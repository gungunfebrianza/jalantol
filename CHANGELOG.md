# Changelog

Release notes for each tagged version. Older releases are described on the
[GitHub releases page](https://github.com/gungunfebrianza/jalantol/releases).

## Unreleased

### CLI & background services

- `--every` now accepts human durations (`1h`, `30m`, `90s`) alongside raw
  seconds, matching `--schedule` and `--max-time`.
- `jalantol service list [--json]` lists all installed background share
  services, their ports and whether each is listening.
- `jalantol service status` now probes the share's bound address
  (`Listening: yes/no`) and prints the last error line from the service log
  when unreachable.
- `jalantol update` checks GitHub Releases and prints the download and
  `.sha256` URLs for the current platform.
- Windows: `write_private` restricts service key files to the current user's
  NTFS SID (`icacls`); stopping/reinstalling a service signals a named Win32
  stop event so open transfers finish cleanly before exit; scheduled syncs
  prefer `jalantol-desktop.exe --run-hidden` when present so Task Scheduler
  receives the real sync exit code with zero console flash.
- Google Drive: `invalid_grant` token errors explain Google Cloud Testing
  mode's 7-day expiry and how to reconnect; ransomware guard now flags slow
  rename-encrypt attacks (`doc.pdf` → `doc.pdf.locked` with encrypted bytes);
  `drive status` gained `--json` and `--max-age DURATION` (for silent-failure
  monitoring), `drive holds` gained `--json`, and `restore-drive --before` now
  accepts local wall-clock timestamps (`YYYY-MM-DD HH:MM[:SS]`).
- `jalantol trash list` strips the Windows `\\?\` verbatim prefix, and
  `jalantol trash restore` gained `--day YYYY-MM-DD` and `--all` for
  conflict-safe bulk recovery.

### Desktop app

- **Share a folder:** added an offline URL-only **QR** code viewer (cleared
  on lock, with a local-preview hint when Tailscale is off), synced
  **Launch Jalantol when I sign in** right on the Share page, and detects
  conflicting CLI share services on port 7433 with one-click uninstall.
- **Sync a folder:** exposed configurable **Safety limit (`--max-change`)**
  with a dedicated warning banner when stopped (exit code 5), selectable
  background schedule intervals (`15m`, `30m`, `1h`, `6h`, `1d`), a **View
  log** button, and a collapsible **Trash (`.jalantol-trash`)** viewer with
  per-file and per-day bulk **Restore**.
- **System tray:** surfaces active Drive alert counts (held uploads, Drive
  health/OAuth errors, damaged copies, failing schedules) in the tray menu
  without needing to open the dashboard first.

### Packaging, licensing & docs

- Added MIT `LICENSE` and declared `license = "MIT"` in `Cargo.toml` and
  `desktop/Cargo.toml`.
- Added Scoop (`packaging/scoop/jalantol.json`) and Homebrew Cask
  (`packaging/homebrew/jalantol.rb`) manifests, updated automatically on
  release via `scripts/update-manifests.py`, plus `scripts/build-windows.ps1`.
- Extended `scripts/check-links.py` to validate `#heading` anchors, added
  `scripts/check-blog-versions.py` to CI and pre-commit, and updated the
  Windows install, DGX Spark sync, and always-on share guides to 0.8.6.

## 0.8.6

A small release on top of 0.8.5.

- Windows: `jalantol service uninstall` left the share running, and
  installing a service again kept the old share alive beside the new task:
  ending the task stopped only its console host. Both now stop the share
  itself. Found by the new Windows end-to-end test.
- A share on battery stays awake only for requests that carry the access
  key: loading the share's page without it no longer counts as use.
- Desktop: two syncs started at the same moment could both start, and the
  first could then no longer be stopped; the sync page also hides **Stop**
  as soon as a sync ends.
- The Mac `START-HERE.txt` names 0.8.2 as the last release with the old
  folder layout (0.8.5's said 0.8.4, which was never published).
- The Mac install and two-way sync guides now follow 0.8.5, with new
  screenshots; posts no longer point readers at 0.8.4.
- CI now runs the desktop **Sync a folder** page in the browser test, and
  installs, reinstalls and removes a share as a Task Scheduler task on
  Windows (`scripts/windows-e2e.ps1`).

## 0.8.5

### Two-way sync you can steer

- **`--delete`**: a file deleted on one side since the last sync, and
  unchanged on the other, is moved to the other side's `.jalantol-trash/DATE/`
  folder instead of coming back. An edit still wins over a deletion, and
  deletions count toward `--max-change`. The host needs this version too.
- **`--keep-local PATH`** and **`--keep-remote PATH`** settle conflicts with
  one side's version, for a file, a folder or (`.`) all of them. Before, the
  only way to choose was `--push --replace` or `--replace`, which replaces
  every differing file, not just the conflicted one.
- A conflict ends the run with its own exit code, `7`, and `--schedule-status`
  says `conflicts to resolve` instead of a plain failure.
- History follows the share, not the address: the same share reached as
  `kantor-pc` one day and `100.64.0.10` the next keeps one history instead of
  turning every difference into a conflict. The host now sends an ID made
  from a random ID of that computer and the shared folder, so two computers
  sharing the same path are still told apart.
- `jalantol trash list|restore|empty FOLDER` looks after the trash, which
  Finder hides; days older than 30 empty on their own, on the share during
  its hourly sweep and on the client after a `--delete` run. A dry run
  against a host too old for `--delete` says so.
- `--keep-local` and `--keep-remote` take a path as Tab completion types it
  from the current folder (`Proyek/notes.md`) as well as one inside the
  synced folder.
- A restored file says why: `GET  logo.png  (deleted here; deletions are not
  synced without --delete)`.
- The history, the hash cache and the lock live in Jalantol's data folder
  instead of the synced folder, so a cloud drive or backup no longer copies
  them, and a copied folder does not bring someone else's history. The files
  of older versions are moved on the first run. While a sync runs it also
  holds the old in-folder lock, so a 0.8.4 sync of the same folder waits.

### Clearer sync output

- A run that `--max-change` stops lists no transfers before saying it
  stopped, so nothing looks done that was not; `--dry-run` still shows the
  plan. Its message now says it counts deletions too.
- Summaries read the same in both modes: `Sync: 1 sent, 6 received,
  1 conflict` and `Sync: 1 copied, 6 identical, 0 skipped`, with `Plan: …`
  for a dry run. Sizes in `ADD`/`UPDATE` lines read like the transfer line
  (`318.0 kB`, not `318000 bytes`).
- A downloaded file gets this computer's usual permissions (umask), and a
  replaced one keeps its own. Received files used to be readable by you only.

### Shares that run on their own, on every system

- `jalantol service install` also works on **macOS** (a launchd agent that
  starts at login and again after errors) and **Windows** (a Task Scheduler
  task that starts at sign-in and again within 5 minutes if it stopped), with
  a fixed key in a private file. `service status` and `service uninstall`
  work there too, and the warning about running Jalantol from Downloads names
  the right place for each system.
- `jalantol serve --key-file FILE` reads a fixed key from a file, and
  `serve --log FILE` writes its output to a file, cut back hourly past 1 MiB
  so a share that runs for months keeps a small log.

### Desktop app

- A **Sync a folder** page: a share's address and key (checked, then kept in
  the credential store; the page says whether one is saved), a folder, and
  two-way, copy or send. **Preview**, **Sync now** with its progress and a
  **Stop** button, **Sync deletions**, **Keep mine** / **Keep theirs** for
  each conflict, and **Sync every hour in the background**. A sync runs apart
  from other tasks, so **Unlock** never waits for it, and its result is still
  there when you come back to the page.
- **Share this folder again when Jalantol starts**, with a kept key: with
  *Launch at sign-in*, a share comes back after a restart, with its key
  hidden until someone unlocks with this computer's sign-in.
- Fixed: starting the Drive agent from the setup page cleared the desktop
  lock, so after the inactivity lock anyone at the computer could open the
  dashboard or a share's key without signing in. Only **Unlock** clears it
  now. Saving a sync key and changing a sync schedule also need it unlocked.
- A new setup suggests this computer's name as the device name (for example
  `budis-macbook-air`) instead of `mac`, `windows` or `linux`, so two
  computers of the same kind do not start with the same name. Existing
  setups keep theirs.

### A better Mac release

- The Mac archive holds **Jalantol.app**, with the agent inside, so the
  desktop app opens from Finder, Launchpad and Spotlight like any app instead
  of through a Terminal window that closed it when closed. A `jalantol` link
  beside it is the agent for Terminal and PATH.
- One archive for every Mac, `Jalantol-VERSION-macos-universal.tar.gz`:
  both programs are universal binaries for Apple silicon and Intel. It
  replaces `macos-arm64`, and Intel Macs no longer build from source.
- Upgrading from the old folder layout: delete the old `jalantol-desktop`
  from the folder and open Jalantol.app once. A *Launch Jalantol when I sign
  in* login item then starts the new app; it kept the old program's path
  before, so it would have kept starting the old desktop app.
- The app icon is drawn at every size up to 1024 px (`desktop/icons/icon.svg`,
  rendered by `scripts/render-icons.cjs`), so it is sharp in the Dock and in
  Finder. The Windows programs get a 16 to 256 px icon too.
- With a Developer ID certificate in the repository secrets, the release
  signs and notarizes the app (`scripts/notarize-macos.sh`), so Gatekeeper
  opens it and the Keychain stops asking again after each update. Without
  one, the build ships unsigned as before. A partial set of the six Apple
  secrets stops the release with the names of the missing ones, and a
  rejected notarization prints Apple's log.
- `START-HERE.txt` for the Mac has its own text: it clears the quarantine
  flag of both programs (`xattr -dr`), not only `jalantol`, and no longer shows
  the Linux polkit step.
- Sensitive Drive actions on a Mac ask for **Touch ID or your account
  password** through LocalAuthentication, which also works for standard
  accounts. The administrator prompt is left only for where that cannot ask.
- Every local approval names the action it approves, such as "export the
  recovery kit" or "revoke a device's access", in the Touch ID dialog,
  Windows Hello and the administrator prompt. Some of these are requested
  from another device over the dashboard.

### Fixes on macOS

- A scheduled sync (`--schedule`) to a host given by its Tailscale name, and a
  desktop app started at login, failed to find the `tailscale` CLI: launchd
  starts them with only `/usr/bin:/bin:/usr/sbin:/sbin` on PATH. Jalantol now
  also looks in `/usr/local/bin`, `/opt/homebrew/bin` and inside
  `Tailscale.app`.
- `jalantol serve` keeps the computer awake on macOS, Windows and Linux
  laptops (`systemd-inhibit`): the whole
  time while it is plugged in, so other devices can reach it, and on battery
  only while someone uses the share and for 5 minutes after, so a share left
  running does not drain a laptop. The display may still sleep.

## 0.8.4

0.8.4 was built but never published: everything below first reached a
release in 0.8.5. 0.8.3 was tagged but never released either: its build
stopped on a test that only failed on Linux. Everything it had is in 0.8.4.

### Faster and safer transfers

- Sending many small files to a host is faster: up to 32 at once instead of 4,
  when the host is also 0.8.4 or later.
- The browser now checks uploads of any size against their SHA-256.
- The Drive dashboard uses one set of text sizes.

### Shares that run unattended

- `jalantol service install FOLDER` runs a share as a systemd user service
  on Linux with a fixed key in `~/.config/jalantol/NAME.env` (mode 600): it
  starts at boot, survives logout (linger), and restarts after errors.
  `service status [--show-key]` and `service uninstall` go with it;
  `--new-key` replaces the key, `--name` allows several shares and `--bind IP`
  listens on one Tailscale or loopback address.
- The unit refuses privilege gain (`NoNewPrivileges`, `RestrictSUIDSGID`,
  `RestrictRealtime`, `LockPersonality`). Settings that need user namespaces
  are left out: Ubuntu 24.04 restricts those for user services.
- `service install` and `--schedule` warn when they would run a copy of
  Jalantol from Downloads or another folder that tends to be cleaned up.
- A share started with `JALANTOL_TOKEN` prints the key's fingerprint, not the
  key, so service logs (the systemd journal) never hold it.
- `serve` stops cleanly on SIGTERM (`systemctl stop`, shutdown) as on Ctrl+C,
  letting open transfers finish.
- `serve --tailscale` without a terminal waits up to two minutes for
  Tailscale to connect instead of failing at boot.
- The desktop app can keep a folder's key across restarts (**Keep the same
  access key next time**), in the OS credential store. Such a share stays on
  port 7433 and says so when the port is taken, instead of moving.

### Syncs that run unattended

- `jalantol key save HOST` checks a share's key and stores it in Windows
  Credential Manager, the macOS Keychain or the Secret Service, or on Linux
  without one in `~/.config/jalantol/keys/` (folder 700, file 600). `ls`,
  `get`, `send` and `sync` use it when `JALANTOL_TOKEN` is not set.
  `key status`, `key list` and `key forget` go with it.
- `sync --schedule 1h` runs a sync on its own, one run at a time, hidden and
  logged: a Task Scheduler task on Windows (runs missed while asleep start on
  wake), a systemd user timer on Linux, a launchd agent on macOS.
  `--schedule-status` shows the next run and the last result,
  `--unschedule` removes the job and its log, and `jalantol schedules` lists
  every scheduled sync on the computer. Jobs are named after the folder and a
  short hash of its whole path, so folders with the same name stay separate.
- On Linux, `--schedule` also keeps the key in the key file, because a
  desktop keyring is locked while you are logged out.
- `sync --quiet` prints one summary per run; `--log FILE` appends output with
  timestamps and a `Finished:` line that names the cause of a failure,
  trimmed past 1 MiB.
- `--max-time` stops a run that takes too long: transfers finish the file in
  progress and take no new one, so the hash cache and two-way state are
  saved; a run still stuck after a grace period is ended, and a download in
  progress resumes on the next run.
- Exit codes: 2 when the host is unreachable (asleep, rebooting, Tailscale
  down on either side), 3 when the key is refused, 4 after `--max-time`, so a
  scheduler can tell waiting from fixing.
- After a failed run, `--every` tries again after 30 s and backs off from
  there, so an hourly sync catches a rebooted host within minutes instead of
  an hour later.
- A refused key says how to fix it for good: a fixed key on the host and
  `jalantol key save` on the client. A run with no stored key and nobody to
  type one says to run `jalantol key save`.

### Ransomware

- **Uploads that look like ransomware are held.** When half or more of a
  folder's files changed or were renamed at once, or three changed files no
  longer look like their type (a `.docx` that is not a zip, a `.jpg` without
  its JPEG header), the upload waits and the last snapshot stays the newest.
  The upload preview, Overview, Backups, Schedules, Alerts and the activity
  log say why, with examples; **Upload anyway** lets it through once. Files
  put back to an earlier version (a restore) are not counted as changes.
- The guard also adds up a day: half or more of a folder of 20 files or more
  changed within a day is held, so ransomware that encrypts a little each
  night is still caught. Files that stop looking like their type are added
  up over a week.
- Changed files of types without a known header (`.csv`, `.txt`,
  `.safetensors` and the like) count when their first 4 KiB look as uniform
  as random data, as encrypted contents do. Compressed and already encrypted
  types are left out.
- The same new file named like a ransom note (`HOW_TO_DECRYPT.txt`,
  `_readme.txt`, `BACA-INI.txt`) in three folders holds an upload on its own.
- Each upload folder's guard is **Normal**, **Strict** or **Off**, chosen in
  the upload dialog.
- A desktop notification says when an upload is held or backups were trashed
  outside Jalantol.
- `drive status --device NAME` shows held uploads, trashed or deleted backups,
  failed checks and uploads waiting for review, from the catalog, with no
  agent running; `--check` exits with code 6 when anything needs attention.
  `drive holds --device NAME` lists held uploads, and `--allow DEST` does what
  Upload anyway does, for a machine reached over SSH.
- **Backups trashed outside Jalantol are reported.** A backup copy moved to
  the Drive Trash or deleted by someone else (or by malware using the
  account) is logged once, with examples, and Recovery counts them until
  they are restored from the Trash.
- `drive restore-drive --timeline` lists the backup runs a device made, how
  many files each one changed, and the `--before` value that restores the
  files as they were before it. A run that changed most files at once is
  marked, and files that came back under a longer name (`a.docx.locked`) are
  counted as renamed. Uploads now record their run, so 0.8.4 groups them
  exactly; older uploads are grouped by time.
- `drive restore-drive --compare FOLDER` says which files in a folder differ
  from the backup, or from the backup as it was `--before` a time, writing
  nothing: point it at a damaged folder to see what was hit, or at a restore
  to prove it. Sizes are compared first; other files are hashed or, when
  encrypted, downloaded into a hash. `--quick` compares names and sizes only,
  and a progress line shows on a terminal.
- `sync --max-change PERCENT` stops before writing anything when a run with
  `--replace`, `--push` or `--two-way` would overwrite more than that share
  of the files on one side, so a damaged source cannot spread to a healthy
  copy. It exits with code 5, and `--schedule` keeps the limit.

### Google Drive backups

- Two uploads that started at once could both create the same Drive folder,
  splitting its files between two folders of one name. Within one program,
  folders are now created one at a time; across programs (the desktop app
  beside the CLI, or two devices with one name), each program checks again
  after creating a folder and everyone uses the oldest copy.
- Uploads go to the oldest copy of a folder an earlier version made twice,
  so they no longer keep splitting between the copies.
- `drive restore-drive` and `drive fetch-kit` read every copy of a folder, so
  backups made by earlier versions come back whole. Before, they read one
  copy and missed the files in the other.
- `restore-drive --list` says that `--before DATE` restores the older
  versions it leaves out, as well as a recovery kit.

### Other

- The Linux ARM64 (DGX Spark) download now includes the desktop app. Its
  `jalantol` stays headless, so it still runs on a server without GTK.
- A check on every push, docs included, refuses real-looking access keys,
  Tailscale addresses, Google OAuth secrets and tokens, and Tailscale auth
  keys; `git config core.hooksPath .githooks` runs it before each commit.
- `scripts/check-links.py` refuses Markdown links and images that point at a
  missing file; it runs on every push and in the pre-commit hook. It found a
  broken screenshot in the Google Drive guide, now fixed.
- `docs/blog/CHECKLIST.md`: what to check before publishing a post, since
  screenshots cannot be scanned for keys or addresses.
- `scripts/docs/` holds the scripts that take the blog's screenshots from
  demo data: the Drive posts against the simulated Drive, the Spark share
  post against a loopback share, cleaning up the test-named task and key
  even when a step fails.
- A test that checks the message for a closed port no longer fails when
  another test takes the freed port first.
- The trash alert says "1 backup copy was moved", not "1 backup copies were".
- Run ids carry a number drawn once per program, so two programs starting an
  upload in the same millisecond still group apart in `--timeline`; two
  folders held at the same moment both keep their hold.
- CI runs `scripts/linux-e2e.sh` (Ubuntu x86-64 and ARM64) and
  `scripts/macos-e2e.sh` against the real systemd user manager and launchd:
  service install, restart, `systemctl stop`, `key save` and a scheduled sync.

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
