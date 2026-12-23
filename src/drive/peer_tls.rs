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

pub(super) struct Identity {
    pub clients: BTreeMap<String, reqwest::blocking::Client>,
    acceptor: TlsAcceptor,
    trusted: BTreeMap<Vec<u8>, String>,
    pub fingerprint: String,
}
fn digest(der: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(der))
}
pub(super) fn generate(path: &Path, ip: IpAddr) -> Result<()> {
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
    fs::create_dir(path.join("peers"))?;
    let mut file = fs::File::create_new(path.join("key.pem"))?;
    file.write_all(key.serialize_pem().as_bytes())?;
    fs::File::create_new(path.join("public.pem"))?.write_all(cert.pem().as_bytes())?;
    println!("Public certificate SHA-256 {}", digest(cert.der()));
    Ok(())
}
impl Identity {
    pub fn load(path: &Path, names: &[String]) -> Result<Self> {
        let cert = fs::read(path.join("public.pem"))?;
        let key = fs::read(path.join("key.pem"))?;
        let identity =
            reqwest::Identity::from_pem(&[cert.as_slice(), b"\n", key.as_slice()].concat())?;
        let own = CertificateDer::from_pem_slice(&cert)?;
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
        let fingerprint = digest(&own);
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_client_cert_verifier(verifier)
            .with_single_cert(vec![own], PrivateKeyDer::from_pem_slice(&key)?)?;
        Ok(Self {
            clients,
            acceptor: TlsAcceptor::from(Arc::new(config)),
            trusted,
            fingerprint,
        })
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
