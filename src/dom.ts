type Child = Node | string | null | undefined | false;

/** Creates an element. Names and messages come from programs, so text is only ever
 * added as text. */
export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  attributes: Record<string, string | boolean>,
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(attributes)) {
    if (value !== false) element.setAttribute(name, value === true ? "" : value);
  }
  element.append(...children.filter((c): c is Node | string => !!c));
  return element;
}

const PATHS = {
  back: "M15 5l-7 7 7 7",
  chevron: "M8 4l8 8-8 8",
  send: "M12 20V5M5 12l7-7 7 7",
  up: "M12 20V5M5 12l7-7 7 7",
  down: "M12 4v15M5 12l7 7 7-7",
  left: "M20 12H5M12 5l-7 7 7 7",
  right: "M4 12h15M12 5l7 7-7 7",
  find: "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM20 20l-4-4",
  side: "M4 5h16v14H4zM9.5 5v14",
  web: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c3 3 3 15 0 18M12 3c-3 3-3 15 0 18",
  again: "M20 11a8 8 0 1 0-2.3 5.7M20 5v6h-6",
  pencil: "M4 20h4L19 9l-4-4L4 16zM13 7l4 4",
  copy: "M9 9h11v11H9zM15 9V4H4v11h5",
  keys: "M3 6h18v12H3zM7 10h.01M12 10h.01M17 10h.01M8 14h8",
  tick: "M5 12.5l4.5 4.5L19 7.5",
  more: "M5 12h.01M12 12h.01M19 12h.01",
  shell: "M4 6l6 6-6 6M12 19h8",
  plus: "M12 5v14M5 12h14",
  close: "M6 6l12 12M18 6L6 18",
  folder: "M3 6h6l2.5 3H21v10H3z",
  file: "M14 3H7a1 1 0 0 0-1 1v16a1 1 0 0 0 1 1h11a1 1 0 0 0 1-1V8zM14 3v5h5M9.5 13h6M9.5 17h4",
  image: "M4 5h16v14H4zM4 16l4.5-4.5 4 4 2.5-2.5 5 5M15.5 9h.01",
  grow: "M14 4h6v6M20 4l-7 7M10 20H4v-6M4 20l7-7",
  shrink: "M20 10h-6V4M14 10l6-6M4 14h6v6M10 14l-6 6",
  pin: "M9 3.5h6l-.8 6 3.8 4.5H6l3.8-4.5zM12 14v6.5",
  phone: "M8 2.5h8A1.5 1.5 0 0 1 17.5 4v16a1.5 1.5 0 0 1-1.5 1.5H8A1.5 1.5 0 0 1 6.5 20V4A1.5 1.5 0 0 1 8 2.5zM11 18.5h2",
  laptop: "M6.5 5h11A1.5 1.5 0 0 1 19 6.5v7.5a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 5 14V6.5A1.5 1.5 0 0 1 6.5 5zM2.5 19h19",
  server: "M4.5 4h15v7h-15zM4.5 13h15v7h-15zM8 7.5h.01M8 16.5h.01",
};

export function icon(name: keyof typeof PATHS, width = 2.2): SVGSVGElement {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  const attributes = {
    viewBox: "0 0 24 24", fill: "none", stroke: "currentColor", "stroke-width": String(width),
    "stroke-linecap": "round", "stroke-linejoin": "round", "aria-hidden": "true",
  };
  for (const [key, value] of Object.entries(attributes)) svg.setAttribute(key, value);
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", PATHS[name]);
  svg.append(path);
  return svg;
}
