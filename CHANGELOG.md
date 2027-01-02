# Changelog

Release notes for each tagged version. Older releases are described on the
[GitHub releases page](https://github.com/bantunetizen-enterprise/jalantol/releases).

## Unreleased

Jalantol moved to <https://github.com/bantunetizen-enterprise/jalantol>.
`jalantol update` and the Scoop and Homebrew packages look for releases there.

### Changes

- **Upload anyway** on an upload the ransomware guard holds, and turning a
  folder's guard **Off**, now ask for your sign-in on the dashboard's computer
  (Windows Hello, Touch ID or your account password, polkit on Linux), so a
  program running as you cannot release its own hold in silence. `jalantol drive holds --allow`
  asks too. Linux and macOS computers where nobody is signed in at a
  screen, such as servers, release without it, and the event log says so.
  Scripts that release holds on a desktop computer now wait for that prompt.

### Fixes

- Windows without Windows Hello: **Unlock** and every other action that needs
  your sign-in failed with "Local OS authorization failed or unavailable".
  Jalantol now asks for your Windows account password there. An account
  without a password needs a password or a PIN first, and the message says so.
- Desktop app: questions before risky actions (stop sharing, forget or replace
  a key, run a whole sync, save an unattended schedule, restore a day from the
  trash, uninstall a share service) are asked again, and **Cancel** cancels.
  The app went ahead without asking.
- Desktop app: **Unlock** works while a restore is running, and the restore's
  progress and **Stop** are there afterwards.
- A damaged Drive catalog stays reported in the dashboard, the tray and
  `drive status --check` until a full check passes. The next Drive check used
  to clear the warning.
- `jalantol drive restore-catalog --device NAME` lists the verified copies of a
  device's catalog. With `--apply` it puts the newest good one back and keeps
  the damaged catalog.
- Downloads over 1 GiB that the host had not hashed yet are now checked with
  SHA-256 as well: the host hashes the file while sending it, and `jalantol get`
  compares afterwards. When the host cannot tell, it says that only the size was
  checked.
- Browser uploads are no longer sent unchecked when the browser could not hash
  the file: they fail and can be tried again.
- Drive, with **Reuse verified content** on: a satellite now asks the other
  devices, through its coordinator, to keep the objects its backups share. Before,
  cleanup on the owning device could move them to the Drive Trash after 30 days.
  A device may now be away for 180 days, and a newer recovery kit no longer ends
  that protection. Update every paired device, the coordinator included.
- Recovery kits you export yourself are never deleted. Only kits the agent makes
  on its own, now named `...-auto.jtkit`, are limited to the newest two.
- **Repair** and **New version** work on files an editor saved by replacing them.
- A connection that breaks while Jalantol reads a Drive copy back is tried again
  instead of waiting in review.
- **Retry** from Baper, and its automatic retry, restart uploads that gave up
  after a long outage. Uploads that failed a check still wait for you.
- `jalantol drive restore-drive --resume` also checks the contents of encrypted
  files already there. A file that differs is kept and listed, and files it can
  only compare by size are no longer counted as verified.
- A folder through which visitors could reach Jalantol's own keys and sign-in
  cannot be shared any more. On macOS that includes your home folder: share the
  folders you need inside it. An installed share of such a folder stops starting;
  its log says why.
- `jalantol service uninstall` and removing a scheduled sync say so when the
  system refused, and can be run again. They used to report success. A sync
  somebody removed from the scheduler by hand can be taken off the list.
- Service and schedule status work in every display language of Windows.
- `jalantol drive run` waits for the network instead of ending when the computer
  starts without one.
- Drive housekeeping frees up to 200 unused catalog pages at a time, not one.
- `jalantol drive retention` stops when the saved settings cannot be read,
  instead of pruning with the default ones.

### Send to Jalantol, from the right-click menu

- `jalantol menu install` (or the switch in the desktop app's **Send files**
  window) adds **Send to Jalantol** for files and folders, for your account
  only: Files, Dolphin and Nemo on Linux, **Send to** on Windows, a Quick
  Action in Finder on macOS. `menu status` and `menu remove` go with it.
- It opens a small window: send to a device, back up to Drive, find previous
  versions, share the folder, make a link, keep a folder synced or show a
  SHA-256. Files can also be dropped on the desktop app.
- Transfers can be paused, resumed and retried. One for a device that is
  offline waits and is sent within seconds of the device being back, also
  after a restart. **Undo** takes a transfer back in its first five seconds.
- A notification says when a transfer failed, not only when it finished, and
  this computer stays awake while it sends.
- The window keeps the last 50 transfers, with **Send again**. It says which
  name a file got when its own was taken, and when a waiting file is gone.
- `send` creates empty folders too, instead of leaving them out silently.
- The sync page lists every synced folder, with a button to stop each one.
- `jalantol send` takes folders and several files, with `--keep-both`,
  `--strip-location`, `--later` and `--paths-from`; `jalantol outbox` lists,
  runs and removes what waits. `jalantol hash` prints SHA-256.

### Who may do what

- `serve --drop-only` (also `--inbox`) only receives: its key cannot list, open or replace files,
  and a taken name keeps both. `--ask` asks before taking files from a new
  device, in the terminal or the desktop app.
- `jalantol access add` gives each device its own key, with a role, an expiry
  and optionally one Tailscale device it works from; `access revoke` turns off
  one key at once, `access log` shows who opened, downloaded or sent what.
- **Fixed: download limits could be exceeded.** Several downloads at the same
  time each counted as the last one, and a copy without its last byte did not
  count at all. This affected one-time links, `serve --once`,
  `--max-downloads` and `guest --max-downloads`. A download now takes its place
  when it starts, and a one-time link belongs to the first device that uses it.
- On a share with a download limit, opening a file in the browser counts as a
  download too, because the bytes are the same. The page asks before it does,
  and shows no thumbnails there. The access log notes how much was viewed.
- A notification says when somebody downloads a file with your link.
- The access log also shows downloads that stopped partway, with their size.
- `jalantol link` makes a link to one file that expires, optionally after one
  download (`--once`) or several (`--downloads 3`). `guest` links stay for people without the page. `--qr` shows a share or link as a QR code.

### Transfers that finish by themselves

- When the other side restarts, sleeps or changes networks, `send`, `get` and
  `sync` wait up to a minute for it and go on from where they were; before,
  most stopped with "nothing is listening". The browser page does the same and
  says **Reconnecting…** instead of showing the last speed.
- `jalantol get HOST FOLDER` downloads a whole folder. Files that are there
  already stay, so running it again goes on after a failure.
- `get` says why it cannot: no such file, or a folder where a file is needed.
  A share that ended at its download limit is reported as that.

### Fixed after a review of the whole app

Sync:

- **Fixed: a synced folder on a disk that was not connected was made again and
  filled with a copy of the whole share.** A folder that was synced before is
  no longer recreated ("is its disk connected?"), and a two-way sync stops
  with exit code 5 before copying everything back to a side that is suddenly
  empty. `--max-change 100` lets it through once.
- A file renamed only in case (`Report.pdf` → `report.pdf`) is renamed on the
  other side too, instead of becoming a conflict that `--keep-local` could not
  settle. A folder renamed only in case is still a conflict, and says so.
- `sync --watch` ignores excluded and hidden files, its own writes and
  downloads, and asks for the key only once. `--watch` with `--max-time` is
  refused.
- `schedules --watch` no longer reports "already running" as a failure: such a
  run exits with code 8 and is not shown as the folder's last sync.
- Folder listings retry while the host restarts, changed folders are compared
  several at a time, and large downloads start right away instead of waiting
  behind thousands of small files.
- The summary counts what was actually sent, received and deleted. A run with
  both conflicts and failures exits with the conflicts code. One unreadable file
  is counted once, not once per folder above it.
- With `--every`, conflicts and `--max-change` stops wait for the next
  interval instead of retrying, and a sync started before Tailscale is up
  waits for it.

Google Drive backups:

- **Fixed: a test restore that could not run, for example into an unplugged
  disk, stopped all scheduled backups.** It is reported and tried again the
  next day, and every other scheduled task runs on its own.
- On Windows, a restore folder that is missing is noticed before a restore
  starts, as on other systems.
- **Fixed: one file that is always being written, or whose upload waits for
  review, left every snapshot unfinished.** It keeps its last backed-up
  version in new snapshots.
- **Fixed: a file saved while it was being backed up could be remembered with
  the wrong checksum** and fail to upload for a month.
- When the Google sign-in expires or Drive is full, uploads wait instead of
  all going to review. They continue after **Reconnect** or once there is
  space.
- The tray counts uploads waiting for review as an alert, not as pending, and
  agrees with `drive status --check`.
- Backups that reuse a copy from a paired device keep that copy from being
  cleaned up there. Uploads continue when someone deletes the Jalantol folder
  in Google Drive.
- Resuming a recovery-kit restore only continues into a folder an earlier
  restore made, so newer files elsewhere are never replaced.
  `restore-drive --resume` checks the SHA-256 of files already there.
- The full recovery check no longer marks good copies as damaged because of a
  quota or a sign-in problem. Cancelling an upload gives its share of the
  daily limit back. Daily, weekly and monthly retention follows local time.
- A token refresh no longer holds up every other Drive request.

Shares and downloads:

- **Fixed: a ZIP of a selection failed partway with "Duplicate filename"**
  when a folder and a similarly named sibling (`photos`, `photos 2023`) were
  both selected.
- Shares with more than 50,000 files no longer re-read most of them on every
  sync: the hash cache grows with the folder.
- A large upload that arrived completely but could not be saved (the file was
  open, or had changed) is not sent again: the retry only saves it.
- A one-time guest link counts when the download finishes, so a dropped
  connection no longer uses it up. A used or expired link says so instead of
  "Invalid access key". Guest links and previews expire on time even when the
  computer sleeps.
- A probe of a file's last byte no longer ends a `--once` share, and devices
  fetching a file in pieces can no longer go past `--max-downloads` together.
- Cutting a big file into chunks no longer holds up other devices' listings,
  and many downloads at once no longer slow uploads and sign-ins.
- An inbox that asks first no longer turns away a sender reconnecting to
  continue the same upload.
- The trash names a second copy `name (deleted 2).ext`, so restoring never
  mixes it up with a file really called `name (2).ext`. Older trash restores
  as before.
- Downloads carry a plain file name for tools such as `curl -OJ`, and a
  `Last-Modified` date so players can resume big files safely.
- A folder that no longer exists answers 404 "Folder not found".

Browser page:

- **Fixed: "Optimize photos & strip GPS" sent some photos with their
  location**: small ones, and ones that did not get smaller. JPEG, PNG and WebP
  of any size are cleaned; photos that cannot be, such as HEIC, are not sent,
  and the page says so.
- **A download that cannot start says why on the page**, instead of replacing
  it and stopping uploads.
- **Files, notes and voice notes added during an upload wait their turn**
  instead of being lost. Cancel says what was not sent.
- Photos shrunk with **Optimize photos** keep their folders when you upload a
  folder.
- A folder that was renamed or deleted on the host opens its nearest existing
  parent instead of leaving you at the key screen.
- Many arriving files refresh the page a few times, with one message. Your own
  uploads no longer show as "New file arrived".
- Audio or video paused for a while plays on where it was, and "downloads
  left" updates as people download.
- Search in a folder matches names only, like search in big folders. The type
  filter, page, sort and search survive refreshes and Back.
- Large files show how far checking is, busy hosts are waited for up to a
  minute, and the speed after a resume is real.
- Two grid tiles across on phones. Keyboard and screen-reader fixes for rows,
  players and the status line.
- The page warns before you leave during an upload, and keeps a phone's
  screen on while it sends.

Desktop app:

- **Reconnect Google Drive** in the tray tells the running agent about the new
  sign-in and says when that fails. **Compact catalog** starts the agent again
  afterwards, also when compacting failed.
- **Choosing a version after Preview says it runs the whole sync**, asks
  first, and uses the options that were previewed. Keys 1, 2 and B in the
  compare window are now Alt+1, Alt+2 and Alt+B.
- **Changing a sync option no longer changes the background sync at once**:
  the page shows what would change, with **Save to background sync** and
  **Undo changes**.
- In Indonesian, the pages no longer keep showing "Memulai berbagi…" or
  "Memeriksa kunci…" after the step is done.
- While the Drive agent starts or restarts, the dashboard in the desktop app
  says so and connects by itself.
- Favorites in the dashboard stay after it locks. **Stop sharing** asks first
  when stopping locks everyone out.
- "Keep all mine/theirs" also works for hundreds of conflicts on Windows.
- Opening "Previous versions" shows the matching history at once. Errors from
  **Show in folder** and from removing a recent folder are shown, and a link
  too long for a QR code says so.
- The send window checks less often when nothing is being sent, and the
  dashboard redraws less in Indonesian.

### Sync and backup safety

- **Fixed: `sync --two-way --delete` could delete files it could not read.** A
  file or folder without read permission, or replaced by a link, counted as
  deleted, and its copy on the other side went to the trash. It is now skipped
  on both sides and counted in the summary.
- **Fixed: an empty folder could empty the other side**, for example when its
  disk was not connected. Such a sync now stops with exit code 5, as does one
  that would delete 10 or more files and over 30% of a side.
  `--max-change 100` lets it through once.
- One unreadable file no longer stops a whole Drive backup. The rest is backed
  up, the skipped ones are listed, and their earlier backups stay in the new
  snapshot.
- The desktop app keeps trying to start a backup that failed to start, instead
  of giving up, and does not ask for a locked keyring's password again and
  again. After two minutes a notification gives the reason, and the setup page
  shows it at the top.
- A failed background sync causes a notification, and the sync page shows how
  the last sync of each folder went. The tray menu has a line for whatever
  needs attention.
- `sync --watch` syncs within seconds of a change on either side. The desktop
  app does so for background syncs while it is open; turn an existing one off
  and on once to switch this on.
- `sync` and `get` create empty folders too. In a two-way sync, both sides
  need this version for that.

### On a phone

- The browser page fits: less used buttons are behind **Menu** and **More**,
  also in a preview, and names no longer break in the middle.
- Back closes a preview instead of leaving the folder behind it.

### Fewer leaks

- Private keys, password stores and similar files are held back until you
  confirm them. `--strip-location` removes location and camera data from JPEG,
  PNG and WebP photos, and refuses formats it cannot clean.
- `drive run --encrypt --hide-names` also hides file and folder names from
  Google Drive. The device name, sizes and dates stay visible.
- Files received in an inbox are marked as downloaded on Windows and macOS.
- Several wrong keys from one device raise an alert. A share takes at most
  512 connections, 128 per address.
- Keys are wiped from memory after use, crash dumps are off, and a key copied
  in the desktop app leaves the clipboard after a minute.

### Faster

- Checksums on ARM64 use the CPU's SHA-256 instructions. On a DGX Spark, over
  loopback, sending one 2 GB file went from about 12 to 5 seconds and pushing
  3000 files of 4 KB from about 13.5 to 2.7 seconds (medians of 5 and 6 runs
  on a machine doing other work). Small files travel in batches,
  and a file is read once while it is sent. Older hosts still work.
- Downloading many small files takes far fewer round trips: `pull` and `sync`
  fetch them in batches, as uploads already did.
- Many small files are written with one folder flush per batch instead of one
  per file. On a DGX Spark, over loopback, sending 30,000 files of about 100
  bytes went from 12 to 3 seconds and getting 60,000 from 23 to 4 (single runs).
- `send` moves up to four large files at once, the browser page three.

### Also

- Every page is available in Indonesian: the browser share page, the desktop
  app with its tray menu and notifications, and the Drive dashboard.
- Right-clicking a row in the dashboard opens a menu.
- **Key QR** in the desktop app now opens the share with its key in one scan.
- Device keys and links cannot make guest links, and a preview link stops
  with the key that made it.
- `key save` accepts inbox keys.
- CI fuzzes a running share, audits dependencies weekly and requires a reason
  on every `unsafe` block.

### Security, leaks & reliability

- Fixed Web Share logout (`forget()`) re-writing private audio paths into
  `sessionStorage`, added wall-clock sleep-safe auto-lock in Desktop
  (`Supervisor::lock_now`) and Drive OAuth (`Google::request` with automatic
  `401` token refresh + retry), switched SSE `/events` to non-blocking
  `try_send()` with a 32-tab permit cap, clamped `RateLimiter` negative debt,
  protected active `.jalantol-sync.lock` via `files::Live`, prevented `prepare()`
  from creating empty parent directories on rejected uploads, hardened
  `keystore::forget`, `peer_tls` Windows ACL ordering, kit temp DB staging,
  Desktop shutdown process/mutex races, `tailscale_devices` pipe draining,
  `awake::Keeper` overlap, and lock-screen DOM/closure cleanup.
- Hardened `POST /archive` with path deduplication, ancestor-folder folding, a
  `10,000`-path / `200,000`-entry cap, and non-blocking error reporting so
  stalled ZIP clients can never wedge server archive slots or blocking threads.
- Hardened Windows `write_private()` and Drive `publish_bridge()` to restrict
  temp-file ACLs (`0o600` / owner-only) **before** writing secret bytes,
  swept stale `hashes-*.json` caches (>60 days) and unlocked `.jalantol-sync.lock`
  files, and purged stale `baper_gate` rows on satellite unpair.
- Hardened Desktop IPC (`share_stats`, `open_share`) with explicit lock-screen
  guards, bounded `sync_log` reads to the final 64 KiB + secret redaction,
  moved `child.kill()` / `wait()` off the global `Supervisor` mutex, and wired
  full timer/Tauri-listener/SSE/storage-abort cleanup across `setup.js`,
  `share.js`, `sync.js`, `drive.js`, `workspace.js`, `storage.js`, and Web
  Share `app.js` (including wall-clock sleep-safe idle lock and `sessionStorage`
  audio resume positions).
- Hardened `drop_only` shares to reject conditional overwrites (`PUT /file?old=`)
  and delta patches (`POST /delta`) with `403 Forbidden`, enforced `--once` and
  `max_downloads` on inline guest downloads, and restricted `?inline=1` to safe
  preview MIME types.
- Added absolute 4-hour lifetime caps (`MEDIA_TICKET_MAX_LIFE`) on sliding
  `/media-ticket` sessions, plus `GET /guest-links`, `DELETE /guest-link/{ticket}`
  revocation, and `max_downloads` limits on guest links.
- Added graceful shutdown wakeup (`Notify`) and instant client-disconnect
  detection (`tx.closed()`) to SSE `GET /events` so `jalantol serve` shuts down
  immediately even with open browser tabs.
- Fixed Web Share `401` login error reporting (`#error`), wiped all session DOM
  state, hash URLs, and timers on `forget()`, bounded ETag caching, guarded
  `getUserMedia` cancellation races, and added 30s idle Web Worker termination.
- Hardened Desktop lock-screen isolation (`desktop/src/main.rs`, `share.js`,
  `sync.js`, `setup.js`, `drive.js`): scrubbed local paths, notice text, ports,
  and `/g/` / `/stream/` secret segments from redacted output and locked IPC
  responses, cleared secret inputs & cached sync results on lock, cancelled
  speech synthesis on lock/unload, and moved `Sharing` drop off the Supervisor
  mutex.
- Hardened Drive agent reliability (`src/drive/`): redacted `proven`, `kit`,
  `info.health`, and `next` in read-only views, released idempotency slots on
  cancelled requests via an RAII guard, cleaned up stale `restore-test-*` trees
  and deduplicated `.jtref` markers on retention/prune, prevented `cloud_plan`
  wedging on externally modified files, added transient accept-error backoff on
  mTLS listeners, normalized Windows environment variable lookups, removed
  synchronous `flush_log()` from read-only `insights()`, and switched remaining
  Drive hash paths to 1 MiB buffered reads and streaming kit fetches.

### Performance & system design

- Eliminated `pump_limited()`'s 512 KiB `Vec` realloc per chunk, buffered CLI
  uploads with `256 KiB` `BufReader`s, made `sync` temp sweeping respect
  `.jalantolignore`/`--exclude-junk`, removed per-file heap allocations in
  `merkle()`, offloaded `HashCache::save()` serialization off the mutex,
  bounded `devices::probe_shares` to 32 workers, skipped healthy
  `ready_snapshots` in Drive `compact()` `discard_scans`, deduplicated Drive
  `audit()` metadata fetches + batched DB writes, read `backlog` directly in
  `tray_summary`, and cached `Intl.DateTimeFormat` + memoized `storagePanel()`
  in the Drive dashboard.
- Added `jalantol get --replace`, true end-to-end `jalantol verify` (`?fresh=true`),
  rich `(local · remote)` size/timestamp details on `--two-way` conflicts,
  `jalantol ls --sort name|size|modified` + totals, `trash list` total size,
  trimmed `JALANTOL_TOKEN` whitespace, `doctor --check`, `--json` on
  `key list` / `service status`, and active flags in the `serve` banner.
- Eliminated intermediate 512 KiB `memcpy` allocations in `pump_limited()`,
  parallelized TCP port probes in `service::installed()`, added Drive SQLite
  schema v6 (`j_marker` partial index, dropped redundant `remote` index),
  moved read-only Drive queries (`accounting`, `diff`, `alarms`, `monitor`,
  `usage`, `unreferenced`, `next_due`, `snapshot_manifest`) off the writer
  mutex onto `self.reader()`, batched `scan.rs` hash-cache flushes, and
  eliminated O(N²) thumbnail lookups, synthetic checkbox storms, and full-object
  `JSON.stringify` polling signatures in the Drive dashboard.
- Added `jalantol serve --max-downloads N` (with shutdown transfer summary),
  `jalantol send --replace` (atomic CAS + FastCDC delta),
  `jalantol guest {create,list,revoke}`, `jalantol verify HOST FOLDER`, and
  `jalantol drive snapshots --device NAME`.
- Reused per-worker `256 KiB` hashing buffers in `files::hash_jobs()`, a
  reusable chunk buffer in `client::download_delta()`, and a single frame buffer
  in `drive::transfer::recover()`, eliminating repeated multi-MiB heap
  allocations on large scans, delta downloads, and restores.
- Added `jalantol ls --recursive --json`, `jalantol get/send --limit RATE`,
  `jalantol doctor --json`, `jalantol schedules --json`,
  `jalantol trash list --json`, `jalantol drive vacuum --device NAME`, and
  schedule ID listings in `jalantol drive status`.
- Added an ASCII fast path to natural filename sorting and weak `ETag` /
  `304 Not Modified` revalidation on paged `GET /list` responses.
- Added authenticated real-time Server-Sent Events (`GET /events`) on
  `jalantol serve` to notify connected browser tabs when new files arrive or
  change (while keeping `drop_only` filenames private).
- Added token-bucket bandwidth throttling (`--limit 10M` / `500K` / `25`) to
  `jalantol serve` (downloads, uploads, and ZIP streams) and `jalantol sync`
  (including scheduled syncs and Desktop Share/Sync speed limit selectors).
- Added single-file expiring guest links (`POST /guest-link` → `GET /g/{ticket}`)
  so users can share one file for 1 hour without giving out the folder's master
  access key.
- Enhanced multi-file `sync` stderr progress lines with total bytes and live
  ETA telemetry (`... X of Y files done, Z / T transferred (R/s, ~ETA left)`).

### Web share UI, voice & audio

- Hardened Voice Note recording (`AudioContext.resume()`, final Opus packet
  flush, and 3s silent-mic detector), added **Audio A–B Loop**, **Video Grab
  Frame (PNG)**, **clickable CSV column sorting**, **bulk "Upload all N as
  numbered copies"** for multi-file conflicts, `Ctrl/Cmd+F` auto-routing to
  `Find in file…`, click-to-expand `#miniTitle`, live upload `%` in tab title,
  mobile Mini-Player wrapping + Sleep active highlight, dark-mode badge/warning
  variants, Desktop Sync inline word-diff highlights + preserved "Keep both"
  toast, Drive Activity log **"Warnings only"** filter, real error surfacing in
  `connect_google`/`unlock`, and smarter Desktop tray status + **"Lock Jalantol"**.
- Added pure DOM **Markdown preview** (`Formatted / Raw` for `.md`), **Pretty
  JSON** formatting for `.json`, **Find in file…** text search with match
  highlighting, **Photo Slideshow** (`4s`) + `R` / `+` / `-` / `0` preview
  shortcuts, **Mini-Player** position resume + **Sleep timer** (`15m / 30m /
  End`), **Into subfolder…** write-share upload target, monotonic batch upload
  speed/ETA, and Dark Mode active-button contrast fixes.
- Added **2-step Key QR** handoff (30s auto-hide + blur/lock wipe) to Desktop
  Share, **lockstep conflict diff scroll + `↑ Prev / ↓ Next diff` jump** to
  Desktop Sync, and built-in **quick actions + keyboard arrow navigation** to
  the Drive Dashboard `Ctrl+K` command palette.
- Added inline **QR code**, **1-time link**, and **Revoke** controls to the
  Preview **Share link** popover (powered by offline `/qr.js`).
- Made **Folder Composition Bar** segments clickable filters, added per-category
  byte totals to category pills, added **smart empty states** ("Search
  subfolders too →" and inline "Upload files"), made the drop zone clickable,
  and fixed `Enter` on keyboard-focused folders to open folders instead of
  downloading ZIPs.
- Enhanced **Image** previews with pixel dimensions, **Rotate 90°**, and **Copy
  image**, and enhanced **Text / CSV** previews with line counts and a
  **Table view / Raw text** toggle for `.csv` files.
- Improved accessibility and layout: added keyboard seeking (`Left`/`Right`/
  `Home`/`End`) on the audio waveform scrubber, bottom padding when the
  Mini-Player is visible, mobile header wrapping, and proper `aria-pressed` /
  `aria-expanded` / `:focus-visible` states across Web Share and Desktop UI.
- Added **Auto / Dark / Light** theme switcher and **Compact** layout toggle in
  the Web Share header, `Shift+Click` range checkbox selection, drag-and-drop
  directly onto subfolder rows and breadcrumbs, a proportional **Folder
  Composition Bar**, and `J`/`K`/`Enter` keyboard row navigation.
- Added parallel small-file browser uploads (up to 4 concurrent for `< 256 KB`)
  and pipelined Web Worker SHA-256 hashing (`N+1` hashed while `N` uploads).
- Upgraded the **Voice note** recorder with a real-time Web Audio conditioning
  chain (`80 Hz` high-pass rumble filter + `DynamicsCompressorNode`), **Pause /
  Resume**, editable filename, and **Listen back / Re-record** review before
  sending.
- Upgraded the Web Share audio player with a **Voice boost** speech-clarity EQ
  toggle (`110 Hz` cut + `+4.5 dB` @ `2.8 kHz` + compressor), clickable
  **Waveform Scrubber** (`<= 8 MB`), automatic **Playback Resume** memory for
  long tracks (`> 2 min`), and one-click **Copy timestamp** / **Note @ time**.
- Added one-click **Share link** (1-hour single-file guest link) in the Preview
  modal and live SSE arrival notifications.

### Desktop app

- Added a collapsed **"Can't connect from your phone?"** 3-step self-check on
  the Share screen, a Show/Hide toggle + key sanitization on the Drive owner
  login field, and platform-aware shortcut hints (`⌘K` on macOS, `Ctrl K` on
  Windows/Linux).
- Added **Speed limit** selectors (`Unlimited`, `5`, `15`, `50 MB/s`) on both
  Share and Sync pages (persisted in saved settings and presets).
- Added lightweight inline SVG **throughput sparklines** on Share and Sync, a
  determinate **Sync progress bar**, and shared click-free singleton audio
  chimes (`sound.js`) on incoming Share uploads and Sync completion/conflicts.

## 0.8.7

### CLI & background services

- Added `jalantol doctor` for one-command health checks (Tailscale status,
  port 7433 availability, stored keys, installed services, and scheduled syncs).
- Added `jalantol ping HOST [--json]` (backed by zero-allocation `GET /ping`)
  to measure median RTT, download throughput (MB/s), and flag slow Tailscale
  DERP relays under 3 MB/s.
- Added `jalantol devices --scan` to probe port 7433 on online Tailscale peers
  and highlight active shares.
- Added `serve --for DURATION` (auto-stop timer), `--once` (stop after one
  completed download), `--drop-only` (upload-only inbox that hides existing
  files and blocks downloads), and `--qr` (compact terminal QR code).
- Added stdin/stdout streaming with SHA-256 verification via
  `jalantol send HOST - remote.txt` and `jalantol get HOST remote.txt -`, plus
  `jalantol ls --human` and directory destination support in `jalantol get`.
- Added `jalantol sync --json` (for both `--dry-run --json` plans and live
  `--json` runs) so scripts and dashboards can parse sync counts, items,
  conflicts, and failures with strict stdout JSON purity.
- Added scoped single-file media streaming (`POST /media-ticket` →
  `GET /stream/{ticket}`, 256-entry LRU sliding TTL) with inline `Range`
  seeking and zero synchronous SHA-256 blocking on uncached Range reads, plus a
  reusable transfer buffer (`256 KiB` / `512 KiB`) in `server::pump()`.
- Added `.jalantolignore` support (UTF-8 BOM safe, glob and folder prefix
  patterns) plus `sync --exclude PATTERN` and `--exclude-junk` (`Thumbs.db`,
  `desktop.ini`, `node_modules/`, `target/`, `__pycache__/`, `*.tmp`, `*.part`,
  `*.swp`), pruning ignored subtrees locally and during remote Merkle traversal.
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

### Web share UI

- Added **List / Grid** view toggle with concurrency-limited lazy image
  thumbnails and color-coded file-type badges, full-viewport drag-and-drop
  overlay, and touch swipe left/right inside the preview lightbox.
- Added native `Range`-streamed **Preview** modal for audio, video (no browser
  RAM ceiling), PDFs, text (with copy button), and images (1:1 zoom + next-image
  prefetch), with `−10s`/`+10s`, `0.75×–2×` speed, `MediaSession` controls,
  live Canvas audio visualizer, and persistent bottom **Mini-Player** bar with
  playlist controls (`‹` / `›`) and continuous auto-advance.
- Added one-tap private **Voice note** recorder (`MediaRecorder` Opus/WebM or
  MP4 with live mic level meter), resumable browser uploads for files
  `>= 4 MB` (`GET /resume` + `PUT /file?size=&offset=`), **Upload folder**,
  **Send note**, clipboard **paste-to-upload** (`Ctrl+V`/`Cmd+V` for
  screenshots or text notes), touch-device **Take photo** capture, live
  `--for`/`--once` countdowns, drop-only session receipts with optional sender
  subfolder prefix, one-click per-folder **ZIP** downloads, category filter
  pills (**Images**, **Docs**, **Media**, **Other**), keyboard shortcuts
  (`/` search, `Backspace` up, `Space` play/pause, `Esc` close), and 409
  conflict rename-and-retry.

### Desktop app

- **Share a folder:** added multi-profile **Recent** share presets (up to 8
  saved profiles), **Drop-only inbox**, **Auto-stop** timers
  (`30m`/`2h`/`6h`/`once`), live transfer stats & countdown pill, an offline
  URL-only **QR** code viewer (cleared on lock, with a local-preview hint when
  Tailscale is off), one-click **Invite** (key-free message) and **Sync cmd**
  copy buttons, drag-and-drop folder picking, synced **Launch Jalantol when I
  sign in**, and conflicting CLI share service detection on port 7433.
- **Sync a folder:** added multi-profile **Recent** sync presets, Tailscale
  device autocomplete, **Test link** speed checks, side-by-side **Compare**
  conflict diff modal with LCS line-by-line highlighting, **Show only
  differences** toggle, and **Keep both** (saves a confined local copy before
  accepting the share's version), single and bulk **Keep mine** / **Keep
  theirs**, **Skip OS & build junk**, configurable **Safety limit
  (`--max-change`)** with a warning banner on exit code 5, selectable schedule
  intervals (`15m`, `30m`, `1h`, `6h`, `1d`), **View log**, and a collapsible
  **Trash (`.jalantol-trash`)** viewer with per-file and per-day bulk
  **Restore**.
- **Setup & Dashboard:** added real-time Tauri push events (`jalantol:status`)
  with live cross-page nav badges, click-free singleton `AudioContext` chimes
  with **Test sound** and optional local `speechSynthesis` **Spoken status
  announcements**, collapsible 4-step Google OAuth guide with allowlisted OS
  browser opening (`open_external`), in-app 256-bit key **Generate** buttons
  (masked on blur), per-peer pairing key management, and silent tray launch on
  `--startup`.
- **System tray:** surfaces active Drive alert counts (held uploads, Drive
  health/OAuth errors, damaged copies, failing schedules) in the tray menu
  without needing to open the dashboard first, with native left-click open on
  Windows/Linux.

### Security, reliability & performance

- Validated untrusted remote delta chunk metadata before allocation, enforced
  consistent inactivity `lock_now()` checks across all Desktop commands, added
  `form-action 'none'` to Desktop CSP, scrubbed inherited `JALANTOL_*` secrets
  from OS helper child processes, and made keystore/schedule/service writes
  atomic and durable.
- Eliminated storage and resource leaks across `.jalantol-sync.lock` on
  `--max-time`, permanent-error `.part` files, empty `.jalantol-trash`, macOS
  `caffeinate` reaping, Baper unpair metadata/receipts, expired guard state,
  and Drive `retired` cleanup.
- Improved transfer and scan throughput with in-place AEAD frame encryption
  (`encrypt_in_place_detached`), shared OAuth HTTP client, 1 MiB buffered
  hashing, 8 MiB download buffer reuse, WAL reader pool expansion, indexed
  SQLite virtual-column queries, zero-clone `HashCache::save()`, and
  lock-free `fsync` snapshots during parallel syncs.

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
