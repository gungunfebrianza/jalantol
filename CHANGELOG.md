# Changelog

Release notes for each tagged version. Older releases are described on the
[GitHub releases page](https://github.com/gungunfebrianza/jalantol/releases).

## Unreleased

### Test restore from the dashboard

- **Recovery** has a **Test restore** button. It restores one small verified
  file end to end (download, decrypt, checksum, write to the restore folder)
  and records the result under **Backup health**, replacing "Never proven".
  Before, only the optional monthly check could record a proven restore.
  Paired devices need restore permission to run it.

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
