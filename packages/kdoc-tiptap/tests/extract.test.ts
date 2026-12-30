import { test } from "node:test";
import assert from "node:assert/strict";
import { extractIndex } from "../src/extract.ts";
import type { KDocDocument } from "../src/index.ts";

test("extractIndex traverses document once and collects text, headings, links, assets, and drawings", () => {
  const doc: KDocDocument = {
    schema: "kdoc",
    version: 1,
    type: "document",
    content: [
      {
        type: "heading",
        id: "h1",
        attrs: { level: 1 },
        content: [{ type: "text", text: "Overview" }],
      },
      {
        type: "paragraph",
        id: "p1",
        content: [
          {
            type: "text",
            text: "See ",
          },
          {
            type: "text",
            text: "Guide",
            marks: [
              {
                type: "documentLink",
                attrs: {
                  occurrenceId: "occ_1",
                  documentId: "doc_target",
                  blockId: "sec_1",
                },
              },
            ],
          },
          {
            type: "text",
            text: " part 2",
            marks: [
              {
                type: "documentLink",
                attrs: {
                  occurrenceId: "occ_1",
                  documentId: "doc_target",
                  blockId: "sec_1",
                },
              },
            ],
          },
          { type: "text", text: " " },
          { type: "inlineMath", attrs: { latex: "x^2" } },
        ],
      },
      {
        type: "callout",
        id: "co1",
        attrs: { kind: "info" },
        content: [
          {
            type: "paragraph",
            id: "co_p",
            content: [{ type: "text", text: "Inside callout" }],
          },
        ],
      },
      {
        type: "codeBlock",
        id: "cb1",
        attrs: { language: "ts" },
        content: [{ type: "text", text: "const x = 1;" }],
      },
      {
        type: "mathBlock",
        id: "mb1",
        attrs: { latex: "E=mc^2" },
      },
      {
        type: "mermaidBlock",
        id: "mm1",
        attrs: { code: "graph TD\nA-->B" },
      },
      {
        type: "image",
        id: "img1",
        attrs: { assetId: "asset_1", altText: "Diagram" },
      },
      {
        type: "attachment",
        id: "att1",
        attrs: {
          assetId: "asset_1",
          name: "a.pdf",
          mimeType: "application/pdf",
          size: 10,
        },
      },
      {
        type: "drawingBlock",
        id: "drw1",
        attrs: { drawingId: "d1", version: 2, title: "Arch" },
      },
      {
        type: "tabs",
        id: "tabs1",
        content: [
          {
            type: "tab",
            id: "tab1",
            attrs: { label: "API" },
            content: [
              {
                type: "paragraph",
                id: "tab_p",
                content: [{ type: "text", text: "Endpoint" }],
              },
            ],
          },
        ],
      },
      {
        type: "details",
        id: "det1",
        attrs: { summary: "More" },
        content: [
          {
            type: "paragraph",
            id: "det_p",
            content: [{ type: "text", text: "Hidden" }],
          },
        ],
      },
    ],
  };

  const idx = extractIndex(doc, {
    drawingTexts: { "d1:2": "Service A -> Service B" },
  });

  assert.deepEqual(idx.headings, [
    { blockId: "h1", level: 1, text: "Overview" },
  ]);
  assert.deepEqual(idx.docLinks, [
    {
      occurrenceId: "occ_1",
      sourceBlockId: "p1",
      documentId: "doc_target",
      blockId: "sec_1",
    },
  ]);
  assert.deepEqual(idx.assetIds, ["asset_1"]);
  assert.deepEqual(idx.drawingRefs, [{ drawingId: "d1", version: 2 }]);
  assert.deepEqual(
    idx.blocks.find((b) => b.blockId === "co_p"),
    {
      blockId: "co_p",
      topLevelBlockId: "co1",
      blockType: "paragraph",
      text: "Inside callout",
    },
  );
  assert.deepEqual(
    idx.blocks.find((b) => b.blockId === "drw1"),
    {
      blockId: "drw1",
      topLevelBlockId: "drw1",
      blockType: "drawingBlock",
      text: "Arch\nService A -> Service B",
    },
  );
  assert.equal(
    idx.blocks.find((b) => b.blockId === "tab_p")?.topLevelBlockId,
    "tabs1",
  );
  assert.equal(
    idx.blocks.find((b) => b.blockId === "det_p")?.topLevelBlockId,
    "det1",
  );
  assert.equal(
    idx.plainText,
    [
      "Overview",
      "See Guide part 2 x^2",
      "Inside callout",
      "const x = 1;",
      "E=mc^2",
      "graph TD",
      "A-->B",
      "Diagram",
      "Arch",
      "Service A -> Service B",
      "API",
      "Endpoint",
      "More",
      "Hidden",
    ].join("\n"),
  );
});
