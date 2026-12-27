use anyhow::{ensure, Context, Result};
use axum::{extract::State, routing::get, serve::Listener, Router};
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    server::graceful::GracefulShutdown,
    service::TowerToHyperService,
};
use std::future::Future;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::signal::unix::{signal, SignalKind};
use tokio::sync::Semaphore;
use tokio::time::timeout;
use tower_http::{
    cors::{Any, CorsLayer},
    trace::{DefaultMakeSpan, DefaultOnRequest, DefaultOnResponse, TraceLayer},
};
use tracing::{debug, info, warn, Level};

use crate::{
    api::{get_fee_for_target, get_fees, get_historical_fee, ApiError},
    service::MempoolCollector,
};

/// How long open requests may take to finish after the signal to stop
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// Connections that are served at once. More have to wait. Together with files and the node they stay
/// below 1024, the usual limit of open files, without which nothing could be collected or saved.
pub const MAX_CONNECTIONS: usize = 400;

/// How long a connection may stay open without a complete request
const SILENCE_LIMIT: Duration = Duration::from_secs(30);

/// How long a connection may stay open at all. It ends earlier, after one answer. Otherwise clients
/// that never read their answers could take all connections for ever.
const CONNECTION_LIMIT: Duration = Duration::from_secs(60);

/// The longest head of a request in bytes, and so the memory that a connection can take for it
const MAX_HEAD: usize = 16 * 1024;

/// Create the Axum application router
pub fn create_app(collector: Arc<MempoolCollector>) -> Router {
    Router::new()
        // Fee estimation endpoints
        .route("/fees", get(get_fees))
        .route("/fees/target/{num_blocks}", get(get_fee_for_target))
        .route("/historical_fee", get(get_historical_fee))
        // Health check endpoint
        .route("/health", get(health_check))
        // Add shared state
        .with_state(collector)
        // Add middleware
        // At the default level a client can't fill the log, or slow others down by it.
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(DefaultMakeSpan::new().level(Level::DEBUG))
                .on_request(DefaultOnRequest::new().level(Level::DEBUG))
                .on_response(DefaultOnResponse::new().level(Level::DEBUG)),
        )
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers(Any),
        )
}

/// GET /health - Whether the fees can be trusted now
async fn health_check(
    State(collector): State<Arc<MempoolCollector>>,
) -> Result<&'static str, ApiError> {
    match collector.problem().await {
        None => Ok("OK"),
        Some(problem) => Err(ApiError::ServiceUnavailable(problem)),
    }
}

/// Asks a running server for its health. An error holds its reason. Nothing is asked through a proxy.
/// For the host `0.0.0.0` the system connects to this machine.
pub fn check_health(host: &str, port: u16) -> Result<()> {
    let mut server = TcpStream::connect((host, port)).context("The server can't be reached")?;
    server.set_read_timeout(Some(Duration::from_secs(3)))?;
    server.write_all(b"GET /health HTTP/1.0\r\n\r\n")?;
    let mut answer = String::new();
    server
        .read_to_string(&mut answer)
        .context("The server does not answer")?;
    let (head, reason) = answer.split_once("\r\n\r\n").unwrap_or_default();
    ensure!(head.starts_with("HTTP/1.0 200 "), "Not healthy: {reason}");
    Ok(())
}

/// Run the HTTP server until `shutdown` ends
pub async fn run_server(
    app: Router,
    host: &str,
    port: u16,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let mut listener = tokio::net::TcpListener::bind((host, port)).await?;

    info!(
        "HTTP server listening on http://{address}",
        address = listener.local_addr()?
    );
    info!("API endpoints:");
    info!("  GET /fees - Current fee estimates");
    info!("  GET /fees/target/{{num_blocks}} - Fee estimates for specific target");
    info!("  GET /historical_fee?timestamp={{unix_ts}} - Historical fee estimates");
    info!("  GET /health - Health check");

    let connections = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let open = GracefulShutdown::new();
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(SILENCE_LIMIT)
        .keep_alive(false)
        .max_buf_size(MAX_HEAD);
    let mut shutdown = pin!(shutdown);
    loop {
        let next = async {
            let permit = connections.clone().acquire_owned().await;
            // Waits and tries again after an error, such as too many open files.
            let (stream, _) = Listener::accept(&mut listener).await;
            (permit, stream)
        };
        let (permit, stream) = tokio::select! {
            () = &mut shutdown => break,
            next = next => next,
        };
        let service = TowerToHyperService::new(app.clone());
        let connection = open.watch(http.serve_connection(TokioIo::new(stream), service));
        tokio::spawn(async move {
            let _permit = permit;
            match timeout(CONNECTION_LIMIT, connection).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => debug!("Connection failed: {e}"),
                Err(_) => debug!("Closed a connection that was open for too long"),
            }
        });
    }
    drop(listener);
    if timeout(SHUTDOWN_GRACE, open.shutdown()).await.is_err() {
        warn!("Closing connections that are still open");
    }
    Ok(())
}

/// Ends at the first SIGTERM or SIGINT. The signals are caught from the call on, not from the
/// first poll. A process with ID 1, as in a container, would otherwise ignore SIGTERM.
pub fn shutdown_signal() -> std::io::Result<impl Future<Output = ()> + Send + 'static> {
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    Ok(async move {
        tokio::select! {
            _ = terminate.recv() => info!("Received SIGTERM, shutting down"),
            _ = interrupt.recv() => info!("Received SIGINT, shutting down"),
        }
    })
}
