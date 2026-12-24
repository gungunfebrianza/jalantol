# Changelog

Release notes for each tagged version. Older releases are described on the
[GitHub releases page](https://github.com/gungunfebrianza/jalantol/releases).

## 0.8.4

### Fixed

- Two scheduled syncs into folders with the same name (`D:\A\Data` and
  `E:\B\Data`) replaced each other's task and shared a log. Job names and
  logs now end with a short hash of the whole path; tasks made by 0.8.3 are
  still found by `--schedule-status` and `--unschedule`, and replaced by
  `--schedule`.
- A desktop share with **Keep the same access key** moved to a random port
  when 7433 was taken, so syncing computers lost it. It now says the port is
  in use instead.
- A device name that cannot be looked up because Tailscale is down on this
  computer counted as a failure (exit code 1); it is now unreachable (2).
- `--max-time` ended the process mid-file. Transfers now finish the file in
  progress and take no new one, so the hash cache and two-way state are
  saved; a run that is still stuck after a grace period is ended as before.
- A refused key in `key save` exits with code 3, like other refused keys.
- The pre-commit hook used the Microsoft Store `python3` placeholder on
  Windows, which blocked every commit. It now uses the first Python that runs.
- `--unschedule` leaves no empty **Jalantol** folder in Task Scheduler.

### Added

- `sync --schedule` on Linux (a systemd user timer) and macOS (a launchd
  agent), with the same `--schedule-status` and `--unschedule`.
- `key save` on Linux without a Secret Service keeps the key in
  `~/.config/jalantol/keys/` (folder 700, file 600).
- `service install --bind IP` listens on one Tailscale or loopback address.
- Units from `service install` and `--schedule` refuse privilege gain
  (`NoNewPrivileges`, `RestrictSUIDSGID`, `RestrictRealtime`,
  `LockPersonality`).
- `service install` and `--schedule` warn when they would run a copy of
  Jalantol from Downloads or another folder that tends to be cleaned up.
- `scripts/check-secrets.py` also refuses real Tailscale addresses, Google
  OAuth client secrets and tokens, and Tailscale auth keys.
- CI runs `scripts/linux-e2e.sh` on Ubuntu x86-64 and ARM64: `service
  install`, a restart, `systemctl stop`, `key save` and a timer-driven sync
  against the real systemd user manager.

## 0.8.3

### Shares that run unattended

- `jalantol service install FOLDER` runs a share as a systemd user service
  on Linux with a fixed key in `~/.config/jalantol/NAME.env` (mode 600): it
  starts at boot, survives logout (linger), and restarts after errors.
  `service status [--show-key]` and `service uninstall` go with it;
  `--new-key` replaces the key, `--name` allows several shares.
- A share started with `JALANTOL_TOKEN` prints the key's fingerprint, not the
  key, so service logs (the systemd journal) no longer hold it.
- `serve` stops cleanly on SIGTERM (`systemctl stop`, shutdown) as on Ctrl+C,
  letting open transfers finish.
- `serve --tailscale` without a terminal waits up to two minutes for
  Tailscale to connect instead of failing at boot.
- The desktop app can keep a folder's key across restarts (**Keep the same
  access key next time**), in the OS credential store.

### Syncs that run unattended

- `jalantol key save HOST` checks a share's key and stores it in Windows
  Credential Manager, the macOS Keychain or the Secret Service; `ls`, `get`,
  `send` and `sync` use it when `JALANTOL_TOKEN` is not set. `key status` and
  `key forget` go with it.
- `sync --schedule 1h` registers a hidden Windows Task Scheduler task (runs
  missed while asleep start on wake, no overlapping runs, a log under
  `%LOCALAPPDATA%\.jalantol\logs`); `--schedule-status` shows the next run and
  the last result, `--unschedule` removes it.
- `sync --quiet` prints one summary per run; `--log FILE` appends output with
  timestamps and a `Finished:` line, trimmed past 1 MiB; `--max-time` stops a
  run that hangs.
- Exit codes: 2 when the host is unreachable, 3 when the key is refused, 4
  after `--max-time`, so a scheduler can tell waiting from fixing.
- After a failed run, `--every` tries again after 30 s and backs off from
  there, so an hourly sync catches a rebooted host within minutes instead of
  an hour later.
- A refused key says how to fix it for good: a fixed key on the host and
  `jalantol key save` on the client.

### Other

- The Linux ARM64 (DGX Spark) download now includes the desktop app. Its
  `jalantol` stays headless, so it still runs on a server without GTK.
- A check on every push, docs included, refuses real-looking access keys;
  `git config core.hooksPath .githooks` runs it before each commit.

## 0.8.2

### Test restore from the dashboard

- **Recovery** has a **Test restore** button. It restores one small verified
  file end to end (download, decrypt, checksum, write to the restore folder)
  and records the result under **Backup health**, replacing "Never proven".
  Before, only the optional monthly check could record a proven restore.
  Paired devices need restore permission to run it.
- The dashboard waits for the result and says "Test restore passed" with the
  file, or why it failed. A slow one keeps being watched for half an hour.
- A successful folder or file restore to the same device also counts as a
  proven restore.
- When monthly test restores are off, **Backup health** offers to turn them
  on in one click.

### Keys and the vault recovery code

- `jalantol drive keys set backup|recovery` stores a key typed at a hidden
  prompt (or piped on standard input), sealed with this computer's vault after
  a Windows Hello, Touch ID or polkit check. Scheduled and sign-in launches no
  longer need the key in an environment variable, which still takes
  precedence. `keys status` shows where each key comes from with a short
  fingerprint; `keys forget` removes a stored key. Storing a different backup
  key than the stored one requires `--replace`.
- The desktop app stores both keys from **Encryption and paired devices**.
- The desktop app now shows the vault recovery code after the first Google
  connection. Before, it was printed to a terminal the app never showed.
  **Connection diagnostics → Show vault recovery code** and
  `jalantol drive unlock --show-recovery-code` show it again after a local
  sign-in check.
- Each device remembers the fingerprint of its backup key. `keys status`
  lists which devices' backups use the current key, and `keys set backup`
  refuses a key that is not the one this computer's backups were made with,
  unless `--replace`.

### Recovery kits

- Kits are named `jalantol-DEVICE-YYYY-MM-DD-HHMMSS.jtkit`.
- After an export, **Download a copy** saves the kit elsewhere from the
  browser, or through a Save dialog in the desktop app.
- **Backup health** shows how old the latest kit is and how many newer
  snapshots it is missing.
- `jalantol drive unpack KIT --summary` lists a kit's snapshots offline
  (`--json` for scripts) without writing the catalog out.
- `jalantol drive restore-kit KIT DIR --path Kerja/report.docx` restores one
  file: its newest version, or the one in `--snapshot`.
- The desktop app restores a snapshot from a kit under **Restore from a
  recovery kit (new computer)**, into a new `Restored snapshot N` folder. It
  shows progress and can stop a running restore; files already verified stay.
- **Keep a recovery kit on Drive** (Backup health, or Upload settings) exports
  a kit after new snapshots, at most hourly, and copies it to
  `Jalantol/Recovery kits/DEVICE` on Drive, keeping the newest two. It is
  encrypted with the recovery key, which stays off Drive. Turning it on asks
  for a local sign-in.
- `jalantol drive fetch-kit` lists the devices with a kit on Drive, and
  `fetch-kit --device NAME FILE` downloads the newest one, checked against
  the SHA-256 recorded at upload. The desktop wizard's **Find on Drive** does
  the same.
- Two exports within the same second no longer collide.

### Restore without a catalog or kit

- `jalantol drive restore-drive --device NAME DIR` restores the newest copy of
  every file a device uploaded, straight from Google Drive, and verifies each
  one. `--dest` limits it to one destination folder. It reports the older
  versions left on Drive and lists any file that failed its check.
- `--list` shows what would come back without downloading. `--before
  2026-12-20` restores the files as they were before that day, for example
  before ransomware. `--resume` continues an interrupted restore into the
  same folder. Four files download at once.
- Every new upload records the path it was made for, so an object renamed or
  moved in Drive is reported instead of restored under the wrong name. New
  unencrypted uploads also record their SHA-256, so a file changed on Drive
  after upload is detected even without the catalog.
- A path that reuses another path's object (content reuse, or a repaired
  version) leaves a zero-byte `.jtref` marker in its own folder. Before, such
  paths were missing from `restore-drive` without a word.

### Desktop app

- Every helper the app runs claims the single helper slot, so a key check or
  kit summary can no longer replace a running restore's process.
- Helper output beyond 1 MiB is drained instead of left in the pipe, which
  could stall a helper until its time limit.

### Clearer restore folders

- Restores land in folders named after what they hold and when, such as
  `restore-snapshot-4-2026-12-24-213807-6fde`, `restore-file-…` and
  `restore-test-…`.
- Paths in the kit dialog and restore reports no longer show the Windows
  `\\?\` prefix.

## 0.8.1

### Downloads for every platform

- Each release now ships Windows x64, Linux x64, Linux ARM64 (DGX Spark) and
  macOS (Apple silicon) archives, each with a SHA-256 file, `START-HERE.txt`
  and the Drive guide. They are built by the release workflow from the tag.
  Linux and macOS archives keep the executable bit.

### Clearer transfers

- The access key prompt no longer shows what you type.
- A sync with `--every` stops with a clear message when the host refuses the
  key (the share restarted with a new one) instead of retrying forever. The
  README shows how to keep one key across restarts with a systemd service.
- "Could not reach" errors fit on one line and say whether nothing is
  listening at that address or the host cannot be reached at all.
- Large syncs report progress every few seconds, and every sync ends with
  the bytes transferred, the time and the speed. A download that continues
  from a partial file says `RESUME`.
- Jalantol's own working files no longer count as skipped entries.
- The share banner shows `D:\Folder` on Windows instead of `\\?\D:\Folder`.
- Each `--every` run is timestamped and says when the next one starts.

## 0.8.0

Read [Upgrading to 0.8.0](docs/drive/README.md#upgrading-to-080) before
replacing an existing Drive installation: the catalog is upgraded in place
and an older release cannot be used with it afterwards.

### Share a folder from the desktop app

- A **Share a folder** page beside Drive backup starts `jalantol serve` for
  you: pick a folder, choose Tailscale reach and uploads, then copy the
  address and a fresh access key. The folder and options are remembered,
  the key never is. Entire drives and Jalantol's own data folder are refused.
- Closing the window keeps the share running. The tray shows it and stops it
  after a confirmation; stopping or quitting lets open transfers finish.
- The computer stays awake while a folder is shared (display sleep is still
  allowed). A taken port 7433 falls back to a free port.
- After 15 minutes without input, or the dashboard's own limit, Jalantol
  locks and the page hides the address and key until you unlock with this
  computer's sign-in. Unlocking works without Google Drive set up. The key is
  hidden again whenever the window loses focus.

### Share page and sync

- One design for the share page, Drive dashboard and desktop setup, with
  dark mode.
- Download several files or folders as a ZIP, search subfolders, see upload
  speed and time left. Plain HTTP uploads are verified in a worker.
- Folder listings are paged, text is compressed and scripts are revalidated.
- Sync runs up to 32 small downloads at once.
- Writes, listings and hashes stay inside the shared folder's directory
  capability, so a path swapped for a link cannot redirect them.
- Resumable `.part` files are kept for a week.

### Drive backup

- Versioned catalog schema with indexes and history search; newer catalogs
  are refused. A quick check runs at start and a full check daily, and
  destructive work needs a passed full check on record.
- Rotating verified catalog backups and a one-time vault recovery code.
- Snapshot membership roots are verified in catalog checks and recovery
  kits; kits list exactly what they pin.
- Retries back off and give up after a day of failures while other uploads
  succeed. Ctrl+C and Quit stop at a checkpoint.
- Faster uploads (multipart for small files, ranged downloads, parallel
  hashing with a cache) and bounded memory, connections and helpers.
- Helper processes start without secrets; keys and tokens are wiped after use.

### Desktop

- One pooled HTTP client with per-operation timeouts; agents run in a
  Windows Job Object so a crashed desktop never leaves them behind.
- The window no longer stays blank on Linux with the NVIDIA driver.
