import { test } from "node:test";
import assert from "node:assert/strict";
import { markdownToKdoc, parseMarkdownBlocks } from "../src/parser.ts";

test("markdownToKdoc parses frontmatter title, heading, paragraph, and inline marks", () => {
  const md = [
    "---",
    'title: "Spec Guide"',
    "author: jack",
    "---",
    "",
    "# Ignored H1",
    "",
    "Hello **bold** *italic* ~~strike~~ `code` ==mark== $E=mc^2$ and [site](https://example.com).",
  ].join("\n");

  const res = markdownToKdoc(md, { entryPath: "guide.md" });
  assert.equal(res.explicitTitle, "Spec Guide");
  assert.equal(res.suggestedTitle, "Spec Guide");
  assert.equal(res.linkStats.external, 1);
  assert.ok(res.warnings.some((w) => w.code === "front_matter_removed"));
  assert.equal(res.document.schema, "kdoc");
  assert.equal(res.document.version, 1);
  assert.equal(res.document.type, "document");
  assert.equal(res.document.content.length, 2);

  const heading = res.document.content[0];
  assert.equal(heading.type, "heading");
  assert.equal(heading.id, "b_imp_1");
  assert.deepEqual(heading.attrs, { level: 1 });
  assert.equal(res.headingSlugToBlock["ignored-h1"], "b_imp_1");
  assert.equal(res.headingSlugToBlock["b_imp_1"], "b_imp_1");

  const para = res.document.content[1];
  assert.equal(para.type, "paragraph");
  assert.equal(para.id, "b_imp_2");
  assert.deepEqual(para.content, [
    { type: "text", text: "Hello " },
    { type: "text", text: "bold", marks: [{ type: "bold" }] },
    { type: "text", text: " " },
    { type: "text", text: "italic", marks: [{ type: "italic" }] },
    { type: "text", text: " " },
    { type: "text", text: "strike", marks: [{ type: "strike" }] },
    { type: "text", text: " " },
    { type: "text", text: "code", marks: [{ type: "code" }] },
    { type: "text", text: " " },
    { type: "text", text: "mark", marks: [{ type: "highlight" }] },
    { type: "text", text: " " },
    { type: "inlineMath", attrs: { latex: "E=mc^2" } },
    { type: "text", text: " and " },
    {
      type: "text",
      text: "site",
      marks: [{ type: "link", attrs: { href: "https://example.com" } }],
    },
    { type: "text", text: "." },
  ]);

  const blocks = parseMarkdownBlocks("Simple line");
  assert.equal(blocks.length, 1);
  assert.equal(blocks[0].type, "paragraph");
});

test("markdownToKdoc parses GFM alerts, blockquotes, lists, tables, code, mermaid, math, and dividers", () => {
  const md = [
    "> [!WARNING]",
    "> Watch the rate limit",
    "",
    "> [!IMPORTANT]",
    "> Key detail",
    "",
    "> [!CAUTION]",
    "> Danger zone",
    "",
    "> [!TIP]",
    "> Helpful tip",
    "",
    "> [!NOTE]",
    "> Just a note",
    "",
    "> Regular quote",
    "",
    "- [x] done",
    "- [ ] todo",
    "",
    "3. third",
    "4. fourth",
    "",
    "- parent",
    "  - child",
    "",
    "| Col | Expr |",
    "| --- | --- |",
    "| A | a \\| b |",
    "",
    "```MERMAID",
    "flowchart LR",
    "  A --> B",
    "```",
    "",
    "```ts",
    "const x = 1;",
    "```",
    "",
    "$$ x^2 + y^2 = z^2 $$",
    "",
    "$$",
    "\\sum_{i=1}^n i",
    "$$",
    "",
    "---",
  ].join("\n");

  const res = markdownToKdoc(md);
  const byType = res.document.content.map((b) => b.type);
  assert.deepEqual(byType, [
    "callout",
    "callout",
    "callout",
    "callout",
    "callout",
    "blockquote",
    "taskList",
    "orderedList",
    "bulletList",
    "table",
    "mermaidBlock",
    "codeBlock",
    "mathBlock",
    "mathBlock",
    "divider",
  ]);
  assert.deepEqual(
    res.document.content.slice(0, 5).map((b) => b.attrs?.kind),
    ["warning", "info", "danger", "tip", "info"],
  );
  assert.equal(res.document.content[7].attrs?.start, 3);
  assert.equal(res.document.content[10].attrs?.code, "flowchart LR\n  A --> B");
  assert.equal(res.document.content[11].attrs?.language, "ts");
  assert.equal(res.document.content[12].attrs?.latex, "x^2 + y^2 = z^2");
  assert.equal(res.document.content[13].attrs?.latex, "\\sum_{i=1}^n i");

  const table = res.document.content[9];
  const cellText =
    table.content?.[1]?.content?.[1]?.content?.[0]?.content?.[0]?.text;
  assert.equal(cellText, "a | b");
});

test("markdownToKdoc parses columns, keeps inner fenced :::, and flattens nested columns", () => {
  const md = [
    ":::columns{gap=16}",
    ":::column{width=40}",
    "Left text",
    "",
    "```md",
    ":::",
    "```",
    ":::",
    ":::column{width=60}",
    ":::columns",
    ":::column",
    "Inner A",
    ":::",
    ":::column",
    "Inner B",
    ":::",
    ":::",
    ":::",
    ":::",
  ].join("\n");

  const res = markdownToKdoc(md);
  assert.equal(res.document.content.length, 1);
  const cols = res.document.content[0];
  assert.equal(cols.type, "columns");
  assert.deepEqual(cols.attrs, { gap: 16 });
  assert.equal(cols.content?.length, 2);
  assert.deepEqual(cols.content?.[0].attrs, { width: 40 });
  assert.equal(cols.content?.[0].content?.[1].type, "codeBlock");
  assert.ok(res.warnings.some((w) => w.code === "style_ignored"));
  assert.equal(cols.content?.[1].content?.[0].content?.[0].text, "Inner A");
  assert.equal(cols.content?.[1].content?.[1].content?.[0].text, "Inner B");
});

test("markdownToKdoc handles comments, heading numbering, kdoc URIs, HTML sanitization, and drawings", () => {
  const md = [
    "<!-- id=sec_intro -->",
    "<!-- kdoc:heading numbering=true start=2 -->",
    "## 2.1 Overview",
    "",
    "See [Doc Ref](kdoc://doc/doc_1#blk_9) and [Dup](kdoc://doc/doc_1#blk_9) <!-- id=p_links -->",
    "",
    "![Asset](kdoc://asset/asset_42)",
    "",
    "![Legacy](docfabric://asset/asset_99)",
    "",
    "![Ext](https://cdn.example.com/a.png)",
    "",
    '<!-- docfabric:drawing {"drawingId":"d1","version":1,"title":"Flow","width":640,"align":"center"} -->',
    "![Arch](diagrams/arch.svg)",
    "",
    '<img src="https://cdn.example.com/b.png" alt="B">',
    "",
    "<script>alert(1)</script><div>Safe text</div>",
    "",
    "Line 1<br>Line 2",
  ].join("\n");

  const res = markdownToKdoc(md, {
    fileName: "fallback-name.md",
    resolveLocalDrawing: (raw) =>
      raw === "diagrams/arch.svg"
        ? {
            valid: true,
            sourceSvgPath: "diagrams/arch.svg",
            sourceSchemaPath: "diagrams/arch.drawing.json",
            title: "Default Flow",
            widthPx: 640,
            heightPx: 400,
          }
        : null,
  });

  assert.equal(res.explicitTitle, "");
  assert.equal(res.suggestedTitle, "fallback-name");
  const h = res.document.content[0];
  assert.equal(h.id, "sec_intro");
  assert.deepEqual(h.attrs, { level: 2, numbering: true, numberingStart: 2 });
  assert.equal(h.content?.[0].text, "Overview");

  const pLinks = res.document.content[1];
  assert.equal(pLinks.id, "p_links");
  const docMarks = (pLinks.content ?? [])
    .flatMap((n) => n.marks ?? [])
    .filter((m) => m.type === "documentLink");
  assert.equal(docMarks.length, 2);
  assert.notEqual(
    docMarks[0].attrs?.occurrenceId,
    docMarks[1].attrs?.occurrenceId,
  );

  assert.equal(res.document.content[2].type, "image");
  assert.equal(res.document.content[2].attrs?.assetId, "asset_42");
  assert.equal(res.document.content[3].type, "image");
  assert.equal(res.document.content[3].attrs?.assetId, "asset_99");
  assert.equal(res.document.content[4].type, "image");
  assert.match(
    String(res.document.content[4].attrs?.assetId),
    /^imp_img_[0-9a-f]{20}$/,
  );

  const drw = res.document.content[5];
  assert.equal(drw.type, "drawingBlock");
  assert.match(String(drw.attrs?.drawingId), /^imp_drw_[0-9a-f]{20}$/);
  assert.equal(drw.attrs?.title, "Arch");
  assert.equal(drw.attrs?.width, 640);
  assert.equal(drw.attrs?.align, "center");
  assert.equal(res.drawings.length, 1);

  assert.equal(res.document.content[6].type, "image");
  assert.equal(res.document.content[6].attrs?.altText, "B");
  assert.equal(res.document.content[7].type, "paragraph");
  assert.equal(res.document.content[7].content?.[0].text, "Safe text");
  assert.ok(res.warnings.some((w) => w.code === "html_stripped"));

  const brPara = res.document.content[8];
  assert.deepEqual(brPara.content, [
    { type: "text", text: "Line 1" },
    { type: "hardBreak" },
    { type: "text", text: "Line 2" },
  ]);
});

test("markdownToKdoc resolves duplicate heading slugs and handles leading H1 title", () => {
  const md = [
    "# Main Title",
    "",
    "## Setup",
    "",
    "## Setup",
    "",
    "Jump to [second](#setup-1) or [missing](./other.md).",
  ].join("\n");

  const res = markdownToKdoc(md);
  assert.equal(res.explicitTitle, "Main Title");
  assert.equal(res.suggestedTitle, "Main Title");
  const secondSetupId = res.document.content[2].id!;
  assert.equal(res.headingSlugToBlock["setup-1"], secondSetupId);
  const para = res.document.content[3];
  const linkMark = para.content?.find((n) => n.text === "second")?.marks?.[0];
  assert.deepEqual(linkMark, {
    type: "link",
    attrs: { href: `#${secondSetupId}` },
  });
  assert.equal(res.linkStats.relativeTotal, 1);
  assert.equal(res.linkStats.unresolved, 1);
  assert.ok(res.warnings.some((w) => w.code === "link_target_unresolved"));
});
