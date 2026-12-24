import type { TabKind } from "./types";

/** The kinds of files that can be shown in a tab, with their names. */
export const PREVIEW_KINDS = { markdown: "Markdown", html: "HTML", image: "Image" } as const;

export type PreviewKind = keyof typeof PREVIEW_KINDS;

export function isPreviewKind(kind: TabKind | undefined): kind is PreviewKind {
  return kind !== undefined && kind in PREVIEW_KINDS;
}
