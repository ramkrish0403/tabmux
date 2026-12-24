#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn print_help() {
    println!(
        "tabmux v{ver}\n\
         \n\
         USAGE:\n\
         \x20 tabmux                    Launch the tabmux terminal window\n\
         \x20 tabmux open <path|url>    Open a Markdown or HTML file, an image or a web address in a tab\n\
         \x20 tabmux hooks [status|install|remove] [claude codex agy pi]   Manage chat restore hooks\n\
         \x20 tabmux server [on|allow|remove|restart|off]   Keep running without the window, and let devices in\n\
         \x20 tabmux update             Download and install the latest GitHub Release\n\
         \x20 tabmux update --restart   Update and restart tabmuxd + GUI automatically\n\
         \x20 tabmux update --check     Check whether a newer release is available\n\
         \x20 tabmux --version          Print current version\n\
         \x20 tabmux --help             Show this help",
        ver = tabmux_lib::update::CURRENT_VERSION
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(first) = args.first().map(String::as_str) {
        match first {
            "--version" | "-V" | "version" => {
                println!("tabmux {}", tabmux_lib::update::CURRENT_VERSION);
                return;
            }
            "--help" | "-h" | "help" => {
                print_help();
                return;
            }
            "--finish-restart" => {
                if let Err(e) = tabmux_lib::update::finish_restart() {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
                return;
            }
            "open" => {
                let Some(target) = args.get(1) else {
                    eprintln!("Usage: tabmux open <path|url>");
                    std::process::exit(2);
                };
                let opened = if tabmux_lib::preview::is_web_url(target) {
                    tabmux_lib::preview::open_url_cli(target)
                } else {
                    tabmux_lib::preview::open_file_cli(target)
                };
                if let Err(e) = opened {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
                return;
            }
            "hooks" | "server" => match tabmux_lib::run_daemon_command(&args) {
                Ok(status) => std::process::exit(status.code().unwrap_or(1)),
                Err(err) => {
                    eprintln!("Error: {err}");
                    std::process::exit(1);
                }
            },
            "update" => {
                let opts = tabmux_lib::update::parse_update_args(&args[1..]);
                if let Err(e) = tabmux_lib::update::run_update(opts) {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
                return;
            }
            _ => {}
        }
    }

    tabmux_lib::run();
}
