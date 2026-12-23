# Files of a laptop on the phone and on other laptops

Markdown and HTML files and images that an agent made, shown where the user talks to it: on the phone, and on another laptop.

## What it does

**On the phone**

- Names of files that exist are underlined in the terminal. A tap on one opens the file over the whole screen. Going back returns to the terminal.
- The message box stays below it, with the agent's last answer above, so that a design can be discussed while looking at it. Agents that report nothing have just the message box.
- The menu under the title lists the workspace's files below its tabs, newest first: open previews, and files that were mentioned in its terminals.
- **Laptop width** shows an HTML page as wide as on a laptop, only smaller. The ⋯ menu shows the source.
- An image is as wide as the screen at most. If it had to be made smaller, **Actual size** or a tap on it shows all of its pixels.

**Between two laptops**

- `Ctrl`+click (`Cmd`+click on macOS) on a file name in a terminal of the other laptop opens a preview tab beside it, like for own files. The tab is on the other laptop, as everything there is.

**On both**

- The view follows the file, and the images and styles of an HTML page. It keeps its place on the page.
- Markdown shows the images in its folder, and folders in there. Others are links that open the image.
- Read-only. Pages run their scripts, but reach neither terminals nor logins.
- Running servers such as `localhost:3000` are not covered.

## Decisions

- **Same code everywhere.** Finding, sharing and reading files is in `tabmux-protocol/src/files.rs`. The window uses it for own files, `tabmuxd` for the other devices.
- **Files go through the server of the phone page**, at `/file/<token>/<path>`. The checks of that server apply (own address, same Tailscale user). The token is random, belongs to one previewed file, and opens only the folder that file is in. It is only given to allowed devices, through their connection. Forgetting a device ends all of them; the others get new ones by themselves.
- **Sealed twice:** the frame has no origin of its own, and the server says so too (`Content-Security-Policy: sandbox`), in case somebody opens the address directly. The page of the phone may read files as text. A previewed page may not, so its scripts cannot read what else is in the folder.
- **Asking again is the way to notice changes.** A device asks for the file it shows every 2 seconds, and gets its version. The version also changes when something that the page loaded does. There is nothing to clean up when a device disappears. These questions wait for each other, but nothing else waits for them, because a network drive may never answer.
- **Refreshing:** pages without an origin do not keep their place when they load again. So the server adds a small script to HTML pages, which tells the viewer where the page is, and goes there again. The new page loads behind the old one, so that nothing flashes. Browsers do not say whether they loaded the page or an error message, but that script does: as long as it is not heard, the old page stays. Pages that forbid such scripts are refreshed too, but start at the top.
- **A window never loads from another laptop directly.** macOS does not allow it, and the page would know addresses in the network. The loopback server for previews fetches the files instead.
- **Mentioned files:** full-screen programs keep no history, so `tabmuxd` looks at each screen that changed, every 2 seconds, and remembers what looks like the name of a file. Only files that exist are listed. Terminals can contain anything, so the search looks at no word that is longer than a path can be.
- **Names that were wrapped** by the program itself are tried together with the next line, because terminals on a phone are narrow.
- **The last answer** comes from the agent's own report, which is dropped as soon as somebody has seen it. The text is kept apart until the agent works again. It is never saved.
- **Versions** may differ. A laptop says whether it can show files, and is not asked otherwise. It lists preview tabs only for laptops that understand them.
- **Images came later** (v0.1.20). Older versions drop a connection that mentions a kind of file they do not know. So phones and laptops say in their greeting that they know images, and hear nothing about images otherwise. `tabmuxd` says so in its state (`supports_images`), because a window may be newer than the `tabmuxd` it talks to.
- **Images are `<img>`**, in which drawings (SVG) run no scripts and load nothing. A new version appears once all of it has arrived. While a program still writes it, the old one stays.
- **Images in Markdown have to be in its folder**, because the token of a file opens nothing else. Anything more would let a text reach files that nobody opened.

## Approaches considered

- **Sending files through the existing connection:** no new addresses, but a page with images would need all of them packed into one, and scripts and styles rewritten.
- **Opening previews on the phone only for tabs that are open on the laptop:** simple, but nobody is at the laptop to open them.
- **Copying the file to this laptop:** works offline, but leaves copies that nobody keeps up to date.
