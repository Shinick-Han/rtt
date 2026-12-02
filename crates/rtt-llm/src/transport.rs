//! Cancellable `ureq` 3.x transport wrapper (implementation plan U5).
//!
//! Wraps the underlying TCP transport before TLS so every blocking socket read
//! (TLS handshake, HTTP response headers, response body, and SSE chunks) slices
//! its read timeout into short intervals (`CANCEL_POLL_SLICE`) and checks the
//! calling thread's [`CancelToken`]. This guarantees cancellation returns
//! [`rtt_core::LlmError::Cancelled`] well within 2 seconds while preserving
//! `ureq`'s keep-alive connection pool for normal requests.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use rtt_core::CancelToken;
use ureq::tls::{RootCerts, TlsConfig};
use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::time::Duration as UreqDuration;
use ureq::unversioned::transport::{
    Buffers, ConnectProxyConnector, ConnectionDetails, Connector, NextTimeout, RustlsConnector,
    TcpConnector, Transport,
};
use ureq::{Agent, Error, Timeout};

/// Maximum duration a single transport read blocks before re-checking [`CancelToken`].
const CANCEL_POLL_SLICE: Duration = Duration::from_millis(200);

/// Marker error returned by [`CancellableTransport`] when a request is cancelled.
#[derive(Debug)]
pub(crate) struct RequestCancelled;

impl fmt::Display for RequestCancelled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("request cancelled")
    }
}

impl std::error::Error for RequestCancelled {}

fn cancelled_error() -> Error {
    Error::Other(Box::new(RequestCancelled))
}

/// Checks whether a `ureq::Error` was caused by [`RequestCancelled`].
pub(crate) fn is_cancelled_ureq_error(err: &Error) -> bool {
    match err {
        Error::Other(inner) => inner.is::<RequestCancelled>(),
        Error::Io(io_err) => is_cancelled_io_error(io_err),
        _ => false,
    }
}

/// Checks whether a `std::io::Error` wraps [`RequestCancelled`].
pub(crate) fn is_cancelled_io_error(err: &std::io::Error) -> bool {
    let Some(inner) = err.get_ref() else {
        return false;
    };
    if inner.is::<RequestCancelled>() {
        return true;
    }
    if let Some(ureq_err) = inner.downcast_ref::<Error>() {
        return is_cancelled_ureq_error(ureq_err);
    }
    false
}

/// Per-thread state for an in-flight call on a specific `OpenAiClient` instance.
#[derive(Debug)]
struct ThreadCallState {
    cancel: CancelToken,
    opened_fresh: bool,
}

/// Instance-scoped registry mapping active worker threads to their [`CancelToken`]
/// and connection-reuse metadata. Contains no global mutable state (C-RT-5).
#[derive(Debug, Default, Clone)]
pub(crate) struct ActiveCalls {
    map: Arc<Mutex<HashMap<ThreadId, ThreadCallState>>>,
}

impl ActiveCalls {
    pub(crate) fn register(&self, cancel: CancelToken) -> ActiveCallGuard {
        let tid = thread::current().id();
        let mut guard = self.map.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(
            tid,
            ThreadCallState {
                cancel,
                opened_fresh: false,
            },
        );
        ActiveCallGuard {
            active: self.clone(),
            tid,
        }
    }

    pub(crate) fn reset_opened_fresh(&self) {
        let tid = thread::current().id();
        let mut guard = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(state) = guard.get_mut(&tid) {
            state.opened_fresh = false;
        }
    }

    pub(crate) fn mark_opened_fresh(&self) {
        let tid = thread::current().id();
        let mut guard = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(state) = guard.get_mut(&tid) {
            state.opened_fresh = true;
        }
    }

    pub(crate) fn was_opened_fresh(&self) -> bool {
        let tid = thread::current().id();
        let guard = self.map.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(&tid).is_some_and(|s| s.opened_fresh)
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        let tid = thread::current().id();
        let guard = self.map.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(&tid).is_some_and(|s| s.cancel.is_cancelled())
    }
}

/// RAII guard that removes the calling thread from [`ActiveCalls`] on drop.
pub(crate) struct ActiveCallGuard {
    active: ActiveCalls,
    tid: ThreadId,
}

impl Drop for ActiveCallGuard {
    fn drop(&mut self) {
        let mut guard = self.active.map.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(&self.tid);
    }
}

/// Builds a `ureq::Agent` configured for keep-alive reuse, no redirects, no env
/// proxies (C-SEC-3), Windows OS certificate verification, and cooperative
/// cancellation via [`CancellableConnector`].
pub(crate) fn build_agent(active: ActiveCalls, connect_timeout: Duration) -> Agent {
    let config = Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .timeout_connect(Some(connect_timeout))
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build();

    let connector =
        ().chain(ConnectProxyConnector::default())
            .chain(TcpConnector::default())
            .chain(CancellableConnector::new(active))
            .chain(RustlsConnector::default());

    Agent::with_parts(config, connector, DefaultResolver::default())
}

#[derive(Debug)]
struct CancellableConnector {
    active: ActiveCalls,
}

impl CancellableConnector {
    fn new(active: ActiveCalls) -> Self {
        Self { active }
    }
}

impl<In: Transport> Connector<In> for CancellableConnector {
    type Out = CancellableTransport<In>;

    fn connect(
        &self,
        _details: &ConnectionDetails,
        chained: Option<In>,
    ) -> Result<Option<Self::Out>, Error> {
        if self.active.is_cancelled() {
            return Err(cancelled_error());
        }
        self.active.mark_opened_fresh();
        Ok(chained.map(|inner| CancellableTransport {
            inner,
            active: self.active.clone(),
        }))
    }
}

#[derive(Debug)]
struct CancellableTransport<T> {
    inner: T,
    active: ActiveCalls,
}

impl<T: Transport> Transport for CancellableTransport<T> {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.inner.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        if self.active.is_cancelled() {
            return Err(cancelled_error());
        }
        self.inner.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        let deadline = match timeout.after {
            UreqDuration::Exact(d) => Some(Instant::now() + d),
            UreqDuration::NotHappening => None,
        };
        let per_read_deadline = timeout.per_read.and_then(|d| match d {
            UreqDuration::Exact(dur) => Some(Instant::now() + dur),
            UreqDuration::NotHappening => None,
        });

        loop {
            if self.active.is_cancelled() {
                return Err(cancelled_error());
            }

            let now = Instant::now();
            let mut remaining: Option<Duration> = None;
            let mut expired_reason = timeout.reason;

            if let Some(dl) = deadline {
                if now >= dl {
                    return Err(Error::Timeout(timeout.reason));
                }
                remaining = Some(dl.saturating_duration_since(now));
            }

            if let Some(pr_dl) = per_read_deadline {
                if now >= pr_dl {
                    return Err(Error::Timeout(Timeout::PerRead));
                }
                let pr_rem = pr_dl.saturating_duration_since(now);
                let use_per_read = match remaining {
                    None => true,
                    Some(rem) => pr_rem < rem,
                };
                if use_per_read {
                    remaining = Some(pr_rem);
                    expired_reason = Timeout::PerRead;
                }
            }

            let slice = match remaining {
                Some(rem) => rem.min(CANCEL_POLL_SLICE),
                None => CANCEL_POLL_SLICE,
            };
            let slice = slice.max(Duration::from_millis(1));

            let sliced = NextTimeout {
                after: UreqDuration::from(slice),
                reason: Timeout::PerRead,
                per_read: None,
                per_write: timeout.per_write,
            };

            match self.inner.await_input(sliced) {
                Ok(progress) => return Ok(progress),
                Err(Error::Timeout(_)) => {
                    if self.active.is_cancelled() {
                        return Err(cancelled_error());
                    }
                    let after_now = Instant::now();
                    if let Some(dl) = deadline {
                        if after_now >= dl {
                            return Err(Error::Timeout(timeout.reason));
                        }
                    }
                    if let Some(pr_dl) = per_read_deadline {
                        if after_now >= pr_dl {
                            return Err(Error::Timeout(expired_reason));
                        }
                    }
                }
                Err(err) => {
                    if self.active.is_cancelled() {
                        return Err(cancelled_error());
                    }
                    return Err(err);
                }
            }
        }
    }

    fn is_open(&mut self) -> bool {
        self.inner.is_open()
    }

    fn is_tls(&self) -> bool {
        self.inner.is_tls()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use ureq::tls::TlsProvider;

    #[test]
    fn build_agent_uses_platform_verifier_with_verification_enabled() {
        let agent = build_agent(ActiveCalls::default(), Duration::from_secs(5));
        let tls = agent.config().tls_config();

        assert!(matches!(tls.root_certs(), RootCerts::PlatformVerifier));
        assert!(matches!(tls.provider(), TlsProvider::Rustls));
        assert!(tls.use_sni());
        assert!(!tls.disable_verification());
    }

    #[test]
    fn build_agent_initializes_platform_verifier_on_https_connect() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
        let addr = listener.local_addr().expect("listener local addr");
        let server = thread::spawn(move || {
            let _ = listener.accept();
        });

        let agent = build_agent(ActiveCalls::default(), Duration::from_secs(5));
        let result = agent
            .get(&format!("https://127.0.0.1:{}", addr.port()))
            .call();
        let _ = server.join();

        assert!(result.is_err());
    }
}
