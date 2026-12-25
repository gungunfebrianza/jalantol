#!/usr/bin/env bash
# End to end on macOS: a share that keeps the Mac awake, `key save` into the
# Keychain, a sync that a `--schedule` launchd agent runs by itself, and a
# share that `service install` runs as a launchd agent with a fixed key. CI
# runs it on macOS runners, which have a logged-in desktop session. It adds
# and then removes launchd agents (a sync, and the share `e2e` on
# 127.0.0.1:7534) and a stored key for 127.0.0.1:7533 in the current account.
#
#     scripts/macos-e2e.sh target/release/jalantol
set -euo pipefail
exe=$(cd "$(dirname "${1:?usage: scripts/macos-e2e.sh path/to/jalantol}")" && pwd)/$(basename "$1")
host=127.0.0.1:7533
key=0123456789abcdef0123456789abcdef0123456789abcdef

work=$(mktemp -d)
serve=""
cleanup() {
    "$exe" service uninstall --name e2e >/dev/null 2>&1 || true
    "$exe" sync "$host" "$work/copy" --unschedule >/dev/null 2>&1 || true
    "$exe" key forget "$host" >/dev/null 2>&1 || true
    [ -n "$serve" ] && kill "$serve" 2>/dev/null || true
    rm -rf "${work:?}"
}
trap cleanup EXIT
mkdir -p "$work/share/sub" "$work/copy"
echo hello >"$work/share/hello.txt"
echo deeper >"$work/share/sub/deeper.txt"

JALANTOL_TOKEN=$key "$exe" serve "$work/share" --port 7533 >"$work/serve.log" 2>&1 &
serve=$!
for _ in $(seq 30); do
    JALANTOL_TOKEN=$key "$exe" ls "$host" >/dev/null 2>&1 && break
    sleep 1
done

echo "== serve keeps the Mac awake (always on AC power, while in use on battery)"
pgrep -f "caffeinate -s -w $serve" >/dev/null

echo "== key save"
printf '%s\n' "$key" | "$exe" key save "$host" | tee "$work/saved"
grep -q "macOS Keychain" "$work/saved"
"$exe" key list | grep -q "$host"
"$exe" ls "$host" | grep -q hello.txt

echo "== sync --schedule (with a trailing slash, checked without one)"
"$exe" sync "$host" "$work/copy/" --schedule 1m
for _ in $(seq 40); do
    "$exe" sync "$host" "$work/copy" --schedule-status >"$work/sched" 2>&1 || true
    grep -q "Last sync: ok" "$work/sched" && break
    sleep 3
done
cat "$work/sched"
grep -q "Last sync: ok" "$work/sched"
test "$(cat "$work/copy/sub/deeper.txt")" = deeper
"$exe" schedules | tee "$work/list"
grep -q "Last sync: ok" "$work/list"
log=$(sed -n 's/^Log: //p' "$work/sched")

echo "== service install: a launchd share with a fixed key"
mkdir -p "$work/always"
echo steady >"$work/always/steady.txt"
"$exe" service install "$work/always" --name e2e --bind 127.0.0.1 --port 7534 | tee "$work/installed"
fixed=$(sed -n 's/^Access key: //p' "$work/installed")
test -n "$fixed"
for _ in $(seq 30); do
    JALANTOL_TOKEN=$fixed "$exe" ls 127.0.0.1:7534 2>/dev/null | grep -q steady.txt && break
    sleep 1
done
JALANTOL_TOKEN=$fixed "$exe" ls 127.0.0.1:7534 | grep -q steady.txt
"$exe" service status --name e2e | tee "$work/status"
grep -q "State: running" "$work/status"
# The key is in a private file, never in the agent.
! grep -q "$fixed" ~/Library/LaunchAgents/org.jalantol.share-e2e.plist
# Stopped, launchd starts it again, with the same key.
pkill -f "share-e2e.log" || true
for _ in $(seq 30); do
    JALANTOL_TOKEN=$fixed "$exe" ls 127.0.0.1:7534 >/dev/null 2>&1 && break
    sleep 1
done
JALANTOL_TOKEN=$fixed "$exe" ls 127.0.0.1:7534 | grep -q steady.txt
"$exe" service install "$work/always" --name e2e --bind 127.0.0.1 --port 7534 | grep -q "Access key unchanged"
"$exe" service uninstall --name e2e | grep -q "Removed org.jalantol.share-e2e"
test ! -e ~/Library/LaunchAgents/org.jalantol.share-e2e.plist

echo "== remove everything"
"$exe" sync "$host" "$work/copy" --unschedule
test ! -e "$log"
test -z "$(ls ~/Library/LaunchAgents/org.jalantol.sync-* 2>/dev/null)"
"$exe" key forget "$host" | grep -q "Removed"
echo "macOS end-to-end check passed"
