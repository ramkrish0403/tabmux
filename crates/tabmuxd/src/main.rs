use tabmux_protocol::{default_config_dir, default_data_dir, default_socket_path};
use tracing_subscriber::EnvFilter;

mod hook;
mod package;
mod server_command;
mod setup;

fn main() {
    let mut args = std::env::args().skip(1);
    let first = args.next();
    match first.as_deref() {
        Some("hook") => {
            let tool = args.next().unwrap_or_default();
            hook::report(&tool);
            if tool == "agy" {
                // Empty JSON response, no changes to the conversation.
                println!("{{}}");
            }
        }
        Some("hooks") => {
            finish(setup::run(&args.collect::<Vec<_>>()));
        }
        Some("server") => {
            finish(server_command::run(&args.collect::<Vec<_>>()));
        }
        Some("serve") => {
            tabmuxd::background::start();
            run();
        }
        _ if package::is_this() => {
            finish(package::run(
                &first.into_iter().chain(args).collect::<Vec<_>>(),
            ));
        }
        // A window starts it like this. If it also runs without one, the system does that.
        None if server_command::start_service() => {}
        None => run(),
        _ => std::process::exit(2),
    }
}

fn finish(result: Result<(), String>) {
    if let Err(err) = result {
        eprintln!("{err}");
        std::process::exit(1);
    }
}

#[tokio::main]
async fn run() {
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
