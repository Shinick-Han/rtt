use rustls::{pki_types::ServerName, ClientConfig, ClientConnection, StreamOwned};
use rustls_platform_verifier::ConfigVerifierExt;
use std::{io, net::TcpStream, sync::Once, time::Duration};
use tungstenite::{client::IntoClientRequest, handshake::HandshakeError, http::HeaderName, Error};

/// Upgraded WebSocket on a nonblocking TCP socket with platform-verified TLS.
pub(crate) type WssSocket = tungstenite::WebSocket<StreamOwned<ClientConnection, TcpStream>>;

pub(crate) fn build_tls_config() -> Result<ClientConfig, rustls::Error> {
    static PROVIDER: Once = Once::new();
    PROVIDER.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    ClientConfig::with_platform_verifier()
}

/// Perform a blocking WSS handshake, then switch to nonblocking streaming.
pub(crate) fn connect_wss(
    url: &str,
    headers: &[(&str, &str)],
) -> Result<WssSocket, WsConnectError> {
    let mut request = url.into_client_request().map_err(|_| "invalid WSS URL")?;
    let uri = request.uri();
    if uri.scheme_str() != Some("wss") {
        return Err("expected a wss:// URL".into());
    }
    let host = uri
        .host()
        .ok_or("missing WSS host")?
        .trim_matches(['[', ']'])
        .to_owned();
    let port = uri.port_u16().unwrap_or(443);
    let server = ServerName::try_from(host.clone()).map_err(|_| "invalid WSS hostname")?;
    for &(name, value) in headers {
        request.headers_mut().append(
            HeaderName::from_bytes(name.as_bytes()).map_err(|_| "invalid header name")?,
            value.parse().map_err(|_| "invalid header value")?,
        );
    }
    // tungstenite 0.26 traces the serialized upgrade request with its Authorization header.
    if log::log_enabled!(target: "tungstenite::handshake::client", log::Level::Trace) {
        return Err("disable tungstenite handshake tracing to connect securely".into());
    }
    let config = build_tls_config().map_err(|_| "invalid WSS configuration")?;
    let tls =
        ClientConnection::new(config.into(), server).map_err(|_| "invalid WSS configuration")?;
    let io_error = |e: io::Error| WsConnectError::Transient(format!("WSS I/O: {}", e.kind()));
    let tcp = TcpStream::connect((host.as_str(), port)).map_err(io_error)?;
    tcp.set_nodelay(true).map_err(io_error)?;
    tcp.set_read_timeout(Some(Duration::from_secs(15)))
        .map_err(io_error)?;
    let (socket, _) =
        tungstenite::client(request, StreamOwned::new(tls, tcp)).map_err(|e| match e {
            HandshakeError::Failure(Error::Http(response)) => {
                WsConnectError::status(response.status().as_u16())
            }
            HandshakeError::Failure(Error::Io(e)) => io_error(e),
            _ => "WSS upgrade failed".into(),
        })?;
    let tcp = socket.get_ref().get_ref();
    tcp.set_read_timeout(None).map_err(io_error)?;
    tcp.set_nonblocking(true).map_err(io_error)?;
    Ok(socket)
}

/// Whether a nonblocking read or flush should be retried later.
pub(crate) fn is_would_block(err: &Error) -> bool {
    matches!(err, Error::Io(e) if e.kind() == io::ErrorKind::WouldBlock)
}

#[derive(Debug, PartialEq)]
pub(crate) enum WsConnectError {
    MissingKey,
    AuthRejected(u16),
    Transient(String),
}

impl WsConnectError {
    pub(crate) fn status(code: u16) -> Self {
        match code {
            401 | 403 => Self::AuthRejected(code),
            _ => Self::Transient(format!("STT service returned status {code}")),
        }
    }
}

impl From<&str> for WsConnectError {
    fn from(reason: &str) -> Self {
        Self::Transient(reason.to_owned())
    }
}
