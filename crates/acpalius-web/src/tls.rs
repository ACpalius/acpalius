//! HTTPS for the panel while it has no name of its own and so listens on the
//! network itself. The certificate is the server's own (self-signed, made by
//! the installer); it is there to encrypt. A plain `http://` request on the
//! same port is sent to `https://`.

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio_rustls::server::TlsStream;

use crate::auth::limit::address_key;

/// The first byte of a TLS handshake record.
const HANDSHAKE: u8 = 0x16;
const OPENING: Duration = Duration::from_secs(10);
/// Connections still opening at one time.
const OPENING_LIMIT: usize = 128;
/// And of those, from one address.
const OPENING_PER_ADDRESS: usize = 8;

/// Connections still opening, by address.
type Opening = Arc<Mutex<HashMap<String, usize>>>;

/// One place among those of an address, given back when dropped.
struct Place(Opening, String);

impl Place {
    fn take(opening: &Opening, address: String) -> Option<Self> {
        let mut open = opening.lock().unwrap_or_else(PoisonError::into_inner);
        let count = open.entry(address.clone()).or_default();
        if *count >= OPENING_PER_ADDRESS {
            return None;
        }
        *count += 1;
        Some(Self(opening.clone(), address))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = open.get_mut(&self.1) {
            *count -= 1;
            if *count == 0 {
                open.remove(&self.1);
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    #[error("the panel's certificate cannot be read: {0}")]
    Pem(#[from] tokio_rustls::rustls::pki_types::pem::Error),
    #[error("the panel's certificate is not usable: {0}")]
    Config(#[from] tokio_rustls::rustls::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// The certificate and key in `directory`, ready to accept with.
pub fn acceptor(directory: &Path) -> Result<TlsAcceptor, TlsError> {
    let chain = CertificateDer::pem_file_iter(directory.join("fullchain.pem"))?
        .collect::<Result<Vec<_>, _>>()?;
    let key = PrivateKeyDer::from_pem_file(directory.join("privkey.pem"))?;
    // The same provider as the rest of the panel: the newer one needs a C
    // toolchain to build.
    #[allow(deprecated)]
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(chain, key)?;
    Ok(TlsAcceptor::from(Arc::new(config)))
}

pub struct TlsListener {
    opened: mpsc::Receiver<(TlsStream<TcpStream>, SocketAddr)>,
    local: SocketAddr,
}

impl TlsListener {
    /// Handshakes run on their own tasks, so a slow client holds up nobody.
    pub fn new(listener: TcpListener, acceptor: TlsAcceptor) -> io::Result<Self> {
        let local = listener.local_addr()?;
        let (send, opened) = mpsc::channel(OPENING_LIMIT);
        let limit = Arc::new(Semaphore::new(OPENING_LIMIT));
        let opening = Opening::default();
        tokio::spawn(async move {
            while !send.is_closed() {
                let Ok(permit) = limit.clone().acquire_owned().await else {
                    break;
                };
                match listener.accept().await {
                    Ok((stream, peer)) => {
                        let address = address_key(&peer.ip().to_string());
                        let Some(place) = Place::take(&opening, address) else {
                            continue;
                        };
                        let (acceptor, send) = (acceptor.clone(), send.clone());
                        tokio::spawn(async move {
                            let _permit = permit;
                            let opened =
                                tokio::time::timeout(OPENING, open(stream, acceptor)).await;
                            drop(place);
                            match opened {
                                Ok(Ok(Some(stream))) => {
                                    // Nobody left to serve it when this fails.
                                    let _ = send.send((stream, peer)).await;
                                }
                                Ok(Err(error)) => tracing::debug!(%error, "no TLS connection"),
                                Ok(Ok(None)) | Err(_) => {}
                            }
                        });
                    }
                    Err(error) => {
                        tracing::warn!(%error, "accept failed");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
        });
        Ok(Self { opened, local })
    }
}

/// `None` when the client spoke plain HTTP and was told where to go.
async fn open(
    mut stream: TcpStream,
    acceptor: TlsAcceptor,
) -> io::Result<Option<TlsStream<TcpStream>>> {
    let mut first = [0u8];
    if stream.peek(&mut first).await? == 0 {
        return Ok(None);
    }
    if first[0] == HANDSHAKE {
        return Ok(Some(acceptor.accept(stream).await?));
    }
    let mut request = [0u8; 2048];
    let length = stream.read(&mut request).await?;
    let answer = redirect(&String::from_utf8_lossy(&request[..length]));
    stream.write_all(answer.as_bytes()).await?;
    stream.shutdown().await?;
    Ok(None)
}

/// Where a plain request is sent. Only characters of a host, path and query
/// are taken from it, so nothing is carried into the answer's headers.
fn redirect(request: &str) -> String {
    let path = request
        .split_ascii_whitespace()
        .nth(1)
        .filter(|path| path.starts_with('/') && path.bytes().all(|b| b.is_ascii_graphic()))
        .unwrap_or("/");
    let host = request
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("host").then(|| value.trim())
        })
        .filter(|host| {
            !host.is_empty()
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
        });
    match host {
        Some(host) => format!(
            "HTTP/1.1 301 Moved Permanently\r\nLocation: https://{host}{path}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        ),
        None => "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
    }
}

impl axum::serve::Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.opened.recv().await {
            Some(opened) => opened,
            // The accepting task never ends while this half is held.
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        Ok(self.local)
    }
}

#[cfg(test)]
mod tests {
    use super::redirect;

    #[test]
    fn a_plain_request_is_sent_to_https() {
        let answer = redirect("GET /setup?token=ab HTTP/1.1\r\nHost: 203.0.113.7:8870\r\n\r\n");
        assert!(answer.contains("Location: https://203.0.113.7:8870/setup?token=ab\r\n"));
        assert!(redirect("GET / HTTP/1.1\r\nHost: a b\r\n\r\n").starts_with("HTTP/1.1 400"));
        assert!(redirect("junk").starts_with("HTTP/1.1 400"));
    }
}
