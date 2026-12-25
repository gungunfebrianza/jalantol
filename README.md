<h1 align="center"><img src="docs/banner.svg" alt="Jalantol" width="100%"></h1>

<p align="center">
  <strong>Your files, on every device you own. No cloud in the middle.</strong><br>
  Share a folder over Tailscale, open it in any browser, or sync it from the terminal.<br>
  One Rust executable for Windows, macOS and Linux, from laptops to a DGX Spark.
</p>

<p align="center">
  <a href="https://github.com/gungunfebrianza/jalantol/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/gungunfebrianza/jalantol?style=flat-square&color=0f705b&label=release"></a>
  <a href="https://github.com/gungunfebrianza/jalantol/actions/workflows/test.yml"><img alt="Tests" src="https://img.shields.io/github/actions/workflow/status/gungunfebrianza/jalantol/test.yml?branch=main&style=flat-square&label=tests"></a>
  <img alt="Windows, macOS, Linux and ARM64" src="https://img.shields.io/badge/runs%20on-Windows%20%C2%B7%20macOS%20%C2%B7%20Linux%20%C2%B7%20ARM64-297863?style=flat-square">
  <img alt="Written in Rust" src="https://img.shields.io/badge/made%20with-Rust-b7410e?style=flat-square&logo=rust&logoColor=white">
  <img alt="Tailscale only" src="https://img.shields.io/badge/network-Tailscale%20only-242424?style=flat-square&logo=tailscale&logoColor=white">
</p>

<p align="center">
  <a href="https://github.com/gungunfebrianza/jalantol/releases/latest"><img alt="Download for Windows" src="https://img.shields.io/badge/Download-Windows%20x64-0f705b?style=for-the-badge&logo=data:image/svg%2bxml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCI+PHBhdGggZmlsbD0id2hpdGUiIGQ9Ik0zIDNoOC41djguNUgzem05LjUgMEgyMXY4LjVoLTguNXpNMyAxMi41aDguNVYyMUgzem05LjUgMEgyMVYyMWgtOC41eiIvPjwvc3ZnPg=="></a>
  <a href="https://github.com/gungunfebrianza/jalantol/releases/latest"><img alt="Download for macOS" src="https://img.shields.io/badge/Download-macOS-0f705b?style=for-the-badge&logo=apple&logoColor=white"></a>
  <a href="https://github.com/gungunfebrianza/jalantol/releases/latest"><img alt="Download for Linux" src="https://img.shields.io/badge/Download-Linux%20x64-0f705b?style=for-the-badge&logo=linux&logoColor=white"></a>
  <a href="https://github.com/gungunfebrianza/jalantol/releases/latest"><img alt="Download for DGX Spark and ARM64" src="https://img.shields.io/badge/Download-DGX%20Spark%20%2F%20ARM64-0f705b?style=for-the-badge&logo=nvidia&logoColor=white"></a>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#why-jalantol">Why Jalantol</a> ·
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

Keep the footage on your Windows PC, grab a shot list from your Mac, and pull a training run onto a DGX Spark. Any machine can host. Only the host needs Jalantol for browser access. For command-line transfers and recurring sync, install Jalantol on the second machine too.

## Why Jalantol

<table>
<tr>
<td width="33%" valign="top">

**Nothing to install on the other side.** Phones, tablets and laptops open the share in a browser: browse, search, sort, download a whole selection as one ZIP, or, on a share started with `--write`, drop files in to upload.

</td>
<td width="33%" valign="top">

**Private by default.** Listens only on this computer or your Tailscale address, makes a fresh random key at every start, rejects unexpected Host headers and stays read-only until you add `--write`.

</td>
<td width="33%" valign="top">

**Every byte checked.** Each file is verified with SHA-256 and staged beside its destination, then moved into place. A failed file never replaces a good one.

</td>
</tr>
<tr>
<td valign="top">

**Fast on big and small files.** Up to 32 small files at once, folder hashes skip unchanged subtrees, changed files of 8 MiB or more send only their changed chunks, and interrupted downloads resume.

</td>
<td valign="top">

**Sync that respects your data.** One-way or two-way, once or every hour. Deletions propagate only when you ask (and go to a trash folder), conflicts keep both versions until you choose, and `--dry-run` shows the plan first.

</td>
<td valign="top">

**A desktop app when you want one.** Share a folder with two clicks, watch it from the tray, and back up to Google Drive with encryption, scheduling and verified recovery.

</td>
</tr>
</table>

### See it work

<p align="center">
  <img src="docs/screenshots/terminal-sync.svg" width="100%" alt="Recorded jalantol sync output: a first sync copies 8 files, a second sync after a new checkpoint reuses 309,682,931 of 314,572,800 bytes and transfers 4.9 MB, and an hourly sync prints when it runs next">
</p>

<p align="center"><em>Real Jalantol 0.8.1 output from a demo share. After training rewrites a 300 MB checkpoint, the second sync sends 4.9 MB.</em></p>

### How it works

<p align="center">
  <img src="docs/flow.svg" width="100%" alt="A Windows PC shares a folder: a Mac and a phone browse, download and upload in a browser, a DGX Spark syncs with it, and an encrypted backup can go to Google Drive">
</p>

The host serves one folder over plain HTTP inside Tailscale's encrypted WireGuard tunnels, behind an access key. Nothing is uploaded to a third party unless you turn on Drive backups.

### What's new in 0.8.5

- **Two-way sync you can steer:** `--delete` sends deletions to the other side's `.jalantol-trash` (30 days, then gone; `jalantol trash` lists and restores), `--keep-local` and `--keep-remote` settle conflicts for one file or folder, conflicts exit with their own code, and history follows the share whether you type its name or its address.
- **Shares that run on their own on every system:** `jalantol service install` now also sets up a launchd agent on macOS and a Task Scheduler task on Windows, with a fixed key in a private file. Plugged in, a share keeps the computer awake; on battery, only while it is in use.
- **One Mac download:** `Jalantol.app` in a universal archive for Apple silicon and Intel, with Touch ID for sensitive Drive actions.
- **Tidier syncs:** no Jalantol files left in a synced folder, readable summaries, and downloaded files with the usual permissions.

0.8.5 also brings what was built as 0.8.4, which was never published: checked transfers of many small files at once, `jalantol service install` for Linux, `key save` and `sync --schedule`, the ransomware guard and `--max-change`. The [changelog](CHANGELOG.md) lists both.

0.8.2 made recovery provable: Test restore, keys in the vault, recovery kits kept on Drive and restores without a kit.

See the [changelog](CHANGELOG.md) for every release.

## Quick start

### Share from Windows

Connect both devices to the same Tailscale network. [Get the Windows executable](#get-jalantol), open PowerShell in its folder, and pick an existing directory to share.

```powershell
.\jalantol.exe serve "D:\Studio" --tailscale
```

This starts a **read-only** share. Keep the terminal open and the PC awake. Press **Ctrl+C** to stop. For a local preview on the host, omit `--tailscale`.

### Open from a Mac

<p align="center">
  <img src="docs/screenshots/studio.png" width="80%" alt="A shared Studio folder in the browser, with two files ticked and a Download ZIP button">
</p>

Open the exact URL printed by the host in a browser and paste the access key from the same terminal. Click a folder to browse or a file to download. Tick several files or folders to download them as one ZIP. Search covers the current folder, or its subfolders too when you tick **Include subfolders in search**. Sort by name, size, or modification time. The folder is part of the address, so Back and refresh keep your place. The browser keeps the key for that tab until you close it or choose **Disconnect**.

To send files back, stop the host and restart it with `--write`. Use the new key, then drop files into the destination folder or choose **Upload files**.

```powershell
.\jalantol.exe serve "D:\Studio" --tailscale --write
```

<p align="center">
  <img src="docs/screenshots/connect.png" width="43%" alt="Connection screen asking for the access key printed on the host">
  &nbsp;
  <img src="docs/screenshots/upload.png" width="43%" alt="A photo uploading to Studio's Inbox with progress and a Cancel button">
</p>

<p align="center"><em>Local demo at a narrow browser width. On another device, use the host’s Tailscale URL.</em></p>

**Write access applies to the whole share.** Browser uploads and `send` refuse duplicate names, but anyone with the key and network access can replace files through sync. Share a dedicated inbox if you only want to receive files there.

### Share from the desktop app

Prefer not to use a terminal? From Jalantol 0.8.0, open `jalantol-desktop`, choose **Share a folder**, pick the folder and choose whether your Tailscale devices can reach it and whether they may upload. **Start sharing** shows the address and a fresh access key with **Copy** and **Open** buttons. **Stop sharing**, or **Quit and stop agent** in the tray, lets open transfers finish and makes the key useless. Closing the window keeps the share running: the tray shows it and can stop it after asking first. The computer stays awake while a folder is shared, also on battery; closing a laptop's lid can still put it to sleep. After 15 minutes without input (or the dashboard's own limit when Drive is set up) Jalantol locks: the share page hides the address and key until you unlock with this computer's sign-in, but **Stop sharing** still works. The key is also hidden again whenever the window loses focus. The app remembers the folder and options, never the key, unless you tick **Keep the same access key next time** (0.8.5): then the folder keeps its key in this computer's credential store, so devices that sync on a schedule keep working after the share restarts; untick it to retire that key. It refuses an entire drive and Jalantol's own data folder. On Windows, allow `jalantol.exe` through the firewall on private networks, or other devices cannot connect.

<p align="center">
  <img src="docs/screenshots/desktop-share.png" width="90%" alt="The desktop app sharing a folder on Tailscale, with its address, a hidden access key and a Stop sharing button">
</p>

## Google Drive

**Jalantol 0.8.2** makes recovery provable: test restores, keys in the vault, recovery kits kept on Drive and restores that need no kit; 0.8.0 added folder sharing from the desktop app. [Download the Windows x64 ZIP](https://github.com/gungunfebrianza/jalantol/releases/latest), extract the folder and start `jalantol-desktop.exe`. Keep `jalantol.exe` next to it. Read the [upgrade guide](docs/drive/README.md#upgrading-to-080) before replacing an existing installation: 0.8.0 upgrades the catalog in place. See the [changelog](CHANGELOG.md).

Open **Recovery → Test restore** to restore one small file end to end, or **Verify contents** to check a batch of downloads. The health panel shows the last batch result and current transfer limits. **Settings → Protection, storage and session limits** controls scheduled verification, retention and inactivity locking. Automatic repair and daily download checks are opt-in.

<table>
<tr>
<td width="50%" valign="top"><img src="docs/drive/health.png" alt="Recovery screen with backup health, verification results and recovery actions"><br><sub><b>Recovery:</b> what is verified, and when a restore was last proven</sub></td>
<td width="50%" valign="top"><img src="docs/drive/dashboard.png" alt="Upload queue with paused transfers and Google Drive storage"><br><sub><b>Transfers:</b> the upload queue, speed limit and daily budget</sub></td>
</tr>
<tr>
<td valign="top"><img src="docs/drive/setup.png" alt="Desktop setup screen for connecting Google Drive and choosing folders"><br><sub><b>Setup:</b> connect Drive and choose two folders</sub></td>
<td valign="top"><img src="docs/drive/storage.png" alt="Storage manager with usage by file type and the largest files"><br><sub><b>Storage:</b> usage by type, duplicates and checkpoints</sub></td>
</tr>
</table>

<p align="center"><em>Screens from the local Drive simulator with made-up data.</em></p>

Read the [upgrade, retention and device security guide](docs/drive/README.md#upgrading-to-080) before switching agents. Export a recovery kit, keep your keys separate and test a small restore first.

Keep both executables together. Open **jalantol-desktop**, choose your Google Desktop OAuth JSON or reuse a saved sign-in, then choose separate backup and restore folders. The desktop app opens the dashboard, shows progress in the tray and can launch at sign-in.

[Setup and recovery guide](docs/drive/README.md)

**Storage** maps your latest backed-up paths by folder, device or type. Compare duplicates, review older files and protect recent model checkpoints. Optional content reuse lets multiple paths share a verified Drive object. Keep your recovery catalog and keys. Archiving a local copy requires confirmation and a full download check.

Use **Backups** to compare two snapshots or restore a folder to a paired device. **Recovery** checks Drive copies and exports an encrypted catalog. On DGX Spark, you can delay transfers while the GPU is busy and trigger a scheduled backup when training ends.

Start with a small test folder. You need a Google Desktop OAuth client and must sign in on each source device. Read the [setup and recovery guide](docs/drive/README.md) before enabling encryption or scheduling unattended uploads.

```powershell
.\jalantol.exe drive login "$HOME\Downloads\client_secret.json"
.\jalantol.exe drive run "D:\Studio" --device windows --restore-dir "D:\Restores"
```

The dashboard defaults to localhost on port 7440. Run `jalantol drive --help` for the available commands. The existing `serve` and `sync` commands work independently of Google.

The agent protects its own catalog:

- **Integrity checks.** It checks the catalog's structure at startup and, once a day, its encrypted pages and every snapshot's file list against the digest recorded when the snapshot was sealed. Archive, cleanup and retention refuse to run until the latest check has passed. Recovery kits carry these digests too, and a restore from a kit refuses a file list that does not match.
- **Catalog backups.** After each new complete snapshot, it keeps up to three verified, encrypted copies (`catalog.bak-0.jtdb` to `catalog.bak-2.jtdb`) in the agent's data folder. It makes at most one copy an hour.
- **Recovery code.** When the local vault key is first created, the agent prints it as a recovery code, and the desktop app shows it after the first Google connection. Store that code offline. `jalantol drive unlock --show-recovery-code` shows it again after a local sign-in check.
- **Keys without environment variables.** `jalantol drive keys set backup` and `set recovery` seal the keys with the same vault, so scheduled and sign-in launches can encrypt and export kits. Keep a copy in your password manager.
- **Recovery without a kit.** `jalantol drive restore-drive --device NAME DIR` restores and verifies the newest copy of every file a device uploaded, straight from Drive. Add `--before DATE` for the files as they were before then, `--list` to look first, `--resume` to continue. `--timeline` lists the backup runs with the `--before` value for each, and `--compare FOLDER` says which files in a folder differ from the backup without writing anything (`--quick` compares names and sizes only).
- **Ransomware guard.** An upload is held when half or more of a folder changed or was renamed at once, or within a day; when changed files no longer look like their type or now look encrypted; or when the same ransom-note-like file appears in several folders. The last snapshot stays the newest, a desktop notification pops up, and the dashboard says why until you choose **Upload anyway** (or `jalantol drive holds --device NAME --allow DEST` over SSH). Each upload folder can be watched **Normal**, **Strict** or **Off**. Backup copies trashed or deleted outside Jalantol are reported in Alerts, Recovery and a notification. `jalantol drive status --device NAME --check` exits with code 6 when anything needs attention, for cron or a monitor.
- **Kits on Drive.** With **Keep a recovery kit on Drive** on, each device keeps its newest two kits in `Jalantol/Recovery kits`, encrypted with the recovery key. `jalantol drive fetch-kit` gets one on a new computer.
- **Upgrades.** Older catalogs are upgraded in place in one transaction. A catalog from a newer release is refused.
- **Upload faults.** Temporary Drive errors back off for up to 30 minutes. One that keeps failing for a day, over 24 attempts, while other uploads still verify goes to review with its last error. If Drive holds a copy with the wrong checksum, the agent discards that copy and uploads the file again, up to three times.
- **Resumable encryption.** Encrypted blocks use a nonce derived from the block's content, its Drive file and its position, so an interrupted upload resumes without downloading what Drive already holds. Two blocks look identical only when they are the same bytes at the same position of the same Drive file.
- **Restore checks.** Once a month, with monthly checks enabled, the agent restores one small file end to end. The health panel shows when that last worked.

## Baper backup health

With [matching companion builds](docs/drive/README.md#connect-from-baper), open **Project → Backup & Sync → Backup & Sync Center → Protection settings** in Baper. Save the recovery key separately, choose **Set up Google Drive** and then **Enable Drive backup**. Baper can start Jalantol on an available loopback port, reuse a saved sign-in and pair a single project after OS approval. Tailscale-only listeners do not expose this API.

**Pause uploads** keeps the watch. **Stop cloud backups** removes it and keeps recovery available. **Disconnect monitoring** only revokes Baper's grant. Stop first if you want both.

For manual setup or older agents, choose a dedicated local folder in Baper under **Protection settings → Jalantol source folder**. Run the Drive agent with that same folder as its source. In the dashboard, select the project's `Baper-…` subfolder and choose **Watch for changes**. Keep the agent running under the same OS account as Baper.

After transfers, and as a ten-minute heartbeat when nothing changed, the agent publishes a local completion report for the newest watched snapshot under `.jalantol/Drive/<device>/baper` in the user's local data directory. Baper matches the uploaded manifest and every encrypted block against this report. Incomplete or invalidated jobs withhold confirmation. Temporary upload errors keep retrying with backoff. Held jobs and integrity failures are left for review.

The report records upload completion. Choose **Load Drive snapshots** and **Test cloud recovery** to check retrieval. On a replacement computer, restore the whole folder in Jalantol and use **Recover from another copy** in Baper. See the [Baper recovery guide](https://github.com/gungunfebrianza/baper/blob/main/docs/backup-recovery.md).

## Get Jalantol

Download the archive for your machine from the [latest release](https://github.com/gungunfebrianza/jalantol/releases/latest), check it against its `.sha256` file and extract it. Each archive has `START-HERE.txt` and the Drive guide.

| Machine | Release archive | Desktop app and tray |
| --- | --- | --- |
| Windows PC | `Jalantol-VERSION-windows-x64.zip` | Yes |
| Mac, Apple silicon or Intel | `Jalantol-VERSION-macos-universal.tar.gz` from 0.8.5; 0.8.1 and 0.8.2, `Jalantol-VERSION-macos-arm64.tar.gz` (Apple silicon only) | Yes (`Jalantol.app` from 0.8.5) |
| Ubuntu desktop | `Jalantol-VERSION-linux-x64.tar.gz` | Yes |
| DGX Spark / Ubuntu ARM64 | `Jalantol-VERSION-linux-arm64.tar.gz` | Desktop app from 0.8.5; the CLI also runs headless |

```sh
tar -xzf Jalantol-VERSION-linux-arm64.tar.gz
sudo install Jalantol-VERSION-linux-arm64/jalantol /usr/local/bin/jalantol
```

On a Mac, after the checksum matched, run `xattr -dr com.apple.quarantine` on the extracted folder if macOS refuses to open an unsigned build; from 0.8.5 the folder holds `Jalantol.app` and a `jalantol` link to the agent inside it. Upgrading an older folder, delete its `jalantol-desktop` and open `Jalantol.app` once. The [Mac guide](docs/blog/2026-12-25-0751-blog-cara-install-jalantol-di-mac.md) goes step by step.

The examples below assume `jalantol` is on your `PATH`. Otherwise, use `./jalantol` from the extracted folder. Releases up to 0.8.0 shipped only the Windows ZIP; for those, take the build artifact of a successful [GitHub Actions](https://github.com/gungunfebrianza/jalantol/actions/workflows/test.yml) run instead (sign in to GitHub, then `chmod +x` the extracted files).

<details>
<summary><strong>Build from source</strong></summary>

Install stable Rust, native C build tools, make and Perl. The Drive build compiles SQLCipher and OpenSSL. On Windows, use MSVC and [Strawberry Perl](https://strawberryperl.com/releases.html) earlier on PATH than Git’s Perl. Run the following commands from the repository root.

```sh
# CLI and browser server, including headless Linux
cargo install --path . --locked

# Desktop build with the optional tray menu
cargo build --release --locked --features tray
```

The desktop build lands in `target/release/`. On Ubuntu Desktop, install `libgtk-3-dev` and `libayatana-appindicator3-dev` and use a desktop with an indicator area. The browser assets are embedded in the binary. Rebuild after editing `web/`. Use `--no-default-features` for the smaller sharing-only build without Drive.

</details>

<details>
<summary><strong>Host from macOS or Linux</strong></summary>

```sh
jalantol serve ~/Studio --tailscale
```

On a desktop build, add `--tray` to open the folder or browser, pause new requests, resume, or quit from the tray menu. Active transfers can finish while paused. Keep the terminal open.

</details>

## File transfers

Use `jalantol devices` to see your Tailscale peers. The **online** label describes the peer's Tailscale status. The host must also be running `jalantol serve`.

In these shell examples, replace `studio-pc` with the verified host name or Tailscale IPv4 address. Add a port if you changed the default of `7433`. Use forward slashes for remote paths.

```sh
jalantol devices
PC=studio-pc

jalantol ls "$PC"
jalantol get "$PC" "Shot list.csv" ./shots.csv
jalantol send "$PC" ./preview.jpg "Inbox/preview.jpg"
```

The CLI prompts for the host key without showing what you type (from 0.8.1; earlier releases echo it). For repeated transfers, you can supply the key through the environment.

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

The server also reads `JALANTOL_TOKEN`. Leave it unset on the host to generate a fresh random key at startup. A custom key must contain 32–128 ASCII letters or digits. Use a random value and keep it private.

</details>

<details>
<summary><strong>Store a share's key on this computer</strong></summary>

From 0.8.5, `jalantol key save HOST` asks for the key (hidden), checks it against the share and stores it in Windows Credential Manager, the macOS Keychain or the Secret Service keyring. `ls`, `get`, `send` and `sync` then use it whenever `JALANTOL_TOKEN` is not set. `jalantol key status HOST` shows its fingerprint and where it is stored, `jalantol key list` shows every stored key, and `jalantol key forget HOST` removes one. From 0.8.5, a Linux machine without a keyring (a DGX Spark, a server) keeps the key in `~/.config/jalantol/keys/`, readable by your account only.

```sh
jalantol key save "$PC"
jalantol sync "$PC" ~/datasets
```

</details>

<details>
<summary><strong>Keep one key across restarts (a share that runs as a service)</strong></summary>

A share makes a new key every time it starts, so a client syncing with `--every` stops with `401 Unauthorized` (exit code 3) after the host restarts. `jalantol service install` runs a share on its own with a fixed key:

| System | What it sets up | Runs |
| --- | --- | --- |
| Linux (0.8.5) | A systemd user service | From boot, also after you log out; restarts after errors and stops cleanly on `systemctl stop` |
| macOS (0.8.5) | A launchd agent, `org.jalantol.share-NAME` | While you are logged in; restarts after errors |
| Windows (0.8.5) | A Task Scheduler task, `Jalantol\Share NAME` | While you are signed in; started again within 5 minutes if it stopped |

Each waits for Tailscale when it starts. On macOS, Windows and Linux (with systemd) a share keeps the computer awake while it is plugged in, so other devices can always reach it, and on battery only while someone uses the share and for 5 minutes after (0.8.5). Closing the lid of a laptop still puts it to sleep.

```sh
jalantol service install ~/hasil-training        # prints the access key once
jalantol service status                          # running? folder, key fingerprint
jalantol service status --show-key               # the key itself
jalantol service install ~/hasil-training --new-key   # replace the key
jalantol service install ~/datasets --name datasets --port 7434 --write
jalantol service install ~/datasets --bind 127.0.0.1   # 0.8.5: loopback only, e.g. behind SSH
jalantol service uninstall
```

On Linux the key lives in `~/.config/jalantol/NAME.env`, readable by you only. On macOS and Windows it lives in `services/NAME.key` in Jalantol's data folder (`~/Library/Application Support/jalantol`, `%LOCALAPPDATA%\.jalantol`), never in the agent or the task, which run `jalantol serve … --key-file` with that file; the share's output goes to `logs/share-NAME.log` beside it. A share started with `JALANTOL_TOKEN` or `--key-file` prints only the key's fingerprint, so no log holds the key. The service runs the `jalantol` you ran `service install` with: install it to `/usr/local/bin` first, so deleting a download does not break the share (0.8.5 warns otherwise). From 0.8.5 the unit also refuses privilege gain (`NoNewPrivileges` and related settings); options that need user namespaces are left out, because Ubuntu 24.04 restricts those for user services.

<details>
<summary>The same by hand, or with 0.8.2 and earlier</summary>

```sh
mkdir -p ~/.config/jalantol
printf 'JALANTOL_TOKEN=%s\n' "$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')" > ~/.config/jalantol/share.env
chmod 600 ~/.config/jalantol/share.env
mkdir -p ~/.config/systemd/user
cat > ~/.config/systemd/user/jalantol-share.service <<'UNIT'
[Unit]
Description=Jalantol share
After=network-online.target

[Service]
EnvironmentFile=%h/.config/jalantol/share.env
ExecStart=/usr/local/bin/jalantol serve %h/hasil-training --tailscale
# Tailscale may still be connecting at boot: try again until it is.
Restart=on-failure
RestartSec=10
# Before 0.8.5, stop like Ctrl+C so open transfers finish first.
KillSignal=SIGINT

[Install]
WantedBy=default.target
UNIT
systemctl --user enable --now jalantol-share
loginctl enable-linger "$USER"   # keep it running while you are logged out
grep JALANTOL_TOKEN ~/.config/jalantol/share.env
```

</details>

Anyone with that key can read the share until you replace it. The desktop app's **Keep the same access key next time** does the same for a share started there.

</details>

## Folder sync

Sync covers the **entire shared folder**. To copy only datasets to a DGX Spark, host `D:\Studio\Datasets` as its own share. On the DGX, set `PC` to the host as above and preview the transfer.

```sh
jalantol sync "$PC" ~/datasets --dry-run
jalantol sync "$PC" ~/datasets
```

The desktop app (0.8.5) runs the same syncs from its **Sync a folder** page, with **Keep mine** and **Keep theirs** for conflicts and an hourly schedule.

By default, Jalantol adds missing files, skips differing copies, and keeps extra files at the destination. **Deletions never propagate**, except in a two-way sync with `--delete` (below).

| Goal | Command |
| --- | --- |
| Preview updates, including replacements | `jalantol sync "$PC" ~/datasets --replace --dry-run` |
| Refresh from the PC every hour | `jalantol sync "$PC" ~/datasets --replace --every 3600` |
| Send results to a writable share on port 7434 | `jalantol sync "$PC:7434" ~/results --push` |
| Preview changes in both directions | `jalantol sync "$PC" ~/Studio --two-way --dry-run` |
| Exchange edits every five minutes | `jalantol sync "$PC" ~/Studio --two-way --every 300` |
| Sync every hour on its own, hidden and logged | `jalantol sync PC D:\Datasets --replace --schedule 1h` |

`--replace` overwrites differing destination files even if they are newer. With `--every`, each run starts with a timestamp and ends with the time of the next one. A large sync reports progress every few seconds, and every sync ends with how much it transferred, how long it took and the speed. A download that continues from a `.part` file says `RESUME`. `--push` and `--two-way` require write access for actual transfers. Use the key for the specific share you connect to. A timer waits after each scan; after a failed run it tries again after 30 seconds and waits twice as long each time, up to 15 minutes or the interval if that is longer. A refused key stops it. Only one sync can use a folder at a time: a second one exits with an error.

For runs nobody watches, `--quiet` prints one summary per run instead of a line per file, `--log FILE` appends everything to a file (trimmed past 1 MiB) with a timestamp and a `Finished:` line per run, and `--max-time 12h` stops a run that takes too long: from 0.8.5 the file in progress finishes and the sync state is saved first, and the next run continues. Exit codes: `0` done, `1` failed, `2` host unreachable (asleep, rebooting, Tailscale down), `3` access key refused, `4` stopped by `--max-time`, `5` stopped by `--max-change`, `6` needs attention (`drive status --check`), `7` conflicts to resolve in a two-way sync (0.8.5; `1` before). `--max-change 30` makes a run with `--replace`, `--push` or `--two-way` stop before writing anything if it would overwrite more than 30% of the files on one side: a source hit by ransomware changes them all at once, and the sync would carry the damage to a healthy copy.

`--schedule 1h` (or `30m`, `1d`) runs this sync on its own, one run at a time, with `--quiet --log --max-time 12h`. Store the key first with `jalantol key save HOST`. `--schedule-status` shows the next run and the last result with its cause, read from the log; `--unschedule` removes the job and its log. `jalantol schedules` lists every scheduled sync on this computer. On Linux, `--schedule` also copies the key to `~/.config/jalantol/keys/`, because a desktop keyring is locked while you are logged out.

| System | What `--schedule` sets up | Log |
| --- | --- | --- |
| Windows 10 1809 or later | A hidden Task Scheduler task under **Jalantol**, while you are signed in; runs missed while the PC slept start when it wakes. Its **Last Run Result** is always `0`: use `--schedule-status` | `%LOCALAPPDATA%\.jalantol\logs` |
| Linux | A systemd user timer, `jalantol-sync-….timer`; it starts again after a reboot, and runs while you are logged out when linger is on | `~/.local/share/jalantol/logs` |
| macOS | A launchd agent in `~/Library/LaunchAgents`, while you are logged in | `~/Library/Application Support/jalantol/logs` |

The job's name ends with a short code from the whole folder path, so `D:\A\Data` and `E:\B\Data` get separate jobs and logs. In Windows PowerShell 5.1, read the log with `Get-Content -Encoding utf8 LOG`, so file names with accents show correctly.

### When both machines edit a file

Two-way sync remembers the last version the two folders agreed on. Run it from the same client each time. Keep a backup before the first run.

| What changed | What happens |
| --- | --- |
| One side edited a file | The edit replaces the unchanged copy. |
| A file exists on only one side | It gets copied to the other side. |
| One side deleted a file the other did not change | It comes back, and the line says `(deleted here; deletions are not synced without --delete)`. With `--delete` (0.8.5), the other side's copy moves to that side's `.jalantol-trash/DATE/` folder instead. A rename is a deletion plus a new file. |
| One side deleted a file the other side edited | The edit wins: the edited file comes back. |
| Both sides edited a file differently, or the initial copies disagree | Jalantol reports a conflict and leaves both versions in place. Other files still sync. |

A conflict makes the run fail with exit code `7`, and the timer retries later. Names that differ only by case or Unicode normalization (`Photo.jpg` and `photo.jpg`) are reported as conflicts before anything is copied. Resolve a conflict by keeping both versions under different names, by making both copies identical, or (0.8.5) by choosing one: `--keep-local PATH` takes this computer's version and `--keep-remote PATH` the share's, for that file or every conflict in that folder (`.` for all of them). Two-way sync cannot be combined with `--push` or `--replace`.

```sh
jalantol sync "$PC" ~/Studio --two-way --delete --dry-run          # what would be deleted, and where to
jalantol sync "$PC" ~/Studio --two-way --keep-local notes/plan.md  # my version of one file
jalantol sync "$PC" ~/Studio --two-way --keep-remote Laporan       # the share's, for a folder
```

Its name starts with a dot, so it is never listed or synced, and Finder hides it (⌘⇧. shows it). Days older than 30 empty on their own: on the share during its hourly sweep, on this computer after a `--delete` run. `jalantol trash` looks after it on the computer that has it:

```sh
jalantol trash list ~/Studio                        # newest day first
jalantol trash restore ~/Studio notes/plan.md       # put it back; the next sync sends it
jalantol trash empty ~/Studio [--older-than 7]      # for good
```

<details>
<summary><strong>Sync history, performance and file limits</strong></summary>

- The client keeps the agreed SHA-256 hashes in Jalantol's data folder (`~/.local/share/jalantol/sync`, `~/Library/Application Support/jalantol/sync`, `%LOCALAPPDATA%\.jalantol\sync`), not in the synced folder, so a cloud drive or backup of that folder does not copy it. History follows the share itself: from 0.8.5, reaching the same share by its name or its address keeps one history, while sharing another folder or moving the local one starts a new comparison. Versions before 0.8.5 kept `.jalantol-<pair>.json` in the folder; a newer version moves it on its first run. Dry runs leave history untouched.
- Both sides remember file hashes by size, modification time and file identity, so unchanged files are not read again: the client beside its sync history, the host in its user cache folder. Folder hashes let a sync skip unchanged subtrees, so an unchanged share costs a single request.
- Up to four files transfer at once, or 32 when downloading files under 256 KiB. Every transfer is verified with SHA-256 and staged beside the destination. A failed file is reported and the others continue; the run then exits with an error and retries it next time.
- Interrupted transfers of files from 4 MiB resume from `.jalantol-*.part` files. When a file of 8 MiB or more changes, only the changed content-defined chunks travel. Older hosts fall back to whole-file transfers.
- Files that are locked, vanish or keep changing during a scan are listed as unreadable and skipped. Abandoned temporary files older than an hour are removed when the host starts and hourly after that. Partial uploads (`.part` files) are kept for a week so an interrupted transfer can resume, and on Windows a file another program still has open is never removed.
- Empty folders and file metadata are not replicated. A new file gets this computer's usual permissions, and a replaced one keeps its own (0.8.5; before, received files were readable by you only). Avoid concurrent jobs or active writes to the same dataset.
- Jalantol skips dot-prefixed entries, symlinks, Windows reparse points, special files and unsupported names. Use portable UTF-8 names and avoid differences only in case or Unicode normalization. The Windows hidden attribute alone does not exclude a file.
- Use trusted folders without untrusted local writers or hard links to sensitive files. A writable share can consume the host's available disk space.

</details>

## Guides

Step-by-step walkthroughs with screenshots, written for newcomers (in Indonesian):

- [Cara install Jalantol di Windows](docs/blog/2026-12-24-1506-blog-cara-install-jalantol-di-windows.md): download, verify, share a folder, open it on a phone and set up Drive backups.
- [Cara install Jalantol di Mac](docs/blog/2026-12-25-0751-blog-cara-install-jalantol-di-mac.md): the universal download for Apple silicon and Intel, `shasum`, Gatekeeper and the quarantine flag, `Jalantol.app` and a home in `~/Applications` on the PATH, a first share, Tailscale on a Mac, the desktop app, scheduled syncs and a share that runs on its own.
- [Cara install Jalantol di DGX Spark](docs/blog/2026-12-24-2320-blog-cara-install-jalantol-di-dgx-spark.md): the ARM64 download or a source build with the desktop app, a first share, an always-on service and Drive backups.
- [Sync hasil training dari DGX Spark ke Windows](docs/blog/2026-12-24-1828-blog-sync-hasil-training-dgx-spark-ke-windows.md): install on a Spark, pull checkpoints to a PC, delta updates, hourly sync and sending datasets back.
- [Sync dua arah Mac dan Windows](docs/blog/2026-12-25-1030-blog-sync-dua-arah-mac-dan-windows.md): `--two-way` from a MacBook to a PC share, reading `--dry-run`, why deleted files come back and `--delete` with its trash, resolving conflicts by keeping both versions, `--keep-local` or the desktop app, `--max-change` and automatic syncs.
- [Backup Google Drive dan restore setelah laptop hilang](docs/blog/2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md): keys, encrypted backups, nightly schedules, test restores, snapshot compare, recovery kits and restoring on a new laptop.
- [Share DGX Spark yang selalu hidup dengan systemd](docs/blog/2026-12-24-2335-blog-share-dgx-spark-selalu-hidup-dengan-systemd.md): a fixed key, a systemd user service that survives reboots and logouts, and an hourly sync from Windows Task Scheduler with the key encrypted by DPAPI.
- [Bagikan folder dalam dua klik](docs/blog/2026-12-25-0230-blog-bagikan-folder-dua-klik-aplikasi-desktop.md): the desktop app for people who avoid terminals, opening a share on a phone, the tray and the lock.
- [Selamat dari ransomware](docs/blog/2026-12-25-0230-blog-selamat-dari-ransomware-pulihkan-file-dari-google-drive.md): the held upload and what it means, find the attack with `restore-drive --timeline`, restore the last clean snapshot from the dashboard or the terminal, prove it with `--compare`, and the settings that keep the next attack harmless.
- [Setup and recovery guide](docs/drive/README.md) for Google Drive (in English).

Writing a post? Go through [the checklist](docs/blog/CHECKLIST.md) first: screenshots are not scanned for keys or addresses.

## Troubleshooting

Jalantol uses HTTP inside [Tailscale’s encrypted connections](https://tailscale.com/docs/reference/connection-types). It has no built-in TLS. Keep Tailscale connected, bypass browser proxies for the share and never forward its port to the public internet. The [address range](https://tailscale.com/docs/concepts/tailscale-ip-addresses) alone cannot verify that a route uses Tailscale.

| Symptom | What to check |
| --- | --- |
| The URL starts with `127.0.0.1` | Restart with `--tailscale` for remote access. Plain Wi-Fi addresses and IPv6 are unsupported. |
| Device name fails | Names require the Tailscale CLI. Use the host's verified Tailscale IPv4 address instead. A host without the CLI can use `--bind` followed by its Tailscale IPv4 address. |
| `nothing is listening at …` | The host is reachable but nothing is shared on that port: start `jalantol serve` there or fix the port. |
| `could not reach …` or the browser cannot connect | Check that the host is awake and sharing. Run `tailscale ping studio-pc` with the actual name and check the tailnet policy and firewall for TCP port 7433 or your chosen port. |
| Invalid key (exit code 3) | Check the current terminal on the host. Restarting normally generates a new key; [keep one key across restarts](#file-transfers) for a long-running share, and store it on the client with `jalantol key save HOST`. |
| Upload button is missing | Restart the share with `--write`. Cancel stops the current upload and queue. Retry resends unfinished files to the original folder. |

Jalantol provides browser and terminal access. It does not mount a drive in Finder or File Explorer.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

Integration tests run real client and server processes against temporary folders on a random loopback port. `node scripts/drive-ui.cjs <test binary>` drives the Drive dashboard and desktop pages in a headless browser and writes the screenshots used in [docs/drive](docs/drive/README.md). The animation and share screenshots on this page come from [`scripts/docs/readme-shots.cjs`](scripts/docs/README.md). `node scripts/render-icons.cjs` renders the app icons in `desktop/icons` from `icon.svg`, with the same Playwright Core and Chromium.

Releases are built by [`.github/workflows/release.yml`](.github/workflows/release.yml): push a `vX.Y.Z` tag that matches `Cargo.toml` and it attaches the four platform archives to a draft release.

<p align="center"><sub>Jalantol means "toll road" in Indonesian: a fast, private lane between your own machines.</sub></p>
