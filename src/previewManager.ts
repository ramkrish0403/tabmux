import { backend } from "./backend";
import { renderMarkdown } from "./markdown";
import type { PreviewFileContent, TabDto } from "./types";

type ViewMode = "rendered" | "source";

interface ManagedPreview {
  tabId: string;
  workspaceId: string;
  filePath: string;
  kind: "markdown" | "html";
  mode: ViewMode;
  container: HTMLDivElement;
  pathBtn: HTMLButtonElement;
  statusEl: HTMLSpanElement;
  btnRendered: HTMLButtonElement;
  btnSource: HTMLButtonElement;
  bodyEl: HTMLDivElement;
  lastModifiedMs: number;
  lastContent: PreviewFileContent | null;
  loaded: boolean;
}

const POLL_INTERVAL_MS = 1500;

function dirname(filePath: string): string {
  const idx = filePath.lastIndexOf("/");
  if (idx <= 0) return "/";
  return filePath.slice(0, idx);
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export class PreviewManager {
  private readonly host: HTMLElement;
  private readonly previews = new Map<string, ManagedPreview>();
  private activeTabId: string | null = null;
  private pollTimer: number | null = null;
  private polling = false;

  constructor(host: HTMLElement) {
    this.host = host;
    this.pollTimer = window.setInterval(() => {
      void this.pollActiveFile();
    }, POLL_INTERVAL_MS);
  }

  public async showTab(workspaceId: string, tab: TabDto): Promise<void> {
    if (tab.kind !== "markdown" && tab.kind !== "html") return;
    const filePath = tab.file_path ?? "";
    this.activeTabId = tab.id;

    let entry = this.previews.get(tab.id);
    if (!entry) {
      entry = this.createPreview(workspaceId, tab.id, filePath, tab.kind);
      this.previews.set(tab.id, entry);
    } else {
      entry.workspaceId = workspaceId;
    }

    for (const [id, item] of this.previews) {
      item.container.classList.toggle("active", id === tab.id);
    }

    if (!entry.loaded) {
      await this.loadEntry(entry, false);
    }
  }

  public hideAll(): void {
    this.activeTabId = null;
    for (const item of this.previews.values()) {
      item.container.classList.remove("active");
    }
  }

  public pruneRemovedTabs(liveIds: Set<string>): void {
    for (const [id, entry] of this.previews) {
      if (!liveIds.has(id)) {
        entry.container.remove();
        this.previews.delete(id);
        if (this.activeTabId === id) {
          this.activeTabId = null;
        }
      }
    }
  }

  public destroy(): void {
    if (this.pollTimer !== null) {
      window.clearInterval(this.pollTimer);
      this.pollTimer = null;
    }
  }

  private createPreview(
    workspaceId: string,
    tabId: string,
    filePath: string,
    kind: "markdown" | "html",
  ): ManagedPreview {
    const container = document.createElement("div");
    container.className = "preview-surface";

    const toolbar = document.createElement("div");
    toolbar.className = "preview-toolbar";

    const left = document.createElement("div");
    left.className = "preview-toolbar-left";

    const badge = document.createElement("span");
    badge.className = `kind-pill ${kind === "markdown" ? "md" : "html"}`;
    badge.textContent = kind === "markdown" ? "MD" : "HTML";

    const pathBtn = document.createElement("button");
    pathBtn.type = "button";
    pathBtn.className = "preview-path-btn";
    pathBtn.textContent = filePath || "(unknown path)";
    pathBtn.title = `${filePath}\nClick to copy path`;

    left.appendChild(badge);
    left.appendChild(pathBtn);

    const right = document.createElement("div");
    right.className = "preview-toolbar-right";

    const statusEl = document.createElement("span");
    statusEl.className = "preview-status";

    const seg = document.createElement("div");
    seg.className = "preview-mode-toggle";

    const btnRendered = document.createElement("button");
    btnRendered.type = "button";
    btnRendered.className = "preview-mode-btn active";
    btnRendered.textContent = "Rendered";

    const btnSource = document.createElement("button");
    btnSource.type = "button";
    btnSource.className = "preview-mode-btn";
    btnSource.textContent = "Source";

    seg.appendChild(btnRendered);
    seg.appendChild(btnSource);

    const btnReload = document.createElement("button");
    btnReload.type = "button";
    btnReload.className = "preview-action-btn";
    btnReload.title = "Reload from disk";
    btnReload.textContent = "Reload";

    right.appendChild(statusEl);
    right.appendChild(seg);
    right.appendChild(btnReload);

    toolbar.appendChild(left);
    toolbar.appendChild(right);

    const bodyEl = document.createElement("div");
    bodyEl.className = "preview-body";

    container.appendChild(toolbar);
    container.appendChild(bodyEl);
    this.host.appendChild(container);

    const entry: ManagedPreview = {
      tabId,
      workspaceId,
      filePath,
      kind,
      mode: "rendered",
      container,
      pathBtn,
      statusEl,
      btnRendered,
      btnSource,
      bodyEl,
      lastModifiedMs: 0,
      lastContent: null,
      loaded: false,
    };

    pathBtn.addEventListener("click", () => {
      if (!entry.filePath) return;
      void backend
        .writeClipboard(entry.filePath)
        .then(() => this.flashStatus(entry, "Path copied"))
        .catch(() => {});
    });

    btnRendered.addEventListener("click", () => {
      if (entry.mode === "rendered") return;
      entry.mode = "rendered";
      this.syncModeButtons(entry);
      this.renderBody(entry, false);
    });

    btnSource.addEventListener("click", () => {
      if (entry.mode === "source") return;
      entry.mode = "source";
      this.syncModeButtons(entry);
      this.renderBody(entry, false);
    });

    btnReload.addEventListener("click", () => {
      void this.loadEntry(entry, true);
    });

    return entry;
  }

  private syncModeButtons(entry: ManagedPreview): void {
    entry.btnRendered.classList.toggle("active", entry.mode === "rendered");
    entry.btnSource.classList.toggle("active", entry.mode === "source");
  }

  private flashStatus(entry: ManagedPreview, label: string): void {
    entry.statusEl.textContent = label;
    entry.statusEl.classList.add("visible");
    window.setTimeout(() => {
      if (entry.statusEl.textContent === label) {
        entry.statusEl.classList.remove("visible");
      }
    }, 1800);
  }

  private async loadEntry(entry: ManagedPreview, manual: boolean): Promise<void> {
    if (!entry.filePath) {
      entry.bodyEl.innerHTML = `<div class="preview-error">No file path associated with this tab.</div>`;
      entry.loaded = true;
      return;
    }

    try {
      const data = await backend.readPreviewFile(entry.filePath);
      const changed = entry.loaded && data.modified_ms !== entry.lastModifiedMs;
      entry.lastContent = data;
      entry.lastModifiedMs = data.modified_ms;
      entry.loaded = true;
      entry.pathBtn.textContent = data.canonical_path;
      entry.pathBtn.title = `${data.canonical_path} (${formatBytes(data.size_bytes)})\nClick to copy path`;
      this.renderBody(entry, true);
      if (manual) {
        this.flashStatus(entry, "Reloaded");
      } else if (changed) {
        this.flashStatus(entry, "Updated");
      }
    } catch (err) {
      entry.loaded = true;
      const msg = document.createElement("div");
      msg.className = "preview-error";
      msg.textContent = `Unable to load preview: ${String(err)}`;
      entry.bodyEl.replaceChildren(msg);
    }
  }

  private renderBody(entry: ManagedPreview, preserveScroll: boolean): void {
    const data = entry.lastContent;
    if (!data) return;

    const prevScrollEl = entry.bodyEl.firstElementChild as HTMLElement | null;
    const prevScrollTop = preserveScroll && prevScrollEl ? prevScrollEl.scrollTop : 0;

    if (entry.mode === "source") {
      const wrap = document.createElement("div");
      wrap.className = "preview-source-wrap";
      const pre = document.createElement("pre");
      pre.className = "preview-source";
      const code = document.createElement("code");
      code.textContent = data.content;
      pre.appendChild(code);
      wrap.appendChild(pre);
      entry.bodyEl.replaceChildren(wrap);
      if (preserveScroll) wrap.scrollTop = prevScrollTop;
      return;
    }

    if (entry.kind === "html") {
      const iframe = document.createElement("iframe");
      iframe.className = "preview-iframe";
      // Strict sandbox: scripts may run, NO allow-same-origin, zero Tauri IPC access.
      iframe.setAttribute("sandbox", "allow-scripts");
      iframe.setAttribute("referrerpolicy", "no-referrer");
      if (data.html_url) {
        iframe.src = `${data.html_url}?v=${data.modified_ms}`;
      } else {
        iframe.srcdoc = data.content;
      }
      entry.bodyEl.replaceChildren(iframe);
      return;
    }

    // Markdown rendered view
    const scroll = document.createElement("div");
    scroll.className = "preview-markdown-scroll";
    const article = document.createElement("article");
    article.className = "preview-markdown";
    article.innerHTML = renderMarkdown(data.content);

    article.addEventListener("click", (ev) => {
      const target = ev.target as HTMLElement | null;
      if (!target) return;

      const copyBtn = target.closest(".md-code-copy") as HTMLButtonElement | null;
      if (copyBtn) {
        const block = copyBtn.closest(".md-code-block");
        const codeText = block?.querySelector("pre code")?.textContent ?? "";
        void backend.writeClipboard(codeText).then(() => {
          copyBtn.textContent = "Copied";
          window.setTimeout(() => {
            copyBtn.textContent = "Copy";
          }, 1200);
        });
        return;
      }

      const link = target.closest("a[data-href]") as HTMLAnchorElement | null;
      if (!link) return;
      ev.preventDefault();
      const href = link.getAttribute("data-href") ?? "";
      if (!href) return;

      if (href.startsWith("#")) {
        const anchorId = href.slice(1);
        const dest = article.querySelector(`[id="${CSS.escape(anchorId)}"]`);
        dest?.scrollIntoView({ behavior: "smooth", block: "start" });
        return;
      }

      if (href.startsWith("http://") || href.startsWith("https://")) {
        void backend.openExternalUrl(href).catch(() => {});
        return;
      }

      // Local relative/absolute .md/.html link: open in a preview tab right beside this one.
      const baseDir = dirname(entry.filePath);
      void backend
        .openPreviewTab(entry.workspaceId, entry.tabId, href, baseDir)
        .catch(() => {
          this.flashStatus(entry, "Target not previewable");
        });
    });

    scroll.appendChild(article);
    entry.bodyEl.replaceChildren(scroll);
    if (preserveScroll) scroll.scrollTop = prevScrollTop;
  }

  private async pollActiveFile(): Promise<void> {
    if (this.polling || !this.activeTabId) return;
    const entry = this.previews.get(this.activeTabId);
    if (!entry || !entry.loaded || !entry.filePath) return;

    this.polling = true;
    try {
      const mtime = await backend.statPreviewMtime(entry.filePath);
      if (mtime !== null && mtime !== entry.lastModifiedMs) {
        await this.loadEntry(entry, false);
      }
    } catch {
      // Ignore transient stat failures while file is being rewritten
    } finally {
      this.polling = false;
    }
  }
}
