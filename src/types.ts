export interface DetectedAgent {
  tool: string;
  session_id?: string | null;
}

export interface TabDto {
  id: string;
  name: string;
  cwd: string;
  exited_code?: number | null;
  agent?: DetectedAgent | null;
}

export interface WorkspaceDto {
  id: string;
  name: string;
  active_tab_id?: string | null;
  tabs: TabDto[];
}

export interface StateSnapshot {
  active_workspace_id?: string | null;
  workspaces: WorkspaceDto[];
}

export type ServerEvent =
  | { type: "state_changed"; state: StateSnapshot }
  | { type: "tab_output"; tab_id: string; data: number[] }
  | { type: "tab_exited"; tab_id: string; code: number };
