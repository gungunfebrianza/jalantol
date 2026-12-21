# Jalantol

A single Rust executable for sharing one folder over Tailscale. Use a browser on the Mac to browse, download and optionally upload. Run the same executable on the DGX Spark or Mac for command-line transfers and recurring one-way sync. Any machine can host a folder. No central server, database, or separate web build is required.

## Start on Windows

1. Connect the Windows PC, Mac and DGX to the same tailnet. Choose a dedicated data folder. Keep private files outside it.
2. In PowerShell from the project directory, replace the example path with your existing folder.

```powershell
cargo build --release --locked
.\target\release\jalantol.exe serve "D:\Data" --tailscale
```

3. Open the exact URL printed by the terminal on the Mac, including the port. Enter the access key printed below it. The browser only needs Tailscale connectivity. Click a folder to open it or a file to download it.
4. Leave the host running and awake. Press Ctrl+C to end the share. To allow uploads, restart with `--write` and use the new key.

If you already have the Windows executable, skip the build step. For a local-only preview, omit `--tailscale` and open the printed loopback URL on the same computer. If the Tailscale command isn't on your PATH, substitute `--bind 100.100.100.100` using your PC's actual Tailscale IPv4 address.

## Use the Mac or DGX terminal

For the CLI, copy this source project to the machine. With current stable Rust and native build tools installed, run `cargo install --path . --locked` there. This builds for the host CPU, including Apple Silicon or Ubuntu ARM64. Alternatively run `cargo build --release --locked` and use `./target/release/jalantol` directly.

Use the address from the host terminal, without the HTTP prefix or trailing slash. These examples use a placeholder address. Port 7433 is the default.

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
| `--replace` | Replace differing destination files, even if the destination is newer. Review a dry run with this flag first. |
| `--dry-run` | Print the plan without creating folders or writing files. |
| `--every N` | Repeat after each successful scan and a wait of N seconds. Errors end the command. |

Extra destination files are kept. There is no automatic merge, deletion, or two-way conflict resolution. Pick one source of truth per folder. Sync compares SHA-256 hashes and reads both trees each pass. Large datasets may take time to scan. Changed files transfer in full. Transfers use temporary files beside their destinations. Rerun after an interruption to skip completed files. No partial resume, snapshot, metadata replication, or empty folder sync. Stop writing to a dataset before syncing it.

Use forward slashes for remote paths. Dot-prefixed entries, symlinks, Windows reparse points, special files and names outside the portable UTF-8 filename rules are skipped. Avoid names that differ only by case or Unicode normalization. The Windows hidden attribute alone does not exclude a file. Use trusted folders with no untrusted local writers or hard links to sensitive files. A writable share lets anyone holding the key add or replace files and consume disk space.

## Network and troubleshooting

Jalantol uses HTTP inside [Tailscale's encrypted connections](https://tailscale.com/docs/reference/connection-types). Tailscale can connect directly over home Wi-Fi or use a relay. Jalantol has no built-in TLS. Only use verified Tailscale routes or loopback. The [100.64.0.0/10 address range](https://tailscale.com/docs/concepts/tailscale-ip-addresses) alone cannot prove a connection is on your tailnet. Keep Tailscale connected, bypass browser proxies for this address and do not expose the port publicly. Plain LAN addresses, hostnames and IPv6 are unsupported.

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
