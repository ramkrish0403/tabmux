import { Channel, invoke } from "@tauri-apps/api/core";
import type {
  AwakeWhen,
  BrowserProfile,
  FolderDto,
  ListedFile,
  PreviewFileContent,
  ResolvedPreview,
  ServerEvent,
  StateSnapshot,
  TabDto,
  TabSnapshot,
  WorkspaceDto,
} from "./types";

export interface AreaRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export const backend = {
  async connectStream(onEvent: (event: ServerEvent) => void): Promise<StateSnapshot> {
    const channel = new Channel<ServerEvent>();
    channel.onmessage = onEvent;
    return invoke<StateSnapshot>("connect_stream", { onEvent: channel });
  },

  attachTab(tabId: string): Promise<TabSnapshot> {
    return invoke("attach_tab", { tabId });
  },

  pickWorkspaceFolder(initial?: string | null): Promise<string | null> {
    return invoke("pick_workspace_folder", { initial: initial ?? null });
  },

  showMessage(text: string): Promise<void> {
    return invoke("show_message", { text });
  },

  confirmMessage(text: string, confirm: string): Promise<boolean> {
    return invoke("confirm_message", { text, confirm });
  },

  setWorkspaceFolder(workspaceId: string, folder: string): Promise<void> {
    return invoke("set_workspace_folder", { workspaceId, folder });
  },

  /** On another laptop if one is given. */
  createWorkspace(name?: string, cwd?: string, laptopId?: string): Promise<WorkspaceDto> {
    return invoke<WorkspaceDto>("create_workspace", {
      name: name ?? null,
      cwd: cwd ?? null,
      laptopId: laptopId ?? null,
    });
  },

  /** Unpins it without a rank. Like `moveTab`, only where `canArrange` says so. */
  pinTab(tabId: string, rank: number | null): Promise<void> {
    return invoke("pin_tab", { tabId, rank });
  },

  /** Puts a tab before another one, or at the end of the workspace. */
  moveTab(tabId: string, workspaceId: string, before: string | null): Promise<void> {
    return invoke("move_tab", { tabId, workspaceId, before });
  },

  renameWorkspace(workspaceId: string, name: string): Promise<void> {
    return invoke<void>("rename_workspace", { workspaceId, name });
  },

  closeWorkspace(workspaceId: string): Promise<void> {
    return invoke<void>("close_workspace", { workspaceId });
  },

  selectWorkspace(workspaceId: string): Promise<void> {
    return invoke<void>("select_workspace", { workspaceId });
  },

  /** Starts an agent in it if one is given. Not every daemon can, see `supports_agent_tabs`. */
  createTab(workspaceId: string, agent?: { tool: string; name: string }): Promise<TabDto> {
    return invoke<TabDto>("create_tab", {
      workspaceId,
      name: agent?.name ?? null,
      cwd: null,
      agent: agent?.tool ?? null,
    });
  },

  /** The files to show in a workspace. Only if the daemon reports `supports_file_lists`. */
  listFiles(workspaceId: string): Promise<ListedFile[]> {
    return invoke("list_files", { workspaceId });
  },

  /** Files are on this laptop unless `laptopId` names another one. */
  resolvePreviewPaths(baseCwd: string, candidates: string[], laptopId: string | null): Promise<ResolvedPreview[]> {
    return invoke<ResolvedPreview[]>("resolve_preview_paths", {
      baseCwd,
      candidates,
      laptopId,
    });
  },

  openPreviewTab(
    workspaceId: string | null,
    sourceTabId: string | null,
    file: ResolvedPreview,
  ): Promise<TabDto> {
    return invoke<TabDto>("open_preview_tab", {
      workspaceId,
      sourceTabId,
      file,
    });
  },

  readPreviewFile(filePath: string, laptopId: string | null): Promise<PreviewFileContent> {
    return invoke<PreviewFileContent>("read_preview_file", { filePath, laptopId });
  },

  previewVersion(filePath: string, laptopId: string | null): Promise<number | null> {
    return invoke<number | null>("preview_version", { filePath, laptopId });
  },

  openExternalUrl(url: string): Promise<void> {
    return invoke<void>("open_external_url", { url });
  },

  openBrowserTab(options: {
    workspaceId: string;
    sourceTabId: string | null;
    url: string;
    profileId: string | null;
    reuse: boolean;
  }): Promise<TabDto> {
    return invoke("open_browser_tab", options);
  },

  setWorkspaceBrowserProfile(workspaceId: string, profileId: string | null): Promise<void> {
    return invoke("set_workspace_browser_profile", { workspaceId, profileId });
  },

  /** Waits while the system asks for the password of its keyring. */
  browserAvailability(): Promise<{ available: boolean; reason: string | null; encrypted: boolean }> {
    return invoke("browser_availability");
  },

  browserShow(tabId: string, url: string, profileId: string, rect: AreaRect): Promise<void> {
    return invoke("browser_show", { tabId, url, profileId, rect });
  },

  browserSetRect(tabId: string, rect: AreaRect): Promise<void> {
    return invoke("browser_set_rect", { tabId, rect });
  },

  /** Leaves a part of the page free, given from the page's corner. Linux only. */
  browserCutOut(card: AreaRect | null): Promise<void> {
    return invoke("browser_cut_out", { card });
  },

  browserHideAll(): Promise<void> {
    return invoke("browser_hide_all");
  },

  browserRetain(liveIds: string[]): Promise<void> {
    return invoke("browser_retain", { liveIds });
  },

  browserNavigate(tabId: string, url: string): Promise<void> {
    return invoke("browser_navigate", { tabId, url });
  },

  browserGo(tabId: string, action: "back" | "forward" | "reload" | "stop"): Promise<void> {
    return invoke("browser_go", { tabId, action });
  },

  browserZoom(tabId: string, factor: number): Promise<void> {
    return invoke("browser_zoom", { tabId, factor });
  },

  browserFocus(tabId: string | null): Promise<void> {
    return invoke("browser_focus", { tabId });
  },

  /** Saved site icons by tab ID, as image addresses. Forgets those of other tabs. */
  browserIcons(liveIds: string[]): Promise<Record<string, string>> {
    return invoke("browser_icons", { liveIds });
  },

  browserProfiles(): Promise<BrowserProfile[]> {
    return invoke("browser_profiles");
  },

  browserProfileCreate(name: string): Promise<BrowserProfile> {
    return invoke("browser_profile_create", { name });
  },

  browserProfileRename(id: string, name: string): Promise<void> {
    return invoke("browser_profile_rename", { id, name });
  },

  browserProfileDelete(id: string): Promise<void> {
    return invoke("browser_profile_delete", { id });
  },

  bindSession(tabId: string): Promise<void> {
    return invoke("bind_session", { tabId });
  },

  renameTab(tabId: string, name: string): Promise<void> {
    return invoke<void>("rename_tab", { tabId, name });
  },

  closeTab(tabId: string): Promise<void> {
    return invoke<void>("close_tab", { tabId });
  },

  selectTab(workspaceId: string, tabId: string): Promise<void> {
    return invoke<void>("select_tab", { workspaceId, tabId });
  },

  restartTab(tabId: string): Promise<void> {
    return invoke<void>("restart_tab", { tabId });
  },

  writeInput(tabId: string, bytes: Uint8Array): Promise<void> {
    return invoke<void>("write_input", { tabId, data: Array.from(bytes) });
  },

  resizeTab(tabId: string, cols: number, rows: number): Promise<void> {
    return invoke<void>("resize_tab", { tabId, cols, rows });
  },

  // The daemon has to know about phones for these.

  /** Takes a terminal's size back from a phone. */
  useTabHere(tabId: string): Promise<void> {
    return invoke("use_tab_here", { tabId });
  },

  setWindowFocus(focused: boolean): Promise<void> {
    return invoke("set_window_focus", { focused });
  },

  setPhone(enabled: boolean): Promise<void> {
    return invoke("set_phone", { enabled });
  },

  /** On this computer without an ID. Only for those that say when they stay awake. */
  setStayAwake(laptopId: string | null, when: AwakeWhen): Promise<void> {
    return invoke("set_stay_awake", { laptopId, when });
  },

  answerPhone(requestId: string, allow: boolean): Promise<void> {
    return invoke("answer_phone", { requestId, allow });
  },

  forgetPhone(deviceId: string): Promise<void> {
    return invoke("forget_phone", { deviceId });
  },

  // The daemon has to list other laptops for these.

  /** Asks another laptop to be allowed there. */
  connectLaptop(laptopId: string): Promise<void> {
    return invoke("connect_laptop", { laptopId });
  },

  stopConnecting(laptopId: string): Promise<void> {
    return invoke("stop_connecting", { laptopId });
  },

  /** Ends it in both directions. */
  forgetLaptop(laptopId: string): Promise<void> {
    return invoke("forget_laptop", { laptopId });
  },

  /** That laptop chooses the folder if no path is given. */
  listFolder(laptopId: string, path: string | null): Promise<FolderDto> {
    return invoke("list_folder", { laptopId, path });
  },

  tabCwd(tabId: string): Promise<string> {
    return invoke("tab_cwd", { tabId });
  },

  readClipboard(): Promise<string> {
    return invoke<string>("read_clipboard");
  },

  writeClipboard(text: string): Promise<void> {
    return invoke<void>("write_clipboard", { text });
  },

  restartUi(): Promise<void> {
    return invoke<void>("restart_ui");
  },

  /** Closes the window. `tabmuxd` and everything in the terminals goes on. */
  closeWindow(): Promise<void> {
    return invoke<void>("close_window");
  },

  /** Tells that the window asks before it closes. It would close by itself otherwise. */
  asksBeforeClosing(): Promise<void> {
    return invoke<void>("asks_before_closing");
  },

  /** Saves everything and stops `tabmuxd` and all programs too. */
  fullQuit(): Promise<void> {
    return invoke<void>("full_quit");
  },
};

/** For what the user starts and does not have to wait for. Says so if it fails. */
export function run(action: Promise<unknown>): void {
  action.catch((err) => void backend.showMessage(String(err)));
}
