import type { ListedFile } from "./types";

/** The files of a workspace in their two parts. `tabmuxd` has put them in order. */
export function fileGroups(files: readonly ListedFile[]): [string, ListedFile[]][] {
  const groups: [string, ListedFile[]][] = [
    ["Opened last", files.filter((file) => file.opened)],
    ["Newest first", files.filter((file) => !file.opened)],
  ];
  return groups.filter(([, part]) => part.length > 0);
}
