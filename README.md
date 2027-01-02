<h1 align="center"><img src="docs/banner.svg" alt="Jalantol" width="100%"></h1>

<p align="center">
  <strong>Your files, on every device you own. No cloud in the middle.</strong><br>
  Share a folder over Tailscale, open it in any browser, sync it two-way, or back it up encrypted to Google Drive.<br>
  One fast Rust executable (plus an optional desktop app) for Windows, macOS, Linux and DGX Spark.
</p>

<p align="center">
  <a href="https://github.com/bantunetizen-enterprise/jalantol/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/bantunetizen-enterprise/jalantol?style=flat-square&color=0f705b&label=release"></a>
  <a href="https://github.com/bantunetizen-enterprise/jalantol/actions/workflows/test.yml"><img alt="Tests" src="https://img.shields.io/github/actions/workflow/status/bantunetizen-enterprise/jalantol/test.yml?branch=main&style=flat-square&label=tests"></a>
  <img alt="Windows, macOS, Linux and ARM64" src="https://img.shields.io/badge/runs%20on-Windows%20%C2%B7%20macOS%20%C2%B7%20Linux%20%C2%B7%20ARM64-297863?style=flat-square">
  <img alt="Written in Rust" src="https://img.shields.io/badge/made%20with-Rust-b7410e?style=flat-square&logo=rust&logoColor=white">
  <img alt="Tailscale only" src="https://img.shields.io/badge/network-Tailscale%20only-242424?style=flat-square&logo=tailscale&logoColor=white">
</p>

<p align="center">
  <a href="https://github.com/bantunetizen-enterprise/jalantol/releases/latest"><img alt="Download for Windows" src="https://img.shields.io/badge/Download-Windows%20x64-0f705b?style=for-the-badge&logo=data:image/svg%2bxml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCI+PHBhdGggZmlsbD0id2hpdGUiIGQ9Ik0zIDNoOC41djguNUgzem05LjUgMEgyMXY4LjVoLTguNXpNMyAxMi41aDguNVYyMUgzem05LjUgMEgyMVYyMWgtOC41eiIvPjwvc3ZnPg=="></a>
  <a href="https://github.com/bantunetizen-enterprise/jalantol/releases/latest"><img alt="Download for macOS" src="https://img.shields.io/badge/Download-macOS-0f705b?style=for-the-badge&logo=apple&logoColor=white"></a>
  <a href="https://github.com/bantunetizen-enterprise/jalantol/releases/latest"><img alt="Download for Linux" src="https://img.shields.io/badge/Download-Linux%20x64-0f705b?style=for-the-badge&logo=linux&logoColor=white"></a>
  <a href="https://github.com/bantunetizen-enterprise/jalantol/releases/latest"><img alt="Download for DGX Spark and ARM64" src="https://img.shields.io/badge/Download-DGX%20Spark%20%2F%20ARM64-0f705b?style=for-the-badge&logo=nvidia&logoColor=white"></a>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#why-jalantol">Why Jalantol</a> ·
  <a href="#desktop-app">Desktop app</a> ·
  <a href="#google-drive">Google Drive</a> ·
  <a href="#get-jalantol">Get Jalantol</a> ·
  <a href="#file-transfers">File transfers</a> ·
  <a href="#folder-sync">Folder sync</a> ·
  <a href="#guides">Guides</a> ·
  <a href="#troubleshooting">Troubleshooting</a>
</p>

<p align="center">
  <img src="docs/screenshots/demo.gif" width="820" alt="Animated demo: connecting with an access key, ticking two files to download as a ZIP, opening Inbox and uploading a photo with a progress bar">
</p>

<p align="center"><em>The real share page with demo files: connect, pick, download as a ZIP, drop a file in.</em></p>

Keep raw footage on your Windows PC, grab a shot list from your Mac, stream audio or photos straight to your phone, and pull a 300 MB checkpoint onto a DGX Spark. Any machine can host. Only the host needs Jalantol for browser access; for command-line transfers and recurring sync, install Jalantol on the second machine too.

## Why Jalantol

<table>
<tr>
<td width="33%" valign="top">

**Nothing to install on the other side.** Phones, tablets and laptops open the share in any browser: browse in List or Grid view, preview photos, docs, audio & video inline, download a selection as one ZIP, or drop files & voice notes into a `--write` or `--drop-only` share.

</td>
<td width="33%" valign="top">

**Private by default.** Listens only on loopback or your Tailscale IPv4 address, mints a fresh random key at every start, rejects unexpected Host headers, stays read-only until you pass `--write`, and lets you share one file via an expiring guest link without revealing the folder key.

</td>
<td width="33%" valign="top">

**Every byte checked.** Each transfer is verified with SHA-256 (in a browser, uploads are) and staged beside its destination before moving into place. Interrupted transfers (`>= 4 MiB`) resume cleanly, and a failed file never replaces a good one.

</td>
</tr>
<tr>
<td valign="top">

**Fast on big and small files.** Up to 32 small files at once, Merkle folder hashes skip unchanged subtrees in one request, changed files of `>= 8 MiB` send only their changed FastCDC chunks, and optional `--limit` keeps video calls smooth.

</td>
<td valign="top">

**Sync that respects your data.** One-way or two-way, once or scheduled in the background. Deletions propagate only when you ask (into `.jalantol-trash` for 30 days), conflicts keep both versions with side-by-side diffs, `--max-change` blocks ransomware blasts, and `--dry-run` shows the plan first.

</td>
<td valign="top">

**A polished desktop app too.** Share with quick recipes, sync with visual text & image conflict previews, watch everything from the tray, and run encrypted Google Drive backups with provable test restores and kit-free recovery.

</td>
</tr>
</table>

### See it work

<p align="center">
  <img src="docs/screenshots/terminal-sync.svg" width="100%" alt="Recorded jalantol sync output: a first sync copies 8 files, a second sync after a new checkpoint reuses 309,682,931 of 314,572,800 bytes and transfers 4.9 MB, and an hourly sync prints when it runs next">
</p>

<p align="center"><em>Real Jalantol output from a demo share. After training rewrites a 300 MB checkpoint, the second sync sends 4.9 MB.</em></p>

### How it works

<p align="center">
  <img src="docs/flow.svg" width="100%" alt="A Windows PC shares a folder: a Mac and a phone browse, download and upload in a browser, a DGX Spark syncs with it, and an encrypted backup can go to Google Drive">
</p>

The host serves one folder over HTTP inside Tailscale's encrypted WireGuard tunnels, behind an access key. Nothing is uploaded to a third party unless you turn on Google Drive backups.

### Highlights in 0.8.7 & latest

- **Browser Share & Media Studio:** List/Grid view with lazy thumbnails, clickable Folder Composition Bar, category filter pills with byte totals, instant local + subfolder search, `Auto / Dark / Light` themes, Compact mode, `Phone QR`, live SSE file-arrival updates, Range-streamed audio/video with a persistent **Mini-Player** (playlist auto-advance, Sleep timer, **Waveform Scrubber**, **Voice Boost** EQ, **A–B Loop**, timestamp notes), Video **Picture-in-Picture** & **Grab Frame (PNG)**, Photo **Filmstrip** & **Slideshow** (rotate/zoom/copy), **Markdown / Pretty JSON / sortable CSV** previews with `Ctrl+F` find-in-file, noise-filtered **Voice Notes**, optional **Optimize photos & strip GPS**, and expiring single-file **Share links** with QR & revocation.
- **Desktop app (`jalantol-desktop`):** Quick share recipes & up to 8 saved **Recent** presets, **Drop-only inbox**, **Auto-stop** timers, **Speed limit**, live throughput sparklines & chimes, 2-step **Key QR** (30s auto-hide), side-by-side **Compare** conflict viewer for both **text** (LCS line + inline word diffs, lockstep scroll) and **images**, **Direct Drive Restore (no kit needed)** with timeline picker, free disk-space badges, one-click **Compact catalog**, cross-page **Dark / Light / Auto** theme sync, `Ctrl+K` / `⌘K` command palette, and rich tray controls.
- **CLI power tools & automation:** `jalantol doctor --check`, `jalantol ping` (latency, throughput & DERP detection), `jalantol devices --scan`, `jalantol ls --search` / `--sort` / `--recursive`, `jalantol get/send --replace` (atomic CAS + FastCDC delta), `jalantol guest {create,list,revoke}`, `jalantol verify` (read-only end-to-end SHA-256 check), `serve --for` / `--once` / `--max-downloads` / `--drop-only` / `--limit` / `--qr`, `service {list,logs,restart}`, `key status --check`, `.jalantolignore` + `--exclude-junk`, and `--json` output across commands.
- **Hardened & faster end to end:** Private owner-only ACLs applied before secret writes, SQLite WAL + incremental vacuum + reader-pool offload for Drive, reusable zero-realloc transfer/hash buffers, wall-clock sleep-safe auto-lock, and stronger ransomware guard detection (including slow rename-encrypt patterns).

See the [changelog](CHANGELOG.md) for full details across every release.

## Quick start

### Share from Windows

Connect both devices to the same Tailscale network. [Get the Windows executable](#get-jalantol), open PowerShell in its folder, and pick an existing directory to share.

```powershell
.\jalantol.exe serve "D:\Studio" --tailscale
```

This starts a **read-only** share. Keep the terminal open and the PC awake, and press **Ctrl+C** to stop. Omit `--tailscale` for a local preview on the host.

Handy `serve` options:
- `--write` — allow authenticated uploads and explicit replacements
- `--drop-only` — upload-only inbox that hides existing files and blocks downloads
- `--for 30m` — auto-stop after a duration (`--once` stops after 1 download; `--max-downloads 5` after 5; opening a file in the browser counts too, and the page asks first)
- `--limit 15M` — cap transfer speed (`500K`, `10M`, or `25` for 25 MB/s) so calls stay smooth
- `--qr` — print a scannable QR code in the terminal (handy over SSH)

Run `jalantol doctor` any time to check Tailscale, port `7433`, stored keys, background services and scheduled syncs.

### Open in any browser

<p align="center">
  <img src="docs/screenshots/studio.png" width="80%" alt="A shared Studio folder in the browser, with two files ticked and a Download ZIP button">
</p>

Open the exact URL printed by the host in any browser and paste the access key from the same terminal (or tap **Paste**). The folder path lives in the URL, so Back and refresh keep your place. The browser keeps the key for that tab until you close it, click **Disconnect**, or sit idle for 30 minutes.

<table>
<tr>
<td width="50%" valign="top">

**Browse, search & preview**
- **List & Grid** views with lazy image thumbnails, file-type badges, **Auto / Dark / Light** theme, **Compact** mode, and **Phone QR**.
- Clickable **Folder Composition Bar**, category filter pills (**Images**, **Docs**, **Media**, **Other**) with byte totals, instant local search, and optional **Include subfolders in search**.
- Inline **Preview** with `←` / `→` (or touch swipe) gallery navigation:
  - **Images:** filmstrip, 4s slideshow, 1:1 zoom, rotate 90°, pixel dimensions, copy image.
  - **Docs & data:** PDFs, **Markdown** (*Formatted / Raw*), **Pretty JSON**, **sortable CSV tables**, plain text, and `Ctrl+F` **Find in file…**.
- **ZIP downloads** for any folder or multi-file selection (`Shift+Click` supported), plus live **Server-Sent Events** updates when new files arrive.
- **Expiring Share link:** mint a 1-hour or 1-time single-file link with inline QR and instant **Revoke** without sharing the folder's master key.

</td>
<td width="50%" valign="top">

**Media studio & private uploads**
- **Range-streamed Audio & Video** with no browser RAM ceiling, `−10s`/`+10s` skip, `0.75×–2×` speed, video **Picture-in-Picture** & **Grab Frame (PNG)**, and a live audio visualizer.
- Persistent bottom **Mini-Player** bar so audio keeps playing while you browse — with playlist auto-advance, **Waveform Scrubber** (`<= 8 MB`), **Voice Boost** speech EQ, **A–B Loop**, **Sleep timer** (`15m / 30m / End`), automatic playback resume, and **Copy timestamp / Note @ time**.
- Restart the host with `--write` (or `--drop-only`) to upload:
  - Drag and drop files or whole folders onto the page, subfolder rows, or breadcrumbs; large files (`>= 4 MB`) resume automatically after a network drop, and small files upload in parallel with Web Worker SHA-256 pipelining.
  - Optional **Optimize photos & strip GPS** (`<= 1920 px`; JPEG, PNG and WebP — photos it cannot clean, such as HEIC, are not sent), **Take photo** on phones, **Into subfolder…** targeting, `Ctrl+V` / `Cmd+V` clipboard paste, **Send note**, and a noise-filtered **Voice note** recorder (80 Hz cut + auto level + pause/listen-back review).

</td>
</tr>
</table>

> **Keyboard shortcuts:** `/` search · `J` / `K` move · `Enter` open/preview · `Backspace` up · `Ctrl+V` paste upload · `Ctrl+F` find in file · `R` / `+` / `-` rotate/zoom image · `Space` play/pause · `Esc` close or clear · `?` show all shortcuts.

```powershell
.\jalantol.exe serve "D:\Studio" --tailscale --write
```

<p align="center">
  <img src="docs/screenshots/connect.png" width="43%" alt="Connection screen asking for the access key printed on the host">
  &nbsp;
  <img src="docs/screenshots/upload.png" width="43%" alt="A photo uploading to Studio's Inbox with progress and a Cancel button">
</p>

<p align="center"><em>Local demo at a narrow browser width. On another device, use the host’s Tailscale URL.</em></p>

**Write access applies to the whole share.** Browser uploads and `send` refuse duplicate names (the browser offers numbered copies), while sync and `send --replace` can update files. To only receive files, use `--drop-only` (or its other name, `--inbox`) instead of `--write`: its key can add files but not list, open or replace any. Add `--ask` to accept each new device yourself, and `--qr` to connect a phone without typing the key.

## Desktop app

Prefer not to use a terminal? Open `jalantol-desktop` (`Jalantol.app` on macOS) for a unified desktop workspace with **Share a folder**, **Sync a folder**, and **Drive backup** — synced across **Dark / Light / Auto** themes and controlled from the system tray.

<p align="center">
  <img src="docs/screenshots/desktop-share.png" width="90%" alt="The desktop app sharing a folder on Tailscale, with its address, a hidden access key and a Stop sharing button">
</p>

- **Share a folder:** Pick a folder (or use **Quick recipes** like *Quick send (2h read-only)*, *Collect files (drop inbox)*, or *Sync with another PC*, plus up to 8 **Recent** presets). Configure Tailscale access, write/drop-only mode, **Auto-stop** (`30m`/`2h`/`6h`/`once`), and **Speed limit**. While running, see live transfer stats & a throughput sparkline, URL **QR**, temporary 30-second **Key QR**, **Invite** (key-free message), **Sync cmd**, **Open**, sound chimes, and a **"Can't connect from your phone?"** self-check. Tick **Keep the same access key next time** (stored in the OS credential store) so scheduled syncs keep working across restarts.
- **Sync a folder:** Pick from **Recent** presets and Tailscale device autocomplete, run **Test link** to check latency & DERP relays, preview changes in grouped buckets with a plain-English summary, resolve conflicts in a side-by-side **Compare** modal (LCS line + inline word diffs, lockstep scroll, `↑ Prev / ↓ Next diff`, **side-by-side image previews**, **Keep mine / Keep theirs / Keep both**, or bulk resolve), see how each synced folder's last sync went, sync right after a change, set `--max-change` safety limits, skip OS & build junk, browse/restore `.jalantol-trash`, and toggle background schedules.
- **What needs attention:** The tray menu says when the Drive backup is not running, when a background sync failed or when files could not be backed up, and opens the page for it. A notification tells you once. A backup that cannot start, for example because the keyring is still locked after an automatic login, is retried until it runs.
- **Tray, awake & auto-lock:** Closing the window keeps active shares and Drive backups running in the tray (with quick actions like *Back up now*, *Pause after current file*, *Pause Drive 1 hour*, *Open restore folder*, and *Lock Jalantol*). The computer stays awake while sharing (closing a laptop lid can still sleep it). After 15 minutes idle (sleep-safe wall-clock) Jalantol locks and hides addresses, keys and cached previews until you unlock with your OS sign-in (or Touch ID on macOS); **Stop sharing** still works while locked. On Windows, allow `jalantol.exe` through the firewall on private networks.

### Send from the right-click menu

Turn on **Show "Send to Jalantol" when I right-click a file** in the desktop app's **Send files** window, or run `jalantol menu install`. It changes only your account.

| System | Where it appears |
| --- | --- |
| Ubuntu (Files) | Under **Scripts**. At the top level after `sudo apt install python3-nautilus` and `nautilus -q`. Dolphin and Nemo get an entry too. |
| Windows | Under **Send to**. On Windows 11, first choose **Show more options** or press Shift+F10. |
| macOS | Under **Quick Actions**. If it is missing, turn it on in System Settings, Keyboard, Keyboard Shortcuts, Services. |

The window lists your devices: choose one and the files go to the folder it shares. The first time, enter that device's access key or paste its share link. A device that is offline gets the files when it is back, as long as the desktop app runs. The same window can back up to Drive, share the folder, make a link that expires or keep a folder synced. Under **Transfers** it keeps the last 50 sends, on this computer only, with **Send again** and **Clear history**. Files that look like private keys or passwords are held back until you confirm them.

## Google Drive

Jalantol includes an encrypted, verifiable **Google Drive** backup agent and owner-only web dashboard. Download the release archive, extract it, and start `jalantol-desktop` (keep `jalantol` next to it). Read the [setup, upgrade and recovery guide](docs/drive/README.md) before replacing an older installation or enabling unattended encrypted backups.

Open **Recovery → Test restore** to restore one small file end to end, or **Verify contents** to check a batch of downloads. **Settings → Protection, storage and session limits** controls scheduled verification, retention and inactivity locking. Use `Ctrl+K` / `⌘K` anywhere in the dashboard to jump tabs, search files, or run quick actions.

<table>
<tr>
<td width="50%" valign="top"><img src="docs/drive/health.png" alt="Recovery screen with backup health, verification results and recovery actions"><br><sub><b>Recovery:</b> what is verified, and when a restore was last proven</sub></td>
<td width="50%" valign="top"><img src="docs/drive/dashboard.png" alt="Upload queue with paused transfers and Google Drive storage"><br><sub><b>Transfers:</b> the upload queue, speed limit and daily budget</sub></td>
</tr>
<tr>
<td valign="top"><img src="docs/drive/setup.png" alt="Desktop setup screen for connecting Google Drive and choosing folders"><br><sub><b>Setup:</b> connect Drive, generate/test keys and choose folders</sub></td>
<td valign="top"><img src="docs/drive/storage.png" alt="Storage manager with usage by file type and the largest files"><br><sub><b>Storage:</b> treemap, instant search, duplicates and checkpoints</sub></td>
</tr>
</table>

<p align="center"><em>Screens from the local Drive simulator with made-up data.</em></p>

Keep both executables together. Open **jalantol-desktop**, follow the built-in 4-step OAuth guide (or reuse a saved sign-in with **Quick reconnect**), generate/test/store your keys, and pick separate backup and restore folders (with live free disk-space badges). The desktop app launches the dashboard, shows progress in the tray, and offers one-click **Compact catalog** maintenance.

[Setup and recovery guide](docs/drive/README.md)

**Storage** maps your latest backed-up paths with an interactive treemap, legend, and instant search by folder, device or type. Compare duplicates, review older files and protect recent model checkpoints. Optional content reuse lets multiple paths (and paired devices) share a verified Drive object. Archiving a local copy requires confirmation and a full download check.

Use **Backups** to compare two snapshots or restore a folder to a paired device, **Activity log** (with debounced search and a *Warnings only* filter) to audit events, and **Recovery** to verify Drive copies and export encrypted kits. On DGX Spark, you can delay transfers while the GPU is busy and trigger a scheduled backup when training ends.

```powershell
.\jalantol.exe drive login "$HOME\Downloads\client_secret.json"
.\jalantol.exe drive run "D:\Studio" --device windows --restore-dir "D:\Restores"
.\jalantol.exe drive snapshots --device windows
.\jalantol.exe drive status --device windows --check --max-age 24h
.\jalantol.exe drive vacuum --device windows
.\jalantol.exe drive restore-catalog --device windows
```

The dashboard defaults to localhost on port `7440`. Run `jalantol drive --help` for every subcommand. The `serve` and `sync` commands work completely independently of Google.

The agent protects its own catalog and backups:

- **Integrity checks.** Verifies the encrypted SQLCipher catalog at startup and daily, checking every snapshot's file list against its sealed digest. Archive, cleanup and retention refuse to run until the latest check passes. Recovery kits carry these digests too.
- **Catalog backups & compaction.** After each new complete snapshot (at most once an hour), keeps up to three verified, encrypted copies (`catalog.bak-0.jtdb` to `catalog.bak-2.jtdb`). Use **Compact catalog** in the desktop app or `jalantol drive vacuum` to reclaim space safely. If a check finds damage, the warning stays until a full check passes; stop the agent, and `jalantol drive restore-catalog --device NAME` lists the copies, `--apply` puts the newest good one back and keeps the damaged catalog beside it.
- **Vault & recovery code.** When the local vault key is first created, Jalantol shows a recovery code to store offline (`jalantol drive unlock --show-recovery-code` reveals it after an OS sign-in check). `jalantol drive keys set backup` and `set recovery` (or **Generate / Test / Store** in the desktop app) seal keys in the vault so sign-in and scheduled launches work without environment variables.
- **Recovery with or without a kit.** Restore a full snapshot or a single relative path from a `.jtkit` file (locally or fetched from Drive) — or restore **directly from Google Drive without a kit** from either the desktop app (**Restore directly from Google Drive**) or the CLI: `jalantol drive restore-drive --device NAME DIR` (`--timeline` lists backup runs, `--before "YYYY-MM-DD HH:MM"` restores point-in-time, `--list` previews, `--resume` continues interrupted runs, and `--compare FOLDER [--quick]` audits local files without writing).
- **Ransomware guard.** Holds an upload when half or more of a folder changes or is renamed at once or within a day, when changed files look encrypted or mismatch their file type (including slow rename-encrypt attacks), or when ransom-note-like files appear across folders. External Drive deletions are flagged in Alerts, Recovery and notifications. Each folder can be watched **Normal**, **Strict** or **Off**. `jalantol drive status --device NAME --check` exits with code `6` when anything needs attention.
- **Kits on Drive.** With **Keep a recovery kit on Drive** enabled, each device keeps its newest two encrypted kits in `Jalantol/Recovery kits`. `jalantol drive fetch-kit` retrieves one on a replacement computer.
- **Resumable encryption & fault handling.** Encrypted blocks derive their nonce from block content, Drive file and position, so interrupted uploads resume without re-downloading. Temporary Drive errors back off up to 30 minutes; checksum mismatches retry up to three times; monthly automated **Test restores** prove end-to-end recoverability.

## Baper backup health

With [matching companion builds](docs/drive/README.md#connect-from-baper), open **Project → Backup & Sync → Backup & Sync Center → Protection settings** in Baper. Save the recovery key separately, choose **Set up Google Drive** and then **Enable Drive backup**. Baper can start Jalantol on an available loopback port, reuse a saved sign-in and pair a single project after OS approval. Tailscale-only listeners do not expose this API.

**Pause uploads** keeps the watch. **Stop cloud backups** removes it and keeps recovery available. **Disconnect monitoring** only revokes Baper's grant. Stop first if you want both.

For manual setup or older agents, choose a dedicated local folder in Baper under **Protection settings → Jalantol source folder**. Run the Drive agent with that same folder as its source. In the dashboard, select the project's `Baper-…` subfolder and choose **Watch for changes**. Keep the agent running under the same OS account as Baper.

After transfers, and as a ten-minute heartbeat when nothing changed, the agent publishes a local completion report for the newest watched snapshot under `.jalantol/Drive/<device>/baper` in the user's local data directory. Baper matches the uploaded manifest and every encrypted block against this report. Incomplete or invalidated jobs withhold confirmation. Temporary upload errors keep retrying with backoff. Held jobs and integrity failures are left for review.

The report records upload completion. Choose **Load Drive snapshots** and **Test cloud recovery** to check retrieval. On a replacement computer, restore the whole folder in Jalantol and use **Recover from another copy** in Baper. See the [Baper recovery guide](https://github.com/gungunfebrianza/baper/blob/main/docs/backup-recovery.md).

## Get Jalantol

Download the archive for your machine from the [latest release](https://github.com/bantunetizen-enterprise/jalantol/releases/latest), verify it against its `.sha256` file and extract it. Each archive includes `START-HERE.txt` and the Drive guide. From an existing install, run `jalantol update` to check for a newer release and print your platform's download and checksum URLs.

| Machine | Release archive | Desktop app and tray |
| --- | --- | --- |
| Windows PC | `Jalantol-VERSION-windows-x64.zip` | Yes |
| Mac (Apple silicon & Intel) | `Jalantol-VERSION-macos-universal.tar.gz` | Yes (`Jalantol.app`, Touch ID) |
| Ubuntu desktop | `Jalantol-VERSION-linux-x64.tar.gz` | Yes |
| DGX Spark / Ubuntu ARM64 | `Jalantol-VERSION-linux-arm64.tar.gz` | Yes (CLI also runs headless) |

```sh
tar -xzf Jalantol-VERSION-linux-arm64.tar.gz
sudo install Jalantol-VERSION-linux-arm64/jalantol /usr/local/bin/jalantol
```

On macOS, after verifying the checksum, run `xattr -dr com.apple.quarantine` on the extracted folder if Gatekeeper blocks an unsigned build; the archive contains `Jalantol.app` and a `jalantol` link to the CLI inside it. Upgrading an older pre-0.8.5 folder? Delete the old `jalantol-desktop` and open `Jalantol.app` once. See the step-by-step [Mac guide](docs/blog/2026-12-25-0751-blog-cara-install-jalantol-di-mac.md).

The examples below assume `jalantol` is on your `PATH` (otherwise use `./jalantol` from the extracted folder).

<details>
<summary><strong>Build from source</strong></summary>

Install stable Rust, native C build tools, `make` and Perl. The default Drive build compiles SQLCipher and OpenSSL. On Windows, use MSVC and [Strawberry Perl](https://strawberryperl.com/releases.html) earlier on `PATH` than Git’s Perl. Run from the repository root:

```sh
# CLI and browser server, including headless Linux
cargo install --path . --locked

# Desktop build with the optional tray menu
cargo build --release --locked --features tray
```

The build lands in `target/release/`. On Ubuntu Desktop, install `libgtk-3-dev` and `libayatana-appindicator3-dev` and use a desktop with an indicator area. Browser assets are embedded in the binary — rebuild after editing `web/`. Use `--no-default-features` for a smaller sharing-only build without Drive.

</details>

<details>
<summary><strong>Host from macOS or Linux</strong></summary>

```sh
jalantol serve ~/Studio --tailscale
```

On a desktop build, add `--tray` to open the folder or browser, pause new requests, resume, or quit from the tray menu. Active transfers finish cleanly while paused. Keep the terminal open, or install a background service below.

</details>

## File transfers

Use `jalantol devices --scan` to discover your Tailscale peers and highlight which ones are actively sharing on port `7433`. In these examples, replace `studio-pc` with your verified host name or Tailscale IPv4 address (add `:PORT` if not `7433`, and use forward slashes for remote paths).

```sh
jalantol doctor --check                        # check Tailscale, port 7433, keys, services & schedules
jalantol devices --scan                        # list Tailscale peers & probe active shares
PC=studio-pc

jalantol ping "$PC"                            # measure RTT & speed (flags slow DERP relays)
jalantol ls "$PC" --human --sort modified      # human-readable listing with folder totals
jalantol ls "$PC" --search report              # instant recursive filename search (no hashing)
jalantol get "$PC" "Shot list.csv" ./shots.csv --replace --limit 20M
jalantol get "$PC" Photos            # a whole folder; run it again to go on after a failure
jalantol send "$PC" ./checkpoint.pt "Runs/checkpoint.pt" --replace   # FastCDC delta >= 8 MiB
jalantol verify "$PC" ~/datasets               # end-to-end SHA-256 verification (read-only)

# Expiring single-file guest link (folder key stays private)
jalantol guest create "$PC" "Exports/cut.mp4" --ttl 1h --max-downloads 1 --qr
jalantol guest list "$PC"
jalantol guest revoke "$PC" <ticket>

# Stream directly through stdin / stdout (SHA-256 verified)
dmesg | jalantol send "$PC" - "logs/dmesg.txt"
jalantol get "$PC" "logs/dmesg.txt" - | tail -n 50
```

`send` also takes folders and several files (`--add`). `--keep-both` keeps both files when a name is taken, `--strip-location` removes location data from photos, and `--later` keeps the files in the outbox when the device cannot be reached. Empty folders arrive too, and a file that got another name there is shown with it.

Most inspection and automation commands (`devices`, `doctor`, `ping`, `ls`, `key list`, `service status/list`, `schedules`, `trash list`, `guest`, `verify`, `sync`, `drive status/holds`) also accept `--json` for scripts and monitors.

The CLI prompts for the host key without echoing what you type. For scripts or repeated commands, you can supply the key via `JALANTOL_TOKEN` or store it once in your OS credential store.

<details>
<summary><strong>Enter the key privately in Bash or Zsh</strong></summary>

```sh
printf 'Access key: '
read -rs JALANTOL_TOKEN
echo
export JALANTOL_TOKEN
# Run your transfer commands, then clear the key
unset JALANTOL_TOKEN
```

The server also reads `JALANTOL_TOKEN`. Leave it unset on the host to generate a fresh random key at startup. A custom key must contain 32–128 ASCII letters or digits.

</details>

<details>
<summary><strong>Store a share's key on this computer</strong></summary>

`jalantol key save HOST` prompts for the key (hidden), checks it against the share and stores it in Windows Credential Manager, macOS Keychain or Secret Service (on headless Linux / DGX Spark, in `~/.config/jalantol/keys/` readable by you only). `ls`, `get`, `send`, `guest`, `verify` and `sync` then use it automatically whenever `JALANTOL_TOKEN` is unset.

```sh
jalantol key save "$PC"
jalantol key status "$PC" --check              # fingerprint, storage location & live check
jalantol key list --json                       # list all stored keys
jalantol key forget "$PC"                      # remove a stored key
```

</details>

<details>
<summary><strong>Give each device its own key, or make a link to one file</strong></summary>

```sh
jalantol access add ~/Studio tablet --role read --device galaxy-tab --expires 30d
jalantol access list ~/Studio
jalantol access log ~/Studio          # who opened, downloaded or sent what
jalantol access revoke ~/Studio tablet

jalantol link ~/Studio "Shot list.pdf" --expires 1d --once --qr      # or --downloads 3
```

Roles are `read`, `write` (only while the share runs with `--write`) and `drop` (send files only). Revoking works at once and leaves other keys alone. A link opens only its file, only on your tailnet and only while the folder is shared; it holds a key, so send it like one. A download limit (`--once` or `--downloads N`) is tied to devices: the first one to download takes the place, may continue after a break, and keeps others out once it has half of the file. The desktop app has the same under **Link to one file** and **Devices and activity**.

</details>

<details>
<summary><strong>Keep one key across restarts (background share service)</strong></summary>

An interactive share generates a fresh key on every start, so scheduled clients stop with `401 Unauthorized` (exit code `3`) after a host reboot. `jalantol service install` runs a share automatically with a fixed key:

| System | What it sets up | Runs |
| --- | --- | --- |
| Linux | A hardened systemd user service (`NoNewPrivileges`) | From boot, also after logout; restarts on errors and stops cleanly |
| macOS | A launchd agent, `org.jalantol.share-NAME` | While logged in; restarts on errors |
| Windows | A Task Scheduler task, `Jalantol\Share NAME` | While signed in; restarted within 5 minutes if stopped |

Each waits for Tailscale at startup, keeps the machine awake while plugged in (and on battery only while active + 5 minutes), and stores its key in a private user-only file (never inside unit/task definitions or logs).

```sh
jalantol service install ~/hasil-training              # prints the access key once
jalantol service list                                  # list all installed share services & ports
jalantol service status                                # running? listening? folder & key fingerprint
jalantol service status --show-key                     # reveal the key
jalantol service logs -n 50                            # view recent service log lines
jalantol service restart                               # restart cleanly without changing the key
jalantol service install ~/hasil-training --new-key    # rotate the key
jalantol service install ~/datasets --name datasets --port 7434 --write
jalantol service install ~/datasets --bind 127.0.0.1   # loopback only, e.g. behind SSH
jalantol service uninstall
```

Install `jalantol` to `/usr/local/bin` (or a permanent folder) before running `service install`, so deleting a download never breaks the service. Anyone with the fixed key can access the share until you rotate it. The desktop app's **Keep the same access key next time** provides the same persistence for GUI shares.

</details>

## Folder sync

Sync covers the **entire shared folder**. To sync only datasets to a DGX Spark, host `D:\Studio\Datasets` as its own share. Preview first, then run:

```sh
jalantol sync "$PC" ~/datasets --dry-run
jalantol sync "$PC" ~/datasets
```

The desktop app runs the exact same sync engine from its **Sync a folder** page — complete with **Test link**, grouped previews, side-by-side text & image conflict **Compare**, **Keep mine / Keep theirs / Keep both**, **Skip OS & build junk**, `.jalantol-trash` restore, and background scheduling.

By default, Jalantol copies missing files, skips differing copies, and keeps extra files at the destination. **Deletions never propagate**, except in a two-way sync with `--delete`. Drop a `.jalantolignore` file into a synced folder (one glob or folder prefix per line, e.g. `*.log`, `build/`) or pass `--exclude PATTERN` / `--exclude-junk` to skip OS metadata (`Thumbs.db`, `desktop.ini`) and build artifacts (`node_modules/`, `target/`, `__pycache__/`).

| Goal | Command |
| --- | --- |
| Preview updates, including replacements | `jalantol sync "$PC" ~/datasets --replace --dry-run` |
| Refresh from the PC every hour | `jalantol sync "$PC" ~/datasets --replace --every 1h` |
| Send results to a writable share on port 7434 | `jalantol sync "$PC:7434" ~/results --push --limit 25M` |
| Preview changes in both directions | `jalantol sync "$PC" ~/Studio --two-way --exclude-junk --dry-run` |
| Exchange edits every five minutes | `jalantol sync "$PC" ~/Studio --two-way --every 5m` |
| Sync every hour in the background, hidden and logged | `jalantol sync "$PC" D:\Datasets --replace --schedule 1h` |

`--replace` overwrites differing destination files even if they are newer. `--every` accepts durations (`5m`, `1h`, or seconds like `3600`), reports live progress with total bytes & ETA, and backs off exponentially on transient failures (30s up to 15m) while stopping immediately on a refused key. Only one sync can lock a folder at a time.

For unattended runs, combine `--quiet`, `--log FILE` (trimmed past 1 MiB), `--max-time 12h` (finishes the active file and saves state so the next run continues), and `--max-change 30` (aborts before writing if >30% of files on one side would be overwritten — protecting healthy copies from ransomware on the source).

With `--two-way --delete`, deletions are checked even without `--max-change`: the sync stops before writing (exit code `5`) if one side is suddenly empty, such as a disk that is not connected, or if it would delete 10 or more files and over 30% of a side. If that is what you want, run it once with `--max-change 100`. Files and folders that cannot be read are never treated as deleted: they are skipped on both sides and counted in the summary.

`--watch` syncs soon after a change on either side, usually within seconds, and still at every interval. With `--schedule`, the desktop app does this while it is open; without it, run `jalantol schedules --watch`.

**Exit codes:** `0` done · `1` failed · `2` host unreachable · `3` access key refused · `4` stopped by `--max-time` · `5` stopped by `--max-change` · `6` needs attention (`doctor --check` / `drive status --check`) · `7` two-way conflicts to resolve.

`--schedule 1h` (or `15m`, `30m`, `6h`, `1d`) installs a background sync (`--quiet --log --max-time 12h`) using your stored `jalantol key save` credential. Check with `--schedule-status`, remove with `--unschedule`, or list all jobs with `jalantol schedules [--json]`. On Linux, `--schedule` mirrors the key to `~/.config/jalantol/keys/` so it still works while logged out.

| System | What `--schedule` sets up | Log |
| --- | --- | --- |
| Windows 10 1809+ | A hidden Task Scheduler task under **Jalantol** (runs missed jobs on wake; uses `jalantol-desktop.exe --run-hidden` when present for zero console flash) | `%LOCALAPPDATA%\.jalantol\logs` |
| Linux | A systemd user timer, `jalantol-sync-….timer` (survives reboots and runs while logged out with linger) | `~/.local/share/jalantol/logs` |
| macOS | A launchd agent in `~/Library/LaunchAgents` while logged in | `~/Library/Application Support/jalantol/logs` |

### When both machines edit a file

Two-way sync remembers the last version the two folders agreed on. Run it from the same client each time, and keep a backup before the first run.

| What changed | What happens |
| --- | --- |
| One side edited a file | The edit replaces the unchanged copy. |
| A file exists on only one side | It gets copied to the other side. |
| One side deleted a file the other did not change | It comes back unless `--delete` is set; with `--delete`, the other side's copy moves to its `.jalantol-trash/DATE/` folder for 30 days. |
| One side deleted a file the other side edited | The edit wins: the edited file comes back. |
| Both sides edited a file differently, or initial copies disagree | Jalantol reports a conflict (with local & remote sizes/timestamps) and leaves both versions untouched. Other files still sync. |

A conflict exits with code `7`. Case-only or Unicode-normalization collisions (`Photo.jpg` vs `photo.jpg`) are caught before copying. Resolve conflicts from the desktop app's **Compare** modal, by renaming/merging, or from the CLI with `--keep-local PATH` / `--keep-remote PATH` (`.` for all conflicts):

```sh
jalantol sync "$PC" ~/Studio --two-way --delete --dry-run          # preview deletions & trash target
jalantol sync "$PC" ~/Studio --two-way --keep-local notes/plan.md  # keep local version of one file
jalantol sync "$PC" ~/Studio --two-way --keep-remote Laporan       # keep share's version for a folder
```

`.jalantol-trash` starts with a dot (never listed or synced; press `⌘⇧.` in Finder to view) and auto-expires days older than 30. Manage it with `jalantol trash`:

```sh
jalantol trash list ~/Studio --json                # newest day first (with total size)
jalantol trash restore ~/Studio notes/plan.md      # restore one file
jalantol trash restore ~/Studio --day 2026-12-28   # restore all non-conflicting files from one day
jalantol trash restore ~/Studio --all              # restore all non-conflicting files
jalantol trash empty ~/Studio --older-than 7       # delete permanently
```

<details>
<summary><strong>Sync history, performance and file limits</strong></summary>

- Agreed SHA-256 history lives in Jalantol's data folder (`~/.local/share/jalantol/sync`, `~/Library/Application Support/jalantol/sync`, `%LOCALAPPDATA%\.jalantol\sync`), never cluttering your synced folder. History follows the share itself whether you connect by name or IP, and dry runs leave it untouched.
- Both sides cache file hashes by size, mtime and file identity, and Merkle folder hashes let an unchanged share finish in a single request.
- Up to 4 files transfer concurrently, and small files under 256 KiB travel many per request in both directions. Every transfer is verified with SHA-256 and atomically staged.
- When the other side restarts or sleeps, `send`, `get` and `sync` wait up to a minute for it and go on by themselves.
- Interrupted transfers of `>= 4 MiB` resume from `.jalantol-*.part` files (kept for 7 days; stale temps older than 1 hour are swept automatically). Changed files of `>= 8 MiB` use FastCDC content-defined delta transfers.
- A sync replicates empty folders, but not file metadata. New files receive standard local permissions; replaced files keep theirs. Dot-prefixed entries, symlinks, Windows reparse points, special files and unsupported names are skipped.
- Use trusted folders without untrusted local writers or hard links to sensitive files. A writable share can consume the host's available disk space.

</details>

## Guides

Step-by-step walkthroughs with screenshots, written for newcomers (in Indonesian unless noted):

- [Cara install Jalantol di Windows](docs/blog/2026-12-24-1506-blog-cara-install-jalantol-di-windows.md): download, verify, share a folder, open it on a phone and set up Drive backups.
- [Cara install Jalantol di Mac](docs/blog/2026-12-25-0751-blog-cara-install-jalantol-di-mac.md): universal download for Apple silicon & Intel, `shasum`, Gatekeeper, `Jalantol.app`, Tailscale, desktop app, scheduled syncs and background shares.
- [Cara install Jalantol di DGX Spark](docs/blog/2026-12-24-2320-blog-cara-install-jalantol-di-dgx-spark.md): ARM64 download or source build with the desktop app, first share, always-on service and Drive backups.
- [Cara download file dari DGX Spark untuk pemula](docs/blog/2026-12-26-2145-blog-cara-download-file-dari-dgx-spark-untuk-pemula.md): beginner-friendly guide to pulling datasets and checkpoints via Browser, `jalantol get`, or `jalantol sync`.
- [Sync hasil training dari DGX Spark ke Windows](docs/blog/2026-12-24-1828-blog-sync-hasil-training-dgx-spark-ke-windows.md): pull checkpoints to a PC, FastCDC delta updates, hourly sync and pushing datasets back.
- [Sync dua arah Mac dan Windows](docs/blog/2026-12-25-1030-blog-sync-dua-arah-mac-dan-windows.md): `--two-way`, `--dry-run`, `--delete` & trash, resolving conflicts, `--max-change` and automatic syncs.
- [Backup Google Drive dan restore setelah laptop hilang](docs/blog/2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md): keys, encrypted backups, nightly schedules, test restores, snapshot compare, recovery kits and restoring on a new laptop.
- [Satu dashboard untuk banyak komputer: Paired Agents & hemat kuota Drive](docs/blog/2026-12-26-1710-blog-satu-dashboard-banyak-komputer-paired-agents-storage.md): coordinator + satellite architecture (Windows + Mac + DGX Spark), per-device permissions, mutual TLS, cross-device deduplication and storage treemap.
- [Share DGX Spark yang selalu hidup dengan systemd](docs/blog/2026-12-24-2335-blog-share-dgx-spark-selalu-hidup-dengan-systemd.md): fixed key, systemd user service surviving reboots & logouts, and scheduled Windows Task Scheduler sync.
- [Bagikan folder dalam dua klik](docs/blog/2026-12-25-0230-blog-bagikan-folder-dua-klik-aplikasi-desktop.md): the desktop app for people who avoid terminals, opening a share on a phone, the tray and auto-lock.
- [Selamat dari ransomware](docs/blog/2026-12-25-0230-blog-selamat-dari-ransomware-pulihkan-file-dari-google-drive.md): held uploads, finding the clean snapshot with `restore-drive --timeline`, restoring from the dashboard or terminal, proving with `--compare`, and hardening settings.
- [Setup and recovery guide](docs/drive/README.md) for Google Drive (in English).

Writing a post? Go through [the checklist](docs/blog/CHECKLIST.md) first: screenshots are not scanned for keys or addresses.

## Troubleshooting

Jalantol uses HTTP inside [Tailscale’s encrypted connections](https://tailscale.com/docs/reference/connection-types) and has no built-in TLS for folder shares. Keep Tailscale connected, bypass browser proxies for the share and never forward its port to the public internet. The [address range](https://tailscale.com/docs/concepts/tailscale-ip-addresses) alone cannot verify that a route uses Tailscale.

| Symptom | What to check |
| --- | --- |
| The URL starts with `127.0.0.1` | Restart with `--tailscale` (or tick **Reachable from my Tailscale devices** in the desktop app). Plain Wi-Fi addresses and IPv6 are unsupported. |
| Device name fails | Names require the Tailscale CLI. Use the host's verified Tailscale IPv4 address instead, or pass `--bind` on a host without the CLI. |
| `nothing is listening at …` | The host is reachable but nothing is shared on that port: start `jalantol serve` there or check the port (`jalantol doctor`). |
| `could not reach …` or phone cannot connect | Verify Tailscale is on and signed into the same account on both devices, run `tailscale ping studio-pc`, and allow TCP port `7433` on private/Tailscale networks in your firewall. |
| Slow transfers (`< 3 MB/s`) | Run `jalantol ping HOST` (or **Test link** in Desktop Sync) to check whether Tailscale is routing through a DERP relay instead of a direct peer connection. |
| Invalid key (exit code `3`) | Check the host's current key. Interactive shares generate a new key on restart; use `jalantol service install` or **Keep the same access key next time** for a persistent key, and `jalantol key save HOST` on clients. |
| Upload button is missing | Restart the share with `--write` (or `--drop-only`). Cancel stops the current upload and queue; Retry resends unfinished files to the original folder. |

Jalantol provides browser, desktop and terminal access. It does not mount a virtual drive in Finder or File Explorer.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

Integration tests run real client and server processes against temporary folders on a random loopback port. `node scripts/share-ui.cjs`, `node scripts/share-access-ui.cjs` and `node scripts/drive-ui.cjs <test binary>` drive the Web Share UI, Drive dashboard and desktop pages in headless Chromium (and `drive-ui.cjs` writes the screenshots in [docs/drive](docs/drive/README.md)). The animation and share screenshots on this page come from [`scripts/docs/readme-shots.cjs`](scripts/docs/README.md). `node scripts/render-icons.cjs` renders the app icons in `desktop/icons` from `icon.svg`. `tests/fuzz.rs` sends damaged requests to a running share for a few seconds, or longer with `JALANTOL_FUZZ_SECONDS`. `python3 scripts/check-lang.py` lists page texts without an Indonesian entry in `web/drive/lang.js` or `lang-drive.js`. Exceptions for `cargo audit` are in `.cargo/audit.toml`, each with its reason.

Releases are built by [`.github/workflows/release.yml`](.github/workflows/release.yml): push a `vX.Y.Z` tag matching `Cargo.toml` and it attaches all four platform archives to a draft release.

<p align="center"><sub>Jalantol means "toll road" in Indonesian: a fast, private lane between your own machines.</sub></p>
