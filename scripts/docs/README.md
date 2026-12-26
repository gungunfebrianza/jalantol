# Screenshot scripts

These scripts take the screenshots in [docs/blog](../../docs/blog). Each
one runs the real Jalantol code against demo data and draws terminal
output as a terminal window, so a post can be re-shot after the UI or the
CLI output changes. The Drive and Spark scripts are Windows scripts; the Mac
install and two-way sync scripts run on a Mac.

| Script | Post | What it runs |
|---|---|---|
| `windows-install-shots.cjs` | Installing Jalantol on Windows | The official Windows release ZIP in a throwaway folder (`Get-FileHash`, `Expand-Archive`, `--version`, `--help`, `serve`, `service install`/`status`), live GitHub release page, and the desktop pages (`setup`, `share`, `sync`) with a stubbed app |
| `spark-sync-shots.cjs` | Syncing DGX Spark training output to Windows | A release build serving demo training/dataset shares on `127.0.0.1`, `ls`, `sync --dry-run`, initial/incremental/delta `--replace`, `--max-change`, `--push`, error messages, and the desktop **Sync a folder** page |
| `drive-backup-shots.cjs` | Google Drive backup and restore after a lost laptop | Dashboard fixture, then the release CLI for keys, kits and `restore-kit` |
| `spark-share-shots.cjs` | Always-on DGX Spark share | A release build serving a demo share on `127.0.0.1:7533`, `sync --every`, the scheduled-sync script, `key save`, `--schedule`, `--schedule-status` (ok and unreachable log), and the desktop **Sync a folder** page |
| `mac-install-shots.cjs` | Installing Jalantol on a Mac | The macOS release archive in a throwaway home folder (`shasum`, `xattr`, PATH, `--help`), a demo share on `127.0.0.1:7533` with its browser page, and the desktop pages of a git tag with a stubbed app |
| `two-way-sync-shots.cjs` | Two-way sync between a Mac and Windows | The macOS release binary serving a demo share on `127.0.0.1:7533` with `--write`, then `sync --two-way` from a throwaway home: dry run, edits on both sides, a deleted file coming back, a conflict and both ways to resolve it, `--keep-local`, `--delete` with `jalantol trash`, `--max-change`, `--every`, and the desktop **Sync a folder** page with a stubbed app (0.8.5 or later) |
| `ransomware-shots.cjs` | Surviving ransomware | Dashboard fixture with a nightly schedule, a harmless simulated attack, the held upload, `restore-drive --timeline`/`--compare`/restore, plus (`--extra-only`) Desktop recovery kit restore, real CLI `sync --max-change 30` (exit 5), Desktop Sync Safety limit + `.jalantol-trash`, and real CLI `trash list`/`restore` |
| `multi-device-shots.cjs` | Desktop Share (2 clicks) & Multi-device Paired Agents + Storage | Real `share.html` (QR code, startup toggle, CLI service conflict notice), `setup.html` (paired agents), and `index.html` (`Devices`, `Storage` treemap + `Compare matching files`, `Analytics`) with a stubbed 3-device backend |
| `spark-download-shots.cjs` | Beginner guide to downloading files from DGX Spark | Real `jalantol serve` browser login & file download/ZIP UI, real `jalantol ls`/`get` CLI execution, and Desktop `sync.html` (`Copy from the share to here`) |

## The main README

The top of the main README has its own script, run on Linux with ffmpeg,
`PLAYWRIGHT_CORE` and `CHROMIUM_PATH` set; copy its output to
`docs/screenshots/`:

```sh
node scripts/docs/readme-shots.cjs target/release/jalantol <out dir>
```

## Requirements

- Node.js, Playwright Core and Chrome or Chromium:

  ```powershell
  npm install --prefix $env:TEMP\pw playwright-core
  $env:PLAYWRIGHT_CORE = "$env:TEMP\pw\node_modules\playwright-core"
  $env:CHROMIUM_PATH = "C:\Program Files\Google\Chrome\Application\chrome.exe"
  ```

- For the Drive posts: a debug build and the unit test binary, which holds
  the ignored `dashboard_fixture` test.

  ```powershell
  cargo build --locked
  cargo test --locked --no-run   # prints the path of the "src\main.rs" test binary
  ```

## Running

```powershell
node scripts/docs/windows-install-shots.cjs <Jalantol-X.Y.Z-windows-x64.zip> <out dir>
node scripts/docs/spark-sync-shots.cjs <release jalantol.exe> <out dir>
node scripts/docs/drive-backup-shots.cjs <test binary> <jalantol.exe> . <out dir>
node scripts/docs/ransomware-shots.cjs <test binary> target\debug\jalantol.exe <out dir>
node scripts/docs/ransomware-shots.cjs --extra-only target\debug\jalantol.exe <out dir>
node scripts/docs/multi-device-shots.cjs <share out dir> <multi-device out dir>
node scripts/docs/spark-download-shots.cjs target\debug\jalantol.exe <out dir>
node scripts/docs/spark-share-shots.cjs <release jalantol.exe> <out dir>
```

On a Mac, with the archive and its `.sha256` file side by side:

```sh
node scripts/docs/mac-install-shots.cjs Jalantol-0.8.5-macos-universal.tar.gz <out dir> v0.8.5
```

The two-way sync post, with the 0.8.5 archive or later:

```sh
node scripts/docs/two-way-sync-shots.cjs Jalantol-0.8.5-macos-universal.tar.gz <out dir>
```

It keys the client with `JALANTOL_TOKEN` instead of `key save` and schedules
nothing, so the Keychain and launchd are left alone.

The install script copies the archive into a throwaway `~/Downloads`, marks it as quarantined
the way Safari does, and removes the whole folder at the end; your own home
folder, `~/.zshrc` and Keychain are left alone. It refuses to draw a picture
that shows your user name, host name or a temp folder.

Each script writes PNG files and a JSON file with the raw output to the out
dir. Demo data lives in a new folder under `%TEMP%` that the script removes
at the end. Copy the pictures you want into `docs/blog/images/<post>/`.
Times, sizes and keys differ from run to run, so update any numbers the post
quotes.

## What they touch

- **The Drive scripts never reach Google.** The fixture serves a simulated
  Drive on a random loopback port. In `ransomware-shots.cjs` the debug CLI
  is pointed at it with `JALANTOL_TEST_GOOGLE` and keeps its data in a
  temporary folder through `JALANTOL_TEST_DATA` (both work only in debug
  builds), and `JALANTOL_VAULT_KEY` gives it a throwaway vault key.
  `drive-backup-shots.cjs` runs only offline release commands (`keygen`,
  `unpack`, `--help`). Your real Drive login, keyring and catalog are left
  alone.
- **`spark-share-shots.cjs` uses the real Windows services.** It saves a key
  in Credential Manager and creates a Task Scheduler task, both under the
  test name `127.0.0.1:7533`, and removes them at the end, also when a step
  fails. If the script is killed outright, clean up by hand: `jalantol
  schedules` names the task (`Jalantol\Sync 127.0.0.1-7533 to Dari-Spark
  (...)`), which you can delete in Task Scheduler, and

  ```powershell
  .\jalantol.exe key forget 127.0.0.1:7533
  ```

  removes the key.

- **Nothing private ends up in a picture.** Addresses are redrawn as
  `100.64.0.10`, folders as `D:\...` or `C:\Users\nama\...`, and
  `ransomware-shots.cjs` refuses to draw a terminal that still shows a real
  home or temp folder. Still look at every picture before committing it:
  see [the blog checklist](../../docs/blog/CHECKLIST.md).
