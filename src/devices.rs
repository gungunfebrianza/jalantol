use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr, SocketAddrV4},
};

/// Where the Mac app and Homebrew put the Tailscale CLI. launchd starts
/// scheduled syncs and login items with only /usr/bin:/bin:/usr/sbin:/sbin on
/// PATH, and the Mac app does not always link the CLI into a PATH folder.
#[cfg(target_os = "macos")]
const MAC_TAILSCALE: &[&str] = &[
    "/usr/local/bin/tailscale",
    "/opt/homebrew/bin/tailscale",
    "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
];

/// The Tailscale CLI: the first `tailscale` on PATH, then, on a Mac, the
/// places Tailscale installs it.
pub fn tailscale() -> std::process::Command {
    #[cfg(target_os = "macos")]
    let program = find_tailscale(std::env::var_os("PATH"), MAC_TAILSCALE, |p| p.is_file());
    #[cfg(not(target_os = "macos"))]
    let program = std::path::PathBuf::from("tailscale");
    crate::child::command(program)
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn find_tailscale(
    path: Option<std::ffi::OsString>,
    known: &[&str],
    exists: impl Fn(&std::path::Path) -> bool,
) -> std::path::PathBuf {
    let on_path = path
        .iter()
        .flat_map(std::env::split_paths)
        .map(|dir| dir.join("tailscale"));
    on_path
        .chain(known.iter().map(std::path::PathBuf::from))
        .find(|p| exists(p))
        .unwrap_or_else(|| "tailscale".into())
}

#[derive(Deserialize)]
struct Status {
    #[serde(rename = "Peer")]
    peers: Option<BTreeMap<String, Device>>,
}

#[derive(Deserialize)]
struct Device {
    #[serde(rename = "HostName")]
    host: String,
    #[serde(rename = "DNSName", default)]
    dns: String,
    #[serde(rename = "TailscaleIPs")]
    ips: Option<Vec<IpAddr>>,
    #[serde(rename = "Online", default)]
    online: bool,
}

impl Device {
    fn address(&self) -> Option<Ipv4Addr> {
        self.ips.as_ref()?.iter().find_map(|ip| match ip {
            IpAddr::V4(v) if !v.is_loopback() && crate::check_ip(*v).is_ok() => Some(*v),
            _ => None,
        })
    }
    fn name(&self) -> &str {
        self.dns
            .split('.')
            .next()
            .filter(|n| !n.is_empty())
            .unwrap_or(&self.host)
    }
}

fn discover() -> Result<Vec<Device>> {
    let output = tailscale()
        .args(["status", "--json"])
        .output()
        .context("install the tailscale CLI for device names, or use an IPv4 address")?;
    ensure!(
        output.status.success(),
        "could not read Tailscale devices. Check the Tailscale connection"
    );
    let status: Status = serde_json::from_slice(&output.stdout)?;
    let mut devices: Vec<_> = status
        .peers
        .unwrap_or_default()
        .into_values()
        .filter(|d| d.address().is_some())
        .collect();
    devices.sort_by(|a, b| b.online.cmp(&a.online).then_with(|| a.name().cmp(b.name())));
    Ok(devices)
}

fn format_devices_json(devices: &[Device]) -> Result<String> {
    let items: Vec<serde_json::Value> = devices
        .iter()
        .filter_map(|peer| {
            let ip = peer.address()?.to_string();
            Some(serde_json::json!({
                "name": peer.name(),
                "ip": ip,
                "online": peer.online,
            }))
        })
        .collect();
    Ok(serde_json::to_string(&items)?)
}

pub fn show(json: bool) -> Result<()> {
    let devices = discover()?;
    if json {
        println!("{}", format_devices_json(&devices)?);
        return Ok(());
    }
    println!("Tailscale peers (online status does not check whether Jalantol is running)");
    for peer in devices {
        println!(
            "{:8} {:16} {}",
            if peer.online { "online" } else { "offline" },
            peer.address().unwrap(),
            peer.name().escape_default()
        );
    }
    Ok(())
}

fn lookup(name: &str, devices: &[Device]) -> Result<Ipv4Addr> {
    let name = name.trim_end_matches('.');
    let mut matches = devices.iter().filter(|p| {
        [p.name(), &p.host, p.dns.trim_end_matches('.')]
            .iter()
            .any(|n| n.eq_ignore_ascii_case(name))
    });
    let device = matches
        .next()
        .context("unknown device. Run jalantol devices")?;
    ensure!(
        matches.next().is_none(),
        "ambiguous device name. Use its Tailscale IPv4 address"
    );
    device
        .address()
        .context("device has no Tailscale IPv4 address")
}

pub fn resolve(host: &str) -> Result<SocketAddrV4> {
    let (name, port) = match host.split_once(':') {
        Some((name, port)) => (name, port.parse::<u16>().context("invalid port")?),
        None => (host, 7433),
    };
    ensure!(
        port > 0 && !name.trim_matches('.').is_empty(),
        "invalid device or port"
    );
    let ip = match name.parse::<Ipv4Addr>() {
        Ok(ip) => ip,
        // Tailscale down on this machine: as unreachable as a sleeping host.
        Err(_) => lookup(
            name,
            &discover().map_err(|e| crate::client::unreachable_because(format!("{e:#}")))?,
        )?,
    };
    crate::check_ip(ip)?;
    Ok(SocketAddrV4::new(ip, port))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unique_tailnet_names_only() {
        let peer = || {
            serde_json::from_str::<Device>(r#"{"HostName":"Lab","DNSName":"spark.example.ts.net.","TailscaleIPs":["::1","100.64.1.2"]}"#).unwrap()
        };
        for name in ["lab", "Spark", "spark.example.ts.net"] {
            assert_eq!(
                lookup(name, &[peer()]).unwrap(),
                Ipv4Addr::new(100, 64, 1, 2)
            );
        }
        assert!(lookup("lab", &[peer(), peer()]).is_err());
        assert!(resolve("192.168.1.1").is_err());
        let json: serde_json::Value =
            serde_json::from_str(&format_devices_json(&[peer()]).unwrap()).unwrap();
        assert_eq!(json[0]["name"], "spark");
        assert_eq!(json[0]["ip"], "100.64.1.2");
    }

    /// PATH wins; without one (launchd), the known places are tried in order.
    #[test]
    fn finds_the_tailscale_cli() {
        use std::path::{Path, PathBuf};
        let known = [
            "/usr/local/bin/tailscale",
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        ];
        let path = std::env::join_paths(["/usr/bin", "/opt/tools"]).ok();
        let only = |p: &'static str| move |c: &Path| c == Path::new(p);
        assert_eq!(
            find_tailscale(path.clone(), &known, |c| c
                == Path::new("/opt/tools/tailscale")
                || c == Path::new(known[0])),
            PathBuf::from("/opt/tools/tailscale")
        );
        assert_eq!(
            find_tailscale(None, &known, only(known[1])),
            PathBuf::from(known[1])
        );
        assert_eq!(
            find_tailscale(path, &known, |_| false),
            PathBuf::from("tailscale")
        );
    }
}
