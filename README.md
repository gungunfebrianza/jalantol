# Jalantol

A single Rust executable for sharing one folder over Tailscale. Use a browser on the Mac to browse, download and optionally upload. Run the same executable on the DGX Spark or Mac for command-line transfers and recurring one-way sync. Any machine can host a folder. No central server, database, or separate web build is required.

## Start on Windows

1. Connect the Windows PC, Mac and DGX to the same tailnet. Choose a dedicated data folder. Keep private files outside it.
2. In PowerShell from the project directory, replace the example path with your existing folder.

```powershell
cargo build --release --locked --features tray
.\target\release\jalantol.exe serve "D:\Data" --tailscale --tray
```

3. On the Mac, open the URL printed by the Windows terminal, including the port. Enter the access key printed below it. Click a folder to open it or a file to download it. Search within the current folder or sort by name, size or date. Large folders show 100 items per page. On writable shares, drop files onto the page or use **Upload files**. Cancel stops the current upload and queue. Retry resends unfinished files to the original folder. Completed files stay in place.
4. Leave the host running and awake. Press Ctrl+C to end the share. To allow uploads, restart with `--write` and use the new key.

If you already have the Windows executable, skip the build step. For a local-only preview, omit `--tailscale` and open the printed loopback URL on the same computer. If the Tailscale command isn't on your PATH, substitute `--bind 100.100.100.100` using your PC's actual Tailscale IPv4 address.

### Desktop tray

The optional `--tray` menu opens the browser or shared folder, pauses new requests, resumes or quits. Active transfers can finish while paused. Keep the terminal open. This does not install a background service. On macOS, use the same build flags and run `./target/release/jalantol serve ~/Data --tailscale --tray`. On Ubuntu Desktop the optional tray build requires GTK 3 and AppIndicator support (`libgtk-3-dev`, `libayatana-appindicator3-dev` and a desktop with an indicator area). Omit both `--features tray` and `--tray` for a headless DGX build.

## Use the Mac or DGX terminal

For the CLI, copy this source project to the machine. With current stable Rust and native build tools installed, run `cargo install --path . --locked` there. This builds for the host CPU, including Apple Silicon or Ubuntu ARM64. Alternatively run `cargo build --release --locked` and use `./target/release/jalantol` directly.

Run `jalantol devices` to discover Tailscale peers and their online status. This reads the local Tailscale CLI's device list and does not test for active Jalantol servers. Use a unique device name like `spark` or the address from the host terminal without the HTTP prefix or trailing slash. Names require the Tailscale CLI. Verify the hostname and address before entering a key. These examples use a placeholder address. Port 7433 is the default.

```sh
PC=100.100.100.100
jalantol ls "$PC"
jalantol ls "$PC" "datasets"
jalantol get "$PC" "datasets/sample.csv" ./sample.csv
jalantol send "$PC" ./results.csv "inbox/results.csv"
```

The CLI prompts for the key with visible input. For repeated commands in a Bash or Zsh terminal, you can set it for the current shell without putting it in shell history.

```sh
printf 'Access key: '
read -rs JALANTOL_TOKEN
echo
export JALANTOL_TOKEN
# Run the commands you need, then clear it
unset JALANTOL_TOKEN
```

`serve` also honors this variable. Leave it unset on the server for a new random key each time. A manually supplied key must be 32–128 ASCII letters or digits. Keep it private and use a random value. Anyone with the key and network access has the share's full permissions.

## Sync a folder

For a DGX dataset, start with a read-only share of the dataset folder on Windows. On the DGX, preview the copy, pull it once, then optionally refresh it every hour.

```sh
jalantol sync "$PC" ~/datasets/pc --dry-run
jalantol sync "$PC" ~/datasets/pc
jalantol sync "$PC" ~/datasets/pc --replace --every 3600
```

To publish DGX outputs to a separate writable Windows folder, host that folder with `--write --port 7434` and use its key.

```sh
jalantol sync "$PC:7434" ~/results --push --dry-run
jalantol sync "$PC:7434" ~/results --push
```

| Option | Behavior |
| --- | --- |
| Default | Copy missing files from the entire share into the local folder. Report and skip different files at existing paths. |
| `--push` | Reverse the direction. The local folder becomes the source. |
| `--two-way` | Exchange new files and edits on a writable share. Cannot combine with `--push` or `--replace`. |
| `--replace` | Replace differing destination files, even if the destination is newer. Review a dry run with this flag first. |
| `--dry-run` | Print the plan without creating folders or writing files. |
| `--every N` | Repeat after each successful scan and a wait of N seconds. Errors end the command. |

Extra destination files are kept. Sync compares SHA-256 hashes and reads both trees each pass. Large datasets may take time to scan. Changed files transfer in full. Downloads are verified against the sync scan while streaming, avoiding an extra read of the downloaded file. Transfers use temporary files beside their destinations. Rerun after an interruption to skip completed files. No partial resume, snapshot, metadata replication, or empty folder sync. Stop writing to a dataset before syncing it.

### Edit on both machines

Share a dedicated folder on Windows with `--write`. On your Mac, run the following commands after setting `PC` as above. Start with a backup and check the preview.

```sh
jalantol sync "$PC" ~/Shared --two-way --dry-run
jalantol sync "$PC" ~/Shared --two-way --every 300
```

Run sync from the same client each time. Each client folder keeps a hidden `.jalantol-<pair>.json` file with the last agreed hashes for that host address, port and shared path. The file stays local. A dry run never updates this history. If you move the share, change the port or remove the history, differing versions need manual review again.

- A file found on only one machine is copied to the other. Renames and local deletions can bring back the old path. Deletions never propagate.
- An edit on one side replaces the unchanged copy on the other. Timestamps do not decide which edit wins.
- Different first-run versions and competing edits are left untouched. Other files still sync. A real run with conflicts exits with an error and stops the timer. Back up both versions, merge them or copy the version you want to the other side, then run sync again. Avoid simultaneous sync jobs for the same folder.

Use forward slashes for remote paths. Dot-prefixed entries, symlinks, Windows reparse points, special files and names outside the portable UTF-8 filename rules are skipped. Avoid names that differ only by case or Unicode normalization. The Windows hidden attribute alone does not exclude a file. Use trusted folders with no untrusted local writers or hard links to sensitive files. A writable share lets anyone holding the key add or replace files and consume disk space.

## Network and troubleshooting

Jalantol uses HTTP inside [Tailscale's encrypted connections](https://tailscale.com/docs/reference/connection-types). Tailscale can connect directly over home Wi-Fi or use a relay. Jalantol has no built-in TLS. Only use verified Tailscale routes or loopback. The [100.64.0.0/10 address range](https://tailscale.com/docs/concepts/tailscale-ip-addresses) alone cannot prove a connection is on your tailnet. Keep Tailscale connected, bypass browser proxies for this address and do not expose the port publicly. Plain LAN addresses, arbitrary DNS names and IPv6 are unsupported.

- **Cannot reach the PC?** Check the host is awake and run `tailscale ping 100.100.100.100` with its actual address from the client. Check your tailnet policy and host firewall allow the chosen TCP port from your devices.
- **Invalid access key?** Check the current server terminal. Restarting normally generates a new key.
- **Upload missing?** The default is read-only. Restart with `--write`. Browser uploads and `send` always refuse existing names.
- **Need a mounted drive?** This version provides browser and command-line file access. It does not mount a Finder volume.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

The integration tests run real client and server processes on a random loopback port with temporary folders. The browser assets in `web/` are embedded at compile time. Rebuild after editing them.
