export type TabKind = "terminal" | "markdown" | "html";

export interface DetectedAgent {
  tool: string;
  session_id?: string | null;
}

export interface TabDto {
  id: string;
  name: string;
  cwd: string;
  kind?: TabKind;
  file_path?: string | null;
  exited_code?: number | null;
  agent?: DetectedAgent | null;
}

export interface ResolvedPreview {
  raw: string;
  canonical_path: string;
  file_name: string;
  kind: TabKind;
}

export interface PreviewFileContent {
  canonical_path: string;
  file_name: string;
  kind: TabKind;
  content: string;
  modified_ms: number;
  size_bytes: number;
  html_url?: string | null;
}

export interface WorkspaceDto {
  folder?: string | null;
  id: string;
  name: string;
  active_tab_id?: string | null;
  tabs: TabDto[];
}

export interface StateSnapshot {
  supports_workspace_folders?: boolean;
  supports_session_binding?: boolean;
  active_workspace_id?: string | null;
  workspaces: WorkspaceDto[];
}

export type ServerEvent =
  | { type: "state_changed"; state: StateSnapshot }
  | { type: "tab_output"; tab_id: string; data: number[] }
  | { type: "tab_exited"; tab_id: string; code: number };
