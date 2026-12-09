import { Channel, invoke } from "@tauri-apps/api/core";
import type { ServerEvent, StateSnapshot, TabDto, WorkspaceDto } from "./types";

export const backend = {
  async connectStream(onEvent: (event: ServerEvent) => void): Promise<StateSnapshot> {
    const channel = new Channel<ServerEvent>();
    channel.onmessage = onEvent;
    return invoke<StateSnapshot>("connect_stream", { onEvent: channel });
  },

  attachTab(tabId: string): Promise<number[]> {
    return invoke<number[]>("attach_tab", { tabId });
  },

  createWorkspace(name?: string, cwd?: string): Promise<WorkspaceDto> {
    return invoke<WorkspaceDto>("create_workspace", {
      name: name ?? null,
      cwd: cwd ?? null,
    });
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

  createTab(workspaceId: string, name?: string, cwd?: string): Promise<TabDto> {
    return invoke<TabDto>("create_tab", {
      workspaceId,
      name: name ?? null,
      cwd: cwd ?? null,
    });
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

  readClipboard(): Promise<string> {
    return invoke<string>("read_clipboard");
  },

  writeClipboard(text: string): Promise<void> {
    return invoke<void>("write_clipboard", { text });
  },

  restartUi(): Promise<void> {
    return invoke<void>("restart_ui");
  },

  fullQuit(): Promise<void> {
    return invoke<void>("full_quit");
  },
};
