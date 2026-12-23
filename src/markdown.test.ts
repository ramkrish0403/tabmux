import { describe, expect, it } from "vitest";
import { renderMarkdown } from "./markdown";

describe("renderMarkdown", () => {
  it("renders headings, inline styles, and preserves snake_case", () => {
    const html = renderMarkdown(
      "# Hello World\n\nThis is **bold**, *italic*, ~~old~~, `foo_bar` and my_var_name.",
    );
    expect(html).toContain('<h1 id="hello-world">Hello World</h1>');
    expect(html).toContain("<strong>bold</strong>");
    expect(html).toContain("<em>italic</em>");
    expect(html).toContain("<del>old</del>");
    expect(html).toContain("<code>foo_bar</code>");
    expect(html).toContain("my_var_name");
    expect(html).not.toContain("<em>var</em>");
  });

  it("renders fenced code blocks with copy button and escapes HTML", () => {
    const html = renderMarkdown("```ts\nconst x = '<script>alert(1)</script>';\n```");
    expect(html).toContain('<span class="md-code-lang">ts</span>');
    expect(html).toContain("md-code-copy");
    expect(html).toContain("&lt;script&gt;alert(1)&lt;/script&gt;");
    expect(html).not.toContain("<script>");
  });

  it("renders GFM tables and checklists", () => {
    const html = renderMarkdown(
      [
        "| Name | Value |",
        "| :--- | ---: |",
        "| RAM | 42 MB |",
        "",
        "- [x] Done task",
        "- [ ] Pending task",
      ].join("\n"),
    );
    expect(html).toContain("<table>");
    expect(html).toContain('<td style="text-align:right">42 MB</td>');
    expect(html).toContain('type="checkbox" disabled checked');
    expect(html).toContain("Pending task");
  });

  it("escapes raw HTML and rejects javascript: links", () => {
    const html = renderMarkdown(
      '<img src=x onerror=alert(1)> [click](javascript:alert(1)) [ok](./spec.md)',
    );
    expect(html).not.toContain("<img");
    expect(html).not.toContain("javascript:");
    expect(html).toContain('data-href="./spec.md"');
  });

  it("marks images that are on this computer, so that they can be put in", () => {
    const html = renderMarkdown('![A <b>](shots/a%20b.png "Title") ![](javascript:x) ![web](https://example.com/a.png)');
    expect(html).toContain('<span class="md-img-fallback" data-href="shots/a%20b.png">[image: A &lt;b&gt;]</span>');
    expect(html).toContain('<span class="md-img-fallback">[image: javascript:x]</span>');
    expect(html).toContain('<img src="https://example.com/a.png" alt="web" loading="lazy" />');
  });
});
