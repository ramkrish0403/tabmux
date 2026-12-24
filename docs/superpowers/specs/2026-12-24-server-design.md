# tabmux on a server

Chats and terminals run on a computer without a window. The phone and the laptops show them and type into them, as they do with a laptop. `tabmuxd` could do that already. What was missing: starting with the computer, and letting the first device in without a window.

## In the terminal

`tabmux server` is part of `tabmuxd`. `tabmux` passes it on, as with `hooks`.

| Command | What it does |
|---|---|
| `tabmux server on` | Starts now and with the computer, switches the page for devices on, shows its address and waits for the first device |
| `tabmux server allow` | Waits for another device, shows its number and asks |
| `tabmux server` | Whether it runs and starts with the computer, its address, and who may use it |
| `tabmux server remove <name>` | Takes the permission back, for example of a lost phone |
| `tabmux server restart` | Starts it again, for example after an update |
| `tabmux server off` | No longer starts with the computer. Asks before it stops what runs |

A question is only answered with `y`. Everything else, and the end of the input, means no.

## Starting with the computer

- **Linux:** a systemd service of the user (`~/.config/systemd/user/tabmux.service`). It also runs while nobody is signed in (`loginctl enable-linger`), which users may switch on for themselves. `off` switches that off again if `on` did it.
- **macOS:** a LaunchAgent. It starts when the user signs in, because the keys of the agents are locked before that.
- **Without systemd:** it starts now, and `on` says that it will not start by itself.

The file of the service is the only place that says whether it is on. The service runs `tabmuxd serve`, which starts login shells: nobody has signed in, so nothing else has read `~/.profile`. `tabmuxd` saves everything and ends the agents gently when it is told to stop, so a restart of the computer loses nothing.

A `tabmuxd` that runs already stays. Its terminals cannot be moved, so the service takes over the next time. A window that finds no `tabmuxd` lets the service start it, if that is on.

Only `tabmuxd` itself gets the signal to stop (`KillMode=process`). It saves what the terminals show and ends their programs. What users sent to the background goes on, as it does without a service.

Programs there may open windows if somebody uses the desktop too: `tabmuxd` asks systemd for its address with each new terminal.

## On a laptop

Closing the window asks: **Cancel**, **Stop everything** or **Keep running**. The question counts the agents that are not finished. The button of the window, **Quit tabmux** and its keys all ask the same.

- **Keep running** closes the window and nothing else. That works with every version of `tabmuxd`, because it never hears about it.
- With `tabmux server on` the window closes without a question. Everything goes on anyway.
- A window that hangs cannot ask. It closes after 2 seconds, and nothing stops: opening it again loses nothing, stopping agents might.
- A `tabmuxd` that is kept running stays in its old version after an update. The question says so.

## For devices

A server says so (`server`), because the texts differ: there is no window where somebody could choose Allow or press Enter. Older versions ignore it.

A server is a computer that runs `tabmuxd serve` and has no desktop. Every Linux calls its sign-in screen `display-manager.service`, so systemd knows. A Mac always has a desktop. A laptop that also runs without the window is therefore still a laptop.

## One package

A server gets the same package as a laptop. Opening the window is then the same everywhere: `tabmux` connects to what already runs. Without a screen it says so, and names `tabmux server on`.

There was a package without the window, a single file. It was removed before its first release: with both on one computer, `tabmux` meant two programs. The price is about 700 MB of libraries on a server without a desktop, and no ARM and no Linux older than Ubuntu 24.04, for which there are no packages with a window either.

## Where the window finds it

The socket is in `$XDG_RUNTIME_DIR`. Small systems have no such folder. It is then in the data folder of the user, not in `/tmp`, where others could wait at its name.

## Not there

Web pages need a window. They stay on the laptop.
