use tabmux_protocol::{default_config_dir, default_data_dir, default_socket_path};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let socket = default_socket_path();
    let data_dir = default_data_dir();
    let config_dir = default_config_dir();

    if let Err(e) = tabmuxd::server::run_daemon(socket, data_dir, config_dir).await {
        tracing::error!("tabmuxd failed: {e}");
        std::process::exit(1);
    }
}
