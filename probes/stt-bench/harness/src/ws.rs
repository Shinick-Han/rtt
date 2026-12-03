use rustls::{ClientConfig, ClientConnection, StreamOwned, pki_types::ServerName};
use rustls_platform_verifier::ConfigVerifierExt;
use std::{io, net::TcpStream, sync::Once, time::Duration};
use tungstenite::{Error, client::IntoClientRequest, handshake::HandshakeError, http::HeaderName};

/// Upgraded WebSocket on a nonblocking TCP socket with platform-verified TLS.
pub type WssSocket = tungstenite::WebSocket<StreamOwned<ClientConnection, TcpStream>>;

fn build_tls_config() -> Result<ClientConfig, rustls::Error> {
    static PROVIDER: Once = Once::new();
    PROVIDER.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    ClientConfig::with_platform_verifier()
}

/// Perform a blocking WSS handshake, then switch to nonblocking streaming.
pub fn connect_wss(url: &str, headers: &[(&str, &str)]) -> Result<WssSocket, String> {
    let url = url::Url::parse(url).map_err(|e| e.to_string())?;
    if url.scheme() != "wss" {
        return Err("expected a wss:// URL".into());
    }
    let host = url
        .host_str()
        .ok_or("missing WSS host")?
        .trim_matches(['[', ']']);
    let server = ServerName::try_from(host.to_owned()).map_err(|e| e.to_string())?;
    // IntoClientRequest supplies Host, the upgrade headers and a fresh handshake key.
    let mut request = url
        .as_str()
        .into_client_request()
        .map_err(|_| "invalid WSS URL")?;
    for &(name, value) in headers {
        request.headers_mut().append(
            HeaderName::from_bytes(name.as_bytes()).map_err(|_| "invalid header name")?,
            value.parse().map_err(|_| "invalid header value")?,
        );
    }
    let config = build_tls_config().map_err(|e| e.to_string())?;
    let tls = ClientConnection::new(config.into(), server).map_err(|e| e.to_string())?;
    let io_error = |e: io::Error| e.to_string();
    let tcp = TcpStream::connect((host, url.port().unwrap_or(443))).map_err(io_error)?;
    tcp.set_nodelay(true).map_err(io_error)?;
    tcp.set_read_timeout(Some(Duration::from_secs(15)))
        .map_err(io_error)?;
    let (socket, _) =
        tungstenite::client(request, StreamOwned::new(tls, tcp)).map_err(|e| match e {
            HandshakeError::Failure(Error::Http(response)) => {
                format!("WSS handshake HTTP {}", response.status().as_u16())
            }
            HandshakeError::Failure(Error::Io(e)) => format!("WSS handshake I/O: {}", e.kind()),
            _ => "WSS upgrade failed".into(),
        })?;
    let tcp = socket.get_ref().get_ref();
    tcp.set_read_timeout(None).map_err(io_error)?;
    tcp.set_nonblocking(true).map_err(io_error)?;
    Ok(socket)
}

/// Whether a nonblocking read or flush should be retried later.
pub fn is_would_block(err: &Error) -> bool {
    matches!(err, Error::Io(e) if e.kind() == io::ErrorKind::WouldBlock)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_platform_tls() {
        assert!(build_tls_config().unwrap().enable_sni);
    }

    #[test]
    fn rejects_plaintext_before_connecting() {
        assert_eq!(
            connect_wss("ws://127.0.0.1:1/", &[]).unwrap_err(),
            "expected a wss:// URL"
        );
    }

    #[test]
    fn invalid_header_value_stays_private() {
        let err =
            connect_wss("wss://localhost/", &[("authorization", "private\nvalue")]).unwrap_err();
        assert_eq!(err, "invalid header value");
    }
}
