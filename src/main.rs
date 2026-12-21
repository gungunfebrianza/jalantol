mod client;
mod files;
mod server;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use std::{io, net::Ipv4Addr, path::PathBuf, process::Command};

#[derive(Parser)]
#[command(
    version,
    about,
    after_help = "HOST is a Tailscale IPv4 address or 127.0.0.1, optionally followed by :PORT (default 7433). Clients read JALANTOL_TOKEN or prompt for the access key."
)]
struct Cli {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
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
    let out = Command::new("tailscale")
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
            eprint!("Access key (visible input): ");
            let mut line = String::new();
            io::stdin().read_line(&mut line)?;
            line.trim().to_owned()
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
    use client::Peer;
    match Cli::parse().action {
        Action::Serve {
            folder,
            tailscale,
            bind,
            port,
            write,
        } => {
            let ip = if tailscale {
                tailscale_ip()?
            } else {
                bind.unwrap_or(Ipv4Addr::LOCALHOST)
            };
            check_ip(ip)?;
            let root = folder.canonicalize().context("select an existing folder")?;
            ensure!(root.is_dir(), "select a folder");
            tokio::runtime::Runtime::new()?.block_on(server::serve(
                root,
                (ip, port),
                key(true)?,
                write,
            ))
        }
        Action::Ls { host, path } => Peer::new(host)?.ls(&path),
        Action::Get { host, path, output } => Peer::new(host)?.get(&path, output),
        Action::Send { host, file, remote } => Peer::new(host)?.send(&file, remote),
        Action::Sync {
            host,
            folder,
            push,
            replace,
            dry_run,
            every,
        } => {
            let peer = Peer::new(host)?;
            loop {
                peer.sync(&folder, push, replace, dry_run)?;
                let Some(seconds) = every else { return Ok(()) };
                std::thread::sleep(std::time::Duration::from_secs(seconds));
            }
        }
    }
}
