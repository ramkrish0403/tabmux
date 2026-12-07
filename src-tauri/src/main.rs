#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn print_help() {
    println!(
        "tabmux v{ver}\n\
         \n\
         USAGE:\n\
         \x20 tabmux                  Launch the tabmux terminal window\n\
         \x20 tabmux update           Download and install the latest GitHub Release\n\
         \x20 tabmux update --check   Check whether a newer release is available\n\
         \x20 tabmux --version        Print current version\n\
         \x20 tabmux --help           Show this help",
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
            "update" => {
                let check_only = args.iter().skip(1).any(|a| a == "--check");
                if let Err(e) = tabmux_lib::update::run_update(check_only) {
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
