# Phone page

Steer the agents on a laptop from a phone, over Tailscale, without an app.

## What it does

- `tabmuxd` serves a web page on the laptop's Tailscale addresses, port 7620. It is off until the user switches it on in the interface.
- The page lists what needs the user, what has finished, and the workspaces with their terminal tabs. A tab shows the program's real screen, a row of keys and a message box.
- **New tab** opens a terminal or an agent, with a first message if wanted, in a workspace or in a folder of the laptop that becomes a new one.
- **Close tab** is in the ⋯ menu and asks first. The question names what stops, and the workspace if it closes too.
- Browser and preview tabs stay on the laptop.

Steps: (1) one laptop: see tabs, open one, answer an agent; (2) new tabs and workspaces; (3) several laptops on one page.

## Decisions

- **Plain HTTP.** Tailscale already encrypts the connection. HTTPS names from Tailscale end up in a public ledger.
- **Who may connect.** Only devices with the laptop's own Tailscale login (`tailscale whois`), and of those only the ones allowed on the laptop by comparing a number. An allowed device gets a random token that works from that device only. `tabmuxd` stores its hash.
- **Other websites** cannot reach the page: `Host` must be one of the laptop's own names and `Origin` must match it.
- **Width.** A program draws for one width, so a terminal has one size. The screen used last decides it. The phone never makes a terminal larger than it is on the laptop.
- **First messages** are arguments of the agent's command, taken from a variable of the shell. Agents may ask something before they start, such as whether to trust the folder, and must not take the message for the answer.
- **Folders.** An allowed phone can list the folders of the laptop. It can type into terminals anyway.
- **Selection.** What the phone shows or opens never changes what is selected on the laptop.
- **Results on screen** count as seen only while the laptop's window has the focus, or a phone shows the tab.

## Recovery

| Case | Behaviour |
|---|---|
| The phone sleeps or loses the network | The page connects again and loads the current screen. |
| The phone goes away with a tab open | The laptop gets its width back after 5 seconds. |
| The connection drops while sending | Each message has an ID. The page sends it again until it is confirmed, and `tabmuxd` types it once. |
| The connection drops while a tab is opened | The same as for messages: the tab is opened once. |
| The connection drops while a tab is closed | The list tells whether it is gone. If not, the user can close it again. |
| The phone is too slow for the output | It gets the current screen instead of what it missed. |
| `tabmuxd` was restarted while sending | The page cannot know whether the message arrived, so it says so and does not send it again. |
| The laptop sleeps | The page says so and keeps trying. "Keep awake" prevents it while agents work. |

## Approaches considered

- **Serve from the window instead of `tabmuxd`:** updates arrive with a live restart, but the phone loses its connection with the window.
- **Leave the terminal at the laptop's width:** nothing changes on the laptop, but the text is too small on a phone.
- **A chat view made from saved conversations:** each device has its own width, but each agent has its own format, and questions are not in it. Possible later.
