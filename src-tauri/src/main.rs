#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn print_help() {
    println!(
        "tabmux v{ver}\n\
         \n\
         USAGE:\n\
         \x20 tabmux                    Launch the tabmux terminal window\n\
         \x20 tabmux open <path>        Open a Markdown or HTML file as a preview tab\n\
         \x20 tabmux hooks [status|install|remove] [claude codex agy pi]   Manage chat restore hooks\n\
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
                let Some(path) = args.get(1) else {
                    eprintln!("Usage: tabmux open <path-to-md-or-html>");
                    std::process::exit(2);
                };
                if let Err(e) = tabmux_lib::preview::open_file_cli(path) {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
                return;
            }
            "hooks" => match tabmux_lib::manage_hooks(&args[1..]) {
                Ok(status) => std::process::exit(status.code().unwrap_or(1)),
                Err(err) => {
                    eprintln!("Hook setup failed: {err}");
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
