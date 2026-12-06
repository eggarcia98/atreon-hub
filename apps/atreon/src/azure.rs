//! `atreon azure ...`: read Azure DevOps work items, link them to a room and
//! post comments. Used by the operator and by agents (the server gives
//! agents `ATREON_CONFIG`).
//!
//! Like `atreon finding`, it runs beside the server: it never takes the
//! instance lock and only reads SQLite. The room snapshot is replaced
//! atomically.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use atreon_azure::{Client, Settings, Snapshot, WorkItem, html_to_text, summary};
use atreon_core::RoomId;
use atreon_instance::ManagedRoot;
use clap::Subcommand;

use crate::finding::{locate, open, room_record};

#[derive(Debug, Subcommand)]
pub(crate) enum AzureCommand {
    /// Print a work item: fields, description, links; optionally its
    /// descendants and comments.
    Item {
        id: u32,
        /// Include its descendants (children, their children…).
        #[arg(long)]
        tree: bool,
        /// Include its comments, newest first.
        #[arg(long)]
        comments: bool,
        /// Print JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Link a work item to the room (of the current directory, or --room)
    /// and save a snapshot of it, with its descendants when --tree. Replaces
    /// any earlier link.
    Link {
        id: u32,
        #[arg(long)]
        tree: bool,
        #[arg(long)]
        room: Option<u64>,
    },
    /// Read the linked work item again and replace the snapshot.
    Refresh {
        #[arg(long)]
        room: Option<u64>,
    },
    /// Print the room's linked work items.
    Show {
        #[arg(long)]
        room: Option<u64>,
    },
    /// Remove the room's link (nothing changes in Azure DevOps).
    Unlink {
        #[arg(long)]
        room: Option<u64>,
    },
    /// Print a work item's comments, newest first.
    Comments {
        id: u32,
        #[arg(long)]
        json: bool,
    },
    /// Add a comment to a work item. The text is HTML (Azure's rich text);
    /// give it with --html, or --file with a path ("-" reads standard
    /// input). Prints the new comment's ID.
    Comment {
        id: u32,
        #[arg(long, conflicts_with = "file")]
        html: Option<String>,
        #[arg(long)]
        file: Option<PathBuf>,
    },
}

pub(crate) fn run(config: &Path, cmd: AzureCommand) -> Result<ExitCode> {
    let (root, store) = open(config)?;
    let settings = Settings::require(&root.data_dir())?;
    let client = Client::new(&settings)?;
    let room_of = |room: Option<u64>| -> Result<RoomId> {
        let room = match room {
            Some(id) => RoomId::new(id).context("invalid room ID")?,
            None => {
                let cwd =
                    std::env::current_dir().context("could not read the current directory")?;
                locate(&root.rooms_dir(), &cwd)?.0
            }
        };
        room_record(&store, room)?;
        Ok(room)
    };

    match cmd {
        AzureCommand::Item {
            id,
            tree,
            comments,
            json,
        } => {
            let items = if tree {
                let (items, truncated) = client.tree(
                    id,
                    atreon_azure::MAX_TREE_DEPTH,
                    atreon_azure::MAX_TREE_ITEMS,
                )?;
                if truncated {
                    eprintln!(
                        "note: only the first {} work items are shown",
                        atreon_azure::MAX_TREE_ITEMS
                    );
                }
                items
            } else {
                vec![(client.item(id)?, 0)]
            };
            let comments = if comments {
                Some(client.comments(id)?)
            } else {
                None
            };
            if json {
                let items: Vec<_> = items
                    .iter()
                    .map(|(item, depth)| serde_json::json!({"depth": depth, "item": item}))
                    .collect();
                let out = serde_json::json!({"items": items, "comments": comments});
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                print_item(&items[0].0);
                if items.len() > 1 {
                    println!("\nDescendants:");
                    for (item, depth) in &items[1..] {
                        println!("{}{}", "  ".repeat(*depth), line(item));
                    }
                }
                if let Some(comments) = comments {
                    print_comments(&comments);
                }
            }
        }
        AzureCommand::Link { id, tree, room } => {
            let room = room_of(room)?;
            let snapshot =
                Snapshot::fetch(&client, &settings.organization, &settings.project, id, tree)?;
            snapshot.save(&private_dir(&root, room))?;
            println!(
                "Linked {} #{} to room {room} ({} work item{}).",
                snapshot.items[0].kind,
                id,
                snapshot.items.len(),
                if snapshot.items.len() == 1 { "" } else { "s" }
            );
        }
        AzureCommand::Refresh { room } => {
            let room = room_of(room)?;
            let dir = private_dir(&root, room);
            let Some(old) = Snapshot::load(&dir)? else {
                bail!("room {room} has no linked work item");
            };
            let snapshot = Snapshot::fetch(
                &client,
                &settings.organization,
                &settings.project,
                old.root,
                old.tree,
            )?;
            snapshot.save(&dir)?;
            println!(
                "Refreshed #{} ({} work items).",
                old.root,
                snapshot.items.len()
            );
        }
        AzureCommand::Show { room } => {
            let room = room_of(room)?;
            match Snapshot::load(&private_dir(&root, room))? {
                None => println!("Room {room} has no linked work item."),
                Some(s) => {
                    println!(
                        "Linked from {}/{} at {}:",
                        s.organization, s.project, s.fetched_at
                    );
                    for item in &s.items {
                        let who = item
                            .assigned_to
                            .as_deref()
                            .map(|a| format!(" ({a})"))
                            .unwrap_or_default();
                        println!(
                            "{}#{} {} · {} · {}{who}",
                            "  ".repeat(item.depth),
                            item.id,
                            item.kind,
                            item.state,
                            item.title
                        );
                    }
                    if let Some(text) = &s.items[0].summary {
                        println!("\n{text}");
                    }
                }
            }
        }
        AzureCommand::Unlink { room } => {
            let room = room_of(room)?;
            Snapshot::remove(&private_dir(&root, room))?;
            println!("Room {room} has no linked work item now.");
        }
        AzureCommand::Comments { id, json } => {
            let comments = client.comments(id)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&comments)?);
            } else {
                print_comments(&comments);
            }
        }
        AzureCommand::Comment { id, html, file } => {
            let html = match (html, file) {
                (Some(html), _) => html,
                (None, Some(path)) if path.as_os_str() == "-" => {
                    std::io::read_to_string(std::io::stdin())
                        .context("could not read standard input")?
                }
                (None, Some(path)) => std::fs::read_to_string(&path)
                    .with_context(|| format!("could not read {}", path.display()))?,
                (None, None) => bail!("give the comment with --html or --file"),
            };
            let comment = client.add_comment(id, &html)?;
            println!("{}", comment.id);
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn private_dir(root: &ManagedRoot, room: RoomId) -> PathBuf {
    root.rooms_dir().join(room.dir_name()).join(".atreon")
}

fn line(item: &WorkItem) -> String {
    let who = item
        .assigned_to
        .as_deref()
        .map(|a| format!(" ({a})"))
        .unwrap_or_default();
    format!(
        "#{} {} · {} · {}{who}",
        item.id, item.kind, item.state, item.title
    )
}

fn print_item(item: &WorkItem) {
    println!("{}", line(item));
    let mut facts = Vec::new();
    if let Some(i) = &item.iteration {
        facts.push(format!("Iteration: {i}"));
    }
    if let Some(a) = &item.area {
        facts.push(format!("Area: {a}"));
    }
    if let Some(p) = item.priority {
        facts.push(format!("Priority: {p}"));
    }
    if !item.tags.is_empty() {
        facts.push(format!("Tags: {}", item.tags.join(", ")));
    }
    if !facts.is_empty() {
        println!("{}", facts.join("   "));
    }
    let ids = |v: &[u32]| {
        v.iter()
            .map(|i| format!("#{i}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if let Some(p) = item.parent {
        println!("Parent: #{p}");
    }
    if !item.children.is_empty() {
        println!("Children: {}", ids(&item.children));
    }
    if !item.related.is_empty() {
        println!("Related: {}", ids(&item.related));
    }
    println!("URL: {}", item.url);
    if let Some(text) = summary(item) {
        println!("\n{text}");
    }
}

fn print_comments(comments: &[atreon_azure::Comment]) {
    println!("\nComments ({}):", comments.len());
    for c in comments {
        println!(
            "\n— {} · {} (#{})",
            c.author.as_deref().unwrap_or("unknown"),
            c.created_at.as_deref().unwrap_or(""),
            c.id
        );
        println!("{}", html_to_text(&c.html));
    }
}
