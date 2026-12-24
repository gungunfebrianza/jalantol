mod child;
mod client;
mod devices;
#[cfg(feature = "drive")]
mod drive;
mod files;
mod prompt;
mod server;
#[cfg(feature = "tray")]
mod tray;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use std::{io, net::Ipv4Addr, path::PathBuf};

#[derive(Parser)]
#[command(
    version,
    about,
    after_help = "HOST is a Tailscale device name, Tailscale IPv4 or 127.0.0.1, optionally followed by :PORT (default 7433). Clients read JALANTOL_TOKEN or prompt for the access key."
)]
struct Cli {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Connect Google Drive or run the owner-only backup dashboard.
    #[cfg(feature = "drive")]
    #[command(subcommand)]
    Drive(drive::Action),
    /// Discover peers by name using the Tailscale CLI.
    Devices,
    /// Share one folder until Ctrl+C. Local preview by default.
    Serve {
        folder: PathBuf,
        /// Listen on this machine's Tailscale IPv4 address.
        #[arg(long, conflicts_with = "bind")]
        tailscale: bool,
        /// Use a specific Tailscale or loopback IPv4 address.
        #[arg(long)]
        bind: Option<Ipv4Addr>,
        #[arg(long, default_value_t = 7433)]
        port: u16,
        /// Allow authenticated uploads and explicit replacements.
        #[arg(long)]
        write: bool,
        /// Add a desktop tray menu for this share.
        #[cfg(feature = "tray")]
        #[arg(long, conflicts_with = "desktop_child")]
        tray: bool,
        /// The desktop app owns a pipe for the lifetime of this share: closing
        /// it stops the share as Ctrl+C would.
        #[arg(long, hide = true)]
        desktop_child: bool,
    },
    /// List a remote folder.
    Ls {
        host: String,
        #[arg(default_value = "")]
        path: String,
    },
    /// Download a file to a new local file.
    Get {
        host: String,
        path: String,
        output: Option<PathBuf>,
    },
    /// Upload one file without replacing an existing file.
    Send {
        host: String,
        file: PathBuf,
        remote: Option<String>,
    },
    /// Copy new files from the share into a local folder, recursively.
    Sync {
        host: String,
        folder: PathBuf,
        /// Reverse direction and send local files to the share.
        #[arg(long)]
        push: bool,
        /// Exchange files and sync edits since the last successful comparison.
        #[arg(long,conflicts_with_all=["push","replace"])]
        two_way: bool,
        /// Update changed destination files. Never delete extras.
        #[arg(long)]
        replace: bool,
        /// Print the plan without writing files.
        #[arg(long)]
        dry_run: bool,
        /// Repeat after this many seconds, until Ctrl+C.
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..), conflicts_with="dry_run")]
        every: Option<u64>,
    },
}

fn check_ip(ip: Ipv4Addr) -> Result<()> {
    let [a, b, ..] = ip.octets();
    ensure!(
        ip.is_loopback() || (a == 100 && (64..128).contains(&b)),
        "use a Tailscale address (100.64.0.0/10) or loopback"
    );
    Ok(())
}

fn tailscale_ip() -> Result<Ipv4Addr> {
    let out = child::command("tailscale")
        .args(["ip", "-4"])
        .output()
        .context("install the tailscale CLI or specify --bind YOUR_TAILSCALE_IP")?;
    ensure!(
        out.status.success(),
        "tailscale ip -4 failed. Check that Tailscale is connected or use --bind"
    );
    Ok(String::from_utf8(out.stdout)?.trim().parse()?)
}

fn key(server: bool) -> Result<String> {
    let key = match std::env::var("JALANTOL_TOKEN") {
        Ok(key) => key,
        Err(std::env::VarError::NotPresent) if server => {
            let mut bytes = [0; 24];
            getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("{e}"))?;
            hex::encode(bytes)
        }
        Err(std::env::VarError::NotPresent) => {
            eprint!("Access key (input hidden): ");
            prompt::hidden()?.trim().to_owned()
        }
        Err(e) => return Err(e.into()),
    };
    ensure!(
        (32..=128).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric()),
        "use an access key of 32–128 ASCII letters and digits"
    );
    Ok(key)
}

fn main() -> Result<()> {
    let result = run(Cli::parse().action);
    match result {
        // A restarted share has a new key; say so instead of a bare 401.
        Err(e) if client::unauthorized(&e) => Err(anyhow::anyhow!(
            "{e:#}. A share makes a new key each time it starts: copy the current key from the host and try again"
        )),
        result => result,
    }
}

fn run(action: Action) -> Result<()> {
    use client::Peer;
    match action {
        #[cfg(feature = "drive")]
        Action::Drive(action) => drive::run(action),
        Action::Devices => devices::show(),
        Action::Serve {
            folder,
            tailscale,
            bind,
            port,
            write,
            #[cfg(feature = "tray")]
            tray,
            desktop_child,
        } => {
            let ip = if tailscale {
                tailscale_ip()?
            } else {
                bind.unwrap_or(Ipv4Addr::LOCALHOST)
            };
            check_ip(ip)?;
            let root = folder.canonicalize().context("select an existing folder")?;
            ensure!(root.is_dir(), "select a folder");
            let runtime = tokio::runtime::Runtime::new()?;
            let listener = runtime.block_on(tokio::net::TcpListener::bind((ip, port)))?;
            let paused = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let token = key(true)?;
            #[cfg(feature = "tray")]
            if tray {
                use std::sync::{Arc, atomic::AtomicBool, atomic::Ordering};
                let url = format!("http://{}/", listener.local_addr()?);
                let stop = Arc::new(tokio::sync::Notify::new());
                let quitting = Arc::new(AtomicBool::new(false));
                runtime.spawn({
                    let stop = stop.clone();
                    async move {
                        if tokio::signal::ctrl_c().await.is_ok() {
                            stop.notify_one();
                        }
                    }
                });
                let signal = {
                    let stop = stop.clone();
                    async move { stop.notified().await }
                };
                let server = server::serve(root, listener, token, write, paused.clone(), signal);
                let task = runtime.spawn({
                    let quitting = quitting.clone();
                    async move {
                        let result = server.await;
                        if !quitting.load(Ordering::Acquire) {
                            // Stopped by Ctrl+C or failed: leave the tray too.
                            if let Err(e) = &result {
                                eprintln!("{e:#}");
                            }
                            std::process::exit(i32::from(result.is_err()));
                        }
                        result
                    }
                });
                // Quitting from the tray stops the server gracefully, so open
                // uploads remove their temporary files before the process exits.
                return tray::run(folder, url, paused, move || {
                    quitting.store(true, Ordering::Release);
                    stop.notify_one();
                    if let Ok(Err(e)) = runtime.block_on(task) {
                        eprintln!("{e:#}");
                    }
                    runtime.shutdown_timeout(std::time::Duration::from_secs(5));
                });
            }
            let stop = async move {
                if desktop_child {
                    // Windows cannot send Ctrl+C to a windowless child, so the
                    // desktop app asks for a stop by closing our stdin.
                    let eof = tokio::task::spawn_blocking(|| {
                        let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
                    });
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => {}
                        _ = eof => {}
                    }
                } else {
                    let _ = tokio::signal::ctrl_c().await;
                }
            };
            let result =
                runtime.block_on(server::serve(root, listener, token, write, paused, stop));
            runtime.shutdown_timeout(std::time::Duration::from_secs(5));
            result
        }
        Action::Ls { host, path } => Peer::new(host)?.ls(&path),
        Action::Get { host, path, output } => Peer::new(host)?.get(&path, output),
        Action::Send { host, file, remote } => Peer::new(host)?.send(&file, remote),
        Action::Sync {
            host,
            folder,
            push,
            two_way,
            replace,
            dry_run,
            every,
        } => {
            // One sync at a time per folder, for as long as this process runs.
            let _lock = if dry_run {
                None
            } else {
                Some(client::SyncLock::acquire(&folder, push)?)
            };
            let peer = Peer::new(host)?;
            let mut failures = 0u32;
            let now = || chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
            loop {
                if every.is_some() {
                    eprintln!("[{}] Sync started", now());
                }
                match peer.sync(&folder, push, replace, dry_run, two_way) {
                    Ok(()) => failures = 0,
                    Err(e) if every.is_none() => return Err(e),
                    // Retrying with a key the host refuses cannot succeed.
                    Err(e) if client::unauthorized(&e) => return Err(e),
                    Err(e) => {
                        failures = failures.saturating_add(1);
                        eprintln!("[{}] Sync failed: {e:#}", now());
                    }
                }
                let Some(seconds) = every else { return Ok(()) };
                let wait = backoff(seconds, failures);
                let next = chrono::Local::now() + chrono::Duration::seconds(wait as i64);
                if failures > 0 {
                    eprintln!("Next attempt in {wait} s, at {}", next.format("%H:%M:%S"));
                } else {
                    eprintln!("Next sync at {}", next.format("%H:%M:%S"));
                }
                std::thread::sleep(std::time::Duration::from_secs(wait));
            }
        }
    }
}

/// The normal interval after success; doubling after each consecutive failure,
/// capped at 15 minutes (or the interval itself, if that is longer).
fn backoff(every: u64, failures: u32) -> u64 {
    if failures == 0 {
        return every;
    }
    every
        .saturating_mul(1 << failures.min(10))
        .min(every.max(900))
}

#[cfg(test)]
mod tests {
    #[test]
    fn backoff_is_capped() {
        assert_eq!(super::backoff(30, 0), 30);
        assert_eq!(super::backoff(30, 1), 60);
        assert_eq!(super::backoff(30, 3), 240);
        assert_eq!(super::backoff(30, 40), 900);
        assert_eq!(super::backoff(3600, 2), 3600);
    }
}
