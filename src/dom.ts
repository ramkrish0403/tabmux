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
  down: "M12 4v15M5 12l7 7 7-7",
  more: "M5 12h.01M12 12h.01M19 12h.01",
  shell: "M4 6l6 6-6 6M12 19h8",
  plus: "M12 5v14M5 12h14",
  close: "M6 6l12 12M18 6L6 18",
  folder: "M3 6h6l2.5 3H21v10H3z",
  laptop: "M6.5 5h11A1.5 1.5 0 0 1 19 6.5v7.5a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 5 14V6.5A1.5 1.5 0 0 1 6.5 5zM2.5 19h19",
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
