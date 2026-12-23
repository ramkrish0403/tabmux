import type { TabKind } from "./types";

/** The kinds of files that can be shown in a tab. `style` is the class of their colour. */
export const PREVIEW_KINDS = {
  markdown: { style: "md", short: "MD", name: "Markdown" },
  html: { style: "html", short: "HTML", name: "HTML" },
  image: { style: "img", short: "IMG", name: "Image" },
} as const;

export type PreviewKind = keyof typeof PREVIEW_KINDS;

export function isPreviewKind(kind: TabKind | undefined): kind is PreviewKind {
  return kind !== undefined && kind in PREVIEW_KINDS;
}
