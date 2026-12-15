use http::Uri;
use hyper_rustls::MaybeHttpsStream;
use tracing::debug;

fn log_tls_session<T>(conn: &MaybeHttpsStream<T>, uri: &Uri) {
    let MaybeHttpsStream::Https(stream) = conn else {
        return;
    };
    let (_, conn) = stream.inner().get_ref();
    debug!(
        "TLS session with {uri}: version={:?}, cipher_suite={:?}, key_exchange={:?}, alpn={:?}",
        conn.protocol_version(),
        conn.negotiated_cipher_suite().map(|suite| suite.suite()),
        conn.negotiated_key_exchange_group()
            .map(rustls::crypto::SupportedKxGroup::name),
        conn.alpn_protocol().map(String::from_utf8_lossy),
    );
}

/// Rewrites the request URI scheme to https for the TLS connector.
///
/// Tonic expects an http URI for its endpoint, but a custom connector performs
/// the TLS handshake and requires https to select the TLS path.
/// Also logs the negotiated TLS parameters at debug level after each handshake.
#[derive(Clone, Debug)]
pub struct HttpsSchemeConnector<C> {
    inner: C,
}

impl<C> HttpsSchemeConnector<C> {
    pub const fn new(inner: C) -> Self {
        Self { inner }
    }
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;

impl<C, T> tower_service::Service<Uri> for HttpsSchemeConnector<C>
where
    C: tower_service::Service<Uri, Response = MaybeHttpsStream<T>, Error = BoxError>
        + Clone
        + Send
        + 'static,
    C::Future: Send,
{
    type Error = BoxError;
    type Future = std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Self::Response, Self::Error>> + Send>,
    >;
    type Response = C::Response;

    fn poll_ready(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx).map_err(Into::into)
    }

    fn call(&mut self, uri: Uri) -> Self::Future {
        let mut parts = uri.into_parts();
        parts.scheme = Some(http::uri::Scheme::HTTPS);
        let https_uri = match Uri::from_parts(parts) {
            Ok(uri) => uri,
            Err(err) => {
                return Box::pin(async move { Err(err.into()) });
            }
        };
        let mut inner = self.inner.clone();
        Box::pin(async move {
            let conn = inner.call(https_uri.clone()).await?;
            log_tls_session(&conn, &https_uri);
            Ok(conn)
        })
    }
}
