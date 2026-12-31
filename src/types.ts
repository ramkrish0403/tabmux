export type TabKind = "terminal" | "markdown" | "html" | "image" | "browser";

export interface DetectedAgent {
  tool: string;
  session_id?: string | null;
}

export interface BrowserTab {
  requested_url: string;
  url: string;
  profile_id: string;
  renamed: boolean;
}

export interface BrowserProfile {
  id: string;
  name: string;
  /** Empty for the built-in profile. */
  color: string;
}

/** What a program in a tab reported and the user has not dealt with yet. */
export interface Attention {
  reason: "permission" | "question" | "sign_in" | "waiting" | "error" | "finished";
  message?: string | null;
  since_ms: number;
}

export interface TermSize {
  cols: number;
  rows: number;
}

/** A terminal's output so far, with the size each part was printed for. */
export interface TabSnapshot {
  data: number[];
  sizes: { at: number; size: TermSize }[];
}

/** Off means that it sleeps as usual. */
export type AwakeWhen = "off" | "working" | "always";

/** When a computer stays awake. */
export interface StaysAwake {
  when: AwakeWhen;
  /** While agents work, it does even with the lid closed. */
  ignores_lid: boolean;
}

/** The page for the user's phone. */
export interface PhoneState {
  enabled: boolean;
  /** Missing with a daemon that cannot be asked for it. */
  stays_awake?: StaysAwake | null;
  awake: boolean;
  /** It also runs without this window, and starts with the computer. */
  stays_on?: boolean;
  addresses: string[];
  problem?: string | null;
  /** What helps: a command for a terminal, or a website. */
  fix?: { run: string } | { open: string } | null;
  devices: { id: string; name: string; connected: boolean; laptop?: boolean; server?: boolean }[];
  requests: PhoneRequest[];
}

/** A phone that asks to be let in. It shows the same number. */
export interface PhoneRequest {
  id: string;
  name: string;
  code: string;
  /** It is a laptop, and the permission counts for both directions. */
  laptop?: boolean;
}

/** Another laptop of the user that runs tabmux. */
export interface LaptopDto {
  id: string;
  name: string;
  status: "found" | "asking" | "too_old" | "connecting" | "open" | "asleep" | "closed";
  /** The number both show while the user has to allow it there. */
  code?: string | null;
  workspaces: WorkspaceDto[];
  /** Missing if its version cannot show its files here. */
  shows_files?: boolean;
  /** Missing if its version cannot pin and move tabs. */
  arranges_tabs?: boolean;
  /** It has no window, so somebody has to answer in a terminal there. */
  server?: boolean;
  /** Missing while it is not connected, or if its version cannot be asked for it. */
  stays_awake?: StaysAwake | null;
}

/** A folder of another laptop. */
export interface FolderDto {
  path: string;
  label: string;
  parent?: string | null;
  folders: string[];
}

export interface TabDto {
  id: string;
  name: string;
  cwd: string;
  kind?: TabKind;
  file_path?: string | null;
  exited_code?: number | null;
  agent?: DetectedAgent | null;
  browser?: BrowserTab | null;
  attention?: Attention | null;
  /** An agent in it is at work. */
  working?: boolean;
  /** What it said it is working on. */
  doing?: string | null;
  size?: TermSize | null;
  /** Another device decides the size at the moment. */
  on_phone?: boolean;
  /** That device is a laptop. It also answers the questions of programs. */
  on_laptop?: boolean;
  /** Its place among the pinned tabs, see `pins.ts`. Missing if it is not pinned. */
  pinned?: number | null;
}

export interface ResolvedPreview {
  raw: string;
  canonical_path: string;
  file_name: string;
  kind: TabKind;
}

/** A file that a workspace has to do with. */
export interface ListedFile {
  path: string;
  name: string;
  /** The folder as people write it. */
  folder: string;
  kind: TabKind;
  modified_ms: number;
  /** It is one of those the user opened last. */
  opened?: boolean;
}

export interface PreviewFileContent {
  canonical_path: string;
  file_name: string;
  kind: TabKind;
  /** Empty for images. */
  content: string;
  /** Changes when the file does, or something its page loaded. */
  version: number;
  size_bytes: number;
  /** Where the page or image can be loaded. What else is in its folder can be loaded too. */
  url?: string | null;
}

export interface WorkspaceDto {
  folder?: string | null;
  id: string;
  name: string;
  active_tab_id?: string | null;
  /** The profile for new browser tabs; missing for the built-in one. */
  browser_profile_id?: string | null;
  tabs: TabDto[];
}

export interface StateSnapshot {
  /** Of the daemon, which can be older than the window. Missing before 0.1.21. */
  version?: string | null;
  supports_workspace_folders?: boolean;
  supports_session_binding?: boolean;
  supports_browser_tabs?: boolean;
  supports_images?: boolean;
  supports_file_lists?: boolean;
  supports_agent_tabs?: boolean;
  /** Tabs can be pinned and moved. */
  supports_arranging_tabs?: boolean;
  /** What this computer is called. */
  computer?: string | null;
  /** Missing with a daemon from before the phone page. */
  phone?: PhoneState | null;
  /** Missing with a daemon that cannot connect to them. */
  laptops?: LaptopDto[] | null;
  active_workspace_id?: string | null;
  workspaces: WorkspaceDto[];
}

export type ServerEvent =
  | { type: "state_changed"; state: StateSnapshot }
  | { type: "tab_output"; tab_id: string; data: number[] }
  | { type: "tab_exited"; tab_id: string; code: number }
  /** A terminal of another laptop starts over. */
  | ({ type: "tab_picture"; tab_id: string } & TabSnapshot);
