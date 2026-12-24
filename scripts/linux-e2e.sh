#!/usr/bin/env bash
# End to end on Linux with the real systemd user manager: `service install`,
# a restart that keeps the key, a clean stop, `key save` without a Secret
# Service, and a sync that a `--schedule` timer runs by itself.
# CI runs it on Ubuntu runners. It adds and then removes a service, a timer
# and a stored key for 127.0.0.1:7533 in the current account.
#
#     scripts/linux-e2e.sh target/release/jalantol
set -euo pipefail
exe=$(realpath "${1:?usage: scripts/linux-e2e.sh path/to/jalantol}")
host=127.0.0.1:7533

sudo loginctl enable-linger "$USER"
export XDG_RUNTIME_DIR="/run/user/$(id -u)"
for _ in $(seq 30); do
    systemctl --user show-environment >/dev/null 2>&1 && break
    sleep 1
done

work=$(mktemp -d)
cleanup() {
    "$exe" sync "$host" "$work/copy" --unschedule >/dev/null 2>&1 || true
    "$exe" key forget "$host" >/dev/null 2>&1 || true
    "$exe" service uninstall --name e2e >/dev/null 2>&1 || true
    rm -rf "${work:?}"
}
trap cleanup EXIT
mkdir -p "$work/share/sub" "$work/copy"
echo hello >"$work/share/hello.txt"
echo deeper >"$work/share/sub/deeper.txt"

listening() {
    for _ in $(seq 60); do
        JALANTOL_TOKEN=$1 "$exe" ls "$host" >/dev/null 2>&1 && return 0
        sleep 1
    done
    systemctl --user status jalantol-e2e --no-pager || true
    return 1
}

echo "== service install"
out=$("$exe" service install "$work/share" --name e2e --port 7533 --bind 127.0.0.1)
echo "$out"
key=$(sed -n 's/^Access key: //p' <<<"$out")
test "${#key}" -eq 48
listening "$key"
JALANTOL_TOKEN=$key "$exe" ls "$host" | grep -q hello.txt
"$exe" service status --name e2e | tee "$work/status"
grep -q "State: active (enabled)" "$work/status"
grep -q "Runs while logged out: yes" "$work/status"
grep -q "NoNewPrivileges=yes" ~/.config/systemd/user/jalantol-e2e.service
if journalctl --user -u jalantol-e2e --no-pager 2>/dev/null | grep -qF "$key"; then
    echo "the access key is in the journal" >&2
    exit 1
fi

echo "== install again and restart: same key"
"$exe" service install "$work/share" --name e2e --port 7533 --bind 127.0.0.1 | grep -q "Access key unchanged"
listening "$key"

echo "== systemctl stop ends the share cleanly (SIGTERM)"
systemctl --user stop jalantol-e2e
state=$(systemctl --user is-active jalantol-e2e || true)
test "$state" = inactive
systemctl --user start jalantol-e2e
listening "$key"

echo "== key save"
printf '%s\n' "$key" | "$exe" key save "$host" | tee "$work/saved"
grep -q "Stored the key for $host" "$work/saved"
"$exe" key status "$host" | grep -q "is stored"
"$exe" key list | grep -q "$host"
"$exe" ls "$host" | grep -q hello.txt

echo "== sync --schedule (with a trailing slash, checked without one)"
"$exe" sync "$host" "$work/copy/" --schedule 1m
for _ in $(seq 40); do
    "$exe" sync "$host" "$work/copy" --schedule-status >"$work/sched" 2>&1 || true
    grep -q "Last sync: ok" "$work/sched" && break
    sleep 5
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
"$exe" key forget "$host" | grep -q "Removed"
"$exe" service uninstall --name e2e
test ! -e ~/.config/systemd/user/jalantol-e2e.service
test -z "$(ls ~/.config/systemd/user/jalantol-sync-* 2>/dev/null)"
echo "Linux end-to-end check passed"
