import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { spawnSync } from "node:child_process";
import { markdownToKdoc } from "../packages/kdoc-markdown/dist/index.js";
import {
  applyBlockOps,
  chunkDocument,
  extractIndex,
  KdocPatchError,
} from "../packages/kdoc-tiptap/dist/index.js";

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const fixtureDir = join(repoRoot, "schema/kdoc/symmetry");

/**
 * @param {"markdown" | "patch" | "extract" | "chunk"} subcommand
 * @param {string} fixturePath
 * @returns {any[]}
 */
function runGo(subcommand, fixturePath) {
  const proc = spawnSync(
    "go",
    ["run", "./cmd/kdocsymmetry", subcommand, fixturePath],
    {
      cwd: repoRoot,
      encoding: "utf8",
      env: { ...process.env, GOTOOLCHAIN: "local", CGO_ENABLED: "0" },
    },
  );
  assert.equal(proc.status, 0, `go run failed: ${proc.stderr || proc.stdout}`);
  return JSON.parse(proc.stdout);
}

/**
 * @param {string} name
 * @param {ReturnType<typeof markdownToKdoc>} res
 */
function mapMarkdownResultToSnake(name, res) {
  return {
    name,
    suggested_title: res.suggestedTitle,
    explicit_title: res.explicitTitle,
    document: res.document,
    images: res.images.map((img) => {
      /** @type {Record<string, unknown>} */
      const mapped = {
        kind: img.kind,
        source_ref: img.sourceRef,
        placeholder_asset_id: img.placeholderAssetId,
        alt_text: img.altText,
        media_type: img.mediaType,
      };
      if (img.byteSize !== undefined) mapped.byte_size = img.byteSize;
      return mapped;
    }),
    warnings: res.warnings.map((w) => ({
      code: w.code,
      message: w.message,
      path: w.path,
    })),
    link_stats: {
      external: res.linkStats.external,
      relative_total: res.linkStats.relativeTotal,
      resolved: res.linkStats.resolved,
      unresolved: res.linkStats.unresolved,
    },
    heading_slug_to_block: res.headingSlugToBlock,
    source_sha256: res.sourceSha256,
    byte_size: res.byteSize,
  };
}

/** @param {any} op */
function mapOpToCamel(op) {
  /** @type {any} */
  const out = {
    op: op.op,
    targetBlockId: op.target_block_id ?? "",
  };
  if (op.after_block_id !== undefined) out.afterBlockId = op.after_block_id;
  if (op.markdown !== undefined) out.markdown = op.markdown;
  if (op.blocks !== undefined) out.blocks = op.blocks;
  return out;
}

/** @param {ReturnType<typeof extractIndex>} idx */
function mapExtractIndexToSnake(idx) {
  return {
    plain_text: idx.plainText,
    blocks: idx.blocks.map((b) => {
      /** @type {Record<string, unknown>} */
      const out = {
        block_id: b.blockId,
        top_level_block_id: b.topLevelBlockId,
        block_type: b.blockType,
      };
      if (b.headingLevel !== undefined && b.headingLevel !== 0) {
        out.heading_level = b.headingLevel;
      }
      out.text = b.text;
      return out;
    }),
    headings: idx.headings.map((h) => ({
      block_id: h.blockId,
      level: h.level,
      text: h.text,
    })),
    doc_links: idx.docLinks.map((l) => {
      /** @type {Record<string, unknown>} */
      const out = {};
      if (l.occurrenceId !== undefined && l.occurrenceId !== "") {
        out.occurrence_id = l.occurrenceId;
      }
      out.source_block_id = l.sourceBlockId;
      out.document_id = l.documentId;
      if (l.blockId !== undefined && l.blockId !== "") {
        out.block_id = l.blockId;
      }
      return out;
    }),
    asset_ids: idx.assetIds,
    drawing_refs: idx.drawingRefs.map((d) => ({
      drawing_id: d.drawingId,
      version: d.version,
    })),
  };
}

/** @param {any} raw */
function normalizeGoMarkdownResult(raw) {
  return {
    name: raw.name,
    suggested_title: raw.suggested_title ?? "",
    explicit_title: raw.explicit_title ?? "",
    document: raw.document,
    images: raw.images ?? [],
    warnings: raw.warnings ?? [],
    link_stats: raw.link_stats,
    heading_slug_to_block: raw.heading_slug_to_block ?? {},
    source_sha256: raw.source_sha256 ?? "",
    byte_size: raw.byte_size ?? 0,
  };
}

test("markdownToKdoc matches Go transfer/markdown.Parse across shared symmetry fixture", () => {
  const fixturePath = join(fixtureDir, "markdown-cases.json");
  const fixture = JSON.parse(readFileSync(fixturePath, "utf8"));
  const goResults = runGo("markdown", fixturePath);
  assert.equal(goResults.length, fixture.cases.length);

  for (let i = 0; i < fixture.cases.length; i += 1) {
    const c = fixture.cases[i];
    const goRes = goResults[i];
    assert.equal(goRes.error, undefined, `${c.name}: Go error ${goRes.error}`);
    const tsRes = mapMarkdownResultToSnake(
      c.name,
      markdownToKdoc(c.markdown, {
        fileName: c.file_name,
        entryPath: c.entry_path,
      }),
    );
    assert.deepEqual(tsRes, normalizeGoMarkdownResult(goRes), c.name);
  }
});

test("applyBlockOps matches Go kdoc.ApplyBlockOps across shared symmetry fixture", () => {
  const fixturePath = join(fixtureDir, "patch-cases.json");
  const fixture = JSON.parse(readFileSync(fixturePath, "utf8"));
  const goResults = runGo("patch", fixturePath);
  assert.equal(goResults.length, fixture.cases.length);

  for (let i = 0; i < fixture.cases.length; i += 1) {
    const c = fixture.cases[i];
    const goRes = goResults[i];
    const opts = c.disable_markdown_parser ? { markdownParser: null } : {};
    let tsRes;
    try {
      const applied = applyBlockOps(c.doc, c.ops.map(mapOpToCamel), opts);
      tsRes = {
        name: c.name,
        ok: true,
        doc: applied.doc,
        affected_block_ids: applied.affectedBlockIds,
      };
    } catch (err) {
      assert.ok(
        err instanceof KdocPatchError,
        `${c.name}: expected KdocPatchError, got ${err}`,
      );
      tsRes = {
        name: c.name,
        ok: false,
        error: {
          op_index: err.opIndex,
          op: err.op,
          code: err.code,
          target_block_id: err.targetBlockId,
          enclosing_block_id: err.enclosingBlockId,
          enclosing_block_type: err.enclosingBlockType,
          path: err.path,
        },
      };
    }
    if (goRes.ok) {
      assert.deepEqual(
        tsRes,
        {
          name: goRes.name,
          ok: true,
          doc: goRes.doc,
          affected_block_ids: goRes.affected_block_ids ?? [],
        },
        c.name,
      );
    } else {
      assert.deepEqual(
        tsRes,
        {
          name: goRes.name,
          ok: false,
          error: {
            op_index: goRes.error.op_index,
            op: goRes.error.op,
            code: goRes.error.code,
            target_block_id: goRes.error.target_block_id,
            enclosing_block_id: goRes.error.enclosing_block_id,
            enclosing_block_type: goRes.error.enclosing_block_type,
            path: goRes.error.path,
          },
        },
        c.name,
      );
    }
  }
});

test("extractIndex matches Go kdoc.ExtractIndexWithOptions across shared symmetry fixture", () => {
  const fixturePath = join(fixtureDir, "extract-cases.json");
  const fixture = JSON.parse(readFileSync(fixturePath, "utf8"));
  const goResults = runGo("extract", fixturePath);
  assert.equal(goResults.length, fixture.cases.length);

  for (let i = 0; i < fixture.cases.length; i += 1) {
    const c = fixture.cases[i];
    const goRes = goResults[i];
    const tsIdx = mapExtractIndexToSnake(
      extractIndex(c.doc, { drawingTexts: c.drawing_texts }),
    );
    assert.deepEqual(tsIdx, goRes.index, c.name);
  }
});

/** @param {ReturnType<typeof chunkDocument>[number]} chunk */
function mapChunkToSnake(chunk) {
  /** @type {Record<string, unknown>} */
  const out = {
    chunk_index: chunk.chunkIndex,
  };
  if (chunk.documentId !== undefined && chunk.documentId !== "") {
    out.document_id = chunk.documentId;
  }
  if (chunk.sectionId !== undefined && chunk.sectionId !== "") {
    out.section_id = chunk.sectionId;
  }
  out.heading_path = chunk.headingPath;
  out.top_level_block_id = chunk.topLevelBlockId;
  out.top_level_block_ids = chunk.topLevelBlockIds;
  out.block_ids = chunk.blockIds;
  out.block_types = chunk.blockTypes;
  out.text = chunk.text;
  out.token_count = chunk.tokenCount;
  if (chunk.oversized === true) {
    out.oversized = true;
  }
  return out;
}

test("chunkDocument matches Go kdoc.ChunkDocument across shared symmetry fixture", () => {
  const fixturePath = join(fixtureDir, "chunk-cases.json");
  const fixture = JSON.parse(readFileSync(fixturePath, "utf8"));
  const goResults = runGo("chunk", fixturePath);
  assert.equal(goResults.length, fixture.cases.length);

  for (let i = 0; i < fixture.cases.length; i += 1) {
    const c = fixture.cases[i];
    const goRes = goResults[i];
    const tsChunks = chunkDocument(c.doc, {
      documentId: c.document_id,
      maxTokens: c.max_tokens,
      minTokens: c.min_tokens,
      overlapBlocks: c.overlap_blocks,
      drawingTexts: c.drawing_texts,
    }).map(mapChunkToSnake);
    assert.deepEqual(tsChunks, goRes.chunks, c.name);
  }
});
