import { test } from "node:test";
import assert from "node:assert/strict";
import {
  createExternalUrlResourceAdapter,
  createHostUploadResourceAdapter,
} from "@jacktea/kdoc-renderer";
import {
  normalizeDiffInput,
  type KdocDiffImportWarning,
} from "../dist/core/index.js";

test("normalizeDiffInput supports legacy { label, blocks } and tiptap formats", () => {
  const legacy = normalizeDiffInput({
    label: "Legacy",
    blocks: [
      {
        type: "paragraph",
        attrs: { id: "p1" },
        content: [{ type: "text", text: "A" }],
      },
    ],
  });
  assert.equal(legacy.format, "blocks");
  assert.equal(legacy.label, "Legacy");
  assert.equal(legacy.blocks.length, 1);
  assert.deepEqual(legacy.warnings, []);

  const tiptapDoc = normalizeDiffInput({
    label: "Tiptap Doc",
    format: "tiptap",
    content: {
      type: "doc",
      content: [
        {
          type: "paragraph",
          attrs: { id: "p2" },
          content: [{ type: "text", text: "B" }],
        },
      ],
    },
  });
  assert.equal(tiptapDoc.format, "tiptap");
  assert.equal(tiptapDoc.blocks[0]?.attrs?.id, "p2");

  const tiptapArr = normalizeDiffInput({
    label: "Tiptap Array",
    format: "tiptap",
    content: [
      {
        type: "paragraph",
        attrs: { id: "p3" },
        content: [{ type: "text", text: "C" }],
      },
    ],
  });
  assert.equal(tiptapArr.blocks[0]?.attrs?.id, "p3");
});

test("normalizeDiffInput supports kdoc format including external-allowed images", () => {
  const coreDoc = normalizeDiffInput({
    label: "Core KDoc",
    format: "kdoc",
    content: {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        { type: "divider", id: "d1" },
        {
          type: "image",
          id: "img1",
          attrs: { assetId: "asset-1", altText: "Asset image" },
        },
      ],
    },
  });
  assert.equal(coreDoc.format, "kdoc");
  assert.equal(coreDoc.blocks[0]?.type, "horizontalRule");
  assert.equal(coreDoc.blocks[0]?.attrs?.id, "d1");
  assert.equal(coreDoc.blocks[1]?.attrs?.assetId, "asset-1");

  const externalKdoc = normalizeDiffInput({
    label: "External KDoc",
    format: "kdoc",
    content: {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "image",
          id: "img2",
          attrs: {
            src: "https://cdn.example.com/pic.png",
            altText: "External",
          },
        },
      ],
    },
  });
  assert.equal(externalKdoc.blocks.length, 1);
  assert.equal(
    externalKdoc.blocks[0]?.attrs?.src,
    "https://cdn.example.com/pic.png",
  );
});

test("normalizeDiffInput converts html via htmlToKdoc, preserves safe external images, and forwards onImportWarnings", () => {
  const captured: Array<{
    side: "left" | "right";
    warnings: readonly KdocDiffImportWarning[];
  }> = [];

  const res = normalizeDiffInput(
    {
      label: "HTML Side",
      format: "html",
      content:
        '<h2>Overview</h2><p>Safe text <a href="javascript:alert(1)">bad</a></p><script>evil()</script><img src="https://cdn.example.com/hero.png" alt="Hero">',
    },
    {
      side: "right",
      resourceAdapter: createExternalUrlResourceAdapter(),
      onImportWarnings: (side, warnings) => captured.push({ side, warnings }),
    },
  );

  assert.equal(res.format, "html");
  assert.equal(res.label, "HTML Side");
  assert.equal(captured.length, 1);
  assert.equal(captured[0]?.side, "right");
  const codes = new Set(res.warnings.map((w) => w.code));
  assert.ok(codes.has("unsafe_element_stripped"));
  assert.ok(codes.has("unsafe_href_stripped"));
  assert.ok(
    res.blocks.some(
      (b) =>
        b.type === "image" &&
        b.attrs?.src === "https://cdn.example.com/hero.png",
    ),
  );

  // asset-only adapter drops external src without data-asset-id and records warning
  const assetOnlyRes = normalizeDiffInput(
    {
      label: "Asset Only",
      format: "html",
      content:
        '<p>Keep</p><img src="https://cdn.example.com/hero.png" alt="Drop">',
    },
    {
      side: "left",
      resourceAdapter: createHostUploadResourceAdapter({
        imageSourceMode: "asset-only",
        async upload() {
          throw new Error("unused");
        },
      }),
    },
  );
  assert.ok(
    assetOnlyRes.warnings.some((w) => w.code === "image_dropped_asset_only"),
  );
  assert.equal(
    assetOnlyRes.blocks.some((b) => b.type === "image"),
    false,
  );
});

test("normalizeDiffInput converts markdown via markdownToKdoc, handles image policy, and feeds diff + merge", async () => {
  const { buildKdocDocumentDiff, mergeKdocDiff } =
    await import("../dist/core/index.js");
  const captured: Array<{
    side: "left" | "right";
    warnings: readonly KdocDiffImportWarning[];
  }> = [];

  const leftSide = normalizeDiffInput(
    {
      label: "MD Before",
      format: "markdown",
      content: [
        "---",
        "title: Spec",
        "---",
        "",
        "# Spec",
        "",
        "> [!WARNING]",
        "> Old warning",
        "",
        "![Hero](https://cdn.example.com/hero.png)",
        "",
        "<script>evil()</script>",
      ].join("\n"),
    },
    {
      side: "left",
      resourceAdapter: createExternalUrlResourceAdapter(),
      onImportWarnings: (side, warnings) => captured.push({ side, warnings }),
    },
  );

  assert.equal(leftSide.format, "markdown");
  assert.equal(leftSide.label, "MD Before");
  assert.equal(captured.length, 1);
  assert.equal(captured[0]?.side, "left");
  assert.ok(
    leftSide.warnings.some((w) => w.code === "html_stripped"),
    `expected html_stripped, got ${JSON.stringify(leftSide.warnings)}`,
  );
  assert.ok(
    leftSide.warnings.some((w) => w.code === "front_matter_removed"),
    `expected front_matter_removed, got ${JSON.stringify(leftSide.warnings)}`,
  );
  assert.ok(
    leftSide.blocks.some(
      (b) => b.type === "callout" && b.attrs?.kind === "warning",
    ),
  );
  assert.ok(
    leftSide.blocks.some(
      (b) =>
        b.type === "image" &&
        b.attrs?.src === "https://cdn.example.com/hero.png",
    ),
  );

  // Additional markdown warning codes preserve their true semantics instead of HTML mappings.
  const warnSide = normalizeDiffInput({
    label: "MD Warnings",
    format: "markdown",
    content: [
      "---",
      "title: Warnings",
      "---",
      "",
      "[Broken](./missing-doc.md)",
      "",
      "![Bad](kdoc://asset/../bad)",
      "",
      "<script>alert(1)</script>",
    ].join("\n"),
  });
  const warnCodes = new Set(warnSide.warnings.map((w) => w.code));
  assert.ok(
    warnCodes.has("front_matter_removed"),
    `got ${[...warnCodes].join(",")}`,
  );
  assert.ok(warnCodes.has("html_stripped"), `got ${[...warnCodes].join(",")}`);
  assert.ok(
    warnCodes.has("image_unavailable"),
    `got ${[...warnCodes].join(",")}`,
  );
  assert.ok(
    warnCodes.has("link_target_unresolved"),
    `got ${[...warnCodes].join(",")}`,
  );

  const rightSide = normalizeDiffInput(
    {
      label: "MD After",
      format: "markdown",
      content: [
        "# Spec",
        "",
        "> [!WARNING]",
        "> New warning",
        "",
        "![Hero](https://cdn.example.com/hero.png)",
      ].join("\n"),
    },
    {
      side: "right",
      resourceAdapter: createExternalUrlResourceAdapter(),
    },
  );

  const diff = buildKdocDocumentDiff(leftSide.blocks, rightSide.blocks);
  assert.ok(
    diff.stats.modified >= 1 ||
      (diff.stats.added >= 1 && diff.stats.removed >= 1),
  );
  const changedBlock = diff.blocks.find((b) => b.status !== "unchanged");
  assert.ok(changedBlock);

  // Run full mergeKdocDiff on asset-backed Markdown inputs (valid KDoc V1 output)
  const mergeLeft = normalizeDiffInput({
    label: "Merge Left",
    format: "markdown",
    content:
      "# Spec\n\n> [!WARNING]\n> Old warning\n\n![Img](kdoc://asset/asset_7)",
  });
  const mergeRight = normalizeDiffInput({
    label: "Merge Right",
    format: "markdown",
    content:
      "# Spec\n\n> [!WARNING]\n> New warning\n\n![Img](kdoc://asset/asset_7)",
  });
  const mergeDiff = buildKdocDocumentDiff(mergeLeft.blocks, mergeRight.blocks);
  const mergeChanged = mergeDiff.blocks.find((b) => b.status !== "unchanged");
  assert.ok(mergeChanged);
  assert.equal(mergeChanged.anchorId, "blk-b_imp_3");
  const merged = mergeKdocDiff(mergeLeft.blocks, mergeRight.blocks, mergeDiff, {
    [mergeChanged.anchorId]: "right",
  });
  assert.equal(merged.schema, "kdoc");
  assert.equal(merged.version, 1);
  assert.equal(merged.type, "document");
  assert.ok(JSON.stringify(merged).includes("New warning"));

  // asset-only mode drops external markdown images with warning while preserving kdoc://asset/
  const assetOnlyRes = normalizeDiffInput(
    {
      label: "Asset Only MD",
      format: "markdown",
      content:
        "![Drop](https://cdn.example.com/hero.png)\n\n![Keep](kdoc://asset/asset_7)",
    },
    {
      side: "left",
      resourceAdapter: createHostUploadResourceAdapter({
        imageSourceMode: "asset-only",
        async upload() {
          throw new Error("unused");
        },
      }),
    },
  );
  assert.ok(
    assetOnlyRes.warnings.some((w) => w.code === "image_dropped_asset_only"),
  );
  assert.equal(assetOnlyRes.blocks.filter((b) => b.type === "image").length, 1);
  assert.equal(
    assetOnlyRes.blocks.find((b) => b.type === "image")?.attrs?.assetId,
    "asset_7",
  );
});
