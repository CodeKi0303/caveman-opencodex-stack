//! One bounded HTTP/1.1 server for the TLS gateway and the loopback bridge.
use crate::{Request, Response};
use axum_core::body::Body;
use hyper::{server::conn::http1, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{convert::Infallible, future::Future, io, net::SocketAddr, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpListener,
    sync::watch,
    task::JoinSet,
    time::timeout,
};
use tokio_rustls::TlsAcceptor;

pub(crate) async fn serve<H, F>(
    listener: TcpListener,
    tls: Option<TlsAcceptor>,
    handle: H,
    shutdown: impl Future<Output = ()> + Send,
) -> io::Result<()>
where
    H: Fn(Request, SocketAddr) -> F + Clone + Send + Sync + 'static,
    F: Future<Output = Response> + Send + 'static,
{
    let mut connections = JoinSet::new();
    let (drain, _) = watch::channel(());
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            biased;
            _ = &mut shutdown => break,
            Some(_) = connections.join_next(), if !connections.is_empty() => {},
            incoming = listener.accept(), if connections.len() < 1024 => {
                let (tcp, peer) = incoming?;
                let _ = tcp.set_nodelay(true);
                let (handle, tls, stop) = (handle.clone(), tls.clone(), drain.subscribe());
                connections.spawn(async move {
                    if let Some(acceptor) = tls {
                        if let Ok(Ok(stream)) = timeout(Duration::from_secs(10), acceptor.accept(tcp)).await {
                            connection(stream, handle, peer, stop).await;
                        }
                    } else {
                        connection(tcp, handle, peer, stop).await;
                    }
                });
            }
        }
    }
    drop(listener);
    let _ = drain.send(());
    // A hung client must not indefinitely prevent service shutdown.
    let _ = timeout(Duration::from_secs(30), async {
        while connections.join_next().await.is_some() {}
    })
    .await;
    Ok(())
}

async fn connection<S, H, F>(stream: S, handle: H, peer: SocketAddr, mut stop: watch::Receiver<()>)
where
    S: AsyncRead + AsyncWrite + Unpin,
    H: Fn(Request, SocketAddr) -> F,
    F: Future<Output = Response>,
{
    let service = service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
        let response = handle(req.map(Body::new), peer);
        async { Ok::<_, Infallible>(response.await) }
    });
    let conn = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(Duration::from_secs(20))
        .max_buf_size(128 * 1024)
        .serve_connection(TokioIo::new(stream), service);
    tokio::pin!(conn);
    tokio::select! {
        _ = conn.as_mut() => {},
        _ = stop.changed() => {
            conn.as_mut().graceful_shutdown();
            let _ = conn.await;
        }
    }
}
