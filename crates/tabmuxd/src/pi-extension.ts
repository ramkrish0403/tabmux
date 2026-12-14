// Managed by tabmux hooks install
import { spawnSync } from "node:child_process";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

export default function (pi: ExtensionAPI) {
  if (!process.env.TABMUX_TAB_ID) return;
  pi.on("session_start", (_event, ctx) => {
    if (!ctx.sessionManager.getSessionFile()) return;
    spawnSync(__TABMUXD__, ["hook", "pi"], {
      input: JSON.stringify({
        hook_event_name: "session_start",
        session_id: ctx.sessionManager.getSessionId(),
      }),
      timeout: 4000,
      stdio: ["pipe", "ignore", "ignore"],
    });
  });
}
