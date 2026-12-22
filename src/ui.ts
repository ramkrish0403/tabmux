import { Menu, type MenuOptions } from "@tauri-apps/api/menu";
import { backend } from "./backend";
import {
  collectAllTabIds,
  getActiveTab,
  getActiveWorkspace,
  getAdjacentTabId,
  getAdjacentWorkspaceId,
  getWorkspaceSubtitle,
  isMacPlatform,
} from "./state";
import { PreviewManager } from "./previewManager";
import { TerminalManager } from "./terminalManager";
import type { ServerEvent, StateSnapshot, TabDto, WorkspaceDto } from "./types";

export class TabmuxApp {
  private state: StateSnapshot = { active_workspace_id: null, workspaces: [] };
  private sidebarCollapsed = false;
  private editingWorkspaceId: string | null = null;
  private editingTabId: string | null = null;
  private readonly isMac = isMacPlatform();

  private readonly root: HTMLElement;
  private readonly sidebarEl: HTMLElement;
  private readonly workspaceListEl: HTMLElement;
  private readonly tabListEl: HTMLElement;
  private readonly terminalHostEl: HTMLElement;
  private readonly terminals: TerminalManager;
  private readonly previews: PreviewManager;

  constructor(root: HTMLElement) {
    this.root = root;
    this.root.innerHTML = `
      <div class="shell">
        <aside class="sidebar" id="sidebar">
          <div class="sidebar-header">
            <div class="brand">
              <img class="brand-icon" src="/icon.png" alt="tabmux" width="18" height="18" />
              <span class="brand-name">tabmux</span>
            </div>
            <button class="icon-btn" id="btn-collapse" title="Toggle Sidebar (${this.isMac ? "⌘B" : "Ctrl+Shift+B"})" aria-label="Toggle Sidebar">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none">
                <rect x="2" y="2.5" width="12" height="11" rx="2" stroke="currentColor" stroke-width="1.4"/>
                <line x1="6" y1="2.5" x2="6" y2="13.5" stroke="currentColor" stroke-width="1.4"/>
              </svg>
            </button>
          </div>
          <div class="workspace-list" id="workspace-list"></div>
          <div class="sidebar-footer">
            <button class="footer-btn primary" id="btn-new-ws" title="New Workspace (${this.isMac ? "⌘⇧N" : "Ctrl+Shift+N"})">
              <span>+ Workspace</span>
            </button>
            <button class="footer-btn restart" id="btn-restart" title="Restart UI while keeping all live shells & agents running (closing the window saves & stops everything)">
              <svg width="12" height="12" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M13.5 8a5.5 5.5 0 1 1-1.4-3.67M13.5 2.5v3h-3" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
              </svg>
              <span>Restart</span>
            </button>
          </div>
        </aside>

        <main class="main-pane">
          <header class="tabbar">
            <button class="icon-btn expand-btn" id="btn-expand" title="Show Sidebar" aria-label="Show Sidebar">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="none">
                <rect x="2" y="2.5" width="12" height="11" rx="2" stroke="currentColor" stroke-width="1.4"/>
                <line x1="6" y1="2.5" x2="6" y2="13.5" stroke="currentColor" stroke-width="1.4"/>
              </svg>
            </button>
            <div class="tab-list" id="tab-list"></div>
            <button class="icon-btn new-tab-btn" id="btn-new-tab" title="New Tab (${this.isMac ? "⌘T" : "Ctrl+Shift+T"})" aria-label="New Tab">+</button>
          </header>
          <section class="terminal-host" id="terminal-host"></section>
        </main>
      </div>
    `;

    this.sidebarEl = this.root.querySelector("#sidebar")!;
    this.workspaceListEl = this.root.querySelector("#workspace-list")!;
    this.tabListEl = this.root.querySelector("#tab-list")!;
    this.terminalHostEl = this.root.querySelector("#terminal-host")!;
    this.previews = new PreviewManager(this.terminalHostEl);
    this.terminals = new TerminalManager(this.terminalHostEl, {
      getTabContext: (tabId) => {
        for (const ws of this.state.workspaces) {
          const tab = ws.tabs.find((t) => t.id === tabId);
          if (tab) {
            return { workspaceId: ws.id, cwd: tab.cwd };
          }
        }
        return null;
      },
      onOpenPreview: (ctx, sourceTabId, resolved) => {
        void backend.openPreviewTab(
          ctx.workspaceId,
          sourceTabId,
          resolved.canonical_path,
          ctx.cwd,
        );
      },
    });

    this.bindStaticControls();
    this.bindKeyboardShortcuts();
  }

  public async start(): Promise<void> {
    try {
      const initial = await backend.connectStream((event) => this.handleEvent(event));
      this.applyState(initial);
    } catch (err) {
      this.terminalHostEl.innerHTML = `
        <div class="error-banner">
          Failed to connect to <code>tabmuxd</code>: ${escapeHtml(String(err))}
        </div>
      `;
    }
  }

  private handleEvent(event: ServerEvent): void {
    switch (event.type) {
      case "state_changed":
        this.applyState(event.state);
        break;
      case "tab_output":
        this.terminals.writeOutput(event.tab_id, new Uint8Array(event.data));
        break;
      case "tab_exited":
        this.terminals.markExited(event.tab_id, event.code);
        break;
    }
  }

  private applyState(next: StateSnapshot): void {
    this.state = next;
    const liveIds = collectAllTabIds(next);
    this.terminals.pruneRemovedTabs(liveIds);
    this.previews.pruneRemovedTabs(liveIds);
    this.renderWorkspaces();
    this.renderTabs();

    const activeWs = getActiveWorkspace(this.state);
    const activeTab = getActiveTab(activeWs);
    if (activeWs && activeTab) {
      if (isPreviewTab(activeTab)) {
        this.terminals.hideAll();
        void this.previews.showTab(activeWs.id, activeTab);
      } else {
        this.previews.hideAll();
        void this.terminals.showTab(activeTab.id);
      }
    }
  }

  private async chooseFolder(ws?: WorkspaceDto): Promise<void> {
    if (!this.state.supports_workspace_folders) {
      void backend.showMessage("Fully quit and reopen Tabmux to enable workspace folders with the updated daemon.");
      return;
    }
    try {
      const folder = await backend.pickWorkspaceFolder(ws?.folder ?? getActiveTab(ws ?? null)?.cwd);
      if (!folder) return;
      if (ws) {
        await backend.setWorkspaceFolder(ws.id, folder);
      } else {
        await backend.createWorkspace(folder.split("/").pop() || "/", folder);
      }
    } catch (err) {
      void backend.showMessage(String(err));
    }
  }

  private async showMenu(event: MouseEvent, items: MenuOptions["items"]): Promise<void> {
    event.preventDefault();
    const menu = await Menu.new({ items });
    try {
      await menu.popup();
    } finally {
      await menu.close();
    }
  }

  private renderWorkspaces(): void {
    const activeWs = getActiveWorkspace(this.state);
    this.workspaceListEl.innerHTML = "";

    this.state.workspaces.forEach((ws, idx) => {
      const isActive = activeWs?.id === ws.id;
      const activeTab = getActiveTab(ws);
      const item = document.createElement("div");
      item.className = `ws-item${isActive ? " active" : ""}`;

      if (this.editingWorkspaceId === ws.id) {
        const input = document.createElement("input");
        input.className = "inline-rename";
        input.value = ws.name;
        let committed = false;
        const commit = () => {
          if (committed) return;
          committed = true;
          const val = input.value.trim();
          this.editingWorkspaceId = null;
          if (val && val !== ws.name) {
            void backend.renameWorkspace(ws.id, val);
          } else {
            this.renderWorkspaces();
          }
          this.terminals.focusActive();
        };
        input.addEventListener("keydown", (e) => {
          e.stopPropagation();
          if (e.key === "Enter") commit();
          if (e.key === "Escape") {
            committed = true;
            this.editingWorkspaceId = null;
            this.renderWorkspaces();
            this.terminals.focusActive();
          }
        });
        input.addEventListener("blur", commit);
        item.appendChild(input);
        requestAnimationFrame(() => {
          input.focus();
          input.select();
        });
      } else {
        const main = document.createElement("div");
        main.className = "ws-content";

        const top = document.createElement("div");
        top.className = "ws-title-row";

        const title = document.createElement("span");
        title.className = "ws-title";
        title.textContent = ws.name;
        top.appendChild(title);

        if (idx < 9) {
          const badge = document.createElement("span");
          badge.className = "ws-shortcut";
          badge.textContent = `${idx + 1}`;
          top.appendChild(badge);
        }

        const sub = document.createElement("div");
        sub.className = "ws-subtitle";
        if (activeTab && isPreviewTab(activeTab)) {
          const dot = document.createElement("span");
          dot.className = `preview-dot ${activeTab.kind === "html" ? "html" : "md"}`;
          dot.title = `${activeTab.kind === "html" ? "HTML" : "Markdown"} preview`;
          sub.appendChild(dot);
        } else if (activeTab?.agent) {
          const dot = document.createElement("span");
          dot.className = "agent-dot";
          dot.title = `${activeTab.agent.tool} running`;
          sub.appendChild(dot);
        }
        const subText = document.createElement("span");
        subText.className = "ws-subtitle-text";
        subText.textContent = getWorkspaceSubtitle(ws);
        sub.appendChild(subText);

        main.appendChild(top);
        main.appendChild(sub);

        const closeBtn = document.createElement("button");
        closeBtn.className = "item-close";
        closeBtn.title = "Close Workspace";
        closeBtn.textContent = "×";
        closeBtn.addEventListener("click", (e) => {
          e.stopPropagation();
          void backend.closeWorkspace(ws.id);
        });

        const folderBtn = document.createElement("button");
        folderBtn.className = "item-close workspace-folder";
        folderBtn.title = ws.folder ? `Change workspace folder — ${ws.folder}` : "Set workspace folder";
        folderBtn.setAttribute("aria-label", folderBtn.title);
        folderBtn.innerHTML = `<svg width="15" height="15" viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M2 3h4l2 2h6v8H2Z" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"/>
        </svg>`;
        folderBtn.addEventListener("click", (e) => {
          e.stopPropagation();
          void this.chooseFolder(ws);
        });
        item.addEventListener("contextmenu", (e) => {
          void this.showMenu(e, [
            { text: "New Tab", action: () => void backend.createTab(ws.id) },
            { text: ws.folder ? "Change Folder…" : "Set Folder…", action: () => void this.chooseFolder(ws) },
            { text: "Rename Workspace", action: () => {
              this.editingWorkspaceId = ws.id;
              this.renderWorkspaces();
            } },
            { item: "Separator" },
            { text: "Close Workspace", action: () => void backend.closeWorkspace(ws.id) },
          ]);
        });

        item.appendChild(main);
        item.appendChild(folderBtn);
        item.appendChild(closeBtn);

        item.addEventListener("click", () => {
          if (activeWs?.id !== ws.id) {
            void backend.selectWorkspace(ws.id);
          } else {
            this.terminals.focusActive();
          }
        });

        item.addEventListener("dblclick", (e) => {
          e.stopPropagation();
          this.editingWorkspaceId = ws.id;
          this.renderWorkspaces();
        });
      }

      this.workspaceListEl.appendChild(item);
    });
  }

  private renderTabs(): void {
    const activeWs = getActiveWorkspace(this.state);
    const activeTab = getActiveTab(activeWs);
    this.tabListEl.innerHTML = "";
    if (!activeWs) return;

    for (const tab of activeWs.tabs) {
      const isActive = activeTab?.id === tab.id;
      const el = document.createElement("div");
      el.className = `tab-item${isActive ? " active" : ""}`;

      if (this.editingTabId === tab.id) {
        const input = document.createElement("input");
        input.className = "inline-rename tab-rename";
        input.value = tab.name;
        let committed = false;
        const commit = () => {
          if (committed) return;
          committed = true;
          const val = input.value.trim();
          this.editingTabId = null;
          if (val && val !== tab.name) {
            void backend.renameTab(tab.id, val);
          } else {
            this.renderTabs();
          }
          this.terminals.focusActive();
        };
        input.addEventListener("keydown", (e) => {
          e.stopPropagation();
          if (e.key === "Enter") commit();
          if (e.key === "Escape") {
            committed = true;
            this.editingTabId = null;
            this.renderTabs();
            this.terminals.focusActive();
          }
        });
        input.addEventListener("blur", commit);
        el.appendChild(input);
        requestAnimationFrame(() => {
          input.focus();
          input.select();
        });
      } else {
        if (tab.kind === "markdown") {
          const pill = document.createElement("span");
          pill.className = "kind-pill md";
          pill.textContent = "MD";
          el.appendChild(pill);
        } else if (tab.kind === "html") {
          const pill = document.createElement("span");
          pill.className = "kind-pill html";
          pill.textContent = "HTML";
          el.appendChild(pill);
        } else if (tab.agent) {
          const pill = document.createElement("span");
          pill.className = "agent-pill";
          pill.textContent = tab.agent.tool;
          el.appendChild(pill);
        }

        const label = document.createElement("span");
        label.className = "tab-label";
        label.textContent = tab.name;
        label.title = tab.file_path ?? tab.cwd;
        el.appendChild(label);

        const closeBtn = document.createElement("button");
        closeBtn.className = "item-close tab-close";
        closeBtn.title = "Close Tab";
        closeBtn.textContent = "×";
        closeBtn.addEventListener("click", (e) => {
          e.stopPropagation();
          void backend.closeTab(tab.id);
        });
        el.appendChild(closeBtn);

        el.addEventListener("click", () => {
          if (activeTab?.id !== tab.id) {
            void backend.selectTab(activeWs.id, tab.id);
          } else {
            this.terminals.focusActive();
          }
        });

        el.addEventListener("contextmenu", (e) => {
          const items: NonNullable<MenuOptions["items"]> = [
            { text: "Rename Tab", action: () => {
              this.editingTabId = tab.id;
              this.renderTabs();
            } },
            { text: tab.file_path ? "Copy File Path" : "Copy Working Directory",
              action: async () => {
                const path = tab.file_path ?? await backend.tabCwd(tab.id);
                await backend.writeClipboard(path);
              } },
          ];
          if (this.state.supports_session_binding && !isPreviewTab(tab) &&
              tab.exited_code == null && !this.terminals.hasExited(tab.id)) {
            items.push({
              text: "Save Chat ID from Clipboard",
              action: async () => {
                try {
                  await backend.bindSession(tab.id);
                  void backend.showMessage("Chat ID saved for this agent. If you switch chats, save the new ID.");
                } catch (err) {
                  void backend.showMessage(String(err));
                }
              },
            });
          }
          if (tab.exited_code != null || this.terminals.hasExited(tab.id)) {
            items.push({ text: "Restart Shell", action: async () => {
              await backend.restartTab(tab.id);
              this.terminals.markRestarted(tab.id);
            } });
          }
          items.push({ item: "Separator" }, { text: "Close Tab", action: () => void backend.closeTab(tab.id) });
          void this.showMenu(e, items);
        });

        el.addEventListener("dblclick", (e) => {
          e.stopPropagation();
          this.editingTabId = tab.id;
          this.renderTabs();
        });
      }

      this.tabListEl.appendChild(el);
    }
  }

  private toggleSidebar(): void {
    this.sidebarCollapsed = !this.sidebarCollapsed;
    this.sidebarEl.classList.toggle("collapsed", this.sidebarCollapsed);
    this.root
      .querySelector("#btn-expand")
      ?.classList.toggle("visible", this.sidebarCollapsed);
    this.terminals.scheduleFitActive();
    this.terminals.focusActive();
  }

  private bindStaticControls(): void {
    this.root
      .querySelector("#btn-collapse")
      ?.addEventListener("click", () => this.toggleSidebar());
    this.root
      .querySelector("#btn-expand")
      ?.addEventListener("click", () => this.toggleSidebar());
    this.root.querySelector("#btn-new-ws")?.addEventListener("click", () => {
      void this.chooseFolder();
    });
    this.root.querySelector("#btn-new-tab")?.addEventListener("click", () => {
      const ws = getActiveWorkspace(this.state);
      if (ws) void backend.createTab(ws.id);
    });
    this.root.querySelector("#btn-restart")?.addEventListener("click", () => {
      void backend.restartUi();
    });
  }

  private bindKeyboardShortcuts(): void {
    window.addEventListener("keydown", (ev: KeyboardEvent) => {
      if (this.editingWorkspaceId || this.editingTabId) return;

      const mod = this.isMac ? ev.metaKey : ev.ctrlKey && ev.shiftKey;
      const zoomMod = this.isMac ? ev.metaKey : ev.ctrlKey;
      const key = ev.key.toLowerCase();

      // New horizontal tab
      if (mod && key === "t") {
        ev.preventDefault();
        const ws = getActiveWorkspace(this.state);
        if (ws) void backend.createTab(ws.id);
        return;
      }

      // Close active tab
      if (mod && key === "w") {
        ev.preventDefault();
        const tab = getActiveTab(getActiveWorkspace(this.state));
        if (tab) void backend.closeTab(tab.id);
        return;
      }

      // New workspace
      if (mod && key === "n") {
        ev.preventDefault();
        void this.chooseFolder();
        return;
      }

      // Rename active workspace
      if (mod && key === "r") {
        ev.preventDefault();
        const ws = getActiveWorkspace(this.state);
        if (ws) {
          this.editingWorkspaceId = ws.id;
          this.renderWorkspaces();
        }
        return;
      }

      // Rename active tab
      if (mod && key === "e") {
        ev.preventDefault();
        const tab = getActiveTab(getActiveWorkspace(this.state));
        if (tab) {
          this.editingTabId = tab.id;
          this.renderTabs();
        }
        return;
      }

      // Toggle sidebar
      if (mod && key === "b") {
        ev.preventDefault();
        this.toggleSidebar();
        return;
      }

      // Full Quit (Option 1: save & stop daemon)
      if (mod && key === "q") {
        ev.preventDefault();
        void backend.fullQuit();
        return;
      }

      // Next / Prev workspace (Ctrl+Shift+Up/Down)
      if (ev.ctrlKey && ev.shiftKey && (ev.key === "ArrowUp" || ev.key === "ArrowDown")) {
        ev.preventDefault();
        const nextId = getAdjacentWorkspaceId(
          this.state,
          ev.key === "ArrowDown" ? 1 : -1,
        );
        if (nextId) void backend.selectWorkspace(nextId);
        return;
      }

      // Next / Prev horizontal tab (Ctrl+Tab / Ctrl+Shift+Tab)
      if (ev.ctrlKey && ev.key === "Tab") {
        ev.preventDefault();
        const ws = getActiveWorkspace(this.state);
        const nextTab = getAdjacentTabId(ws, ev.shiftKey ? -1 : 1);
        if (ws && nextTab) void backend.selectTab(ws.id, nextTab);
        return;
      }

      // Alt+1..9 jump directly to workspace 1..9
      if (ev.altKey && !ev.ctrlKey && !ev.metaKey && ev.key >= "1" && ev.key <= "9") {
        const idx = Number(ev.key) - 1;
        const ws = this.state.workspaces[idx];
        if (ws) {
          ev.preventDefault();
          void backend.selectWorkspace(ws.id);
        }
        return;
      }

      // Font zoom
      if (zoomMod && (ev.key === "=" || ev.key === "+")) {
        ev.preventDefault();
        this.terminals.adjustFontSize(1);
      } else if (zoomMod && ev.key === "-") {
        ev.preventDefault();
        this.terminals.adjustFontSize(-1);
      } else if (zoomMod && ev.key === "0") {
        ev.preventDefault();
        this.terminals.adjustFontSize("reset");
      }
    });
  }
}

function isPreviewTab(tab: TabDto): boolean {
  return tab.kind === "markdown" || tab.kind === "html";
}

function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}
