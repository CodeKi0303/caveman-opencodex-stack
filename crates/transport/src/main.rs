use caveman_transport::{Gateway, GatewayConfig};
use std::process::ExitCode;

async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! { _=terminate.recv()=>{}, _=tokio::signal::ctrl_c()=>{} }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

#[tokio::main(worker_threads = 2)]
async fn main() -> ExitCode {
    let gateway = match GatewayConfig::from_env().and_then(Gateway::new) {
        Ok(gateway) => gateway,
        Err(reason) => {
            eprintln!("Gateway configuration failed ({reason})");
            return ExitCode::FAILURE;
        }
    };
    if gateway.run(shutdown()).await.is_err() {
        eprintln!("Gateway listener failed");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
