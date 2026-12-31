# Moving and pinning tabs

Tabs stayed where they were opened, and going to a tab in another workspace took two
clicks. Now tabs can be put in another order, moved to another workspace, and pinned to the
top of the list.

## What the user gets

- **Another order:** drag a tab along the bar.
- **Another workspace:** drag a tab onto a workspace in the list, or choose **Move to…** in
  its menu. The program in it goes on in the folder it is in.
- **Pinned tabs:** a section at the top of the list, with tabs of any workspace on any
  connected computer. One click goes there. Drag a tab into it or choose **Pin**, and drag
  the pinned ones to change their order. A pinned tab stays in its workspace.
- **The whole name** of a tab, and where it is, when the mouse rests on it.
- **On the phone:** pinned tabs come after what waits for the user, and first in the list
  that opens with the name of a tab. **Pin** and **Move to…** are in the menu of the tab.
- **The colour of a browser profile** is a short line at the left of the tab. Along the top
  it looked like the mark of the selected tab, which other programs draw there.

## Decisions

- **A pin belongs to the tab.** The computer that has the tab stores it, so every window and
  phone shows the same pins, and nothing has to be kept in step.
- **The order is a number in the tab** (`pinned`), because no computer knows the pins of all
  others. It is a time in microseconds: a new pin gets the current one, and one that is
  dropped between two others gets the middle of theirs. Whoever moves a pin works the number
  out (`src/pins.ts`), because it sees all of them. If there is no room left between two,
  those behind move up.
- **A tab moves only within its computer.** A running program cannot go to another one.
  While dragging, workspaces elsewhere are dimmed.
- **The view goes along with the tab it shows,** whoever moves it. Moving any other tab
  changes nothing on the screen.
- **A workspace whose last tab leaves is closed,** as when that tab is closed.
- **Pages and files can be pinned too.** Phones list terminals only, as before, and other
  laptops do not list web pages.
- **Dragging uses the mouse directly,** not the drag and drop of the browser engine, which
  shows its own picture, differs between Linux and macOS, and gets lost over web pages. The
  lists are not drawn again meanwhile, so what is dragged stays the same element.

## Protocol

| Where | What |
|---|---|
| `TabDto`, list for devices | `pinned`: the number, or missing |
| `ClientRequest::PinTab` | `tab_id`, `rank` (missing to unpin) |
| `ClientRequest::MoveTab` | `tab_id`, `workspace_id`, `before`: a tab, or missing for the end |
| `StateSnapshot` | `supports_arranging_tabs` |
| `LaptopDto`, `welcome` | `arranges_tabs` |
| Messages of devices | `pin` and `move` with the same fields and an `id` |

Older daemons drop the connection on a request they do not know, and older laptops never
answer. So both are only sent to those that said they can do it. Otherwise the window has no
such choices for own tabs, and says for others what to update.
