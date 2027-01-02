# Jalantol Drive · Setup and recovery

Jalantol uploads a selected tree to **My Drive / Jalantol / device / destination**. The Rust agent owns the transfer. You can close the browser after queuing a job. Keep the agent running and its machine awake. Startup integration and temporary sleep prevention are opt-in. The agent leaves Tailscale and firewall configuration alone.

[Dashboard screenshot](dashboard.png) · [Narrow layout](schedules.png) · [Original offline prototype](index.html)

This is an early implementation. The automated integration tests use a loopback Drive simulator. Test a small folder against your account and restore it before trusting the application with your only copy.

## Upgrading to 0.8.0

1. Do everything in [Upgrading to 0.7.0](#upgrading-to-070) first: export a recovery kit, stop the previous agent and copy its full local state directory.
2. The first start upgrades the catalog in place and runs a full catalog check before any archive, cleanup, retention or storage change. Both can take time on a large catalog. Destructive work is refused until the check passes.
3. Going back to an older release after 0.8.0 has opened the catalog is not supported. Restore the copy from step 1 instead.
4. Resumable `.part` files are now kept for a week, so a paused upload can still resume after a weekend.

## Upgrading to 0.7.0

1. Finish or pause transfers and export a recovery kit with your existing version. Keep the original vault, backup and recovery keys. Stop the previous agent for this device. Take a separate copy of the stopped agent's full local state directory before opening its catalog with the new version.
2. Keep both executables together. Use the same source, device name, restore folder, Google account and encryption settings. Upgrade paired agents together. First launch indexes snapshot membership, which can take time on a large catalog.
3. Open **Recovery**. Test a small upload and restore. **Check Drive copies** checks metadata. **Verify contents** downloads one batch, decrypts when applicable and verifies file and transfer checksums. Each batch advances a saved cursor across distinct objects. The panel distinguishes verified versions in the catalog from objects actually downloaded in the last batch.
4. Use **Repair damaged versions** on the coordinator to inspect up to 32 flagged versions per pass. Verified replacement content can come from a compatible backup on a participating agent or from an unchanged local file. The latter queues a fresh upload. Jalantol keeps the original version ID and snapshot membership. Changed or unavailable sources stay flagged. Export a fresh recovery kit after repairs because existing kits refer to the original Drive IDs.

![Backup health in a simulated account](health.png)

### What runs automatically

- A watch groups filesystem events by affected schedule. Ordinary file changes can reuse unchanged members of a complete snapshot. Moves, missing paths, event overflow, Baper watches and model shards can require a full walk. Periodic walks catch missed events. Deduplication queries up to four peers at once and caches metadata within a plan. Transfer workers verify the remote object again before accepting a reference.
- Adaptive transfers reduce worker admission, request sizes and pacing after slow disk reads, partial acknowledgments, network delays or memory pressure. Successful transfers gradually restore capacity up to configured limits. See **Overview** for current limits.
- Under **Settings → Protection, storage and session limits**, daily full checks default to zero. Enable them by setting a batch size. The manual button checks at least one object. Automatic repair is a separate switch. These operations can download large models in full. Enable content reuse or automatic repair on participating devices to share compatible recovery references.
- Active agents check for abandoned working files every 15 minutes. The default age is 24 hours. Resumable jobs and active previews are protected. Startup can immediately clear abandoned plans and orphan frames. Temporary upload and scan space defaults to 2 GiB, the metadata cache budget to 256 MiB, the catalog growth limit to 8 GiB and the log budget to 100 MiB. These are working budgets. SQLCipher journals, filesystem overhead and existing data may temporarily exceed them. Raising a limit can unblock a held job. Drive capacity warnings appear at 80%, 90% and 95%.

### Two separate cleanup reviews

**Storage → Review history** previews permanent removal of selected local records. By default, the newest snapshots in 30 daily, 12 weekly and 12 monthly UTC buckets are retained per source and destination. The newest three verified versions per path and destination are protected. Snapshots still awaiting verification are excluded from recovery and kit manifests. A preview lists at most 250 snapshots and 250 versions. Review the list before approving. Snapshot retention is independent of checkpoint retention for local archiving.

**Storage → Review Drive Trash** only offers unreferenced objects created and tagged by this catalog, at least 24 hours after history pruning. The agent checks up to 100 candidates per pass. Older untagged content, recovery kit references, objects a paired device asked for in the last 180 days, live references and changed metadata are protected. The review expires in five minutes and can be used once. The agent rechecks references before moving each eligible object to Drive Trash. It never empties Trash. A failed request can leave part of a batch completed. Review again before retrying. Keep a separate tested backup.

On a device without a dashboard, stop the agent and run `jalantol drive retention --device NAME` to preview the same history review. `--apply` prunes, and `--trash` adds the Drive Trash review. It follows the same rules and the saved settings, and stops when those cannot be read. It does not ask for local OS authorization: anyone who can run commands as you on that device can use it.

### Device and session security

The browser session has an eight-hour maximum. Desktop and browser dashboards lock after 15 minutes of inactivity by default. Background refresh does not reset the timer. Desktop unlock, kit export, credential reconnection, permission changes, manual repairs, archiving, cleanup, **Upload anyway** and turning a ransomware guard off require local OS authorization. Increasing the idle limit or enabling automatic repair or content reuse also requests authorization. Use Windows Hello on Windows (or your account password where Hello is not set up; an account without a password needs a password or PIN first), Touch ID or your account password on macOS (an administrator's password only where neither can be asked, such as without a login session) or an active polkit session on Linux. If authorization is unavailable, the action fails closed, except for releasing a held upload on a server (see the ransomware guard).

On a Linux coordinator install the included policy once with `sudo install -m 0644 org.jalantol.policy /usr/share/polkit-1/actions/org.jalantol.policy`. The repository copy is in `desktop/`. A headless satellite can use the coordinator for approval.

Under **Devices → Permissions**, choose browse, upload, restore and administration independently. Upload previews also require browse access. Kit export requires restore and administration. Clear all grants for status only. Satellites can impose their own ceiling with `--allow browse,upload` or `--allow status`. Existing peers retain full grants until restricted. Revoking a peer blocks subsequent requests. Stop any in-progress work separately.

### Optional mutual TLS

First pair agents with individual secrets as in section 3. Use a private directory outside backup and restore roots. On each machine, substitute its own Tailscale IPv4 address and a new directory.

```powershell
.\jalantol.exe drive identity "$HOME\Jalantol-TLS" --ip 100.64.0.10
```

```sh
./jalantol drive identity "$HOME/Jalantol-TLS" --ip 100.64.0.11
```

Exchange only **public.pem**. Check the printed certificate SHA-256 with the other operator over a trusted channel. For example, use `openssl x509 -in public.pem -noout -fingerprint -sha256` to check a received certificate. Keep **key.pem** private and accessible only to your OS user.

- Put each satellite's certificate under the coordinator's `peers/` directory, named after that satellite, for example `mac.pem` or `spark.pem`. Put the coordinator certificate at `peers/coordinator.pem` on each satellite.
- Add `--tls-dir <identity-directory>` to each paired `drive run --tailscale` command. Desktop can instead inherit `JALANTOL_TLS_DIR` at startup. The coordinator dashboard stays on loopback and only the authenticated peer service listens on Tailscale. The remote browser instructions in section 3 apply to the original Tailscale-only mode. With TLS enabled, use the local coordinator dashboard.
- To rotate, generate a new identity in a new directory. Stage the new public certificate as `peers/<name>.next.pem` on the other machines and restart them. Copy the trusted peer certificates into the new identity directory and restart the rotating device with it. After verifying connectivity, replace the old peer PEM with the new one, remove the duplicate next file and restart the other machines. For a compromised key, revoke access first and pair again with new secrets.

## Desktop quick start

1. Keep `jalantol-desktop` and `jalantol` together. Both names end in `.exe` on Windows. For a source build, run `cargo build --locked --release` and `cargo build --locked --release --manifest-path desktop/Cargo.toml`, then copy the desktop executable from `desktop/target/release` into `target/release`. Windows uses WebView2. Ubuntu desktop builds need WebKitGTK 4.1, GTK 3, librsvg and Ayatana AppIndicator development packages. On ARM64 (DGX Spark), releases from 0.8.3 include the desktop app; its `jalantol` has no `--tray` option and also runs without a desktop.
2. Stop a previous agent for the same device before switching. Start **jalantol-desktop**. If no sign-in is saved, select or drop a Google Desktop OAuth JSON, then approve access in your system browser. Keep this file outside your backup folders. See section 1 for client setup.
3. Select a source and a separate restore folder. Keep the original device name, source, account, encryption mode and key for an existing catalog. For a paired coordinator, enter peers such as `mac=macbook:7440,spark=spark:7440` under **Encryption and paired devices**. This enables the peer endpoint on the coordinator's Tailscale IP at port 7440. Section 3 describes the required keys and satellite commands. Make keys available to the process at launch, including when using startup.
4. Choose **Open dashboard**. The local agent uses port 7440 when available and selects a free local port otherwise. The desktop window connects automatically. **Desktop settings** shows the port and diagnostics. Lock your OS session when you leave the machine.
5. Closing the window hides it when a tray is available. The tray shows pending work and offers **Quit and stop agent**. Automatic launch at sign-in is optional. After a successful start, the app saves device and folder settings locally in `.jalantol/Drive/desktop.json`. It reopens that configuration and resumes schedules on launch. It tries to restart a failed child agent up to three times.

![Setup in a simulated desktop session](setup.png)

## Manage storage

**Storage → Analyze storage** reads the latest verified paths in Jalantol catalogs. The treemap shows original file sizes. Click a tile to filter the list. Account totals include older versions and other Google services. Estimates for 30 and 90 days use recent net quota growth after two days of readings. Offline devices and a limit of 100,000 displayed paths can make an analysis partial.

- **Duplicates** groups paths by SHA-256. Compare up to 20 paths at once, including thumbnails for small local images. Enable **Reuse verified content** in upload settings to consult paired catalogs when planning future uploads. The preview estimates avoided traffic and storage. A matching completed object must pass a Drive metadata check and use compatible encryption. Encrypted references also require a download check. Existing duplicate objects stay in Drive.
- With reuse enabled, multiple logical paths can depend on one physical object under its original Drive name. Losing that object affects every reference. Keep a recovery kit and backup keys outside this computer. This feature shares content digests and matching object metadata with trusted paired agents. Each device asks the others once a day to keep the objects its backups share, and satellites ask through the coordinator. Cleanup on the owning device leaves such an object alone for 180 days after the last request. Before a device stays off for longer than that, do not clean up the Drive Trash on the others.
- **Review** applies your age threshold and checkpoint retention settings. The defaults are 90 days since modification and the newest three standalone model files per device, destination and folder. Shards and Baper recovery folders are protected. A daily catalog review records candidates in Activity when the agent is active. Recommendations use catalog data and can include files you have already moved.
- **Review archive** is available only for local files on the coordinator. Check the path and size, then explicitly confirm within five minutes. Jalantol downloads the entire object, verifies its contents, rechecks the source and asks the OS to move the local file to trash. Leave space for the trash and keep an independent backup. The Drive object stays in place. Use **Archived → Restore** to recover into a new restore folder. A satellite must run locally as a standalone coordinator to archive its own files.

![Storage manager with simulated account data](storage.png)

## 1 · Connect Google

1. Use a Google Cloud project with the Drive API enabled. Configure the OAuth consent screen, add yourself as a test user if applicable and download an OAuth client JSON of type **Desktop app**. See [Google's desktop setup](https://developers.google.com/workspace/drive/api/quickstart/python). Use the same app and Google account for all agents. Keep the JSON outside the repository and backup roots.
2. For the source build, run `cargo build --locked --release` with stable Rust, a C compiler, make and Perl. Windows builds need MSVC and native Perl on PATH. Add `--features tray` for the optional desktop menu. Drive is enabled by default. The commands below assume you are in the folder containing the binary.
3. On Windows, substitute your downloaded file name and actual source directory.

```powershell
.\jalantol.exe drive login "$HOME\Downloads\client_secret.json"
.\jalantol.exe drive run "D:\Studio" --device windows --restore-dir "D:\Jalantol-Restores"
```

Approve access in the system browser. Jalantol uses [desktop OAuth with PKCE](https://developers.google.com/identity/protocols/oauth2/native-app) and the [drive.file scope](https://developers.google.com/workspace/drive/api/guides/api-specific-auth). This does not enumerate your entire existing Drive. New destinations are folders managed by Jalantol. A name matching an existing unmanaged folder can produce a separate folder with the same name.

Open the printed URL and enter the **owner key**. The key changes at each launch. Anyone with that key and access to the coordinator can control backups, so keep the terminal and URL private. Use the lock button before leaving a shared browser. Ctrl+C stops the agent. To remove local sign-in, stop all agents and run `jalantol drive logout`. Revoke access separately in your Google account if needed. [Google documents a seven-day refresh-token lifetime for external apps in Testing](https://developers.google.com/identity/protocols/oauth2#expiration) with this scope. Repeat login and restart the agent when required.

### Mac or Ubuntu

```sh
./jalantol drive login ~/Downloads/client_secret.json
./jalantol drive run ~/Studio --device mac --restore-dir ~/Jalantol-Restores
```

The default vault uses Windows Credential Manager, macOS Keychain or Linux Secret Service to hold an encryption key. OAuth credentials and resumable session URLs are encrypted locally. SQLCipher encrypts the working catalog and disk-backed previews using the local vault. On first use, 0.4 exports an older plaintext catalog into `catalog.jtdb` and checks the job count. **The old `catalog.sqlite3` and any sidecars remain on disk.** Secure those files and retire them separately after confirming the migration. Keep the vault key available. Copying just the database to another computer will not unlock it.

For a headless DGX without an unlocked keyring, generate a dedicated vault key with `./jalantol drive keygen`. Store it in a password manager. Supply it through the environment on **every** login and run. For example, in Bash:

```sh
read -rs -p 'Vault key: ' JALANTOL_VAULT_KEY
echo
export JALANTOL_VAULT_KEY
./jalantol drive login ~/private/client_secret.json --no-browser
```

The callback binds to a random loopback port on the DGX. If signing in from a Mac, read the port from the printed URL's `redirect_uri` parameter. In a second terminal on the Mac, forward that same port with `ssh -N -L 127.0.0.1:PORT:127.0.0.1:PORT user@spark`, replacing both occurrences of PORT. Open the printed Google URL on the Mac within five minutes. Stop forwarding once the DGX reports success.

## 2 · Make a first backup

- In **New upload**, choose a connected source, browse its approved files and folders and choose the destination below that device. A nested source retains its relative path under the approved root. Select **Now** for a one-time job.
- Click **Preview**. Check file count, new bytes, identical files, exclusions and capacity. The latest preview for each device stays valid for 30 minutes. Previews read file contents and can take a long time. Start with a small subfolder. Changing settings or starting another preview may require a new scan.
- Confirm the upload. Two workers run per device by default. Choose 1–8 upload workers and independent disk and scan limits in Settings. Requests adapt from 8 to 64 MiB, with shorter final or resumed requests. The encrypted frame size stays at 8 MiB. Pause takes effect between chunks. Network errors and temporary rate limits trigger bounded retries. If the agent stops, restart with the original arguments. It reconciles the preallocated file ID and Drive's acknowledged byte range. If Drive expires the session, that file can restart.
- Check **History** and select **Restore**. The source device writes a new copy to its configured restore directory and checks its original SHA-256 before publishing. Existing files are never replaced. **Verify** performs a full read-back without keeping the downloaded copy. Both operations can consume significant bandwidth.
- If a file changes while uploading, check **Review**. For a changed source, remove the obsolete job and preview again. Use Retry for a resolved transient problem. Removing a queue entry does not delete any Drive copies or source files.

The app saves changed content as a new Drive file ID. Versions can have identical display names. Choose by timestamp and path in History. History pruning and moving a Drive object to Trash require separate reviews. There is no cloud-to-source mirroring. Deleting or renaming a local file leaves previously uploaded copies on Drive. The agent checks the [Google Drive change feed](https://developers.google.com/workspace/drive/api/reference/rest/v3/changes/list) about every five minutes. A missing, moved, trashed or modified copy is flagged for review. Run **Recovery → Check Drive copies** to check every known version. The first feed cursor only covers future changes.

## 3 · Connect all three machines

Choose one always-on coordinator. For example, keep the Windows PC on and use the Mac as a controller. Each agent needs its own login and a unique stable device name. Use the same Google account and OAuth Desktop client. Generate **two independent secrets** with `jalantol drive keygen`. On the coordinator, set `JALANTOL_PAIR_KEY_mac` and `JALANTOL_PAIR_KEY_spark`. On each satellite set `JALANTOL_PAIR_KEY` to its own matching value. Keep them separate from the vault, recovery and backup keys. The legacy shared secret still works without `--individual-keys`.

On Windows, use actual Tailscale device names or verified Tailscale IPv4 addresses.

```powershell
.\jalantol.exe drive run "D:\Studio" --device windows --restore-dir "D:\Restores" --tailscale --individual-keys --peer mac=macbook:7440 --peer spark=spark:7440
```

On the Mac and DGX, respectively, replace `studio-pc` with the coordinator's Tailscale name or IPv4 address.

```sh
./jalantol drive run ~/Studio --device mac --restore-dir ~/Restores --tailscale --coordinator studio-pc:7440
./jalantol drive run ~/datasets --device spark --restore-dir ~/Restores --tailscale --coordinator studio-pc:7440
```

Peer names on the left of each equals sign must match the other agent's `--device`. Names on the right are resolved through the Tailscale CLI at startup. The coordinator checks the peer's address, pairing secret and Google permission ID. Satellites accept management from their configured coordinator. Only the coordinator serves the dashboard. For status-only access, add `--read-only` to a satellite. **Devices → Revoke access** persistently blocks that satellite on the coordinator. Rotate the secret and use a new device name to pair again. Browser sessions expire after eight hours. **Lock dashboard** revokes the current browser session. Rotate the owner key by restarting the coordinator.

Open the coordinator URL on your Mac. If the Mac only controls other machines, omit its peer entry and agent. Files go from the source directly to Google over HTTPS. The coordinator sees control requests, status and catalog metadata. A disconnected source cannot upload. A disconnected coordinator cannot authorize new chunks. Use the HTTP control ports only over verified Tailscale routes or loopback, never through a public port forward. Bypass browser proxies for these addresses.

## 4 · Automate and manage capacity

- **Schedules** supports daily or Sunday runs at a local time on the source device, plus a watch mode. Native filesystem events trigger a scan after changes settle. A five-minute scan covers missed events. Watch can reuse a recorded hash for unchanged size and timestamp. A full check runs after 24 hours on the next watch pass. Use **Now** for an immediate rehash. Already active jobs are skipped. **Run now** triggers the next scan. Removing a schedule leaves existing transfers alone.
- **Upload settings** sets a combined pacing target of 40 MB/s and a 600 GB daily budget by default. Both are adjustable. Quiet mode caps the target at 2 MB/s. A reservation happens before transmission. Analytics separates reserved bytes, acknowledged bytes, retries and unresolved reservations. Unused reservations can be refunded before sending. Uncertain requests remain charged while the agent checks the Drive offset. Timing differences, restarts and abandoned sessions can leave residual reservations. It resets at coordinator midnight. This is an app setting, not Google's remaining allowance. Google documents [separate Workspace upload and file limits](https://developers.google.com/workspace/drive/api/guides/quotas).
- **Power and metered holds** are best effort, based on available OS signals. Unknown status allows transfers. Pause manually on a costly connection. Quiet mode affects uploads, not preview scans and restores. The open dashboard reports a drained queue and can request browser notifications where the browser permits them.
- **Storage insights** uses [Google's account quota fields](https://developers.google.com/workspace/drive/api/reference/rest/v3/about). These may include other services or organization-wide storage. A growth estimate requires multiple daily observations. The local catalog summarizes transferred bytes by destination and estimates the bytes in versions older than the three newest copies per path. Nothing is removed.
- Enable **monthly verification** to audit all recorded versions by metadata every 30 days and download a random recorded file per agent each calendar month. A metadata audit makes one request per recorded version. A very large library can take a long time. Check History for the outcome. Keep independent offline backups and periodically test a real restore.
- Hidden dotfiles, symlinks, reparse points, unsupported names, common caches, `node_modules`, `client_secret*`, and partial-file suffixes are excluded. Review the source manually for other private material. A Windows hidden attribute alone does not exclude a file.

## 5 · Optional encryption and offline recovery

Generate a third independent 64-character hex key for `JALANTOL_BACKUP_KEY` with `jalantol drive keygen`. Save it somewhere independent of the source device and Drive. Store it with `jalantol drive keys set backup` (a hidden prompt; the key is sealed with this computer's vault after a Windows Hello (or Windows password), Touch ID or polkit check), or set the variable before launching the agent with `--encrypt` from its first run. A variable takes precedence over a stored key, so scheduled and sign-in launches need only the stored copy. `drive keys status` shows where each key comes from and a short fingerprint to compare across machines; `drive keys forget backup` removes the stored copy. Storing a different backup key than the one already stored requires `--replace`. Keep the same key and flag across restarts. Switching encryption mode, account or source root requires a different device catalog. Reusing a device name with a different identity is rejected.

Encryption hides contents, not names. Add `--hide-names` (or tick **Hide file and folder names from Google Drive** in the desktop app) to hide the names of files and folders in new uploads too. In Drive they show as random text starting with `jt1~`. The dashboard, recovery kits and `restore-drive` show the real names; `restore-drive` needs the backup key for that, also with `--list`. The device name, file sizes, dates and the number of files stay visible, and uploads from before keep their names. You can turn the option on or off at any time: one restore brings back both kinds.

Encryption protects file contents. Names, sizes, directory layout and timing remain visible. The v1 format uses XChaCha20-Poly1305 from RustCrypto in independent frames up to 8 MiB, with a fresh random nonce per frame. Each frame authenticates the original Drive file ID, index and plaintext length. Keep the original file ID alongside the key. A new copy made in Drive has a different ID.

If the catalog is unavailable, download the original `.jtenc` object, provide the backup key (stored or in `JALANTOL_BACKUP_KEY`), and give its original ID from the Drive URL.

```sh
./jalantol drive recover --drive-id ORIGINAL_ID ./video.mp4.jtenc ./recovered.mp4
```

There is no password reset for encrypted files. Test recovery before a large transfer. Plain backups can also be downloaded directly from Drive.

## 6 · Restore a snapshot or recover after device loss

**Backups** shows the latest 40 snapshots per device. Compare two snapshots to see up to 500 changed paths. A snapshot records the files included by the scan, including reused versions. Check the excluded or pending count. Empty directories and files skipped by the scan are absent. Wait for all recorded jobs to finish. A failed or cancelled member makes that snapshot incomplete. **Restore folder** checks disk space and downloads to a new directory on the chosen agent, named after what it holds and when, such as `restore-snapshot-4-2026-12-24-213807-6fde` (single files use `restore-file-…`, test restores `restore-test-…`). A partial failure leaves only files already verified. No source files are replaced. Use the same backup key on a destination restoring encrypted files.

**Recovery → Test restore** restores one small verified file end to end and reports the result; a successful folder or file restore to the same device also counts. **Backup health** shows the last proven restore, whether monthly test restores are on, and how old the latest recovery kit is.

For a portable catalog, generate a fresh key with `drive keygen`, keep a copy safely and store it with `drive keys set recovery` on the source (or set `JALANTOL_RECOVERY_KEY` and restart the agent). Choose **Recovery → Export recovery kit**. The kit is written to the restore folder as `jalantol-DEVICE-YYYY-MM-DD-HHMMSS.jtkit`; **Download a copy** saves it elsewhere from the browser or the desktop app. Copy it to independent storage. **Backup health** turns the kit line yellow when newer snapshots are missing from it; export again then.

Turn on **Keep a recovery kit on Drive** (in Backup health or Upload settings) to have the agent export a kit after new snapshots, at most once an hour, and copy it to `My Drive / Jalantol / Recovery kits / DEVICE`. The newest two stay there; older ones go to the Drive Trash. In the restore folder these kits end in `-auto.jtkit`, and only the newest two are kept. Kits you export yourself stay until you delete them. The kit is encrypted with the recovery key, so keep that key off Drive and off the computer. Turning it on asks for a local sign-in, like a manual export. On a new computer, `./jalantol drive fetch-kit` lists the devices with a kit on Drive and `./jalantol drive fetch-kit --device studio ./studio.jtkit` downloads the newest one, checked against the SHA-256 recorded at upload. The desktop wizard's **Find on Drive** does the same. The kit contains version metadata and Drive IDs. It omits file contents, OAuth credentials, active sessions and secret keys.

On a replacement machine sign into the same Google account and OAuth application. Supply the recovery key and, for encrypted content, the original backup key, stored or in the environment. Choose a new destination. The desktop app offers the same restore under **Restore from a recovery kit (new computer)**: choose the kit (or **Find on Drive**), list its snapshots, pick one and a folder. It shows progress, and **Stop restore** ends it; files already verified stay in the new folder. The example numbers below must match your kit.

```sh
# Lists the kit's snapshots offline; add --json for scripts.
./jalantol drive unpack archive.jtkit --summary
./jalantol drive restore-kit archive.jtkit ./recovered-folder --snapshot 4
# One file by its backup path: the newest version, or the one in --snapshot.
./jalantol drive restore-kit archive.jtkit ./recovered-file --path Kerja/report.docx
./jalantol drive restore-kit archive.jtkit ./recovered-version --version 27
# Optional. The resulting JSON lines are plaintext and should be kept private.
./jalantol drive unpack archive.jtkit inventory.jsonl
```

Without a kit, sign in and restore the newest copy of every file a device uploaded straight from Drive. It needs no catalog, verifies every file and reports how many older versions it left behind; a kit restores any snapshot, `--before` the files as they were before a time.

```sh
./jalantol drive restore-drive --device studio --list
./jalantol drive restore-drive --device studio ./recovered-latest
./jalantol drive restore-drive --device studio --dest Archive ./recovered-archive
# The files as they were before a day (local midnight) or an RFC 3339 time.
./jalantol drive restore-drive --device studio --before 2026-12-20 ./before-the-20th
# After an interruption, continue into the same folder.
./jalantol drive restore-drive --device studio --resume ./recovered-latest
# The backup runs, with the --before value that undoes each one.
./jalantol drive restore-drive --device studio --timeline
# Which files in a folder differ from the backup (as it was before a time); writes nothing.
./jalantol drive restore-drive --device studio --before 2026-12-20 --compare ./Documents
```

An upload is held as possible ransomware when:

- half or more of a folder's files (at least 5) changed or were renamed at once, or half or more of a folder of at least 20 files changed within a day;
- three changed files no longer look like their type (a `.docx` that is not a zip, a `.jpg` without its JPEG header), or changed files of other types now look encrypted (the first 4 KiB as uniform as random data), counted at once or over a week;
- a new file named like a ransom note (`HOW_TO_DECRYPT.txt`, `_readme.txt`, `BACA-INI.txt`) appears in three folders.

The last snapshot stays the newest. The dashboard shows why, with examples, in Overview, Backups, Schedules and Alerts, and a desktop notification pops up, until someone chooses **Upload anyway**, which lets the next upload of that folder through once within an hour. Putting files back to an earlier version is never held. The upload dialog sets each folder's guard: **Normal**, **Strict** (a quarter of the files, one wrong-typed file, one note) or **Off** for folders an app rewrites whole.

**Upload anyway** and switching a guard to **Off** ask for your sign-in (Windows Hello or your Windows password, Touch ID or your account password, or polkit) on the computer that runs the dashboard. `drive holds --allow` asks on the computer it runs on. A Linux or macOS computer where your account is not signed in at a screen has nobody to ask: it releases the upload without approval and says so in the event log. While you are signed in at the screen, a release over SSH is refused; approve it at the screen or in the coordinator's dashboard.

On a headless machine:

```
./jalantol drive status --device studio --check   # exit code 6 when something needs attention
./jalantol drive holds --device studio            # what is held, and why
./jalantol drive holds --device studio --allow Archive
```

Backup copies moved to the Drive Trash or deleted outside Jalantol are logged, counted in Recovery and announced by a notification until they are restored from the Trash, which keeps them for 30 days. `--timeline` also counts files that came back under a longer name (`a.docx.locked`), and `--compare --quick` checks names and sizes without downloading anything.

Every upload records the path it was made for, so an object renamed or moved in the Drive website is listed as failed rather than restored under its new name. A path that reuses another path's object leaves a zero-byte `.jtref` marker in its own folder; keep those markers. Objects uploaded before 0.8.2 carry no path record and are restored by their current name.

The vault recovery code reopens the local catalog and Google sign-in if the OS keyring is reset. The desktop app shows it after the first Google connection; `./jalantol drive unlock --show-recovery-code` (or **Connection diagnostics → Show vault recovery code**) shows it again after a local sign-in check.

If the Google login expires, repeat **drive login** on that device and choose **Devices → Reconnect**. A different account is rejected. To rotate the file key, export and test a kit first, retain the old keys, then create a new device catalog with a different device name and a new backup key. Existing objects keep their original keys. For a vault change, keep the old vault and state together, test recovery and initialize a fresh login and device identity. Rotate pairing secrets on both ends and restart them.

## 7 · Dashboard and DGX Spark

- Use **Ctrl/Cmd+K** or **/** to search. Press **N** for a new upload and **comma** for Settings. Drag a top-level folder or file name onto the dashboard to select a matching item on the approved device. Confirm the device and path in Preview. The browser does not upload dropped bytes.
- **Files** and **Drive history** show version pages. Grid mode can preview matching local JPEG, PNG and WebP files up to 512 KiB. Viewing a preview sends those image bytes to the dashboard. Use the details drawer or right-click for the checksum, relative path, private Drive URL, favorite, new version or remote restore. Copying a Drive URL does not change permissions. Exports cover the displayed history page or recent activity. Clearing activity hides it in this browser session.
- Select queue rows for batch actions. **Pause options** offers 15, 30 or 60 minutes, or a stop after active files. Adjust speed profiles, quiet mode, disk readers, upload workers and scan workers in Settings. The device speed test measures the browser connection to the coordinator. Actual Drive speed depends on the internet connection and Google.
- For DGX Spark set a write-settling interval and a GPU utilization threshold. Missing or unavailable `nvidia-smi` readings allow transfers. Numbered shard sets such as `model-00001-of-00002.safetensors` require every matching, nonempty shard. Supported numbered suffixes include `.safetensors`, `.gguf`, `.pt`, `.onnx` and `.bin`. Unnumbered checkpoints use the normal file checks.
- Add a scheduled source once, then call the following after a successful training run. Replace 3 with its ID from **Schedules**. The running local agent picks up the request on its next scheduler pass. For many tiny files, create a separate uncompressed tar archive outside the input tree and select it in the dashboard. The archive is plaintext until encrypted through an encrypted upload.

```sh
./jalantol drive trigger --device spark --schedule 3
./jalantol drive bundle ./dataset/labels ./dataset/labels.tar --max-kib 1024
```

## 8 · Optional desktop integration

The tray build accepts `drive run ... --tray` on the coordinator. Add `--open` to open the dashboard immediately. The tray can display the owner key, show reservation speed and toggle quiet mode or pause. Notifications and temporary sleep inhibition depend on the OS. On Linux install a notification service, `notify-send` and `zenity` for desktop prompts. Headless systems can use the CLI and browser alone.

The following helpers write current-user startup entries or file-manager actions only when run explicitly. They target a standalone loopback agent. Add `-Encrypt` or `--encrypt` for an encrypted source and make sure required environment variables are available to the login session. The helpers never save keys. Add `-Uninstall` or `--uninstall` with the same integration flags to remove them.

```powershell
.\scripts\windows-drive.ps1 -Binary .\jalantol.exe -Source D:\Studio -Restore D:\Restores -Startup -Explorer
```

```sh
python3 scripts/desktop-drive.py ./jalantol ~/Studio --restore ~/Restores --startup --finder
python3 scripts/desktop-drive.py ./jalantol ~/datasets --restore ~/Restores --startup
```

The first Python example is for Finder on macOS. The second uses Linux desktop autostart. Windows Explorer and Finder select a folder under the configured root for a manual preview. Sign a release with your own certificate using `scripts/sign-windows.ps1` or with a configured Apple or GPG identity using `JALANTOL_SIGN_ID` and `scripts/sign-unix.sh`. These helpers do not notarize or publish the build. For a Mac release folder from `scripts/package-macos.sh`, `scripts/notarize-macos.sh` signs Jalantol.app with the same identity and notarizes it with Apple.

## Local state and development

The state directory is `.jalantol/Drive` under the operating system's local app data folder, normally `%LOCALAPPDATA%` on Windows, `~/Library/Application Support` on macOS and `~/.local/share` on Linux. Stop the process before copying the entire catalog directory. Protect the vault key, OAuth JSON and encrypted backup keys separately. Never grant an untrusted local writer access to source, restore or app data directories.

```sh
cargo test --locked --all-features
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked dashboard_fixture -- --ignored --nocapture
```

The last command runs a temporary loopback-only test dashboard for 90 seconds with the test key `demo`. It uses generated files and a fake Google server compiled only in test builds. The [design proposal](concept.md) and [offline UI](index.html) are separate from the production agent.

Run `cargo test --locked large_catalog -- --ignored --nocapture` to benchmark an encrypted database populated with one million synthetic queue records. This uses temporary storage and does not upload anything. The browser test in `scripts/drive-ui.cjs` accepts the compiled Rust unit test executable as its argument and requires Playwright Core with Chromium. The CI workflow runs it on Ubuntu.

The separate live test creates a synthetic encrypted file in a disposable Drive folder and verifies a download. Use a dedicated authorized test account. Set `JALANTOL_LIVE_TEST=create-test-file` and run `cargo test --locked live_drive_round_trip -- --ignored --nocapture`. Remove the printed disposable folder afterward. Never run all ignored tests together on a personal account.

## Connect from Baper

Jalantol 0.7.0 supports **bridge revision 2**. Use [a compatible Baper build](https://github.com/gungunfebrianza/baper/commit/4ec221ccfe0eedd8a4416fcbc24fde0e92161ec5) or newer. Run `jalantol drive companion` to check the revision, build version and login availability without printing credentials. On Windows, place both extracted executables directly in `%LOCALAPPDATA%\Programs\Jalantol` for automatic discovery. Baper also looks for the CLI beside the Baper executable, in the user’s Cargo bin or .local/bin directory, and in standard platform installation directories. A source install with `cargo install --locked --path .` uses Cargo’s bin directory by default.

1. Open **Project → Backup & Sync → Backup & Sync Center → Protection settings**. Generate and save the Baper recovery key outside the project and all backup folders.
2. Select **Set up Google Drive**. Reuse the saved Google account or choose **Sign in with Google**. If asked, select a Google Desktop OAuth client JSON. Use **Advanced** to supply a different client. Keep the same OAuth project and account for existing backups.
3. Select **Enable Drive backup** and approve the system prompt. The companion runs the regular Jalantol engine on a loopback port. Baper uses a dedicated encrypted handoff folder and reopens a configured companion with the project. If a matching agent is already running, Baper uses that agent. Standalone agents retain their usual startup settings.
4. **Confirming backup** means Baper is still waiting for matching evidence. Wait for **Drive uploaded** and test a recovery. Use **Open Jalantol** for the queue. For companions, the OS confirms browser access and the browser redeems a single-use login within 30 seconds.
5. Expand **Connection and upload controls** to stop future project uploads or disconnect monitoring. Disconnecting leaves the schedule intact. **Pause uploads** is reversible and keeps the project watch. **Stop cloud backups** removes the watch and holds pending uploads after the current chunk. Pair again to restart. None of these actions deletes Drive files.

### Desktop OAuth for distributors

A distribution build can supply `JALANTOL_DESKTOP_OAUTH_JSON` at compile time from a dedicated [Google Desktop app client](https://developers.google.com/identity/protocols/oauth2/native-app). The installed-client configuration becomes part of the binary. Never include a web client, refresh token, user account or vault key. Use a separate project for production and review [Google’s branding requirements](https://developers.google.com/identity/protocols/oauth2/production-readiness/brand-verification) before distribution. The application requests [per-file Drive access](https://developers.google.com/workspace/drive/api/guides/api-specific-auth). A new Google Cloud project may not see files created by a different OAuth project. Without a bundled client, first sign-in still requires the custom client JSON. A reconnect can reuse the previously stored client.

## Baper cloud recovery

In Baper, choose **Load Drive snapshots** to list up to 100 recent encrypted manifests from complete snapshots of the paired project, even after its upload watch stops. Select a date, then **Test cloud recovery** or **Restore from Drive**. Approve the OS prompt. Jalantol checks the Drive transfer checksum and the original input digest before handing each encrypted part to Baper. The short-lived download session is scoped to one project and snapshot and expires after 15 minutes of inactivity. Baper authenticates the manifest, downloads only the required blocks and checks reconstructed files. It never sends its recovery key to Jalantol.

Baper checks free space for the encrypted cache and decrypted output. A cloud-only restore first needs the encrypted index to determine the size. Up to three distinct blocks download in parallel. Retry the same snapshot to reuse authenticated blocks after an interruption. Baper removes its encrypted cache after success and sweeps inactive marked caches older than 24 hours during recovery and protection checks. A drill also requires temporary space for a decrypted project. An actual restore writes a new folder. If the project configuration and keyring are lost, use the independent folder restore and saved Baper recovery key instead.

## Baper retention

Start **Storage and retention → Handoff and Drive** in Baper. The integration compares a digest of every staged manifest and encrypted block with the newest complete watched snapshot. Only matching inventories can be reviewed together. Both apps issue single-use five-minute approvals. The agent rechecks references, asks for OS authorization and commits a replacement catalog snapshot for retained members in one transaction. Older snapshots outside the reviewed inventory stay protected. Shared content, pinned kits and other live references cannot be moved to Trash by this operation.

After checking the remaining history, use **Storage → Review Drive Trash** in Jalantol for separately reviewed cleanup after 24 hours. If interrupted, reopen the paired project. Baper checks the recorded decision with Jalantol before finishing local cleanup. A changed inventory requires a new review. Baper needs its own key to verify the retained recovery points. Jalantol never receives that key.
