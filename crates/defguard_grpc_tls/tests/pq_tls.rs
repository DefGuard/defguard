//! Post-quantum-only mTLS handshakes.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
};

use defguard_certs::{
    CertificateAuthority, CertificateInfo, Csr, PemLabel, der_to_pem, generate_key_pair,
};
use rcgen::DnType;
use rustls::{
    ClientConfig, NamedGroup, ProtocolVersion, RootCertStore,
    crypto::{CryptoProvider, SupportedKxGroup, aws_lc_rs},
    pki_types::{CertificateDer, PrivateKeyDer, ServerName},
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::watch,
};
use tokio_rustls::TlsConnector;
use tokio_stream::StreamExt;
use tonic::transport::server::TcpIncoming;

use defguard_grpc_tls::{
    certs::client_config,
    server::{pq_server_config, pq_tls_incoming},
};

const HOST: &str = "localhost";

struct Pki {
    ca: CertificateAuthority<'static>,
    server_cert_pem: String,
    server_key_pem: String,
    server_serial: String,
    client_cert_der: Vec<u8>,
    client_key_der: Vec<u8>,
}

fn pki() -> Pki {
    let ca = CertificateAuthority::new("Test CA", "test@example.com", 1).unwrap();
    let key = generate_key_pair().unwrap();
    let csr = Csr::new(&key, &[HOST.to_owned()], vec![(DnType::CommonName, HOST)]).unwrap();
    let cert = ca.sign_server_cert(&csr).unwrap();
    let client = ca.issue_core_client_cert("core").unwrap();
    Pki {
        server_cert_pem: der_to_pem(cert.der(), PemLabel::Certificate).unwrap(),
        server_key_pem: der_to_pem(&key.serialize_der(), PemLabel::PrivateKey).unwrap(),
        server_serial: CertificateInfo::from_der(cert.der()).unwrap().serial,
        client_cert_der: client.cert_der,
        client_key_der: client.key_der,
        ca,
    }
}

async fn start_server(pki: &Pki) -> SocketAddr {
    let config = pq_server_config(
        &pki.server_cert_pem,
        &pki.server_key_pem,
        pki.ca.cert_pem().unwrap(),
    )
    .unwrap();
    let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let mut incoming = pq_tls_incoming(TcpIncoming::from(listener), Arc::new(config));
    tokio::spawn(async move {
        // Keep connections open.
        let mut streams = Vec::new();
        while let Some(Ok(stream)) = incoming.next().await {
            streams.push(stream);
        }
    });
    addr
}

#[tokio::test]
async fn pq_client_negotiates_x25519mlkem768() {
    let pki = pki();
    let addr = start_server(&pki).await;
    let (_, certs_rx) = watch::channel(Arc::new(HashMap::from([(1, pki.server_serial.clone())])));
    let config = client_config(
        pki.ca.cert_der(),
        certs_rx,
        1,
        &pki.client_cert_der,
        &pki.client_key_der,
    )
    .unwrap();

    let tcp = TcpStream::connect(addr).await.unwrap();
    let stream = TlsConnector::from(Arc::new(config))
        .connect(ServerName::try_from(HOST).unwrap(), tcp)
        .await
        .expect("PQ handshake should succeed");
    let (_, conn) = stream.get_ref();
    assert_eq!(
        conn.negotiated_key_exchange_group()
            .map(SupportedKxGroup::name),
        Some(NamedGroup::X25519MLKEM768)
    );
    assert_eq!(conn.protocol_version(), Some(ProtocolVersion::TLSv1_3));
}

#[tokio::test]
async fn classical_client_is_rejected() {
    let pki = pki();
    let addr = start_server(&pki).await;
    let provider = CryptoProvider {
        kx_groups: vec![aws_lc_rs::kx_group::X25519],
        ..aws_lc_rs::default_provider()
    };
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from(pki.ca.cert_der().to_vec()))
        .unwrap();
    let config = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_client_auth_cert(
            vec![CertificateDer::from(pki.client_cert_der.clone())],
            PrivateKeyDer::try_from(pki.client_key_der.clone()).unwrap(),
        )
        .unwrap();

    let tcp = TcpStream::connect(addr).await.unwrap();
    TlsConnector::from(Arc::new(config))
        .connect(ServerName::try_from(HOST).unwrap(), tcp)
        .await
        .expect_err("classical key exchange must be refused");
}
