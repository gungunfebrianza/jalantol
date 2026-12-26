//! Opt-in mutual TLS for the Drive peer endpoint. Each peer is a separate trust domain.
use super::*;
use hyper_util::{rt::TokioIo, service::TowerToHyperService};
use std::{
    net::{IpAddr, SocketAddr},
    path::Path,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self, RootCertStore,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    },
};

#[derive(Clone, Debug, Serialize)]
pub(super) struct CertSummary {
    pub name: String,
    pub fingerprint: String,
    pub expires_at: Option<i64>,
    pub expiring_soon: bool,
    pub expired: bool,
}

pub(super) const CERT_WARN_SECS: i64 = 30 * 86400;

pub(super) struct Identity {
    pub clients: BTreeMap<String, reqwest::blocking::Client>,
    acceptor: TlsAcceptor,
    trusted: BTreeMap<Vec<u8>, String>,
    pub fingerprint: String,
    certs: Vec<(String, String, Option<i64>)>,
}
fn digest(der: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(der))
}

/// Reads one DER TLV (tag, value slice, remaining bytes) without allocating.
fn der_tlv(input: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let &tag = input.first()?;
    let &first = input.get(1)?;
    let (len, rest) = if first & 0x80 == 0 {
        (first as usize, input.get(2..)?)
    } else {
        let count = (first & 0x7f) as usize;
        if count == 0 || count > 4 {
            return None;
        }
        let len_bytes = input.get(2..2 + count)?;
        let mut len = 0usize;
        for &b in len_bytes {
            len = (len << 8) | (b as usize);
        }
        (len, input.get(2 + count..)?)
    };
    let value = rest.get(..len)?;
    let tail = rest.get(len..)?;
    Some((tag, value, tail))
}

fn parse_asn1_time(tag: u8, bytes: &[u8]) -> Option<i64> {
    let s = std::str::from_utf8(bytes).ok()?;
    let s = s.strip_suffix('Z')?;
    // Strip optional fractional seconds (valid in GeneralizedTime).
    let s = s.split('.').next()?;
    let digits = |range: std::ops::Range<usize>| s.get(range)?.parse::<u32>().ok();
    let (year, rest) = match tag {
        0x17 if s.len() == 12 => {
            let yy = digits(0..2)? as i32;
            (if yy >= 50 { 1900 + yy } else { 2000 + yy }, 2)
        }
        0x18 if s.len() == 14 => (digits(0..4)? as i32, 4),
        _ => return None,
    };
    let month = digits(rest..rest + 2)?;
    let day = digits(rest + 2..rest + 4)?;
    let hour = digits(rest + 4..rest + 6)?;
    let min = digits(rest + 6..rest + 8)?;
    let sec = digits(rest + 8..rest + 10)?;
    let dt = chrono::NaiveDate::from_ymd_opt(year, month, day)?.and_hms_opt(hour, min, sec)?;
    Some(dt.and_utc().timestamp())
}

/// Extracts X.509 `Validity.notAfter` as a Unix timestamp from a DER certificate.
pub(super) fn cert_not_after(der: &[u8]) -> Option<i64> {
    let (0x30, cert_body, _) = der_tlv(der)? else {
        return None;
    };
    let (0x30, mut tbs, _) = der_tlv(cert_body)? else {
        return None;
    };
    // Optional explicit [0] version.
    if let Some((0xA0, _, rest)) = der_tlv(tbs) {
        tbs = rest;
    }
    // serialNumber, signature, issuer
    for _ in 0..3 {
        let (_, _, rest) = der_tlv(tbs)?;
        tbs = rest;
    }
    // validity SEQUENCE { notBefore, notAfter }
    let (0x30, validity, _) = der_tlv(tbs)? else {
        return None;
    };
    let (_, _, after_not_before) = der_tlv(validity)?;
    let (tag, not_after, _) = der_tlv(after_not_before)?;
    parse_asn1_time(tag, not_after)
}

fn summarize_fields(
    name: String,
    fingerprint: String,
    expires_at: Option<i64>,
    now_ts: i64,
) -> CertSummary {
    let expired = expires_at.is_some_and(|exp| exp <= now_ts);
    let expiring_soon =
        expires_at.is_some_and(|exp| exp > now_ts && exp - now_ts <= CERT_WARN_SECS);
    CertSummary {
        name,
        fingerprint,
        expires_at,
        expiring_soon,
        expired,
    }
}

fn summarize_cert(name: String, der: &[u8], now_ts: i64) -> CertSummary {
    summarize_fields(name, digest(der), cert_not_after(der), now_ts)
}

/// Reads local `public.pem` and every `peers/*.pem` certificate in a TLS identity directory.
pub(super) fn inspect_dir(path: &Path) -> Result<Vec<CertSummary>> {
    let now_ts = now();
    let mut certs = Vec::new();
    let own = CertificateDer::from_pem_file(path.join("public.pem"))
        .context("Missing or malformed local public.pem")?;
    certs.push(summarize_cert("local".into(), &own, now_ts));
    let peers_dir = path.join("peers");
    if peers_dir.is_dir() {
        let mut entries: Vec<PathBuf> = fs::read_dir(&peers_dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|ext| ext == "pem"))
            .collect();
        entries.sort();
        for file in entries {
            let stem = file
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("peer")
                .trim_end_matches(".pem");
            let label = match stem.strip_suffix(".next") {
                Some(base) => format!("{base} (next)"),
                None => stem.to_owned(),
            };
            let der = CertificateDer::from_pem_file(&file)
                .with_context(|| format!("Malformed peer certificate {}", file.display()))?;
            certs.push(summarize_cert(label, &der, now_ts));
        }
    }
    Ok(certs)
}

fn write_private_new(path: &Path, data: &[u8]) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        file.write_all(data)?;
        file.sync_all()?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        #[cfg(windows)]
        crate::service::restrict_windows_acl(path);
        Ok(())
    }
}

pub(super) fn generate(path: &Path, ip: IpAddr, valid_days: Option<u32>) -> Result<()> {
    use chrono::Datelike;
    use rcgen::{CertificateParams, DnType, ExtendedKeyUsagePurpose, KeyPair};
    let mut params = CertificateParams::new(vec![ip.to_string()])?;
    params.distinguished_name.push(
        DnType::CommonName,
        format!("Jalantol-{}", hex::encode(auth::random::<12>()?)),
    );
    params.extended_key_usages = vec![
        ExtendedKeyUsagePurpose::ServerAuth,
        ExtendedKeyUsagePurpose::ClientAuth,
    ];
    if let Some(days) = valid_days {
        ensure!((1..=3650).contains(&days), "--valid-days must be 1–3650");
        let end = chrono::Utc::now() + chrono::Duration::days(i64::from(days));
        params.not_after = rcgen::date_time_ymd(end.year(), end.month() as u8, end.day() as u8);
    }
    let key = KeyPair::generate()?;
    let cert = params.self_signed(&key)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    #[cfg(not(unix))]
    builder.recursive(false);
    builder
        .create(path)
        .context("Use a new private identity directory")?;
    #[cfg(windows)]
    crate::service::restrict_windows_acl(path);
    fs::create_dir(path.join("peers"))?;
    write_private_new(&path.join("key.pem"), key.serialize_pem().as_bytes())?;
    fs::File::create_new(path.join("public.pem"))?.write_all(cert.pem().as_bytes())?;
    println!("Public certificate SHA-256 {}", digest(cert.der()));
    if let Some(exp) = cert_not_after(cert.der())
        && valid_days.is_some()
        && let Some(dt) = chrono::DateTime::from_timestamp(exp, 0)
    {
        println!("Valid until {}", dt.format("%Y-%m-%d UTC"));
    }
    Ok(())
}
impl Identity {
    pub fn load(path: &Path, names: &[String]) -> Result<Self> {
        let cert = fs::read(path.join("public.pem"))?;
        let key = fs::read(path.join("key.pem"))?;
        let identity =
            reqwest::Identity::from_pem(&[cert.as_slice(), b"\n", key.as_slice()].concat())?;
        let own = CertificateDer::from_pem_slice(&cert)?;
        let fingerprint = digest(&own);
        let mut certs = vec![("local".into(), fingerprint.clone(), cert_not_after(&own))];
        let mut roots = RootCertStore::empty();
        let mut clients = BTreeMap::new();
        let mut trusted = BTreeMap::new();
        for name in names {
            let mut client = reqwest::blocking::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .use_rustls_tls()
                .tls_built_in_root_certs(false)
                .https_only(true)
                .identity(identity.clone())
                .connect_timeout(Duration::from_secs(8));
            for suffix in ["pem", "next.pem"] {
                let file = path.join("peers").join(format!("{name}.{suffix}"));
                if suffix == "next.pem" && !file.try_exists()? {
                    continue;
                }
                let der = CertificateDer::from_pem_file(&file).with_context(|| {
                    format!("Missing or malformed public certificate for {name}")
                })?;
                ensure!(
                    der != own && trusted.insert(der.to_vec(), name.clone()).is_none(),
                    "Each peer must use a distinct certificate"
                );
                let label = if suffix == "next.pem" {
                    format!("{name} (next)")
                } else {
                    name.clone()
                };
                certs.push((label, digest(&der), cert_not_after(&der)));
                roots.add(der.clone())?;
                client = client.add_root_certificate(reqwest::Certificate::from_der(&der)?);
            }
            clients.insert(name.clone(), client.build()?);
        }
        // Use the same provider as reqwest/rustls-tls on the supported desktop and ARM targets.
        #[allow(
            deprecated,
            reason = "rustls 0.23 still exposes the ring provider through this API"
        )]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
            Arc::new(roots),
            provider.clone(),
        )
        .build()?;
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_client_cert_verifier(verifier)
            .with_single_cert(vec![own], PrivateKeyDer::from_pem_slice(&key)?)?;
        Ok(Self {
            clients,
            acceptor: TlsAcceptor::from(Arc::new(config)),
            trusted,
            fingerprint,
            certs,
        })
    }

    /// Evaluates certificate expiry against `now_ts` dynamically so long-running
    /// agents surface upcoming expirations without needing a restart.
    pub fn cert_summaries_at(&self, now_ts: i64) -> Vec<CertSummary> {
        self.certs
            .iter()
            .map(|(name, fp, exp)| summarize_fields(name.clone(), fp.clone(), *exp, now_ts))
            .collect()
    }

    pub fn cert_summaries(&self) -> Vec<CertSummary> {
        self.cert_summaries_at(now())
    }
}
#[derive(Clone)]
pub(super) struct Verified(pub String);
pub(super) async fn serve(
    listener: tokio::net::TcpListener,
    hub: Arc<Hub>,
    routes: axum::Router,
) -> Result<()> {
    let slots = Arc::new(tokio::sync::Semaphore::new(64));
    loop {
        let (tcp, addr) = listener.accept().await?;
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            continue;
        };
        let hub = hub.clone();
        let routes = routes.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let Some(tls) = hub.runtime.tls.as_ref() else {
                return;
            };
            let Ok(Ok(stream)) =
                tokio::time::timeout(Duration::from_secs(8), tls.acceptor.accept(tcp)).await
            else {
                return;
            };
            let Some(peer) = stream
                .get_ref()
                .1
                .peer_certificates()
                .and_then(|c| c.first())
                .and_then(|der| tls.trusted.get(der.as_ref()))
            else {
                return;
            };
            let service = routes
                .layer(axum::Extension(axum::extract::ConnectInfo::<SocketAddr>(
                    addr,
                )))
                .layer(axum::Extension(Verified(peer.clone())));
            let _ = hyper::server::conn::http1::Builder::new()
                .keep_alive(false)
                .timer(hyper_util::rt::TokioTimer::new())
                .header_read_timeout(Duration::from_secs(12))
                .serve_connection(TokioIo::new(stream), TowerToHyperService::new(service))
                .await;
        });
    }
}
