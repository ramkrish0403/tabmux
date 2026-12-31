# Redesign of the window and the phone page

The same features, easier to find and calmer to look at. Nothing was removed.

## Order of things

- **The list on the left** names each computer, with its workspaces below. A workspace says in its second line what matters most in it: a question, a result, what an agent is working on, or else the tab used last.
- **One line above the list** counts what waits for the user on all computers. A click leads to the most urgent one.
- **+** starts agents, terminals and web pages, with their names. It replaces separate buttons for tabs and pages.
- **Go to…** finds tabs, files and commands by name, on all computers.
- **⋯ on a workspace** and right-clicks open the same menu. **⋯ at the bottom of the list** is about the app: restart, shortcuts, quit.
- **Files** at the end of the tab bar lists what there is to see in the workspace. The last three that were opened come first, then the newest.
- **On the phone**, the menu at the top is about the tab, the one beside the keys about the agent. The list has two sides, tabs and files, so many files never push the workspaces away. Answers are buttons with their words.

## Rules

- **States** have a shape and a colour each, the same everywhere: dot for a question, ! for a failure, tick for a result, ring for work. That is also the order of urgency.
- **What is chosen is brighter**, never coloured. Colours are for states and for the one main action.
- **Profiles are square, states are round.** A profile is a short line at the left of its tabs, or a small square in menus. Along the top it would look like the mark of the selected tab.
- **Words first.** Only +, ×, ⋯ and arrows stand alone. Everything else has a label.
- **What cannot be used now** stays in its place, dimmed, and says why.
- **Letters:** Inter in 15, 13 and 12 px, nothing smaller. Terminals keep their font.
- **Corners:** 8 px for what is pressed, 10 px for what opens, 16 px on the phone.
- **Closing asks** only if an agent is in the middle of something. On the phone it always asks.

## Decisions

- **Menus are drawn by the interface**, not by the system. They can show icons, states and reasons, and look the same on Linux and macOS. Pages lie above the interface, so each menu asks them for room. The panels did that already.
- **Shared parts:** `look.css`, `agentState.ts`, `files.ts` and the font are used by the window and the phone. The font is part of the app, so nothing is loaded from elsewhere.
- **Answers do not resize the terminal** on the phone. The program would draw everything again just when the user wants to read. The terminal moves up instead, as far as its text needs.
- **No line for "working" below the phone's terminal.** It would come and go all the time. The ring in the bar says it.
- **Versions** may differ. New fields are optional, and new requests go only to daemons that report them.

## Approaches considered

- **Only new colours and spacing:** quick, but the unexplained icons and the many buttons stay.
- **Agents in a list of their own:** shorter ways to them, but every tab would be in two places.
- **Split panes and docks as in larger tools:** more on the screen at once, against the purpose of a small app.
