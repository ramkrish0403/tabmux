//! The package for servers: a single file called `tabmux`, which is `tabmuxd` itself.
use crate::server_command;
use std::path::Path;
use std::process::Command;
use tabmux_protocol::release::{download_file, find_update, parse_update_args, prompt_yes};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Whether this program is that file. In the packages with a window it is called `tabmuxd`.
pub fn is_this() -> bool {
    let program = std::env::current_exe().and_then(|p| p.canonicalize());
    program.is_ok_and(|p| p.file_stem().is_some_and(|name| name == "tabmux"))
}

pub fn run(arguments: &[String]) -> Result<(), String> {
    match arguments.first().map(String::as_str) {
        None | Some("--help" | "-h" | "help") => {
            println!("{}", usage());
            Ok(())
        }
        Some("--version" | "-V" | "version") => {
            println!("tabmux {VERSION}");
            Ok(())
        }
        Some("update") => update(&arguments[1..]),
        Some(other) => Err(format!(
            "tabmux {other} does not exist here.\n\n{}",
            usage()
        )),
    }
}

fn usage() -> String {
    format!(
        "tabmux v{VERSION}, without a window\n\n{}\n  \
         tabmux hooks [status|install|remove] [claude codex agy pi]\n                                \
         Manage chat restore hooks\n  \
         tabmux update                 Install the latest version (--check, --restart)",
        server_command::USAGE
    )
}

fn update(arguments: &[String]) -> Result<(), String> {
    let options = parse_update_args(arguments);
    let Some(release) = find_update(VERSION, options)? else {
        return Ok(());
    };
    let name = format!("tabmux-server-linux-{}.tar.gz", std::env::consts::ARCH);
    let asset = release.assets.iter().find(|a| a.name == name);
    let asset = asset.ok_or_else(|| format!("{} has no {name}.", release.tag_name))?;
    let program = std::env::current_exe().and_then(|p| p.canonicalize());
    let program = program.map_err(|e| e.to_string())?;
    // In the same folder, so that the new file can take the place of the old one at once.
    let folder = program.with_file_name(format!(".tabmux-update-{}", std::process::id()));
    std::fs::create_dir(&folder).map_err(|e| {
        format!(
            "{} cannot be replaced: {e}\nTry again with sudo: sudo {0} update",
            program.display()
        )
    })?;
    let installed = install(&asset.browser_download_url, &folder, &program);
    let _ = std::fs::remove_dir_all(&folder);
    installed?;
    println!("Updated tabmux to {}.", release.tag_name);

    if !server_command::is_running() {
        // Asked with sudo, it belongs to somebody else.
        if std::env::var_os("SUDO_USER").is_some() {
            println!("If it runs, restart it without sudo: tabmux server restart");
        }
        return Ok(());
    }
    let question = "Restart it now? Chats go on where they were, other programs end.";
    if options.restart || prompt_yes(question)? {
        return server_command::restart(&program);
    }
    println!("The old version still runs. Restart it later: tabmux server restart");
    Ok(())
}

fn install(url: &str, folder: &Path, program: &Path) -> Result<(), String> {
    let archive = folder.join("tabmux.tar.gz");
    download_file(url, &archive)?;
    let mut tar = Command::new("tar");
    tar.arg("-xzf").arg(&archive).arg("-C").arg(folder);
    let unpacked = tar
        .arg("tabmux")
        .status()
        .map_err(|e| format!("tar: {e}"))?;
    let new = folder.join("tabmux");
    // Whatever arrived, only something that runs may replace what works.
    let runs = Command::new(&new).arg("--version").output();
    if !unpacked.success() || !runs.is_ok_and(|done| done.status.success()) {
        return Err("What was downloaded does not work here. Nothing was changed.".into());
    }
    std::fs::rename(&new, program).map_err(|e| format!("{}: {e}", program.display()))
}
