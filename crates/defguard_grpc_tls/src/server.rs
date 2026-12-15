//! Server-side mTLS utilities for gateway and proxy gRPC servers.

use std::{io, sync::Arc, time::Duration};

use rustls::{
    ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    server::WebPkiClientVerifier,
};
use tokio::{
    net::TcpStream,
    sync::mpsc,
    time::{sleep, timeout},
};
use tokio_rustls::{TlsAcceptor, server::TlsStream};
use tokio_stream::{StreamExt, wrappers::ReceiverStream};
use tonic::{
    Request, Status,
    transport::server::{TcpConnectInfo, TcpIncoming, TlsConnectInfo},
};
use tracing::warn;
use x509_parser::prelude::*;

use crate::certs::{
    CertConfigError, PQ_PROTOCOL_VERSIONS, PQ_PROVIDER, root_store_from_ca, tls_err,
};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
// Avoids a busy loop on persistent accept errors such as EMFILE.
const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_millis(100);
const INCOMING_QUEUE: usize = 64;

/// mTLS server config for gateway/proxy gRPC: TLS 1.3 and X25519MLKEM768 only.
/// Serve it with [`pq_tls_incoming`].
pub fn pq_server_config(
    component_cert_pem: impl AsRef<[u8]>,
    component_key_pem: impl AsRef<[u8]>,
    ca_cert_pem: impl AsRef<[u8]>,
) -> Result<ServerConfig, CertConfigError> {
    let provider = Arc::clone(&PQ_PROVIDER);

    let ca_certs = CertificateDer::pem_slice_iter(ca_cert_pem.as_ref())
        .collect::<Result<Vec<_>, _>>()
        .map_err(tls_err("invalid CA certificate PEM"))?;
    let roots = Arc::new(root_store_from_ca(ca_certs)?);
    let client_verifier = WebPkiClientVerifier::builder_with_provider(roots, Arc::clone(&provider))
        .build()
        .map_err(tls_err("client verifier error"))?;

    let cert_chain = CertificateDer::pem_slice_iter(component_cert_pem.as_ref())
        .collect::<Result<Vec<_>, _>>()
        .map_err(tls_err("invalid component certificate PEM"))?;
    let key = PrivateKeyDer::from_pem_slice(component_key_pem.as_ref())
        .map_err(tls_err("invalid component key PEM"))?;

    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(PQ_PROTOCOL_VERSIONS)
        .map_err(tls_err("protocol version error"))?
        .with_client_cert_verifier(client_verifier)
        .with_single_cert(cert_chain, key)
        .map_err(tls_err("server certificate error"))?;
    config.alpn_protocols = vec![b"h2".to_vec()];
    Ok(config)
}

/// TLS stream for tonic's `serve_with_incoming`. Handshakes run concurrently; failures are
/// logged and dropped. Set TCP options on `incoming`, as `Server`'s are ignored here.
#[must_use]
pub fn pq_tls_incoming(
    mut incoming: TcpIncoming,
    config: Arc<ServerConfig>,
) -> ReceiverStream<Result<TlsStream<TcpStream>, io::Error>> {
    let acceptor = TlsAcceptor::from(config);
    let (tx, rx) = mpsc::channel(INCOMING_QUEUE);
    tokio::spawn(async move {
        loop {
            let tcp = tokio::select! {
                () = tx.closed() => break,
                next = incoming.next() => match next {
                    Some(Ok(tcp)) => tcp,
                    Some(Err(err)) => {
                        warn!("Failed to accept gRPC connection: {err}");
                        sleep(ACCEPT_ERROR_BACKOFF).await;
                        continue;
                    }
                    None => break,
                },
            };
            tokio::spawn(handshake(acceptor.clone(), tcp, tx.clone()));
        }
    });
    ReceiverStream::new(rx)
}

async fn handshake(
    acceptor: TlsAcceptor,
    tcp: TcpStream,
    tx: mpsc::Sender<Result<TlsStream<TcpStream>, io::Error>>,
) {
    let addr = tcp
        .peer_addr()
        .map_or_else(|_| "unknown peer".to_owned(), |addr| addr.to_string());
    match timeout(HANDSHAKE_TIMEOUT, acceptor.accept(tcp)).await {
        Ok(Ok(stream)) => {
            // Fails only once the server has stopped.
            let _ = tx.send(Ok(stream)).await;
        }
        Ok(Err(err)) => warn!("TLS handshake with {addr} failed: {err}"),
        Err(_) => warn!("TLS handshake with {addr} timed out"),
    }
}

/// Returns a tonic interceptor closure that enforces the Core client certificate serial.
///
/// On every incoming RPC the interceptor:
/// 1. Reads the peer certificate from [`TlsConnectInfo`] (populated by tonic's TLS stack).
/// 2. Parses its serial via `x509_parser`.
/// 3. Rejects the request with [`Status::unauthenticated`] if the serial does not match
///    `expected_serial` (case-insensitive, colon-separated hex comparison).
///
/// When `expected_serial` is `None` the check is skipped entirely, which allows the
/// same service builder chain to be used in plain-HTTP (no-TLS) development mode.
///
/// # Usage
///
/// Place this interceptor **outermost** in the `ServiceBuilder` chain so that
/// authentication runs before any other middleware:
///
/// ```rust,ignore
/// ServiceBuilder::new()
///     .layer(tonic::service::interceptor(certificate_serial_interceptor(serial)))
///     .layer(/* version layer */)
///     .service(/* gRPC service */)
/// ```
pub fn certificate_serial_interceptor(
    expected_serial: String,
) -> impl Fn(Request<()>) -> Result<Request<()>, Status> + Clone + Send + 'static {
    move |req| {
        let certs = req
            .extensions()
            .get::<TlsConnectInfo<TcpConnectInfo>>()
            .and_then(tonic::transport::server::TlsConnectInfo::peer_certs)
            .ok_or_else(|| Status::unauthenticated("Missing client certificate"))?;

        let der = certs
            .first()
            .ok_or_else(|| Status::unauthenticated("Empty client certificate chain"))?;

        let (_, cert) = parse_x509_certificate(der)
            .map_err(|_| Status::unauthenticated("Invalid client certificate"))?;

        let peer_serial = cert.tbs_certificate.raw_serial_as_string();

        if !peer_serial.eq_ignore_ascii_case(&expected_serial) {
            return Err(Status::unauthenticated(
                "Client certificate serial mismatch",
            ));
        }

        Ok(req)
    }
}
