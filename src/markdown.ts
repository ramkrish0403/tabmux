/**
 * Zero-dependency, XSS-safe GitHub Flavored Markdown renderer for read-only
 * preview tabs. All raw HTML is escaped before inline/block formatting runs.
 */

export function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function slugify(text: string): string {
  return text
    .toLowerCase()
    .replace(/[^\w\s-]/g, "")
    .trim()
    .replace(/\s+/g, "-");
}

function sanitizeHref(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const lower = trimmed.toLowerCase();
  if (
    lower.startsWith("javascript:") ||
    lower.startsWith("vbscript:") ||
    lower.startsWith("data:")
  ) {
    return null;
  }
  return trimmed;
}

function renderInline(raw: string): string {
  const tokens: string[] = [];
  const stash = (html: string): string => {
    const idx = tokens.length;
    tokens.push(html);
    return `\u0000T${idx}\u0000`;
  };

  // 1. Protect inline code spans first so formatting inside backticks is untouched.
  let text = raw.replace(/(`+)([\s\S]*?)\1/g, (_m, _ticks, code: string) => {
    return stash(`<code>${escapeHtml(code.trim())}</code>`);
  });

  // 2. Escape remaining HTML before applying Markdown inline syntax.
  text = escapeHtml(text);

  // 3. Images ![alt](url)
  text = text.replace(
    /!\[([^\]]*)\]\(([^)\s]+)(?:\s+&quot;[^&]*&quot;)?\)/g,
    (_m, alt: string, url: string) => {
      const safe = sanitizeHref(url);
      if (
        safe &&
        (safe.startsWith("http://") ||
          safe.startsWith("https://") ||
          safe.startsWith("data:image/"))
      ) {
        return stash(
          `<img src="${safe}" alt="${alt}" loading="lazy" />`,
        );
      }
      // Whoever shows the text can put the image in, see `showImages`.
      const href = safe && ` data-href="${safe}"`;
      return stash(`<span class="md-img-fallback"${href ?? ""}>[image: ${alt || url}]</span>`);
    },
  );

  // 4. Links [label](href)
  text = text.replace(
    /\[([^\]]+)\]\(([^)\s]+)(?:\s+&quot;[^&]*&quot;)?\)/g,
    (_m, label: string, href: string) => {
      const decodedHref = href.replace(/&amp;/g, "&");
      const safe = sanitizeHref(decodedHref);
      if (!safe) return label;
      const renderedLabel = renderInlineTextOnly(label);
      return stash(
        `<a href="${escapeHtml(safe)}" data-href="${escapeHtml(safe)}">${renderedLabel}</a>`,
      );
    },
  );

  // 5. Autolinks <https://...>
  text = text.replace(/&lt;(https?:\/\/[^&\s]+)&gt;/g, (_m, url: string) => {
    const clean = url.replace(/&amp;/g, "&");
    return stash(
      `<a href="${escapeHtml(clean)}" data-href="${escapeHtml(clean)}">${escapeHtml(clean)}</a>`,
    );
  });

  // 6. Bare http(s) URLs
  text = text.replace(/(^|[\s(])(https?:\/\/[^\s<)]+)/g, (_m, lead: string, url: string) => {
    let trimmed = url;
    let trail = "";
    while (/[.,;:!?]$/.test(trimmed)) {
      trail = trimmed.slice(-1) + trail;
      trimmed = trimmed.slice(0, -1);
    }
    const clean = trimmed.replace(/&amp;/g, "&");
    return `${lead}${stash(
      `<a href="${escapeHtml(clean)}" data-href="${escapeHtml(clean)}">${escapeHtml(clean)}</a>`,
    )}${trail}`;
  });

  text = renderInlineTextOnly(text);

  // Restore stashed HTML tokens.
  return text.replace(/\u0000T(\d+)\u0000/g, (_m, i) => tokens[Number(i)] ?? "");
}

function renderInlineTextOnly(text: string): string {
  // Bold + italic
  let out = text.replace(/\*\*\*(.+?)\*\*\*/g, "<strong><em>$1</em></strong>");
  // Bold
  out = out.replace(/\*\*(.+?)\*\*/g, "<strong>$1</strong>");
  out = out.replace(/(^|[^\w])__(.+?)__(?=[^\w]|$)/g, "$1<strong>$2</strong>");
  // Strikethrough
  out = out.replace(/~~(.+?)~~/g, "<del>$1</del>");
  // Italic
  out = out.replace(/(^|[^*])\*([^*\n]+?)\*(?!\*)/g, "$1<em>$2</em>");
  out = out.replace(/(^|[^\w])_([^_\n]+?)_(?=[^\w]|$)/g, "$1<em>$2</em>");
  return out;
}

function isTableSeparator(line: string): boolean {
  const trimmed = line.trim();
  if (!trimmed.includes("-")) return false;
  const cells = splitTableRow(trimmed);
  if (cells.length === 0) return false;
  return cells.every((cell) => /^:?-{3,}:?$/.test(cell.trim()));
}

function splitTableRow(line: string): string[] {
  let s = line.trim();
  if (s.startsWith("|")) s = s.slice(1);
  if (s.endsWith("|")) s = s.slice(0, -1);
  return s.split("|").map((c) => c.trim());
}

function parseTableAlignments(line: string): Array<"left" | "center" | "right"> {
  return splitTableRow(line).map((cell) => {
    const left = cell.startsWith(":");
    const right = cell.endsWith(":");
    if (left && right) return "center";
    if (right) return "right";
    return "left";
  });
}

function isHorizontalRule(line: string): boolean {
  return /^\s{0,3}([-*_])(?:\s*\1){2,}\s*$/.test(line);
}

function matchListLine(
  line: string,
): { indent: number; ordered: boolean; checked: boolean | null; content: string } | null {
  const ul = line.match(/^(\s*)[-*+]\s+(.*)$/);
  if (ul) {
    const indent = ul[1].length;
    const rest = ul[2];
    const task = rest.match(/^\[( |x|X)\]\s+(.*)$/);
    if (task) {
      return {
        indent,
        ordered: false,
        checked: task[1].toLowerCase() === "x",
        content: task[2],
      };
    }
    return { indent, ordered: false, checked: null, content: rest };
  }
  const ol = line.match(/^(\s*)\d+[.)]\s+(.*)$/);
  if (ol) {
    return {
      indent: ol[1].length,
      ordered: true,
      checked: null,
      content: ol[2],
    };
  }
  return null;
}

export function renderMarkdown(source: string): string {
  const lines = source.replace(/\r\n?/g, "\n").split("\n");
  const out: string[] = [];
  let i = 0;

  // Optional YAML frontmatter at top of file
  if (lines.length >= 3 && lines[0].trim() === "---") {
    let end = -1;
    for (let j = 1; j < Math.min(lines.length, 60); j++) {
      if (lines[j].trim() === "---") {
        end = j;
        break;
      }
    }
    if (end > 1 && lines.slice(1, end).some((l) => /^[\w-]+\s*:/.test(l))) {
      const fm = lines.slice(1, end).join("\n");
      out.push(`<pre class="md-frontmatter"><code>${escapeHtml(fm)}</code></pre>`);
      i = end + 1;
    }
  }

  while (i < lines.length) {
    const line = lines[i];

    // Blank line
    if (line.trim() === "") {
      i++;
      continue;
    }

    // Fenced code block (``` or ~~~)
    const fence = line.match(/^\s{0,3}(`{3,}|~{3,})\s*([^\s`~]*)/);
    if (fence) {
      const marker = fence[1];
      const lang = fence[2] ?? "";
      const codeLines: string[] = [];
      i++;
      while (i < lines.length) {
        if (lines[i].trimStart().startsWith(marker) && lines[i].trim() === marker) {
          i++;
          break;
        }
        codeLines.push(lines[i]);
        i++;
      }
      const codeText = codeLines.join("\n");
      const langLabel = lang ? `<span class="md-code-lang">${escapeHtml(lang)}</span>` : "";
      out.push(
        `<div class="md-code-block">` +
          `<div class="md-code-header">${langLabel}<button type="button" class="md-code-copy">Copy</button></div>` +
          `<pre><code>${escapeHtml(codeText)}</code></pre>` +
          `</div>`,
      );
      continue;
    }

    // ATX Heading (# .. ######)
    const heading = line.match(/^\s{0,3}(#{1,6})\s+(.+?)\s*#*\s*$/);
    if (heading) {
      const level = heading[1].length;
      const body = heading[2];
      const id = slugify(body);
      out.push(
        `<h${level}${id ? ` id="${escapeHtml(id)}"` : ""}>${renderInline(body)}</h${level}>`,
      );
      i++;
      continue;
    }

    // Horizontal rule
    if (isHorizontalRule(line)) {
      out.push("<hr />");
      i++;
      continue;
    }

    // Blockquote (and GitHub-style alerts)
    if (/^\s{0,3}>/.test(line)) {
      const quoteLines: string[] = [];
      while (i < lines.length && /^\s{0,3}>/.test(lines[i])) {
        quoteLines.push(lines[i].replace(/^\s{0,3}>\s?/, ""));
        i++;
      }
      const firstAlert = quoteLines[0]?.match(/^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\]\s*(.*)$/i);
      if (firstAlert) {
        const alertType = firstAlert[1].toLowerCase();
        const rest = [firstAlert[2], ...quoteLines.slice(1)].filter(Boolean).join("\n");
        out.push(
          `<blockquote class="md-alert md-alert-${alertType}">` +
            `<div class="md-alert-title">${escapeHtml(firstAlert[1].toUpperCase())}</div>` +
            `${renderMarkdown(rest)}` +
            `</blockquote>`,
        );
      } else {
        out.push(`<blockquote>${renderMarkdown(quoteLines.join("\n"))}</blockquote>`);
      }
      continue;
    }

    // GFM Table
    if (
      line.includes("|") &&
      i + 1 < lines.length &&
      isTableSeparator(lines[i + 1])
    ) {
      const headers = splitTableRow(line);
      const aligns = parseTableAlignments(lines[i + 1]);
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && lines[i].trim() !== "" && lines[i].includes("|")) {
        rows.push(splitTableRow(lines[i]));
        i++;
      }
      const thead =
        "<thead><tr>" +
        headers
          .map(
            (h, idx) =>
              `<th style="text-align:${aligns[idx] ?? "left"}">${renderInline(h)}</th>`,
          )
          .join("") +
        "</tr></thead>";
      const tbody =
        "<tbody>" +
        rows
          .map(
            (row) =>
              "<tr>" +
              headers
                .map(
                  (_h, idx) =>
                    `<td style="text-align:${aligns[idx] ?? "left"}">${renderInline(row[idx] ?? "")}</td>`,
                )
                .join("") +
              "</tr>",
          )
          .join("") +
        "</tbody>";
      out.push(`<div class="md-table-wrap"><table>${thead}${tbody}</table></div>`);
      continue;
    }

    // Lists (ul / ol / checklist)
    const firstList = matchListLine(line);
    if (firstList) {
      const tag = firstList.ordered ? "ol" : "ul";
      const hasTasks = firstList.checked !== null;
      const items: string[] = [];
      while (i < lines.length) {
        const m = matchListLine(lines[i]);
        if (!m || m.ordered !== firstList.ordered) break;
        const itemLines = [m.content];
        i++;
        // Continuation lines indented under this list item
        while (
          i < lines.length &&
          lines[i].trim() !== "" &&
          !matchListLine(lines[i]) &&
          /^\s{2,}/.test(lines[i])
        ) {
          itemLines.push(lines[i].trim());
          i++;
        }
        const rendered = renderInline(itemLines.join(" "));
        if (m.checked !== null) {
          items.push(
            `<li class="md-task"><input type="checkbox" disabled${m.checked ? " checked" : ""} /><span>${rendered}</span></li>`,
          );
        } else {
          items.push(`<li>${rendered}</li>`);
        }
      }
      out.push(
        `<${tag}${hasTasks ? ' class="md-task-list"' : ""}>${items.join("")}</${tag}>`,
      );
      continue;
    }

    // Paragraph: collect lines until blank or block start
    const paraLines: string[] = [];
    while (i < lines.length) {
      const cur = lines[i];
      if (
        cur.trim() === "" ||
        /^\s{0,3}(`{3,}|~{3,})/.test(cur) ||
        /^\s{0,3}#{1,6}\s+/.test(cur) ||
        isHorizontalRule(cur) ||
        /^\s{0,3}>/.test(cur) ||
        matchListLine(cur) !== null ||
        (cur.includes("|") && i + 1 < lines.length && isTableSeparator(lines[i + 1]))
      ) {
        break;
      }
      paraLines.push(cur.trim());
      i++;
    }
    out.push(`<p>${renderInline(paraLines.join(" "))}</p>`);
  }

  return out.join("\n");
}
