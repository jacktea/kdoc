import { test } from "node:test";
import assert from "node:assert/strict";
import {
  renderKdocHtml,
  renderKdocToMarkdown,
  htmlToKdoc,
  kdocToHtml,
} from "../src/index.ts";
import type { KDocDocument } from "../src/types.ts";

test("renders sub/sup marks, table cell align, codeBlock line numbers/highlights, and extended embeds", () => {
  const doc: KDocDocument = {
    schema: "kdoc",
    version: 1,
    type: "document",
    content: [
      {
        type: "paragraph",
        id: "p-1",
        content: [
          { type: "text", text: "H" },
          { type: "text", text: "2", marks: [{ type: "sub" }] },
          { type: "text", text: "O and x" },
          { type: "text", text: "2", marks: [{ type: "sup" }] },
        ],
      },
      {
        type: "codeBlock",
        id: "cb-1",
        attrs: {
          language: "ts",
          showLineNumbers: true,
          highlightLines: [2, 2, 1],
        },
        content: [
          { type: "text", text: "/* line 1\nline 2 */\nconst ok = true;" },
        ],
      },
      {
        type: "codeBlock",
        id: "cb-plain",
        attrs: { language: "ts" },
        content: [{ type: "text", text: "const x = 1;" }],
      },
      {
        type: "table",
        id: "tbl-1",
        content: [
          {
            type: "tableRow",
            id: "tr-1",
            content: [
              {
                type: "tableHeader",
                id: "th-1",
                attrs: { align: "center" },
                content: [
                  {
                    type: "paragraph",
                    id: "hp-1",
                    content: [{ type: "text", text: "Center" }],
                  },
                ],
              },
              {
                type: "tableCell",
                id: "td-1",
                attrs: { align: "right" },
                content: [
                  {
                    type: "paragraph",
                    id: "cp-1",
                    content: [{ type: "text", text: "Right" }],
                  },
                ],
              },
            ],
          },
        ],
      },
      {
        type: "embed",
        id: "emb-1",
        attrs: { provider: "figma", resourceId: "design/AbCdEfGhIj123456" },
      },
      {
        type: "embed",
        id: "emb-2",
        attrs: { provider: "bilibili", resourceId: "BV1xx411c7mD" },
      },
      {
        type: "embed",
        id: "emb-3",
        attrs: { provider: "codesandbox", resourceId: "react-new-abc_123" },
      },
    ],
  };

  const html = renderKdocHtml(doc.content);
  assert.ok(html.includes('<sub class="kdoc-sub">2</sub>'));
  assert.ok(html.includes('<sup class="kdoc-sup">2</sup>'));
  assert.ok(html.includes('data-line-numbers="true"'));
  assert.ok(html.includes('data-highlight-lines="1,2"'));
  assert.ok(
    html.includes(
      'class="kdoc-code-line" data-line="2" data-highlighted="true"',
    ),
  );
  // Ensure multiline comment span is closed before newline and reopened on line 2.
  assert.match(
    html,
    /data-line="1"[^>]*>.*<\/span><\/span>\n<span class="kdoc-code-line" data-line="2"/,
  );
  // Plain codeBlock without line numbers or highlight lines stays untouched.
  assert.ok(
    !html.includes(
      'id="cb-plain" class="kdoc-code" data-language="ts" data-line-numbers',
    ),
  );
  assert.ok(html.includes('data-align="center"'));
  assert.ok(html.includes("text-align: center"));
  assert.ok(html.includes('data-align="right"'));
  assert.ok(html.includes("https://www.figma.com/design/AbCdEfGhIj123456"));
  assert.ok(html.includes("https://www.bilibili.com/video/BV1xx411c7mD"));
  assert.ok(html.includes("https://codesandbox.io/s/react-new-abc_123"));

  // Round-trip HTML codec preserves cell align on cell (without duplicating onto paragraph), sub/sup, and codeBlock attrs.
  const exportedHtml = kdocToHtml(doc);
  const { document: roundTripped } = htmlToKdoc(exportedHtml);
  const p0 = roundTripped.content[0];
  assert.ok(p0.content?.some((n) => n.marks?.some((m) => m.type === "sub")));
  assert.ok(p0.content?.some((n) => n.marks?.some((m) => m.type === "sup")));
  const cb0 = roundTripped.content[1];
  assert.equal(cb0.attrs?.showLineNumbers, true);
  assert.deepEqual(cb0.attrs?.highlightLines, [1, 2]);
  const th0 = roundTripped.content[3].content?.[0].content?.[0];
  assert.equal(th0?.attrs?.align, "center");
  assert.equal(th0?.content?.[0].attrs?.align, undefined);

  // Markdown naturally degrades sub/sup and emits aligned separator row + embed URLs.
  const md = renderKdocToMarkdown(doc);
  assert.ok(!md.includes("<sub") && !md.includes("<sup"));
  assert.ok(md.includes("| :---: | ---: |"));
  assert.ok(md.includes("https://www.figma.com/design/AbCdEfGhIj123456"));
  assert.ok(md.includes("https://www.bilibili.com/video/BV1xx411c7mD"));
  assert.ok(md.includes("https://codesandbox.io/s/react-new-abc_123"));
});
