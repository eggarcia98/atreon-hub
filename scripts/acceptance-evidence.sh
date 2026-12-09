#!/usr/bin/env bash
# Collects release evidence (instance isolation, startup refusals, installer
# and upgrade safety; see docs/contributing/architecture.md) on a host where
# the production and development instances both run.
#
# Run it from the source checkout as your normal user (the production
# user); it uses sudo for the development user and the throwaway install.
# Tokens stay in private temporary files and are never printed or saved.
#
# What it changes:
# - development: a temporary instance under /tmp (deleted), a rebuild and
#   reinstall with scripts/deploy-dev.sh, and a restart you do yourself;
# - development and production: a fixture repository `acceptance-fixture`
#   and a room with the same ID, both deleted again (asks first);
# - a throwaway instance `evidence` installed for a new user (asks first);
#   it is uninstalled at the end, and its user and data are kept until you
#   remove them.
# Production files are only read, except for the fixture room above.
#
# Usage: scripts/acceptance-evidence.sh
#
# Settings (environment):
#   ATREON_PROD_USER        production user (default: you)
#   ATREON_PROD_CONFIG      default ~prod/.config/atreon/prod.toml
#   ATREON_PROD_BIN         default ~prod/.local/bin/atreon
#   ATREON_PROD_WEB         default ~prod/.local/share/atreon-web
#   ATREON_DEV_USER         development user (default atreon-dev)
#   ATREON_DEV_CONFIG       default ~dev/.config/atreon/config.toml
#   ATREON_DEV_BIN          default ~dev/.local/bin/atreon
#   ATREON_DEV_RESTART      command that restarts the development server
#                           (default: you restart it and press Enter)
#   ATREON_EVIDENCE_ROOM_ID room ID created in both instances (default 101)
#   ATREON_EVIDENCE_USER    throwaway install user (default atreon-evidence)
#   ATREON_EVIDENCE_PORT    throwaway install port (default 7409)
#   ATREON_EVIDENCE_SKIP    space-separated sections to skip:
#                           build, room, install
#   ATREON_EVIDENCE_YES=1   do not ask before the changes listed above
#   ATREON_EVIDENCE_DIR     report directory (default
#                           ~/.local/state/atreon-evidence/<UTC time>)
set -uo pipefail

REPO_ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
ME=$(id -un)

home_of() { getent passwd "$1" | cut -d: -f6; }

PROD_USER=${ATREON_PROD_USER:-$ME}
PROD_HOME=$(home_of "$PROD_USER")
PROD_CONFIG=${ATREON_PROD_CONFIG:-$PROD_HOME/.config/atreon/prod.toml}
PROD_BIN=${ATREON_PROD_BIN:-$PROD_HOME/.local/bin/atreon}
PROD_WEB=${ATREON_PROD_WEB:-$PROD_HOME/.local/share/atreon-web}
DEV_USER=${ATREON_DEV_USER:-atreon-dev}
DEV_HOME=$(home_of "$DEV_USER")
DEV_CONFIG=${ATREON_DEV_CONFIG:-$DEV_HOME/.config/atreon/config.toml}
DEV_BIN=${ATREON_DEV_BIN:-$DEV_HOME/.local/bin/atreon}
DEV_RESTART=${ATREON_DEV_RESTART:-}
ROOM_ID=${ATREON_EVIDENCE_ROOM_ID:-101}
EV_USER=${ATREON_EVIDENCE_USER:-atreon-evidence}
EV_PORT=${ATREON_EVIDENCE_PORT:-7409}
EV_INSTANCE=evidence
SKIP=" ${ATREON_EVIDENCE_SKIP:-} "
YES=${ATREON_EVIDENCE_YES:-}
FIXTURE_REPO=acceptance-fixture
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
OUT=${ATREON_EVIDENCE_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/atreon-evidence/$STAMP}

if [ "$(id -u)" -eq 0 ]; then
    echo "Run this as your normal user; it uses sudo where needed." >&2
    exit 2
fi
for u in "$PROD_USER" "$DEV_USER"; do
    if [ -z "$(home_of "$u")" ]; then
        echo "User $u does not exist (set ATREON_PROD_USER / ATREON_DEV_USER)." >&2
        exit 2
    fi
done
if [ "$PROD_USER" = "$DEV_USER" ] && [ "$PROD_CONFIG" = "$DEV_CONFIG" ]; then
    echo "Production and development point to the same config." >&2
    exit 2
fi

mkdir -p -m 0700 "$OUT"
TMP=$(mktemp -d)
exec > >(tee "$OUT/report.txt") 2>&1

PASSED=0 FAILED=0 SKIPPED=0
pass() { PASSED=$((PASSED + 1)); echo "  PASS  $*"; }
fail() { FAILED=$((FAILED + 1)); echo "  FAIL  $*"; }
skip() { SKIPPED=$((SKIPPED + 1)); echo "  SKIP  $*"; }
info() { echo "        $*"; }
section() { echo; echo "== $*"; }
skipped() { [[ $SKIP == *" $1 "* ]]; }

# Runs a command as a user, from / so the caller's directory does not leak.
as_user() {
    local u=$1
    shift
    if [ "$u" = "$ME" ]; then
        (cd / && "$@")
    else
        (cd / && sudo -u "$u" -H -- "$@")
    fi
}

confirm() {
    [ "$YES" = 1 ] && return 0
    local answer
    read -r -p "$1 [y/N] " answer </dev/tty
    [ "$answer" = y ] || [ "$answer" = Y ]
}

# ----- cleanup ---------------------------------------------------------------

CLEANUPS=()
on_exit() {
    local i
    for ((i = ${#CLEANUPS[@]} - 1; i >= 0; i--)); do
        eval "${CLEANUPS[i]}" || echo "cleanup failed: ${CLEANUPS[i]}"
    done
    rm -rf -- "$TMP"
}
trap on_exit EXIT

# ----- instances -------------------------------------------------------------

declare -A USER_OF CONFIG_OF BIN_OF NAME ID PORT ROOT EXCLUDE
USER_OF[prod]=$PROD_USER CONFIG_OF[prod]=$PROD_CONFIG BIN_OF[prod]=$PROD_BIN
USER_OF[dev]=$DEV_USER CONFIG_OF[dev]=$DEV_CONFIG BIN_OF[dev]=$DEV_BIN

# Prints name, ID, port, managed root and excluded paths (one line, `:`
# separated) of a config; never the token.
read_config() {
    as_user "$1" python3 -I -c '
import sys, tomllib
with open(sys.argv[1], "rb") as f:
    c = tomllib.load(f)
print(c["instance"]["name"])
print(c["instance"]["id"])
print(c["server"]["port"])
print(c["paths"]["managed_root"])
print(":".join(c["paths"].get("exclude", [])))
' "$2"
}

load_instance() {
    local i=$1 lines
    mapfile -t lines < <(read_config "${USER_OF[$i]}" "${CONFIG_OF[$i]}") || return 1
    [ "${#lines[@]}" -ge 4 ] || return 1
    NAME[$i]=${lines[0]} ID[$i]=${lines[1]} PORT[$i]=${lines[2]} ROOT[$i]=${lines[3]}
    EXCLUDE[$i]=${lines[4]:-}
    # The token goes straight into a private header file for curl.
    as_user "${USER_OF[$i]}" "${BIN_OF[$i]}" --config "${CONFIG_OF[$i]}" instance token |
        sed 's/^/Authorization: Bearer /' >"$TMP/$i.auth"
    [ -s "$TMP/$i.auth" ]
}

# api <port> <header file> <method> <path> [json body]; sets STATUS, body in $TMP/resp.
api() {
    local args=(-sS -o "$TMP/resp" -w '%{http_code}' -X "$3" "http://127.0.0.1:$1/api/v1$4")
    [ -n "$2" ] && args+=(-H "@$2")
    [ -n "${5:-}" ] && args+=(-H 'Content-Type: application/json' --data-binary "$5")
    STATUS=$(curl "${args[@]}" 2>/dev/null) || STATUS=000
}
api_as() { api "${PORT[$1]}" "$TMP/$1.auth" "${@:2}"; }

# Cleanup call: anything gone already is fine; other answers, and servers
# without the route, are reported so the leftover can be removed by hand.
undo_api() {
    api_as "$@"
    case $STATUS in
    2??) ;;
    404) grep -q "no such API endpoint" "$TMP/resp" &&
        echo "  WARN  cleanup: $1 has no $2 ${3%/*} route (older build); remove ${3##*/} by hand" ;;
    *) echo "  WARN  cleanup: $2 $3 on $1 answered HTTP $STATUS; remove it by hand" ;;
    esac
    true
}

# json <python expression over d>: reads the last response.
json() { python3 -I -c "import json,sys; d=json.load(open(sys.argv[1])); print($1)" "$TMP/resp"; }

overlaps() {
    local a=${1%/}/ b=${2%/}/
    [[ $a == "$b"* || $b == "$a"* ]]
}

# Waits until an instance answers /instance with its own token.
wait_ready() {
    local n
    for n in $(seq 1 "${2:-60}"); do
        api_as "$1" GET /instance
        [ "$STATUS" = 200 ] && return 0
        sleep 1
    done
    return 1
}

echo "Atreon Hub MVP acceptance evidence, $STAMP"
echo "Host: $(hostname), source: $(git -C "$REPO_ROOT" rev-parse --short HEAD 2>/dev/null || echo unknown)"
echo "Report: $OUT/report.txt"

# ----- 1. both instances run at once -----------------------------------------

section "1. Both instances run at once"
for i in prod dev; do
    if ! load_instance "$i"; then
        fail "$i: could not read ${CONFIG_OF[$i]} as ${USER_OF[$i]}"
        echo "Cannot continue without both instances." >&2
        exit 1
    fi
    api_as "$i" GET /instance
    if [ "$STATUS" = 200 ] && [ "$(json 'd["id"]')" = "${ID[$i]}" ]; then
        pass "$i answers on 127.0.0.1:${PORT[$i]}: $(json 'd["name"] + " " + d["id"] + " version " + d["version"]')"
    else
        fail "$i does not answer on 127.0.0.1:${PORT[$i]} with its config's instance ID (HTTP $STATUS)"
        echo "Start both instances first." >&2
        exit 1
    fi
done
[ "${ID[prod]}" != "${ID[dev]}" ] && pass "instance IDs differ" || fail "both instances have ID ${ID[prod]}"
[ "${NAME[prod]}" != "${NAME[dev]}" ] && pass "instance names differ (${NAME[prod]}, ${NAME[dev]})" ||
    fail "both instances are named ${NAME[prod]}"
[ "${PORT[prod]}" != "${PORT[dev]}" ] && pass "ports differ (${PORT[prod]}, ${PORT[dev]})" ||
    fail "both instances use port ${PORT[prod]}"

# ----- 2. tokens -------------------------------------------------------------

section "2. Each instance rejects the other's token"
for pair in "prod dev" "dev prod"; do
    read -r owner other <<<"$pair"
    api "${PORT[$owner]}" "$TMP/$other.auth" GET /instance
    [ "$STATUS" = 401 ] && pass "$owner rejects the $other token (HTTP 401)" ||
        fail "$owner answered HTTP $STATUS to the $other token"
    api "${PORT[$owner]}" "" GET /instance
    [ "$STATUS" = 401 ] && pass "$owner rejects a request without a token (HTTP 401)" ||
        fail "$owner answered HTTP $STATUS without a token"
done

# ----- 3. separate paths -----------------------------------------------------

section "3. Separate paths, databases and native state"
info "prod: user ${USER_OF[prod]}, config ${CONFIG_OF[prod]}, root ${ROOT[prod]}"
info "dev:  user ${USER_OF[dev]}, config ${CONFIG_OF[dev]}, root ${ROOT[dev]}"
overlaps "${ROOT[prod]}" "${ROOT[dev]}" && fail "managed roots overlap" || pass "managed roots do not overlap"
for pair in "dev prod" "prod dev"; do
    read -r a b <<<"$pair"
    if [[ ":${EXCLUDE[$a]}:" == *":${ROOT[$b]}:"* ]]; then
        pass "the $a config excludes the $b root, so it can never be pointed at it"
    else
        info "note: the $a config does not list the $b root in paths.exclude"
    fi
done
db_prod=$(as_user "${USER_OF[prod]}" stat -c '%d:%i' "${ROOT[prod]}/data/manager.db")
db_dev=$(as_user "${USER_OF[dev]}" stat -c '%d:%i' "${ROOT[dev]}/data/manager.db")
[ -n "$db_prod" ] && [ "$db_prod" != "$db_dev" ] &&
    pass "databases are different files (device:inode $db_prod and $db_dev)" ||
    fail "could not tell the databases apart ($db_prod, $db_dev)"
prod_home=$(home_of "${USER_OF[prod]}") dev_home=$(home_of "${USER_OF[dev]}")
if [ "$prod_home" != "$dev_home" ]; then
    pass "native agent state lives in different homes ($prod_home, $dev_home)"
    for d in .claude .codex .local/share/opencode; do
        for i in prod dev; do
            h=$(home_of "${USER_OF[$i]}")
            as_user "${USER_OF[$i]}" test -d "$h/$d" && info "$i: $h/$d exists" || info "$i: $h/$d absent"
        done
    done
else
    fail "both instances run as ${USER_OF[prod]} and share native agent state in $prod_home"
fi

# ----- 4. startup refusals ---------------------------------------------------

section "4. Overlapping roots and a mismatched instance ID stop startup"
# A temporary instance of the development user, so neither real instance is
# touched. The server is started with altered copies of its config.
edit_config() { # <src> <dst> <python statement over s>
    as_user "$DEV_USER" python3 -I -c '
import os, re, sys
s = open(sys.argv[1]).read()
'"$3"'
fd = os.open(sys.argv[2], os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
os.write(fd, s.encode())
os.close(fd)
' "$1" "$2"
}
startup() { # <config> -> sets OUTPUT and CODE
    OUTPUT=$(as_user "$DEV_USER" timeout 20 "$DEV_BIN" --config "$1" serve 2>&1)
    CODE=$?
}
st=$(as_user "$DEV_USER" mktemp -d /tmp/atreon-evidence-startup.XXXXXX)
if [ -n "$st" ]; then
    CLEANUPS+=("as_user '$DEV_USER' rm -rf -- '$st'")
    if as_user "$DEV_USER" "$DEV_BIN" --config "$st/base.toml" instance init \
        --name evidence --port "$EV_PORT" --root "$st/root" >/dev/null &&
        as_user "$DEV_USER" "$DEV_BIN" --config "$st/base.toml" instance check >/dev/null; then
        pass "control: a temporary instance at $st/root passes instance check"

        edit_config "$st/base.toml" "$st/overlap.toml" \
            "s = re.sub(r'exclude\s*=\s*\[.*?\]', 'exclude = [\"' + os.path.dirname(sys.argv[2]) + '\"]', s, flags=re.S)"
        startup "$st/overlap.toml"
        if [ "$CODE" -ne 0 ] && [ "$CODE" -ne 124 ] && grep -q "overlaps excluded path" <<<"$OUTPUT"; then
            pass "a root inside an excluded path stops startup (exit $CODE)"
            info "$(grep -m1 "overlaps" <<<"$OUTPUT")"
        else
            fail "a root inside an excluded path did not stop startup as expected (exit $CODE): $OUTPUT"
        fi

        edit_config "$st/base.toml" "$st/mismatch.toml" \
            "import uuid; s = re.sub(r'(?m)^id\s*=.*$', 'id = \"' + str(uuid.uuid4()) + '\"', s, count=1)"
        startup "$st/mismatch.toml"
        if [ "$CODE" -ne 0 ] && [ "$CODE" -ne 124 ] && grep -q "database belongs to instance" <<<"$OUTPUT"; then
            pass "a config whose instance ID differs from the database's stops startup (exit $CODE)"
            info "$(grep -m1 "database belongs" <<<"$OUTPUT")"
        else
            fail "a mismatched instance ID did not stop startup as expected (exit $CODE): $OUTPUT"
        fi
    else
        fail "could not create the temporary instance in $st"
    fi
else
    fail "could not create a temporary directory as $DEV_USER"
fi

# ----- 5. a development rebuild leaves production unchanged --------------------

section "5. A development rebuild and restart leave production unchanged"
UNIT_DIR=/etc/systemd/system
snapshot() { # <prefix>
    as_user "$PROD_USER" sh -c '
        sha256sum -- "$1" "$2"
        [ -d "$3" ] && find "$3" -type f -print0 | sort -z | xargs -0 -r sha256sum --
        for f in "$5/atreon@.service" "$5/atreon@$6.service.d"/*; do
            [ -f "$f" ] && sha256sum -- "$f"
        done
        true' sh "$PROD_BIN" "$PROD_CONFIG" "$PROD_WEB" "${ROOT[prod]}" "$UNIT_DIR" "${NAME[prod]}" \
        >"$1.files"
    as_user "$PROD_USER" find "${ROOT[prod]}" -path "${ROOT[prod]}/data" -prune -o -printf '%P\t%s\t%T@\n' |
        sort >"$1.tree"
    as_user "$PROD_USER" sha256sum -- "${ROOT[prod]}/data/manager.db" >"$1.db"
}
serve_pid() { # <user> <config>
    local pid
    for pid in $(pgrep -u "$1" -f -- "serve"); do
        tr '\0' ' ' <"/proc/$pid/cmdline" 2>/dev/null | grep -qF -- "$2" && echo "$pid" && return
    done
}
snapshot "$OUT/prod-before"
info "production snapshot: $(wc -l <"$OUT/prod-before.files") files hashed, $(wc -l <"$OUT/prod-before.tree") managed-root entries listed"
pid_before=$(serve_pid "$DEV_USER" "$DEV_CONFIG")
if skipped build; then
    skip "rebuild (ATREON_EVIDENCE_SKIP contains build)"
elif ATREON_DEV_USER=$DEV_USER "$REPO_ROOT/scripts/deploy-dev.sh"; then
    pass "development rebuilt and installed with scripts/deploy-dev.sh"
else
    fail "scripts/deploy-dev.sh failed"
fi
if [ -n "$DEV_RESTART" ]; then
    eval "$DEV_RESTART"
else
    read -r -p "Restart the development server now (stop it and start it again), then press Enter. " _ </dev/tty
fi
if wait_ready dev 60; then
    pid_after=$(serve_pid "$DEV_USER" "$DEV_CONFIG")
    if [ -n "$pid_after" ] && [ "$pid_after" != "$pid_before" ]; then
        pass "development restarted (server process $pid_before -> $pid_after) and answers again"
    else
        fail "the development server process did not change ($pid_before -> $pid_after)"
    fi
    info "pending migrations, if any, were applied when it started"
else
    fail "development does not answer after the restart"
fi
snapshot "$OUT/prod-after"
if diff -u "$OUT/prod-before.files" "$OUT/prod-after.files" >"$OUT/prod-files.diff"; then
    pass "production binary, web UI, config and systemd files are byte-for-byte unchanged"
else
    fail "production files changed; see $OUT/prod-files.diff"
fi
if diff -u "$OUT/prod-before.tree" "$OUT/prod-after.tree" >"$OUT/prod-tree.diff"; then
    pass "production managed root (repositories, rooms, findings, logs) is unchanged"
else
    info "production managed root changed; see $OUT/prod-tree.diff (expected only if production was in use meanwhile)"
fi
if cmp -s "$OUT/prod-before.db" "$OUT/prod-after.db"; then
    pass "production database file is unchanged"
else
    info "production database file changed (expected only if production was in use meanwhile)"
fi
api_as prod GET /instance
[ "$STATUS" = 200 ] && [ "$(json 'd["id"]')" = "${ID[prod]}" ] &&
    pass "production still answers with instance ${ID[prod]}" || fail "production no longer answers (HTTP $STATUS)"

# ----- 6. the same room ID in both instances ---------------------------------

section "6. A room with the same ID in each instance"
# Creates a fixture repository (a local Git repository of the instance user)
# in the catalog, then room <id> on it. Echoes the fixture directory.
make_fixture() { # <user>
    as_user "$1" sh -c '
        set -e
        d=$(mktemp -d /tmp/atreon-evidence-fixture.XXXXXX)
        git -C "$d" init -q -b main
        git -C "$d" -c user.name=Atreon -c user.email=evidence@localhost commit -q --allow-empty -m fixture
        echo "$d"'
}
add_fixture_room() { # <instance> <fixture dir>; sets MEMBER_PATH
    local i=$1 base
    api_as "$i" POST /repositories "{\"id\":\"$FIXTURE_REPO\",\"url\":\"$2\"}"
    if [ "$STATUS" != 201 ]; then
        fail "$i: could not add $FIXTURE_REPO (HTTP $STATUS): $(cat "$TMP/resp")"
        return 1
    fi
    ADDED[$i]=1
    CLEANUPS+=("undo_api $i DELETE /repositories/$FIXTURE_REPO")
    base=$(json 'd.get("default_base") or "main"')
    api_as "$i" POST /rooms "{\"id\":$ROOM_ID,\"title\":\"Acceptance evidence\",\"kind\":\"task\",\"branch\":\"chore/acceptance-evidence\",\"repositories\":[{\"repo_id\":\"$FIXTURE_REPO\",\"base_ref\":\"$base\"}]}"
    if [ "$STATUS" != 201 ]; then
        fail "$i: could not create room $ROOM_ID (HTTP $STATUS): $(cat "$TMP/resp")"
        grep -q 'unknown field `id`' "$TMP/resp" &&
            info "$i runs a build older than explicit room IDs; upgrade it (atreon upgrade) and run again"
        return 1
    fi
    CREATED[$i]=1
    CLEANUPS+=("undo_api $i DELETE /rooms/$ROOM_ID '{\"confirm\":\"$ROOM_ID\"}'")
    MEMBER_PATH=$(json 'd["members"][0]["path"]')
    pass "$i: room $ROOM_ID is $(json 'd["state"]') with worktree $MEMBER_PATH"
    info "$i: git worktree list of the base checkout:"
    as_user "${USER_OF[$i]}" git -C "${ROOT[$i]}/repositories/$FIXTURE_REPO" worktree list | sed 's/^/          /'
}
declare -A ADDED CREATED
if skipped room; then
    skip "room (ATREON_EVIDENCE_SKIP contains room)"
else
    free=1
    for i in prod dev; do
        api_as "$i" GET "/rooms/$ROOM_ID"
        [ "$STATUS" = 404 ] || { free=0; info "$i already has room $ROOM_ID (HTTP $STATUS)"; }
        api_as "$i" GET /repositories
        [ "$(json "any(r['id'] == '$FIXTURE_REPO' for r in d)")" = False ] ||
            { free=0; info "$i already has a repository $FIXTURE_REPO"; }
    done
    if [ "$free" = 0 ]; then
        skip "room $ROOM_ID or $FIXTURE_REPO is in use; set ATREON_EVIDENCE_ROOM_ID to a free ID"
    elif ! confirm "Create repository $FIXTURE_REPO and room $ROOM_ID in production and development (both deleted at the end)?"; then
        skip "room (not confirmed)"
    else
        declare -A PATHS
        for i in prod dev; do
            fixture=$(make_fixture "${USER_OF[$i]}")
            if [ -z "$fixture" ]; then
                fail "$i: could not create a fixture repository"
                continue
            fi
            CLEANUPS+=("as_user '${USER_OF[$i]}' rm -rf -- '$fixture'")
            add_fixture_room "$i" "$fixture" && PATHS[$i]=$MEMBER_PATH
        done
        if [ -n "${PATHS[prod]:-}" ] && [ -n "${PATHS[dev]:-}" ]; then
            [ "${PATHS[prod]}" != "${PATHS[dev]}" ] && ! overlaps "${PATHS[prod]}" "${PATHS[dev]}" &&
                pass "room $ROOM_ID has separate worktrees (${PATHS[prod]}, ${PATHS[dev]}), Git clones and databases" ||
                fail "room $ROOM_ID worktrees are not separate"
        fi
        for i in prod dev; do
            if [ -n "${CREATED[$i]:-}" ]; then
                api_as "$i" DELETE "/rooms/$ROOM_ID" "{\"confirm\":\"$ROOM_ID\"}"
                [ "$STATUS" = 204 ] && pass "$i: room $ROOM_ID deleted after the release checks" ||
                    fail "$i: could not delete room $ROOM_ID (HTTP $STATUS): $(cat "$TMP/resp")"
            fi
            [ -n "${ADDED[$i]:-}" ] || continue
            api_as "$i" DELETE "/repositories/$FIXTURE_REPO"
            [ "$STATUS" = 204 ] && info "$i: fixture repository removed" ||
                fail "$i: could not remove $FIXTURE_REPO (HTTP $STATUS): $(cat "$TMP/resp")"
        done
    fi
fi

# ----- 7. installer rerun and upgrade preserve data ---------------------------

section "7. An installer rerun and an upgrade with backup preserve data"
NEW_BIN=$REPO_ROOT/target/release/atreon
NEW_WEB=$REPO_ROOT/apps/web/dist
EV_HOME=$(home_of "$EV_USER")
EV_CONFIG=${EV_HOME:-/home/$EV_USER}/.config/atreon/$EV_INSTANCE.toml
if skipped install; then
    skip "install (ATREON_EVIDENCE_SKIP contains install)"
elif [ ! -x "$NEW_BIN" ] || [ ! -f "$NEW_WEB/index.html" ]; then
    fail "build first: $NEW_BIN and $NEW_WEB/index.html are needed"
elif [ -n "$EV_HOME" ] && ! sudo test -f "$EV_CONFIG"; then
    skip "user $EV_USER exists but is not a throwaway evidence user ($EV_CONFIG is missing); set ATREON_EVIDENCE_USER"
elif ! confirm "Install a throwaway instance '$EV_INSTANCE' for user $EV_USER on port $EV_PORT (created if missing)?"; then
    skip "install (not confirmed)"
else
    USER_OF[ev]=$EV_USER CONFIG_OF[ev]=$EV_CONFIG
    install_ev() {
        sudo "$NEW_BIN" install --instance "$EV_INSTANCE" --user "$EV_USER" --port "$EV_PORT" \
            --web-dir "$NEW_WEB" --exclude "${ROOT[prod]}" --exclude "${ROOT[dev]}" --exclude "$REPO_ROOT"
    }
    ev_state() { # prints the instance ID and the rooms, for comparison
        api_as ev GET /instance && json 'd["id"]'
        api_as ev GET /rooms && json '"\n".join(" ".join([str(t["id"]), t["title"], t["state"], t["members"][0]["branch"]]) for t in d)'
    }
    if install_ev >"$OUT/install-1.txt" 2>&1; then
        pass "installed (plan and output in $OUT/install-1.txt)"
        EV_HOME=$(home_of "$EV_USER")
        BIN_OF[ev]=$EV_HOME/.local/bin/atreon
        CLEANUPS+=("sudo '$NEW_BIN' uninstall --instance $EV_INSTANCE --user '$EV_USER' >'$OUT/uninstall.txt' 2>&1")
        if load_instance ev && wait_ready ev 60; then
            fixture=$(make_fixture "$EV_USER")
            CLEANUPS+=("as_user '$EV_USER' rm -rf -- '$fixture'")
            api_as ev POST /repositories "{\"id\":\"$FIXTURE_REPO\",\"url\":\"$fixture\"}"
            base=$(json 'd.get("default_base") or "main"')
            api_as ev POST /rooms "{\"title\":\"Data to keep\",\"repositories\":[{\"repo_id\":\"$FIXTURE_REPO\",\"base_ref\":\"$base\"}]}"
            [ "$STATUS" = 201 ] && pass "created data to keep: room $(json 'd["id"]') on $FIXTURE_REPO" ||
                fail "could not create a room (HTTP $STATUS)"
            ev_state >"$OUT/evidence-1.txt"
            cfg_1=$(sudo sha256sum -- "$EV_CONFIG" | cut -d' ' -f1)

            if install_ev >"$OUT/install-2.txt" 2>&1 && wait_ready ev 60; then
                pass "installer rerun succeeded (output in $OUT/install-2.txt)"
                grep -q "exists; the instance and its data are kept" "$OUT/install-2.txt" &&
                    info "$(grep -m1 "data are kept" "$OUT/install-2.txt")"
            else
                fail "installer rerun failed; see $OUT/install-2.txt"
            fi
            ev_state >"$OUT/evidence-2.txt"
            cmp -s "$OUT/evidence-1.txt" "$OUT/evidence-2.txt" && [ "$(sudo sha256sum -- "$EV_CONFIG" | cut -d' ' -f1)" = "$cfg_1" ] &&
                pass "after the rerun: same config, instance ID and rooms" ||
                fail "the rerun changed the instance (see $OUT/evidence-1.txt and evidence-2.txt)"

            backups_before=$(sudo find "$EV_HOME/.local/state/atreon/$EV_INSTANCE/backups" -mindepth 1 -maxdepth 1 -type d | wc -l)
            if sudo "$NEW_BIN" upgrade --instance "$EV_INSTANCE" --user "$EV_USER" --web-dir "$NEW_WEB" \
                >"$OUT/upgrade.txt" 2>&1 && wait_ready ev 60; then
                pass "upgrade succeeded (output in $OUT/upgrade.txt)"
            else
                fail "upgrade failed; see $OUT/upgrade.txt"
            fi
            newest=$(sudo find "$EV_HOME/.local/state/atreon/$EV_INSTANCE/backups" -mindepth 1 -maxdepth 1 -type d | sort | tail -n1)
            backups_after=$(sudo find "$EV_HOME/.local/state/atreon/$EV_INSTANCE/backups" -mindepth 1 -maxdepth 1 -type d | wc -l)
            [ "$backups_after" -gt "$backups_before" ] && sudo test -s "$newest/manager.db" && sudo test -s "$newest/config.toml" &&
                pass "the upgrade took a backup first: $newest (manager.db, config.toml)" ||
                fail "no new backup with manager.db and config.toml"
            sudo test -x "$EV_HOME/.local/bin/atreon.prev" &&
                pass "the previous binary is kept as $EV_HOME/.local/bin/atreon.prev" ||
                fail "no atreon.prev after the upgrade"
            ev_state >"$OUT/evidence-3.txt"
            cmp -s "$OUT/evidence-1.txt" "$OUT/evidence-3.txt" &&
                pass "after the upgrade: same instance ID and rooms" ||
                fail "the upgrade changed the instance (see $OUT/evidence-1.txt and evidence-3.txt)"
            info "remove the throwaway user and its data afterwards with: sudo userdel -r $EV_USER"
        else
            fail "the throwaway instance does not answer on port $EV_PORT"
        fi
    else
        fail "install failed; see $OUT/install-1.txt"
    fi
fi

# ----- summary ---------------------------------------------------------------

section "Summary"
echo "  $PASSED passed, $FAILED failed, $SKIPPED skipped"
echo "  Report and snapshots: $OUT"
echo "  Not covered: native session files are shown as separate homes only; agents are not launched."
[ "$FAILED" -eq 0 ]
