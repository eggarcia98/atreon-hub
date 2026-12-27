//! Phase P2 acceptance tests: catalog, provisioning, close/reopen, release
//! and reconciliation, using real Git repositories in temporary directories.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use atreon_core::{RepoState, RoomId, RoomKind, RoomState, WorktreeState};
use atreon_store::StoreError;
use atreon_workspace::{Blocker, RoomRequest, WorkspaceError};
use common::{Fixture, git, git_ok, member, repo};

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// Asserts no symlink exists anywhere under `dir` (except inside `.git`
/// directories, which the manager does not create).
fn assert_no_symlinks(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let ty = entry.file_type().unwrap();
        assert!(
            !ty.is_symlink(),
            "unexpected symlink {}",
            entry.path().display()
        );
        if ty.is_dir() && entry.file_name() != ".git" {
            assert_no_symlinks(&entry.path());
        }
    }
}

// ----- catalog ---------------------------------------------------------------

#[test]
fn clone_creates_verified_repository() {
    let mut f = Fixture::new();
    let id = f.add_repo("frontend");
    let rec = f.ws().store().repository(&id).unwrap().unwrap();
    assert_eq!(rec.state, RepoState::Ready);
    let base = f.base_path("frontend");
    assert!(base.join(".git").is_dir());
    assert!(!base.join(".git/objects/info/alternates").exists());
    assert_eq!(git(&base, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    assert!(f.ws().store().running_operations().unwrap().is_empty());
}

#[test]
fn failed_clones_can_be_retried_with_another_url_or_removed() {
    let mut f = Fixture::new();
    let missing = f.tmp.path().join("does-not-exist");
    let broken = repo("broken");
    f.ws()
        .clone_repository(broken.clone(), missing.to_str().unwrap(), false)
        .unwrap_err();

    // Retrying a clone that is not failed is refused.
    f.add_repo("frontend");
    let err = f.ws().retry_clone(&repo("frontend"), None).unwrap_err();
    assert!(
        matches!(
            err,
            WorkspaceError::Store(StoreError::RepositoryState { .. })
        ),
        "{err}"
    );

    // Retry with the same (still bad) URL fails again and stays failed.
    f.ws().retry_clone(&broken, None).unwrap_err();
    let rec = f.ws().store().repository(&broken).unwrap().unwrap();
    assert_eq!(rec.state, RepoState::CloneFailed);

    // Retry with a working URL succeeds and records it.
    let origin = f.origin("broken-origin");
    let rec = f
        .ws()
        .retry_clone(&broken, Some(origin.to_str().unwrap()))
        .unwrap();
    assert_eq!(rec.state, RepoState::Ready);
    assert_eq!(rec.remote_url, origin.to_str().unwrap());
    assert!(f.base_path("broken").join(".git").is_dir());

    // An unused repository can be removed, with its base checkout.
    f.ws().remove_repository(&broken).unwrap();
    assert!(f.ws().store().repository(&broken).unwrap().is_none());
    assert!(!f.base_path("broken").exists());

    // A repository used by a room cannot.
    f.ws()
        .create_room("t", &[member("frontend", "origin/main")])
        .unwrap();
    let err = f.ws().remove_repository(&repo("frontend")).unwrap_err();
    assert!(
        matches!(
            err,
            WorkspaceError::Store(StoreError::RepositoryInUse { .. })
        ),
        "{err}"
    );
    assert!(f.base_path("frontend").join(".git").is_dir());
}

#[test]
fn default_base_follows_the_remote_default_branch() {
    let mut f = Fixture::new();
    let id = f.add_repo("frontend");
    assert_eq!(
        f.ws().default_base(&id).unwrap().as_deref(),
        Some("origin/main")
    );

    // A remote whose default branch is not `main`.
    let origin = f.origin("legacy");
    git(&origin, &["branch", "-m", "main", "master"]);
    let legacy = repo("legacy");
    f.ws()
        .clone_repository(legacy.clone(), origin.to_str().unwrap(), false)
        .unwrap();
    assert_eq!(
        f.ws().default_base(&legacy).unwrap().as_deref(),
        Some("origin/master")
    );

    // A clone without origin/HEAD has no default.
    let base = f.base_path("legacy");
    git(
        &base,
        &["symbolic-ref", "--delete", "refs/remotes/origin/HEAD"],
    );
    assert_eq!(f.ws().default_base(&legacy).unwrap(), None);
}

#[test]
fn clone_rejects_duplicates_and_records_failures() {
    let mut f = Fixture::new();
    f.add_repo("frontend");
    let origin = f.origin("again");
    let err = f
        .ws()
        .clone_repository(repo("frontend"), origin.to_str().unwrap(), false)
        .unwrap_err();
    assert!(
        matches!(err, WorkspaceError::Store(StoreError::RepositoryExists(_))),
        "{err}"
    );

    let missing = f.tmp.path().join("does-not-exist");
    let err = f
        .ws()
        .clone_repository(repo("broken"), missing.to_str().unwrap(), false)
        .unwrap_err();
    assert!(matches!(err, WorkspaceError::Git(_)), "{err}");
    let rec = f.ws().store().repository(&repo("broken")).unwrap().unwrap();
    assert_eq!(rec.state, RepoState::CloneFailed);
    assert!(rec.last_error.is_some());

    let err = f
        .ws()
        .clone_repository(repo("dash"), "--upload-pack=evil", false)
        .unwrap_err();
    assert!(matches!(err, WorkspaceError::InvalidInput(_)), "{err}");
}

#[test]
fn fetch_updates_remote_refs_without_touching_base_checkout() {
    let mut f = Fixture::new();
    f.add_repo("frontend");
    let origin = f.tmp.path().join("origins/frontend");
    fs::write(origin.join("new.txt"), "new").unwrap();
    git(&origin, &["add", "."]);
    git(&origin, &["commit", "-q", "-m", "second"]);
    let base = f.base_path("frontend");
    let head_before = git(&base, &["rev-parse", "HEAD"]);

    f.ws().fetch_repository(&repo("frontend")).unwrap();
    assert_eq!(git(&base, &["rev-parse", "HEAD"]), head_before);
    assert_eq!(
        git(&base, &["rev-parse", "origin/main"]),
        git(&origin, &["rev-parse", "HEAD"])
    );
    assert!(!base.join("new.txt").exists());
}

// ----- provisioning ------------------------------------------------------------

#[test]
fn single_repo_room_layout() {
    let mut f = Fixture::new();
    f.add_repo("frontend");
    let room = f
        .ws()
        .create_room("Fix login", &[member("frontend", "origin/main")])
        .unwrap();
    assert_eq!(room.state, RoomState::Ready);
    assert_eq!(room.members[0].branch.as_deref(), Some("feat/fix-login"));
    assert_eq!(room.members[0].state, WorktreeState::Created);

    let wt = f.wt(room.id, "frontend");
    let base = f.base_path("frontend");
    // Git reports the worktree as linked to the right base repository.
    let list = git(&base, &["worktree", "list", "--porcelain"]);
    assert!(
        list.contains(&format!("worktree {}", wt.display())),
        "{list}"
    );
    assert!(list.contains("branch refs/heads/feat/fix-login"), "{list}");
    assert!(wt.join(".git").is_file(), ".git must be a pointer file");
    assert_eq!(
        git(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "feat/fix-login"
    );

    let room_dir = f.ws().room_dir(room.id);
    let private = room_dir.join(".atreon");
    assert_eq!(mode(&room_dir), 0o700);
    assert_eq!(mode(&private), 0o700);
    assert!(private.join("findings").is_dir());
    assert!(private.join("sessions").is_dir());
    // The plan is written by the room's agents, on its first change.
    assert!(!private.join("plan.json").exists());
    assert!(!private.join("handoff.json").exists());

    assert!(
        !git_ok(&room_dir, &["rev-parse", "--show-toplevel"]) || {
            // The room root must not itself be a repository.
            git(&room_dir, &["rev-parse", "--show-toplevel"]) != room_dir.display().to_string()
        }
    );
    assert!(!f.tmp.path().join("root/data/rooms").exists());
    assert_no_symlinks(&room_dir);
}

#[test]
fn multi_repo_room_uses_same_layout() {
    let mut f = Fixture::new();
    for name in ["frontend", "backend", "shared"] {
        f.add_repo(name);
    }
    let room = f
        .ws()
        .create_room(
            "Cross-repo change",
            &[
                member("frontend", "origin/main"),
                member("backend", "main"),
                member("shared", "origin/main"),
            ],
        )
        .unwrap();
    assert_eq!(room.state, RoomState::Ready);
    for name in ["frontend", "backend", "shared"] {
        let wt = f.wt(room.id, name);
        let base = f.base_path(name);
        assert_eq!(
            git(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "feat/cross-repo-change"
        );
        let common = git(
            &wt,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        );
        assert_eq!(Path::new(&common), base.join(".git"), "{name}");
    }
    let room_dir = f.ws().room_dir(room.id);
    assert_no_symlinks(&room_dir);
}

#[test]
fn rooms_take_an_optional_id_kind_and_branch() {
    let mut f = Fixture::new();
    f.add_repo("frontend");
    let m = [member("frontend", "origin/main")];

    // Explicit ID, kind and the generated branch.
    let room = f
        .ws()
        .create_room_with(
            &RoomRequest {
                id: Some(RoomId::new(500).unwrap()),
                title: "Login crash on Safari".into(),
                kind: RoomKind::Bug,
                branch: None,
                existing_branch: false,
                pre_room: false,
            },
            &m,
        )
        .unwrap();
    assert_eq!(room.id.get(), 500);
    assert_eq!(room.kind, RoomKind::Bug);
    assert_eq!(
        room.members[0].branch.as_deref(),
        Some("fix/500-login-crash-on-safari")
    );
    assert!(f.wt(room.id, "frontend").join(".git").is_file());

    // Without an ID the sequence continues after it.
    let next = f.ws().create_room("Next", &m).unwrap();
    assert_eq!(next.id.get(), 501);

    // A custom branch is used as given.
    let custom = f
        .ws()
        .create_room_with(
            &RoomRequest {
                branch: Some("release/2.0-prep".into()),
                ..RoomRequest::titled("Prep")
            },
            &m,
        )
        .unwrap();
    assert_eq!(
        custom.members[0].branch.as_deref(),
        Some("release/2.0-prep")
    );

    // Conflicts are refused before anything is recorded.
    let before = f.ws().rooms().unwrap().len();
    let taken_id = f.ws().create_room_with(
        &RoomRequest {
            id: Some(RoomId::new(500).unwrap()),
            ..RoomRequest::titled("Other")
        },
        &m,
    );
    assert!(
        matches!(
            taken_id,
            Err(WorkspaceError::Store(StoreError::RoomExists(_)))
        ),
        "{taken_id:?}"
    );
    let taken_branch = f.ws().create_room("Next", &m);
    assert!(
        matches!(taken_branch, Err(WorkspaceError::BranchExists { .. })),
        "{taken_branch:?}"
    );
    let bad_branch = f.ws().create_room_with(
        &RoomRequest {
            branch: Some("bad..name".into()),
            ..RoomRequest::titled("Bad")
        },
        &m,
    );
    assert!(
        matches!(bad_branch, Err(WorkspaceError::InvalidInput(_))),
        "{bad_branch:?}"
    );
    assert_eq!(f.ws().rooms().unwrap().len(), before);
}

#[test]
fn deleting_a_room_releases_it_and_frees_its_id_but_keeps_branches() {
    let mut f = Fixture::new();
    f.add_repo("frontend");
    let m = [member("frontend", "origin/main")];
    let request = RoomRequest {
        id: Some(RoomId::new(500).unwrap()),
        ..RoomRequest::titled("Doomed")
    };
    let room = f.ws().create_room_with(&request, &m).unwrap();
    let id = room.id;
    let wt = f.wt(id, "frontend");
    let branch = room.members[0].branch.clone().unwrap();
    let private = f.ws().private_dir(id);
    assert!(private.join("findings").is_dir());

    // A dirty worktree blocks, and nothing changes.
    fs::write(wt.join("wip.txt"), "unsaved").unwrap();
    let plan = f.ws().plan_delete(id).unwrap();
    assert!(plan.is_blocked());
    let err = f.ws().delete_room(id).unwrap_err();
    assert!(matches!(err, WorkspaceError::DeleteBlocked { .. }), "{err}");
    assert_eq!(f.ws().room(id).unwrap().state, RoomState::Ready);
    assert!(wt.join("wip.txt").exists());
    fs::remove_file(wt.join("wip.txt")).unwrap();

    // A file the hub did not create in the room directory blocks too.
    let stray = f.ws().room_dir(id).join("notes.md");
    fs::write(&stray, "mine").unwrap();
    assert!(!f.ws().plan_delete(id).unwrap().unexpected.is_empty());
    assert!(f.ws().delete_room(id).is_err());
    fs::remove_file(&stray).unwrap();

    // Clean: everything of the room goes, the branch stays.
    assert!(!f.ws().plan_delete(id).unwrap().is_blocked());
    f.ws().delete_room(id).unwrap();
    assert!(matches!(
        f.ws().room(id),
        Err(WorkspaceError::RoomNotFound(_))
    ));
    assert!(!f.ws().room_dir(id).exists());
    assert!(git_ok(
        &f.base_path("frontend"),
        &["show-ref", "--verify", &format!("refs/heads/{branch}")]
    ));

    // The ID can be used again (with another branch name).
    let again = f
        .ws()
        .create_room_with(
            &RoomRequest {
                branch: Some("feat/doomed-again".into()),
                existing_branch: false,
                ..request
            },
            &m,
        )
        .unwrap();
    assert_eq!(again.id, id);
}

#[test]
fn room_creation_validates_before_writing() {
    let mut f = Fixture::new();
    f.add_repo("frontend");
    let cases = [
        f.ws()
            .create_room("t", &[member("frontend", "no-such-ref")]),
        f.ws().create_room("t", &[member("missing", "main")]),
        f.ws().create_room("t", &[]),
        f.ws().create_room("   ", &[member("frontend", "main")]),
        f.ws().create_room(
            "t",
            &[member("frontend", "main"), member("frontend", "main")],
        ),
        f.ws().create_room("t", &[member("frontend", "--all")]),
    ];
    for result in cases {
        assert!(result.is_err());
    }
    assert!(
        f.ws().rooms().unwrap().is_empty(),
        "no room may be recorded"
    );
    assert!(
        fs::read_dir(f.tmp.path().join("root/rooms"))
            .unwrap()
            .next()
            .is_none()
    );
}

#[test]
fn failure_on_second_of_three_repos_is_recoverable() {
    let mut f = Fixture::new();
    for name in ["alpha", "bravo", "charlie"] {
        f.add_repo(name);
    }
    // Inject a failure: the room branch already exists in "bravo". A title
    // without ASCII letters makes the branch depend on the room ID, so it
    // is only known (and checked) during provisioning.
    let bravo = f.base_path("bravo");
    git(&bravo, &["branch", "feat/room-1"]);
    let bravo_head = git(&bravo, &["rev-parse", "HEAD"]);

    let err = f
        .ws()
        .create_room(
            "— — —",
            &[
                member("alpha", "main"),
                member("bravo", "main"),
                member("charlie", "main"),
            ],
        )
        .unwrap_err();
    assert!(
        matches!(err, WorkspaceError::ProvisionFailed { .. }),
        "{err}"
    );
    assert!(err.to_string().contains("already exists"), "{err}");

    let id = RoomId::new(1).unwrap();
    let room = f.ws().room(id).unwrap();
    assert_eq!(room.state, RoomState::ProvisionFailed);
    let states: Vec<_> = room.members.iter().map(|m| m.state).collect();
    assert_eq!(
        states,
        [
            WorktreeState::Created,
            WorktreeState::Pending,
            WorktreeState::Pending
        ]
    );
    // The base checkout of the failed repo is untouched.
    assert_eq!(git(&bravo, &["rev-parse", "HEAD"]), bravo_head);
    assert_eq!(git(&bravo, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    assert_eq!(git(&bravo, &["status", "--porcelain"]), "");
    assert!(f.ws().store().running_operations().unwrap().is_empty());

    // Retry without fixing: still refused, nothing forced.
    assert!(f.ws().retry_provision(id).is_err());
    // The operator resolves the collision, then retries.
    git(&bravo, &["branch", "-D", "feat/room-1"]);
    let room = f.ws().retry_provision(id).unwrap();
    assert_eq!(room.state, RoomState::Ready);
    assert!(
        room.members
            .iter()
            .all(|m| m.state == WorktreeState::Created)
    );
}

#[test]
fn room_folders_are_named_after_the_title_and_never_reused() {
    let mut f = Fixture::new();
    f.add_repo("frontend");
    let rooms = f.tmp.path().join("root/rooms");
    // A folder on disk that is not a room is left alone.
    fs::create_dir(rooms.join("fix-login")).unwrap();
    let ws = f.ws();
    let first = ws
        .create_room("Fix login", &[member("frontend", "main")])
        .unwrap();
    assert_eq!(first.dir, "fix-login-2");
    assert!(rooms.join("fix-login-2/frontend/.git").is_file());
    assert_eq!(ws.room_by_dir("fix-login-2").unwrap(), Some(first.id));
    assert_eq!(ws.room_by_dir("fix-login").unwrap(), None);
    let second = ws
        .create_room_with(
            &RoomRequest {
                branch: Some("feat/fix-login-again".into()),
                ..RoomRequest::titled("Fix login")
            },
            &[member("frontend", "main")],
        )
        .unwrap();
    assert_eq!(second.dir, "fix-login-3");
    assert_eq!(ws.room_dir(second.id), rooms.join("fix-login-3"));
}

#[test]
fn unexpected_room_directory_is_not_adopted() {
    let mut f = Fixture::new();
    f.add_repo("frontend");
    let stray = f.tmp.path().join("root/rooms/room-1");
    fs::create_dir(&stray).unwrap();
    fs::write(stray.join("keep.txt"), "operator data").unwrap();

    // A title without letters or digits falls back to `room-<id>`.
    let err = f
        .ws()
        .create_room("!!!", &[member("frontend", "main")])
        .unwrap_err();
    assert!(
        err.to_string().contains("unexpected existing path"),
        "{err}"
    );
    let id = RoomId::new(1).unwrap();
    assert_eq!(f.ws().room(id).unwrap().state, RoomState::ProvisionFailed);
    // Retrying must not adopt a directory without .atreon/.
    assert!(f.ws().retry_provision(id).is_err());
    assert_eq!(
        fs::read_to_string(stray.join("keep.txt")).unwrap(),
        "operator data"
    );
}

// ----- close / reopen ----------------------------------------------------------------

#[test]
fn close_is_refused_while_a_run_is_active_and_launch_dir_is_the_anchor() {
    let mut f = Fixture::new();
    f.add_repo("frontend");
    f.add_repo("backend");
    let id = f
        .ws()
        .create_room(
            "t",
            &[member("frontend", "main"), member("backend", "main")],
        )
        .unwrap()
        .id;
    assert_eq!(
        f.ws().launch_dir(id, &repo("backend")).unwrap(),
        f.wt(id, "backend")
    );
    assert!(f.ws().launch_dir(id, &repo("other")).is_err());

    let db = f.raw_db();
    db.execute_batch(
        "INSERT INTO sessions (id, room_id, tool, anchor_repo, created_at)
           VALUES ('00000000-0000-4000-8000-000000000001', 1, 'fake', 'frontend', 'x');
         INSERT INTO runs (id, session_id, room_id, idempotency_key, state, program, cwd, started_at)
           VALUES ('00000000-0000-4000-8000-000000000002',
                   '00000000-0000-4000-8000-000000000001', 1, 'k', 'running', '/bin/sh', '/', 'x');",
    )
    .unwrap();
    assert!(matches!(
        f.ws()
            .edit_repository(&repo("frontend"), &repo("client"), None, None),
        Err(WorkspaceError::ActiveRun { .. })
    ));
    let err = f.ws().close_room(id).unwrap_err();
    assert!(matches!(err, WorkspaceError::ActiveRun { .. }), "{err}");
    assert_eq!(f.ws().room(id).unwrap().state, RoomState::Ready);

    db.execute_batch("UPDATE runs SET state = 'stopped'")
        .unwrap();
    f.ws().close_room(id).unwrap();
    assert!(matches!(
        f.ws().launch_dir(id, &repo("frontend")),
        Err(WorkspaceError::InvalidRoomState { .. })
    ));
}

#[test]
fn close_and_reopen() {
    let mut f = Fixture::new();
    f.add_repo("frontend");
    let id = f
        .ws()
        .create_room("t", &[member("frontend", "main")])
        .unwrap()
        .id;
    assert!(matches!(
        f.ws().reopen_room(id),
        Err(WorkspaceError::InvalidRoomState { .. })
    ));
    assert_eq!(f.ws().close_room(id).unwrap().state, RoomState::Closed);
    assert!(f.wt(id, "frontend").is_dir(), "close keeps worktrees");
    assert!(matches!(
        f.ws().close_room(id),
        Err(WorkspaceError::InvalidRoomState { .. })
    ));
    // An agent may have switched branches; reopen still works.
    git(&f.wt(id, "frontend"), &["switch", "-q", "-c", "feature/x"]);
    assert_eq!(f.ws().reopen_room(id).unwrap().state, RoomState::Ready);
}

// ----- release -------------------------------------------------------------------

fn closed_room(f: &mut Fixture, names: &[&str]) -> RoomId {
    for name in names {
        f.add_repo(name);
    }
    let members: Vec<_> = names.iter().map(|n| member(n, "main")).collect();
    let id = f.ws().create_room("t", &members).unwrap().id;
    f.ws().close_room(id).unwrap();
    id
}

fn blockers(f: &mut Fixture, id: RoomId) -> Vec<Blocker> {
    f.ws()
        .plan_release(id)
        .unwrap()
        .worktrees
        .into_iter()
        .flat_map(|w| w.blockers)
        .collect()
}

#[test]
fn release_requires_closed_room() {
    let mut f = Fixture::new();
    f.add_repo("frontend");
    let id = f
        .ws()
        .create_room("t", &[member("frontend", "main")])
        .unwrap()
        .id;
    assert!(matches!(
        f.ws().release_room(id),
        Err(WorkspaceError::InvalidRoomState { .. })
    ));
}

#[test]
fn release_blocks_on_tracked_and_untracked_changes() {
    let mut f = Fixture::new();
    let id = closed_room(&mut f, &["frontend"]);
    let wt = f.wt(id, "frontend");

    fs::write(wt.join("README.md"), "changed").unwrap();
    assert!(matches!(blockers(&mut f, id)[..], [Blocker::Changes(_)]));
    git(&wt, &["checkout", "--", "README.md"]);

    fs::write(wt.join("notes.txt"), "untracked").unwrap();
    assert!(matches!(blockers(&mut f, id)[..], [Blocker::Changes(_)]));
    let err = f.ws().release_room(id).unwrap_err();
    assert!(matches!(err, WorkspaceError::ReleaseBlocked(_)), "{err}");
    assert!(wt.join("notes.txt").exists(), "nothing may be removed");
    let room = f.ws().room(id).unwrap();
    assert_eq!(room.state, RoomState::Closed);
    assert!(room.last_error.unwrap().contains("untracked"));
}

#[test]
fn release_blocks_on_lock() {
    let mut f = Fixture::new();
    let id = closed_room(&mut f, &["frontend"]);
    let wt = f.wt(id, "frontend");
    let base = f.base_path("frontend");
    git(&base, &["worktree", "lock", wt.to_str().unwrap()]);
    assert_eq!(
        blockers(&mut f, id),
        [Blocker::Locked {
            path: wt.clone(),
            reason: None
        }]
    );
    assert!(f.ws().release_room(id).is_err());
    assert!(wt.is_dir());
}

#[test]
fn release_blocks_on_merge_in_progress() {
    let mut f = Fixture::new();
    let id = closed_room(&mut f, &["frontend"]);
    let wt = f.wt(id, "frontend");
    git(&wt, &["switch", "-q", "-c", "side"]);
    fs::write(wt.join("README.md"), "side\n").unwrap();
    git(&wt, &["commit", "-q", "-am", "side"]);
    git(&wt, &["switch", "-q", "feat/t"]);
    fs::write(wt.join("README.md"), "room\n").unwrap();
    git(&wt, &["commit", "-q", "-am", "room"]);
    assert!(
        !git_ok(&wt, &["merge", "-q", "side"]),
        "merge must conflict"
    );

    let found = blockers(&mut f, id);
    assert!(
        found.contains(&Blocker::OperationInProgress("merge")),
        "{found:?}"
    );
}

#[test]
fn release_blocks_on_unreachable_detached_head() {
    let mut f = Fixture::new();
    let id = closed_room(&mut f, &["frontend"]);
    let wt = f.wt(id, "frontend");

    // Detached at a commit that a branch contains: allowed.
    git(&wt, &["switch", "-q", "--detach"]);
    assert!(blockers(&mut f, id).is_empty());

    // A new commit on the detached HEAD would be lost: blocked.
    fs::write(wt.join("README.md"), "detached work\n").unwrap();
    git(&wt, &["commit", "-q", "-am", "detached"]);
    assert!(matches!(
        blockers(&mut f, id)[..],
        [Blocker::DetachedUnreachable(_)]
    ));
}

#[test]
fn release_lists_ignored_files_then_removes_and_keeps_history() {
    let mut f = Fixture::new();
    let id = closed_room(&mut f, &["frontend", "backend"]);
    let fe = f.wt(id, "frontend");
    fs::create_dir_all(fe.join("node_modules/pkg")).unwrap();
    fs::write(fe.join("node_modules/pkg/index.js"), "x").unwrap();
    // Committed work on the room branch must survive release.
    fs::write(fe.join("feature.txt"), "work").unwrap();
    git(&fe, &["add", "feature.txt"]);
    git(&fe, &["commit", "-q", "-m", "feature"]);
    let room_commit = git(&fe, &["rev-parse", "HEAD"]);

    let plan = f.ws().plan_release(id).unwrap();
    assert!(!plan.is_blocked());
    let fe_check = &plan.worktrees[0];
    assert_eq!(fe_check.ignored, [Path::new("node_modules/")]);

    let room = f.ws().release_room(id).unwrap();
    assert_eq!(room.state, RoomState::Released);
    assert!(
        room.members
            .iter()
            .all(|m| m.state == WorktreeState::Removed)
    );
    for name in ["frontend", "backend"] {
        let base = f.base_path(name);
        assert!(!f.wt(id, name).exists());
        assert!(
            !git(&base, &["worktree", "list", "--porcelain"]).contains("room-1/"),
            "{name} still lists the worktree"
        );
        assert!(git_ok(
            &base,
            &["show-ref", "--verify", "refs/heads/feat/t"]
        ));
    }
    let fe_base = f.base_path("frontend");
    assert_eq!(git(&fe_base, &["rev-parse", "feat/t"]), room_commit);
    let private = f.ws().private_dir(id);
    assert!(private.join("findings").is_dir(), ".atreon is kept");

    // Released is final.
    assert!(f.ws().release_room(id).is_err());
    assert!(f.ws().reopen_room(id).is_err());
}

#[test]
fn provision_failed_room_can_be_released() {
    let mut f = Fixture::new();
    for name in ["alpha", "bravo"] {
        f.add_repo(name);
    }
    git(&f.base_path("bravo"), &["branch", "feat/room-1"]);
    let _ = f
        .ws()
        .create_room("—", &[member("alpha", "main"), member("bravo", "main")]);
    let id = RoomId::new(1).unwrap();
    let plan = f.ws().plan_release(id).unwrap();
    assert_eq!(plan.worktrees.len(), 1, "only the created worktree");
    let room = f.ws().release_room(id).unwrap();
    assert_eq!(room.state, RoomState::Released);
    assert!(!f.wt(id, "alpha").exists());
    // The pre-existing branch in bravo was never touched.
    assert!(git_ok(
        &f.base_path("bravo"),
        &["show-ref", "--verify", "refs/heads/feat/room-1"]
    ));
}

// ----- reconciliation -------------------------------------------------------------

#[test]
fn reconcile_completes_interrupted_provisioning() {
    let mut f = Fixture::new();
    f.add_repo("frontend");
    f.add_repo("backend");
    let id = f
        .ws()
        .create_room(
            "t",
            &[member("frontend", "main"), member("backend", "main")],
        )
        .unwrap()
        .id;
    // Simulate a crash right after `git worktree add` for backend, before
    // its success was recorded.
    let db = f.raw_db();
    db.execute_batch(
        "UPDATE rooms SET state = 'provisioning' WHERE id = 1;
         UPDATE room_repositories SET worktree_state = 'pending' WHERE repo_id = 'backend';
         INSERT INTO operations (kind, room_id, state, started_at)
           VALUES ('provision', 1, 'running', 'x');",
    )
    .unwrap();
    drop(db);
    f.restart();

    let report = f.ws().reconcile().unwrap();
    assert_eq!(report.actions.len(), 1, "{:?}", report.actions);
    let room = f.ws().room(id).unwrap();
    assert_eq!(room.state, RoomState::Ready);
    assert!(
        room.members
            .iter()
            .all(|m| m.state == WorktreeState::Created)
    );
    assert!(f.ws().store().running_operations().unwrap().is_empty());
    assert!(f.ws().reconcile().unwrap().actions.is_empty(), "idempotent");
}

#[test]
fn reconcile_fails_incomplete_provisioning() {
    let mut f = Fixture::new();
    f.add_repo("frontend");
    // Crash after recording intent, before any worktree existed.
    let db = f.raw_db();
    let commit = git(&f.base_path("frontend"), &["rev-parse", "main"]);
    db.execute_batch(&format!(
        "INSERT INTO rooms (id, title, state, created_at, updated_at)
           VALUES (1, 't', 'provisioning', 'x', 'x');
         INSERT INTO room_repositories
           (room_id, repo_id, position, base_ref, base_commit, branch, worktree_state)
           VALUES (1, 'frontend', 0, 'main', '{commit}', 'ai/room-1', 'pending');
         INSERT INTO operations (kind, room_id, state, started_at)
           VALUES ('provision', 1, 'running', 'x');"
    ))
    .unwrap();
    drop(db);
    f.restart();

    f.ws().reconcile().unwrap();
    let id = RoomId::new(1).unwrap();
    assert_eq!(f.ws().room(id).unwrap().state, RoomState::ProvisionFailed);
    let room = f.ws().retry_provision(id).unwrap();
    assert_eq!(room.state, RoomState::Ready);
}

#[test]
fn reconcile_interrupted_release_then_continue() {
    let mut f = Fixture::new();
    let id = closed_room(&mut f, &["frontend", "backend"]);
    // Simulate a crash after removing frontend, before recording it.
    let fe = f.wt(id, "frontend");
    git(
        &f.base_path("frontend"),
        &["worktree", "remove", fe.to_str().unwrap()],
    );
    let db = f.raw_db();
    db.execute_batch(
        "UPDATE room_repositories SET worktree_state = 'removing' WHERE repo_id = 'frontend';
         INSERT INTO operations (kind, room_id, state, started_at)
           VALUES ('release', 1, 'running', 'x');",
    )
    .unwrap();
    drop(db);
    f.restart();

    f.ws().reconcile().unwrap();
    let room = f.ws().room(id).unwrap();
    assert_eq!(room.state, RoomState::Closed, "backend still exists");
    assert_eq!(room.members[0].state, WorktreeState::Removed);
    assert_eq!(room.members[1].state, WorktreeState::Created);
    assert!(room.last_error.unwrap().contains("interrupted"));

    let room = f.ws().release_room(id).unwrap();
    assert_eq!(room.state, RoomState::Released);
}

#[test]
fn reconcile_interrupted_clone() {
    let mut f = Fixture::new();
    let db = f.raw_db();
    db.execute_batch(
        "INSERT INTO repositories (id, remote_url, state, created_at, updated_at)
           VALUES ('ghost', 'u', 'cloning', 'x', 'x');
         INSERT INTO operations (kind, repo_id, state, started_at)
           VALUES ('clone', 'ghost', 'running', 'x');",
    )
    .unwrap();
    drop(db);
    f.restart();
    let report = f.ws().reconcile().unwrap();
    assert!(report.actions[0].contains("nothing was left on disk"));
    let rec = f.ws().store().repository(&repo("ghost")).unwrap().unwrap();
    assert_eq!(rec.state, RepoState::CloneFailed);
}

#[test]
fn a_room_can_start_from_an_existing_branch() {
    let mut f = Fixture::new();
    // A branch only the remote has, with its own commit.
    let origin = f.origin("frontend");
    git(&origin, &["checkout", "-q", "-b", "feat/remote-work"]);
    fs::write(origin.join("remote.txt"), "remote\n").unwrap();
    git(&origin, &["add", "."]);
    git(&origin, &["commit", "-q", "-m", "remote work"]);
    git(&origin, &["checkout", "-q", "main"]);
    let id = repo("frontend");
    f.ws()
        .clone_repository(id.clone(), origin.to_str().unwrap(), false)
        .unwrap();
    let base = f.base_path("frontend");
    // A local branch with unpushed work.
    git(&base, &["branch", "feat/local-work", "origin/main"]);
    let local_tip = git(&base, &["rev-parse", "feat/local-work"]);
    let request = |branch: &str| RoomRequest {
        branch: Some(branch.into()),
        existing_branch: true,
        ..RoomRequest::titled("Continue")
    };
    // The member base ref is ignored.
    let m = [member("frontend", "")];

    // The local branch is checked out as it is, never recreated.
    let room = f
        .ws()
        .create_room_with(&request("feat/local-work"), &m)
        .unwrap();
    let wt = f.wt(room.id, "frontend");
    assert_eq!(git(&wt, &["rev-parse", "HEAD"]), local_tip);
    assert_eq!(git(&wt, &["branch", "--show-current"]), "feat/local-work");
    assert_eq!(room.members[0].base_ref, "refs/heads/feat/local-work");

    // A branch only the remote has is created from it and tracks it.
    let room = f
        .ws()
        .create_room_with(&request("feat/remote-work"), &m)
        .unwrap();
    let wt = f.wt(room.id, "frontend");
    assert!(wt.join("remote.txt").is_file());
    assert_eq!(
        git(&wt, &["rev-parse", "--abbrev-ref", "@{upstream}"]),
        "origin/feat/remote-work"
    );

    // A branch already checked out elsewhere is refused before anything
    // is recorded, as is a branch that does not exist.
    let before = f.ws().rooms().unwrap().len();
    let in_use = f.ws().create_room_with(&request("feat/local-work"), &m);
    assert!(
        matches!(in_use, Err(WorkspaceError::BranchInUse { .. })),
        "{in_use:?}"
    );
    let missing = f.ws().create_room_with(&request("feat/nowhere"), &m);
    assert!(
        matches!(missing, Err(WorkspaceError::BranchNotFound { .. })),
        "{missing:?}"
    );
    let unnamed = f.ws().create_room_with(
        &RoomRequest {
            existing_branch: true,
            ..RoomRequest::titled("No branch")
        },
        &m,
    );
    assert!(
        matches!(unnamed, Err(WorkspaceError::InvalidInput(_))),
        "{unnamed:?}"
    );
    assert_eq!(f.ws().rooms().unwrap().len(), before);
}

#[test]
fn branches_lists_local_and_origin_branches_and_marks_those_in_use() {
    let mut f = Fixture::new();
    let origin = f.origin("frontend");
    git(&origin, &["branch", "feat/remote-only"]);
    let id = repo("frontend");
    f.ws()
        .clone_repository(id.clone(), origin.to_str().unwrap(), false)
        .unwrap();
    let base = f.base_path("frontend");
    git(&base, &["branch", "feat/local-only", "origin/main"]);

    let branches = f.ws().branches(&id).unwrap();
    let find = |name: &str| branches.iter().find(|b| b.name == name).cloned();
    // origin/HEAD is not a branch.
    assert!(find("HEAD").is_none());
    let main = find("main").unwrap();
    assert!(main.local && main.remote && main.in_use, "{main:?}");
    let remote = find("feat/remote-only").unwrap();
    assert!(
        !remote.local && remote.remote && !remote.in_use,
        "{remote:?}"
    );
    let local = find("feat/local-only").unwrap();
    assert!(local.local && !local.remote && !local.in_use, "{local:?}");
    let names: Vec<_> = branches.iter().map(|b| b.name.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
}

// ----- pre-rooms -------------------------------------------------------------

fn pre_room(f: &mut Fixture, repos: &[&str]) -> RoomId {
    let members: Vec<_> = repos
        .iter()
        .map(|r| {
            f.add_repo(r);
            member(r, "origin/main")
        })
        .collect();
    f.ws()
        .create_room_with(&RoomRequest::pre_room("Try an idea"), &members)
        .unwrap()
        .id
}

#[test]
fn pre_room_worktrees_are_detached_at_the_base_commit_without_a_branch() {
    let mut f = Fixture::new();
    let id = pre_room(&mut f, &["frontend", "backend"]);
    let room = f.ws().room(id).unwrap();
    assert!(room.pre_room);
    assert_eq!(room.state, RoomState::Ready);
    assert_eq!(room.dir, "pre-try-an-idea");
    for name in ["frontend", "backend"] {
        let wt = f.wt(id, name);
        let base = f.base_path(name);
        assert_eq!(git(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]), "HEAD");
        assert_eq!(
            git(&wt, &["rev-parse", "HEAD"]),
            git(&base, &["rev-parse", "origin/main"])
        );
        // Only the base checkout's own branch exists: none was created.
        assert_eq!(git(&base, &["branch", "--format=%(refname:short)"]), "main");
    }
    assert!(room.members.iter().all(|m| m.branch.is_none()));
    assert_eq!(
        f.ws().launch_dir(id, &repo("frontend")).unwrap(),
        f.wt(id, "frontend")
    );
}

#[test]
fn pre_room_refuses_a_branch_and_room_actions() {
    let mut f = Fixture::new();
    f.add_repo("frontend");
    let request = RoomRequest {
        branch: Some("feat/x".into()),
        ..RoomRequest::pre_room("idea")
    };
    let err = f
        .ws()
        .create_room_with(&request, &[member("frontend", "main")])
        .unwrap_err();
    assert!(matches!(err, WorkspaceError::InvalidInput(_)), "{err}");

    let id = f
        .ws()
        .create_room_with(
            &RoomRequest::pre_room("idea"),
            &[member("frontend", "main")],
        )
        .unwrap()
        .id;
    for err in [
        f.ws().close_room(id).unwrap_err(),
        f.ws().plan_release(id).unwrap_err(),
        f.ws().delete_room(id).unwrap_err(),
    ] {
        assert!(matches!(err, WorkspaceError::PreRoom { .. }), "{err}");
    }

    // And a room cannot be discarded.
    let room = f
        .ws()
        .create_room("t", &[member("frontend", "main")])
        .unwrap()
        .id;
    let err = f.ws().discard_pre_room(room).unwrap_err();
    assert!(matches!(err, WorkspaceError::NotPreRoom(_)), "{err}");
}

#[test]
fn clean_pre_room_is_discarded_with_nothing_to_lose() {
    let mut f = Fixture::new();
    let id = pre_room(&mut f, &["frontend"]);
    let plan = f.ws().plan_discard(id).unwrap();
    assert!(!plan.is_blocked(), "{}", plan.describe_blockers());
    assert_eq!(plan.describe_losses(), "");

    let dir = f.ws().room_dir(id);
    f.ws().discard_pre_room(id).unwrap();
    assert!(!dir.exists());
    assert!(f.ws().store().room(id).unwrap().is_none());
    let base = f.base_path("frontend");
    assert_eq!(
        git(&base, &["worktree", "list", "--porcelain"])
            .matches("worktree ")
            .count(),
        1
    );
    assert!(f.ws().store().running_operations().unwrap().is_empty());
}

#[test]
fn discard_deletes_changes_and_commits_but_keeps_branches() {
    let mut f = Fixture::new();
    let id = pre_room(&mut f, &["frontend"]);
    let wt = f.wt(id, "frontend");
    let base = f.base_path("frontend");

    // A commit on the detached HEAD, a branch, and uncommitted work.
    fs::write(wt.join("README.md"), "detached work\n").unwrap();
    git(&wt, &["commit", "-q", "-am", "detached"]);
    git(&wt, &["branch", "idea-spike"]);
    git(&wt, &["switch", "-q", "--detach", "HEAD"]);
    fs::write(wt.join("README.md"), "more\n").unwrap();
    git(&wt, &["commit", "-q", "-am", "unreachable"]);
    fs::write(wt.join("notes.txt"), "untracked").unwrap();

    let plan = f.ws().plan_discard(id).unwrap();
    assert!(!plan.is_blocked(), "{}", plan.describe_blockers());
    let losses = plan.describe_losses();
    assert!(losses.contains("untracked"), "{losses}");
    assert!(losses.contains("no local branch contains"), "{losses}");

    f.ws().discard_pre_room(id).unwrap();
    assert!(!wt.exists());
    assert!(f.ws().store().room(id).unwrap().is_none());
    assert!(git_ok(
        &base,
        &["rev-parse", "--verify", "refs/heads/idea-spike"]
    ));
}

#[test]
fn discard_is_blocked_by_an_active_run_and_a_lock() {
    let mut f = Fixture::new();
    let id = pre_room(&mut f, &["frontend"]);
    let wt = f.wt(id, "frontend");
    fs::write(wt.join("notes.txt"), "work").unwrap();

    let db = f.raw_db();
    db.execute_batch(
        "INSERT INTO sessions (id, room_id, tool, anchor_repo, created_at)
           VALUES ('00000000-0000-4000-8000-000000000001', 1, 'fake', 'frontend', 'x');
         INSERT INTO runs (id, session_id, room_id, idempotency_key, state, program, cwd, started_at, console)
           VALUES ('00000000-0000-4000-8000-000000000002',
                   '00000000-0000-4000-8000-000000000001', 1, 'k', 'running', '/bin/sh', '/', 'x', 1);",
    )
    .unwrap();
    let err = f.ws().discard_pre_room(id).unwrap_err();
    assert!(
        matches!(err, WorkspaceError::DiscardBlocked { .. }),
        "{err}"
    );
    assert!(wt.join("notes.txt").exists(), "nothing may be removed");
    assert_eq!(f.ws().room(id).unwrap().state, RoomState::Ready);

    db.execute_batch("UPDATE runs SET state = 'stopped'")
        .unwrap();
    let base = f.base_path("frontend");
    git(
        &base,
        &[
            "worktree",
            "lock",
            "--reason",
            "on a USB disk",
            wt.to_str().unwrap(),
        ],
    );
    let err = f.ws().discard_pre_room(id).unwrap_err().to_string();
    assert!(err.contains("reason: on a USB disk"), "{err}");
    assert!(
        err.contains(&format!("git worktree unlock {}", wt.display())),
        "{err}"
    );
    assert!(wt.join("notes.txt").exists());

    git(&base, &["worktree", "unlock", wt.to_str().unwrap()]);
    f.ws().discard_pre_room(id).unwrap();
    assert!(!wt.exists());
}

#[test]
fn rooms_still_refuse_to_release_changes() {
    let mut f = Fixture::new();
    let id = closed_room(&mut f, &["frontend"]);
    let wt = f.wt(id, "frontend");
    fs::write(wt.join("notes.txt"), "untracked").unwrap();
    assert!(f.ws().release_room(id).is_err());
    assert!(wt.join("notes.txt").exists());
}

#[test]
fn repository_edit_moves_dirty_and_detached_worktrees_and_keeps_their_branches() {
    let mut f = Fixture::new();
    let pre = pre_room(&mut f, &["app"]);
    let room = f
        .ws()
        .create_room("Feature", &[member("app", "origin/main")])
        .unwrap();
    let old = repo("app");
    let new = repo("client");
    let parent = f.ws().room_dir(room.id);
    let tree = f.wt(room.id, "app");
    fs::write(tree.join("README.md"), "work in progress").unwrap();
    fs::write(tree.join("local"), "untracked").unwrap();
    let before = git(&tree, &["status", "--porcelain"]);
    let base = f.base_path("app");
    git(&base, &["branch", "develop"]);
    git(
        &base,
        &["update-ref", "refs/remotes/origin/develop", "HEAD"],
    );
    let db = f.raw_db();
    db.execute(
        "INSERT INTO sessions (id, room_id, tool, anchor_repo, created_at)
         VALUES ('00000000-0000-4000-8000-000000000001', ?1, 'fake', 'app', 'x')",
        [i64::try_from(room.id.get()).unwrap()],
    )
    .unwrap();
    let updated = f
        .ws()
        .edit_repository(&old, &new, Some("origin/develop"), None)
        .unwrap();
    assert_eq!(updated.id, new);
    assert!(!base.exists());
    assert!(!tree.exists());
    assert_eq!(f.ws().room_dir(room.id), parent);
    assert_eq!(
        git(&f.wt(room.id, "client"), &["status", "--porcelain"]),
        before
    );
    assert_eq!(
        git(&f.wt(pre, "client"), &["rev-parse", "--abbrev-ref", "HEAD"]),
        "HEAD"
    );
    assert_eq!(
        f.ws().room(room.id).unwrap().members[0].base_ref,
        "origin/main"
    );
    assert_eq!(
        f.ws().default_base(&new).unwrap().as_deref(),
        Some("origin/develop")
    );
    assert_eq!(
        db.query_row("SELECT anchor_repo FROM sessions", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "client"
    );
    assert_eq!(
        f.ws().launch_dir(room.id, &new).unwrap(),
        parent.join("client")
    );
    assert_eq!(
        git(&f.base_path("client"), &["remote", "get-url", "origin"]),
        updated.remote_url
    );
    assert!(f.ws().store().pending_repository_edit().unwrap().is_none());
}

#[test]
fn repository_edit_refuses_collisions_locks_and_unknown_bases_before_moving() {
    let mut f = Fixture::new();
    let old = f.add_repo("app");
    let new = repo("client");
    let a = f
        .ws()
        .create_room("First", &[member("app", "origin/main")])
        .unwrap()
        .id;
    let b = f
        .ws()
        .create_room("Second", &[member("app", "origin/main")])
        .unwrap()
        .id;
    fs::create_dir(f.wt(a, "client")).unwrap();
    assert!(matches!(
        f.ws().edit_repository(&old, &new, None, None),
        Err(WorkspaceError::PathExists(_))
    ));
    fs::remove_dir(f.wt(a, "client")).unwrap();
    let base = f.base_path("app");
    git(
        &base,
        &["worktree", "lock", f.wt(a, "app").to_str().unwrap()],
    );
    assert!(f.ws().edit_repository(&old, &new, None, None).is_err());
    assert!(
        f.ws()
            .edit_repository(&old, &old, Some("origin/missing"), None)
            .is_err()
    );
    assert!(f.wt(a, "app").join(".git").is_file());
    assert!(f.wt(b, "app").join(".git").is_file());
    assert!(f.ws().store().pending_repository_edit().unwrap().is_none());
}

#[test]
fn repository_edit_recovers_interrupted_git_moves() {
    let mut f = Fixture::new();
    let old = f.add_repo("app");
    let new = repo("client");
    let room = f
        .ws()
        .create_room("First", &[member("app", "origin/main")])
        .unwrap()
        .id;
    let base = f.base_path("app");
    f.ws()
        .store()
        .begin_repository_edit(&old, &new, false)
        .unwrap();
    git(
        &base,
        &[
            "worktree",
            "move",
            f.wt(room, "app").to_str().unwrap(),
            f.wt(room, "client").to_str().unwrap(),
        ],
    );
    fs::rename(&base, f.base_path("client")).unwrap();
    f.restart();
    f.ws().reconcile().unwrap();
    assert_eq!(f.ws().launch_dir(room, &old).unwrap(), f.wt(room, "app"));
    assert!(f.ws().store().pending_repository_edit().unwrap().is_none());
    assert!(f.ws().reconcile().unwrap().actions.is_empty());
}

#[test]
fn repository_edit_rolls_back_git_origin_and_dirty_tree_on_catalog_failure() {
    let mut f = Fixture::new();
    let old = f.add_repo("app");
    let new = repo("client");
    let room = f
        .ws()
        .create_room("Changes", &[member("app", "main")])
        .unwrap()
        .id;
    let tree = f.wt(room, "app");
    fs::write(tree.join("unsaved"), "draft").unwrap();
    let base = f.base_path("app");
    let origin = git(&base, &["remote", "get-url", "origin"]);
    let db = f.raw_db();
    db.execute_batch(
        "CREATE TRIGGER block_edit BEFORE UPDATE OF id ON repositories
        BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
    )
    .unwrap();
    let error = f
        .ws()
        .edit_repository(
            &old,
            &new,
            Some("origin/main"),
            Some("git@github.com:org/client.git"),
        )
        .unwrap_err();
    assert!(error.to_string().contains("test failure"), "{error}");
    assert_eq!(git(&base, &["remote", "get-url", "origin"]), origin);
    assert_eq!(fs::read_to_string(tree.join("unsaved")).unwrap(), "draft");
    assert_eq!(f.ws().launch_dir(room, &old).unwrap(), tree);
    assert!(f.ws().store().pending_repository_edit().unwrap().is_none());
    assert!(!f.base_path("client").exists());
    assert!(!f.wt(room, "client").exists());
}

#[test]
fn repository_edit_updates_released_rooms_without_recreating_worktrees() {
    let mut f = Fixture::new();
    let room = closed_room(&mut f, &["app"]);
    f.ws().release_room(room).unwrap();
    f.ws()
        .edit_repository(&repo("app"), &repo("client"), None, None)
        .unwrap();
    assert_eq!(
        f.ws().room(room).unwrap().members[0].repo_id,
        repo("client")
    );
    assert!(!f.wt(room, "client").exists());
    assert!(git_ok(
        &f.base_path("client"),
        &["rev-parse", "--verify", "feat/t"]
    ));
}

#[test]
fn repository_edit_accepts_missing_findings_and_reconciles_documents_on_restart() {
    let mut f = Fixture::new();
    let old = f.add_repo("app");
    let new = repo("client");
    let room = f
        .ws()
        .create_room("Legacy", &[member("app", "main")])
        .unwrap()
        .id;
    let findings = f.ws().room_files(room).findings_dir();
    fs::remove_dir(&findings).unwrap();
    f.ws().edit_repository(&old, &new, None, None).unwrap();
    assert!(!findings.exists());
    // A restart after the catalog transaction but before clearing the journal.
    f.ws()
        .store()
        .begin_repository_edit(&old, &new, false)
        .unwrap();
    f.restart();
    f.ws().reconcile().unwrap();
    assert!(f.ws().store().pending_repository_edit().unwrap().is_none());
    assert_eq!(f.ws().launch_dir(room, &new).unwrap(), f.wt(room, "client"));
}

#[test]
fn repository_edit_updates_unrelated_pre_room_proposals_on_save_and_recovery() {
    use atreon_findings::{ProposalOp, ProposedRepo, ProposedRoom};
    let mut f = Fixture::new();
    let old = f.add_repo("app");
    let new = repo("client");
    let room = pre_room(&mut f, &["other"]);
    let files = f.ws().room_files(room);
    let proposal = |ids: &[&str]| {
        ProposalOp::PutRoom(ProposedRoom {
            title: "Feature".into(),
            kind: RoomKind::Feature,
            branch: None,
            repositories: ids
                .iter()
                .map(|id| ProposedRepo {
                    repo_id: repo(id),
                    base_ref: None,
                })
                .collect(),
            findings: vec![],
            notes: "Keep app in prose".into(),
        })
    };
    // A rename that would create duplicate entries fails before any move.
    files
        .apply_proposal(vec![proposal(&["app", "client"])], "operator")
        .unwrap();
    assert!(f.ws().edit_repository(&old, &new, None, None).is_err());
    assert!(f.base_path("app").exists());
    assert!(f.ws().store().pending_repository_edit().unwrap().is_none());

    files
        .apply_proposal(vec![proposal(&["app"])], "operator")
        .unwrap();
    f.ws().edit_repository(&old, &new, None, None).unwrap();
    let saved = files.proposal().unwrap().unwrap();
    assert_eq!(saved.rooms[0].repositories[0].repo_id, new);
    assert_eq!(saved.rooms[0].notes, "Keep app in prose");
    assert!(f.wt(room, "other").exists());
    assert!(!f.wt(room, "client").exists());

    files
        .apply_proposal(vec![proposal(&["app"])], "operator")
        .unwrap();
    f.ws()
        .store()
        .begin_repository_edit(&old, &new, false)
        .unwrap();
    f.restart();
    f.ws().reconcile().unwrap();
    assert_eq!(
        files.proposal().unwrap().unwrap().rooms[0].repositories[0].repo_id,
        new
    );
    assert!(f.ws().store().pending_repository_edit().unwrap().is_none());
}

// ----- script sheets ---------------------------------------------------------

fn save_sheet(f: &mut Fixture, name: &str) {
    let script = atreon_findings::Script {
        command: "make run".into(),
        engine: "make".into(),
        description: "Run it".into(),
    };
    f.ws()
        .script_sheets()
        .save(
            &repo(name),
            vec![script],
            "0123456789abcdef".into(),
            "agent",
        )
        .unwrap();
}

fn has_sheet(f: &mut Fixture, name: &str) -> bool {
    f.ws().script_sheets().read(&repo(name)).unwrap().is_some()
}

#[test]
fn script_fingerprint_follows_the_tracked_script_files() {
    let mut f = Fixture::new();
    f.add_repo("app");
    let room = f
        .ws()
        .create_room("Scripts", &[member("app", "origin/main")])
        .unwrap()
        .id;
    let tree = f.wt(room, "app");
    let git_program = atreon_workspace::Git::discover().unwrap();
    let print = || atreon_workspace::script_fingerprint(&git_program, &tree).unwrap();

    let empty = print();
    fs::write(tree.join("README.md"), "changed").unwrap();
    fs::write(tree.join("main.rs"), "fn main() {}").unwrap();
    git(&tree, &["add", "."]);
    assert_eq!(print(), empty, "unrelated files");

    fs::create_dir_all(tree.join("apps/web")).unwrap();
    fs::write(tree.join("apps/web/package.json"), "{}").unwrap();
    assert_eq!(print(), empty, "not yet tracked");
    git(&tree, &["add", "."]);
    let nested = print();
    assert_ne!(nested, empty);
    assert_eq!(nested.len(), 16);

    // A link is listed by its target's name; the target is never read.
    let outside = f.tmp.path().join("outside");
    fs::write(&outside, "a").unwrap();
    std::os::unix::fs::symlink(&outside, tree.join("Makefile")).unwrap();
    git(&tree, &["add", "Makefile"]);
    let linked = print();
    assert_ne!(linked, nested);
    fs::write(&outside, "b").unwrap();
    assert_eq!(print(), linked);

    git(&tree, &["commit", "-q", "-m", "scripts"]);
    git(&tree, &["checkout", "-q", "--detach"]);
    assert_eq!(print(), linked, "a detached worktree");
}

#[test]
fn scripts_due_is_false_when_git_fails() {
    let mut f = Fixture::new();
    f.add_repo("app");
    let room = f
        .ws()
        .create_room("Due", &[member("app", "origin/main")])
        .unwrap()
        .id;
    let app = repo("app");
    assert_eq!(
        f.ws().scripts_due(room, std::slice::from_ref(&app)),
        std::slice::from_ref(&app)
    );
    save_sheet(&mut f, "app");
    assert!(
        f.ws()
            .scripts_due(room, std::slice::from_ref(&app))
            .is_empty()
    );

    // From an earlier day, with no worktree for Git to list.
    let file = f.tmp.path().join("root/data/scripts/app.json");
    let sheet = f.ws().script_sheets().read(&app).unwrap().unwrap();
    let text = fs::read_to_string(&file).unwrap();
    fs::write(
        &file,
        text.replace(&sheet.updated_at, "2026-01-01T00:00:00Z"),
    )
    .unwrap();
    fs::remove_dir_all(f.wt(room, "app")).unwrap();
    assert!(f.ws().scripts_due(room, &[app]).is_empty());
}

#[test]
fn script_sheets_follow_renames_and_start_clean_after_removal() {
    let mut f = Fixture::new();
    f.add_repo("app");
    save_sheet(&mut f, "app");
    f.ws()
        .edit_repository(&repo("app"), &repo("client"), None, None)
        .unwrap();
    assert!(!has_sheet(&mut f, "app"));
    assert!(has_sheet(&mut f, "client"));

    // A restart after the catalog commit repeats the rename; here the sheet
    // had not moved yet.
    let dir = f.tmp.path().join("root/data/scripts");
    fs::rename(dir.join("client.json"), dir.join("app.json")).unwrap();
    f.ws()
        .store()
        .begin_repository_edit(&repo("app"), &repo("client"), false)
        .unwrap();
    f.restart();
    f.ws().reconcile().unwrap();
    assert!(!has_sheet(&mut f, "app"));
    assert!(has_sheet(&mut f, "client"));
    // Recovering again keeps the moved sheet.
    f.ws()
        .store()
        .begin_repository_edit(&repo("app"), &repo("client"), false)
        .unwrap();
    f.restart();
    f.ws().reconcile().unwrap();
    assert!(has_sheet(&mut f, "client"));

    f.ws().remove_repository(&repo("client")).unwrap();
    assert!(!has_sheet(&mut f, "client"));
    // A leftover, for example from a restored folder.
    save_sheet(&mut f, "client");
    f.add_repo("client");
    assert!(!has_sheet(&mut f, "client"));
}

#[test]
fn a_leftover_sheet_does_not_attach_to_a_renamed_repository() {
    let mut f = Fixture::new();
    f.add_repo("app");
    save_sheet(&mut f, "client");
    // A refused edit leaves it alone.
    assert!(
        f.ws()
            .edit_repository(&repo("app"), &repo("client"), Some("origin/missing"), None)
            .is_err()
    );
    assert!(has_sheet(&mut f, "client"));
    f.ws()
        .edit_repository(&repo("app"), &repo("client"), None, None)
        .unwrap();
    assert!(!has_sheet(&mut f, "client"));
}

#[test]
fn a_broken_scripts_folder_never_blocks_clones_edits_or_startup() {
    let mut f = Fixture::new();
    let dir = f.tmp.path().join("root/data/scripts");
    let elsewhere = f.tmp.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &dir).unwrap();

    f.add_repo("app");
    f.ws()
        .edit_repository(&repo("app"), &repo("client"), None, None)
        .unwrap();
    assert!(f.ws().store().pending_repository_edit().unwrap().is_none());

    // Recovery after the catalog commit, with a file in the folder's place.
    fs::remove_file(&dir).unwrap();
    fs::write(&dir, "not a folder").unwrap();
    f.ws()
        .store()
        .begin_repository_edit(&repo("app"), &repo("client"), false)
        .unwrap();
    f.restart();
    f.ws().reconcile().unwrap();
    assert!(f.ws().store().pending_repository_edit().unwrap().is_none());
    f.ws().remove_repository(&repo("client")).unwrap();
}
