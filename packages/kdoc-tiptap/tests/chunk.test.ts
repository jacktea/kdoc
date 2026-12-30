import { test } from "node:test";
import assert from "node:assert/strict";
import { chunkDocument, estimateTokens } from "../src/chunk.ts";
import type { KDocDocument } from "../src/index.ts";

test("estimateTokens matches Unicode code-point CJK and run rules", () => {
  const cases: Array<[string, number]> = [
    ["", 0],
    [" \t\n\r\v\f\u00a0\u3000", 0],
    ["hi", 1],
    ["abcd", 1],
    ["abcde", 2],
    ["hello world test", 5],
    ["结构感知分块", 6],
    ["あア한Ａ豈", 5],
    ["Go语言1.24版本API", 7],
    ["ab\u3000cd", 2],
    ["a😀b", 1],
    ["😀😀😀😀", 1],
  ];
  for (const [text, want] of cases) {
    assert.equal(estimateTokens(text), want, JSON.stringify(text));
  }
});

test("chunkDocument handles headings, sections, containers, drawing overlays, and oversized blocks", () => {
  const longCode = 'fmt.Println("hello world")\n'.repeat(40);
  const doc: KDocDocument = {
    schema: "kdoc",
    version: 1,
    type: "document",
    content: [
      {
        type: "heading",
        id: "h1",
        attrs: { level: 1 },
        content: [{ type: "text", text: "Guide" }],
      },
      {
        type: "heading",
        id: "h2",
        attrs: { level: 2 },
        content: [{ type: "text", text: "Install" }],
      },
      {
        type: "paragraph",
        id: "p1",
        content: [{ type: "text", text: "Run install step." }],
      },
      {
        type: "codeBlock",
        id: "cb_big",
        attrs: { language: "go" },
        content: [{ type: "text", text: longCode }],
      },
      {
        type: "section",
        id: "sec1",
        content: [
          {
            type: "heading",
            id: "sec_h1",
            attrs: { level: 2 },
            content: [{ type: "text", text: "Architecture" }],
          },
          {
            type: "drawingBlock",
            id: "drw1",
            attrs: { drawingId: "d1", version: 3, title: "Topology" },
          },
        ],
      },
      {
        type: "section",
        id: "sec2",
        content: [
          {
            type: "paragraph",
            id: "sec2_p1",
            content: [{ type: "text", text: "Isolated." }],
          },
        ],
      },
    ],
  };

  const chunks = chunkDocument(doc, {
    documentId: "doc-42",
    maxTokens: 32,
    drawingTexts: { "d1:3": "API -> Worker" },
  });

  assert.equal(chunks.length, 4);
  assert.deepEqual(chunks[0].headingPath, ["Guide", "Install"]);
  assert.equal(chunks[0].documentId, "doc-42");
  assert.equal(chunks[0].topLevelBlockId, "h1");
  assert.deepEqual(chunks[0].blockIds, ["h1", "h2", "p1"]);

  assert.equal(chunks[1].oversized, true);
  assert.equal(chunks[1].topLevelBlockId, "cb_big");
  assert.equal(chunks[1].text, longCode);

  assert.equal(chunks[2].sectionId, "sec1");
  assert.equal(chunks[2].topLevelBlockId, "sec1");
  assert.deepEqual(chunks[2].headingPath, ["Architecture"]);
  assert.ok(chunks[2].text.includes("Topology\nAPI -> Worker"));

  assert.equal(chunks[3].sectionId, "sec2");
  assert.equal(chunks[3].topLevelBlockId, "sec2");
  assert.deepEqual(chunks[3].headingPath, []);
});

test("chunkDocument supports overlapBlocks and custom tokenCounter", () => {
  const doc: KDocDocument = {
    schema: "kdoc",
    version: 1,
    type: "document",
    content: [
      {
        type: "heading",
        id: "h1",
        attrs: { level: 1 },
        content: [{ type: "text", text: "Topic" }],
      },
      {
        type: "paragraph",
        id: "p1",
        content: [{ type: "text", text: "alpha" }],
      },
      {
        type: "paragraph",
        id: "p2",
        content: [{ type: "text", text: "beta" }],
      },
      {
        type: "paragraph",
        id: "p3",
        content: [{ type: "text", text: "gamma" }],
      },
      {
        type: "paragraph",
        id: "p4",
        content: [{ type: "text", text: "z" }],
      },
    ],
  };

  const chunks = chunkDocument(doc, {
    maxTokens: 15,
    overlapBlocks: 1,
    tokenCounter: (s) => s.length,
  });
  assert.equal(chunks.length, 2);
  assert.deepEqual(chunks[0].blockIds, ["h1", "p1", "p2"]);
  assert.deepEqual(chunks[1].blockIds, ["p2", "p3", "p4"]);
});
