# Laptops that use each other's terminals

The workspaces of the user's other laptops, in the sidebar below the own ones.

## What it does

- Another laptop that runs tabmux appears as **Connect _name_**. Both show the same number, and the user allows it on the other one. After that each can use the terminals of the other.
- Its workspaces follow under its name, which folds them away. The orange and green numbers count there too, and the shortcuts for workspaces go on across laptops.
- A click shows its tabs at the top, after a label with the laptop's name, so that nobody types into the wrong computer. The terminal works like any other: typing, pasting, shortcuts, scrolling.
- Tabs and workspaces there can be opened, renamed and closed from here. **+** beside the name opens a folder of that laptop as a new workspace.
- A laptop that sleeps is greyed out. What was on the screen stays readable.
- Browser tabs stay on their laptop, because the logins are there. Markdown and HTML files can be seen from here, see [the design for files](2026-12-23-files-design.md).

## Decisions

- **`tabmuxd` connects, not the window.** The connection survives a live restart, and the interface needs no access to the network. It dials the server of the phone page at the same port, with a path of its own (`/laptop`). Browsers always name the page they come from, and that path refuses whoever does.
- **One switch.** The phone page has to be on at both laptops. It already finds the others through Tailscale and knows who may come in.
- **One permission for both directions.** The laptop that was allowed hands over a token for itself in return. The user has agreed on both: with **Connect** here, with **Allow** there. When one forgets the other, the other hears "refused" the next time, and forgets too.
- **Tokens.** A laptop that lets others in stores a hash. The one that connects has to keep the token itself, in `phone.json`, which only the user can read. It works from that device only.
- **IDs.** Everything on another laptop has the ID `laptop/id`. So the requests for own tabs work for those too, and `tabmuxd` passes them on.
- **Selection** is kept here for each laptop's workspaces. Neither laptop changes what the other shows.
- **One connection for each terminal**, besides the one for the list. A terminal that prints a lot does not hold up the others. It stays connected in the back, so that switching tabs is instant and keeps the place.
- **Size.** The screen used last decides, as with the phone. Unlike a phone, a laptop may make a terminal larger than it is there. The other window then shows it smaller. Selecting, clicking and typing count as using it. A tab that is only shown because the one before was closed there keeps its size. The window goes on drawing for the old size until the other laptop confirms the new one.
- **Only that screen answers** when a program asks the terminal something. Two answers would end up as typed text. The other window stays silent, and nobody answers what is only replayed.
- **Seen.** Results of agents count as seen when their tab is on a screen and that window has the focus, on whichever laptop.
- **Staying awake.** Laptops are always connected, so a connection from one does not count as somebody working.
- **Versions** may differ. Both sides ignore what they do not know, and new fields are optional. A laptop whose version does not know the path is shown as too old.

## Recovery

| Case | Behaviour |
|---|---|
| The other laptop sleeps | It turns grey after the connection stays silent for 10 seconds. Keys are not kept for later. Only those typed while a terminal still loads wait for it, for up to 5 seconds. |
| It wakes up | The list and all open terminals load again. |
| This laptop slept | It notices the gap in its clock and connects again at once. |
| tabmux is closed there | It is greyed out and says so. |
| The connection breaks while a tab is opened or closed | The user hears that there was no answer. Nothing is sent again. |
| A terminal prints faster than the network | It gets the current screen instead of what it missed. |
| The selected workspace is closed there | The next one of that laptop is selected, or the last own one. |

## Approaches considered

- **The window connects, as the phone page does:** the code exists, but the page's addresses do not include the app, macOS blocks such connections from its web view, and each restart would cut them.
- **One connection for everything:** fewer connections, but one busy terminal would delay all others.
- **Showing the phone page in a browser tab:** works today, with a message box instead of a terminal, and apart from the sidebar.
