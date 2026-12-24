//! `tabmux server`: keeps tabmux running without a window, and lets devices in from a
//! terminal.
use std::io::{IsTerminal, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tabmux_protocol::{
    default_socket_path, ClientRequest, PhoneDevice, PhoneFix, PhoneState, RequestEnvelope,
    ResponsePayload, ServerMessage, StateSnapshot,
};
use tabmuxd::service::{self, Starts};

const USAGE: &str = "\
USAGE:
  tabmux server on              Run in the background, start with this computer, and let your phone in
  tabmux server allow           Let another device in
  tabmux server                 Show whether it runs, its address, and who may use it
  tabmux server remove <name>   Take the permission back
  tabmux server restart         Start again, for example after an update
  tabmux server off             No longer start with this computer";

const LOOK_AGAIN: Duration = Duration::from_millis(250);
const SOON: Duration = Duration::from_secs(10);
/// It ends programs one by one, and gives each a moment to save its chat.
const PATIENCE: Duration = Duration::from_secs(60);

pub fn run(arguments: &[String]) -> Result<(), String> {
    find_the_socket();
    let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
    match arguments[..] {
        [] => show(),
        ["on"] => switch_on(),
        ["allow"] => allow(),
        ["remove", name] => remove(name),
        ["restart"] => restart(&this_program()?),
        // Not for people, see `restart`.
        ["finish-restart"] => finish_restart(),
        ["off"] => switch_off(),
        _ => Err(USAGE.into()),
    }
}

/// After `su` or `sudo` this is missing, and nothing would find each other.
fn find_the_socket() {
    let folder = PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() }));
    if std::env::var_os("XDG_RUNTIME_DIR").is_none() && folder.is_dir() {
        std::env::set_var("XDG_RUNTIME_DIR", folder);
    }
}

fn this_program() -> Result<PathBuf, String> {
    let program = std::env::current_exe().and_then(|p| p.canonicalize());
    program.map_err(|e| e.to_string())
}

fn switch_on() -> Result<(), String> {
    let program = this_program()?;
    if std::env::var_os("APPDIR").is_some_and(|image| program.starts_with(image)) {
        return Err(
            "An AppImage cannot run in the background. Install tabmux as a .deb or .rpm.".into(),
        );
    }
    let starts = service::switch_on(&program)?;
    start(&program)?;
    println!("tabmux now runs in the background{}", when(&starts));
    let request = ClientRequest::SetPhone {
        enabled: Some(true),
        keep_awake: None,
    };
    ask(request)?;
    let phone = reachable("Do that, then run `tabmux server on` again.")?;
    if !phone.devices.is_empty() {
        println!("Open it at {}\n", phone.addresses.join(" or "));
        show_devices(&phone.devices);
        println!("\nLet another one in: tabmux server allow");
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        println!("Open it at {}", phone.addresses.join(" or "));
        println!("Let your phone in: tabmux server allow");
        return Ok(());
    }
    let_one_in(&phone)
}

fn allow() -> Result<(), String> {
    let state = state().ok_or("tabmux is not running. Start it: tabmux server on")?;
    if !phone_of(state)?.enabled {
        return Err(
            "Other devices may not use tabmux here. Allow that: tabmux server on".to_string(),
        );
    }
    let_one_in(&reachable(
        "Do that, then run `tabmux server allow` again.",
    )?)
}

/// Waits for devices that ask, until one of them is allowed.
fn let_one_in(phone: &PhoneState) -> Result<(), String> {
    let mut addresses = phone.addresses.iter();
    println!(
        "\nOpen this on your phone: {}",
        addresses.next().map_or("", String::as_str)
    );
    for other in addresses {
        println!("If that does not open: {other}");
    }
    println!("Or connect from tabmux on your laptop.");
    loop {
        let phone = phone_of(state().ok_or("tabmux is no longer running.")?)?;
        let Some(request) = phone.requests.first() else {
            std::thread::sleep(LOOK_AGAIN);
            continue;
        };
        let kind = if request.laptop { "laptop" } else { "phone" };
        let (name, code) = (&request.name, &request.code);
        let question = format!("\n{name} asks to connect. It shows {code}. Is that your {kind}?");
        let allow = prompt_yes(&question)?;
        let answer = ClientRequest::AnswerPhone {
            request_id: request.id.clone(),
            allow,
        };
        match (ask(answer), allow) {
            (Ok(_), true) => {
                println!("{name} is allowed. You can close this terminal.");
                return Ok(());
            }
            (Ok(_), false) => println!("{name} was not allowed."),
            (Err(reason), _) => println!("{reason}"),
        }
    }
}

fn show() -> Result<(), String> {
    let starts = service::starts();
    let Some(state) = state() else {
        match starts {
            Starts::Never(_) => println!("tabmux is not running. Start it: tabmux server on"),
            _ => println!("tabmux is not running, but starts by itself the next time. Start it now: tabmux server on"),
        }
        return Ok(());
    };
    println!("tabmux runs in the background{}", when(&starts));
    let phone = phone_of(state)?;
    if !phone.enabled {
        println!("Other devices may not use it. Allow that: tabmux server on");
        return Ok(());
    }
    match (&phone.problem, phone.addresses.is_empty()) {
        (Some(_), _) => println!("{}", problem(&phone)),
        (None, true) => {}
        (None, false) => println!("Open it at {}", phone.addresses.join(" or ")),
    }
    println!();
    show_devices(&phone.devices);
    Ok(())
}

fn show_devices(devices: &[PhoneDevice]) {
    if devices.is_empty() {
        println!("No device may use it yet. Let one in: tabmux server allow");
        return;
    }
    println!("These may use it:");
    let width = devices.iter().map(|d| d.name.chars().count()).max();
    let width = width.unwrap_or(0);
    for device in devices {
        let kind = if device.laptop { "laptop" } else { "phone" };
        let now = if device.connected {
            "connected"
        } else {
            "not connected"
        };
        println!("  {:width$}  {kind:6}  {now}", device.name);
    }
}

fn remove(name: &str) -> Result<(), String> {
    let state = state().ok_or("tabmux is not running. Start it: tabmux server on")?;
    let devices = phone_of(state)?.devices.into_iter();
    let devices: Vec<_> = devices
        .filter(|d| d.name.to_lowercase() == name.to_lowercase())
        .collect();
    if devices.is_empty() {
        return Err(format!("No device called {name} may use tabmux here."));
    }
    for PhoneDevice { id, .. } in devices {
        ask(ClientRequest::ForgetPhone { device_id: id })?;
    }
    println!("{name} may no longer use tabmux here.");
    Ok(())
}

fn switch_off() -> Result<(), String> {
    let was_on = service::is_on();
    if was_on {
        service::switch_off()?;
        println!("tabmux no longer starts by itself.");
    }
    let Some(state) = state() else {
        if !was_on {
            println!("tabmux is not running.");
        }
        return Ok(());
    };
    // Windows hear about it this way.
    let _ = ask(ClientRequest::SetPhone {
        enabled: None,
        keep_awake: None,
    });
    let tabs = state.workspaces.iter().flat_map(|ws| &ws.tabs);
    let working = match tabs.filter(|tab| tab.working).count() {
        0 => String::new(),
        1 => ", and an agent is working".into(),
        n => format!(", and {n} agents are working"),
    };
    let question = format!("It still runs{working}. Stop it now? Your tabs are kept.");
    if !prompt_yes(&question)? {
        println!("It goes on for now. Stop it later: tabmux server off");
        return Ok(());
    }
    stop()?;
    println!("Stopped.");
    Ok(())
}

/// The rest of a sentence that says that it runs.
fn when(starts: &Starts) -> String {
    match starts {
        Starts::WithTheComputer => " and starts with this computer.".into(),
        Starts::WhenSignedIn if cfg!(target_os = "macos") => " and starts when you sign in.".into(),
        Starts::WhenSignedIn => " while you are signed in.\n\
            To keep it running after that, and start it with this computer, run this once:\n\
            \x20 sudo loginctl enable-linger $USER"
            .into(),
        Starts::Never(reason) if reason.is_empty() => {
            ". It does not start by itself. Change that: tabmux server on".into()
        }
        Starts::Never(reason) => {
            format!(
                ". It does not start by itself, because systemd is not there for you ({reason})."
            )
        }
    }
}

/// The page for other devices, once it can be opened. `next` is what to do after the
/// problem is solved.
fn reachable(next: &str) -> Result<PhoneState, String> {
    let end = Instant::now() + PATIENCE;
    loop {
        let phone = phone_of(state().ok_or("tabmux is no longer running.")?)?;
        if !phone.addresses.is_empty() {
            return Ok(phone);
        }
        if phone.problem.is_some() {
            return Err(format!("\n{}\n{next}", problem(&phone)));
        }
        if Instant::now() > end {
            return Err("Tailscale does not answer.".into());
        }
        std::thread::sleep(LOOK_AGAIN);
    }
}

fn problem(phone: &PhoneState) -> String {
    let text = phone.problem.as_deref().unwrap_or_default();
    match &phone.fix {
        Some(PhoneFix::Run(command)) => format!("{text}\n  {command}"),
        Some(PhoneFix::Open(address)) => format!("{text}\n  {address}"),
        None => text.into(),
    }
}

fn phone_of(state: StateSnapshot) -> Result<PhoneState, String> {
    state.phone.ok_or_else(|| {
        "An older version of tabmux is running. Quit it, then try again.".to_string()
    })
}

fn is_running() -> bool {
    find_the_socket();
    connect().is_some()
}

/// Lets the system start it, if the user switched that on.
pub fn start_service() -> bool {
    find_the_socket();
    if !service::is_on() {
        return false;
    }
    let end = Instant::now() + SOON;
    // While an old one still ends, the system thinks that it runs and does nothing.
    while Instant::now() < end && service::start().is_ok() {
        if runs_soon(Duration::from_millis(500)) {
            return true;
        }
    }
    false
}

fn start(program: &Path) -> Result<(), String> {
    if start_service() || runs_soon(Duration::ZERO) {
        return Ok(());
    }
    spawn(program, &["serve"])?;
    match runs_soon(PATIENCE) {
        true => Ok(()),
        false => Err("tabmux did not start.".into()),
    }
}

/// This may be typed in one of the terminals that end with it, so something else does it.
fn restart(program: &Path) -> Result<(), String> {
    if !is_running() {
        return Err("tabmux is not running. Start it: tabmux server on".into());
    }
    println!("Starting tabmux again…");
    let done = spawn(program, &["server", "finish-restart"])?.wait();
    match done.is_ok_and(|status| status.success()) {
        true => println!("It runs again."),
        false => return Err("tabmux did not start again. Try: tabmux server on".into()),
    }
    Ok(())
}

fn finish_restart() -> Result<(), String> {
    stop()?;
    start(&this_program()?)
}

fn stop() -> Result<(), String> {
    ask(ClientRequest::Shutdown)?;
    let end = Instant::now() + PATIENCE;
    while connect().is_some() {
        if Instant::now() > end {
            return Err("tabmux does not stop.".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Everything but a clear yes means no, and so does having nobody to ask.
fn prompt_yes(question: &str) -> Result<bool, String> {
    if !std::io::stdin().is_terminal() {
        return Ok(false);
    }
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let read = std::io::stdin().read_line(&mut line);
    read.map_err(|e| format!("failed to read input: {e}"))?;
    Ok(matches!(line.trim().to_lowercase().as_str(), "y" | "yes"))
}

/// Starts something that outlives this terminal.
fn spawn(program: &Path, arguments: &[&str]) -> Result<Child, String> {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(program);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    command.spawn().map_err(|e| e.to_string())
}

fn runs_soon(patience: Duration) -> bool {
    let end = Instant::now() + patience;
    while connect().is_none() {
        if Instant::now() > end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

fn connect() -> Option<UnixStream> {
    UnixStream::connect(default_socket_path()).ok()
}

/// None while tabmux is not running.
fn state() -> Option<StateSnapshot> {
    match ask(ClientRequest::GetState).ok()? {
        ResponsePayload::State { state } => Some(state),
        _ => None,
    }
}

/// Each question has its own connection, because news would pile up in one that waits for
/// the user.
fn ask(request: ClientRequest) -> Result<ResponsePayload, String> {
    let text = |e: std::io::Error| format!("tabmux does not answer: {e}");
    let mut stream = connect().ok_or("tabmux is not running.")?;
    stream.set_read_timeout(Some(PATIENCE)).map_err(text)?;
    let request = RequestEnvelope { id: 1, request };
    let request = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
    let length = (request.len() as u32).to_be_bytes();
    stream.write_all(&length).map_err(text)?;
    stream.write_all(&request).map_err(text)?;
    loop {
        let mut length = [0; 4];
        stream.read_exact(&mut length).map_err(text)?;
        let mut answer = vec![0; u32::from_be_bytes(length) as usize];
        stream.read_exact(&mut answer).map_err(text)?;
        let answer = serde_json::from_slice(&answer).map_err(|e| e.to_string())?;
        if let ServerMessage::Response { id: 1, payload } = answer {
            return match payload {
                ResponsePayload::Error { message } => Err(message),
                payload => Ok(payload),
            };
        }
    }
}
