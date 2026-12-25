#!/usr/bin/env bash
# End to end on macOS: a share that keeps the Mac awake, `key save` into the
# Keychain and a sync that a `--schedule` launchd agent runs by itself. CI
# runs it on macOS runners, which have a logged-in desktop session. It adds
# and then removes a launchd agent and a stored key for 127.0.0.1:7533 in the
# current account.
#
#     scripts/macos-e2e.sh target/release/jalantol
set -euo pipefail
exe=$(cd "$(dirname "${1:?usage: scripts/macos-e2e.sh path/to/jalantol}")" && pwd)/$(basename "$1")
host=127.0.0.1:7533
key=0123456789abcdef0123456789abcdef0123456789abcdef

work=$(mktemp -d)
serve=""
cleanup() {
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

echo "== serve keeps the Mac awake"
pgrep -f "caffeinate -i -w $serve" >/dev/null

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

echo "== remove everything"
"$exe" sync "$host" "$work/copy" --unschedule
test ! -e "$log"
test -z "$(ls ~/Library/LaunchAgents/org.jalantol.sync-* 2>/dev/null)"
"$exe" key forget "$host" | grep -q "Removed"
echo "macOS end-to-end check passed"
