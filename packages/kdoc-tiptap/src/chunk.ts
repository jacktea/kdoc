// Structure-aware RAG chunker aligned 1:1 with kdoc/chunk.go.

import { extractIndex, type ExtractedBlock } from "./extract.ts";
import type { KDocDocument } from "./index.ts";

const DEFAULT_MAX_TOKENS = 512;

export interface ChunkOptions {
  documentId?: string;
  maxTokens?: number;
  minTokens?: number;
  overlapBlocks?: number;
  drawingTexts?: Record<string, string>;
  tokenCounter?: (text: string) => number;
}

export interface RagChunk {
  chunkIndex: number;
  documentId?: string;
  sectionId?: string;
  headingPath: string[];
  topLevelBlockId: string;
  topLevelBlockIds: string[];
  blockIds: string[];
  blockTypes: string[];
  text: string;
  tokenCount: number;
  oversized?: boolean;
}

function isChunkWhitespace(cp: number): boolean {
  return (
    cp === 0x20 ||
    cp === 0x09 ||
    cp === 0x0a ||
    cp === 0x0d ||
    cp === 0x0b ||
    cp === 0x0c ||
    cp === 0x00a0 ||
    cp === 0x3000
  );
}

function isCJKCodePoint(cp: number): boolean {
  return (
    (cp >= 0x3000 && cp <= 0x30ff) ||
    (cp >= 0x3400 && cp <= 0x4dbf) ||
    (cp >= 0x4e00 && cp <= 0x9fff) ||
    (cp >= 0xac00 && cp <= 0xd7af) ||
    (cp >= 0xf900 && cp <= 0xfaff) ||
    (cp >= 0xff00 && cp <= 0xffef)
  );
}

export function estimateTokens(text: string): number {
  let tokens = 0;
  let runLen = 0;
  const flush = () => {
    if (runLen > 0) {
      tokens += Math.floor((runLen + 3) / 4);
      runLen = 0;
    }
  };
  for (const ch of text) {
    const cp = ch.codePointAt(0);
    if (cp === undefined) continue;
    if (isChunkWhitespace(cp)) {
      flush();
      continue;
    }
    if (isCJKCodePoint(cp)) {
      flush();
      tokens += 1;
      continue;
    }
    runLen += 1;
  }
  flush();
  return tokens;
}

type AnyNode = Record<string, unknown>;

interface AtomicChunkUnit {
  seq: number;
  isHeading: boolean;
  headingLevel: number;
  headingText: string;
  sectionId: string;
  topLevelBlockId: string;
  blockIds: string[];
  blockTypes: string[];
  text: string;
  tokens: number;
}

interface HeadingFrame {
  level: number;
  text: string;
}

interface PendingChunk {
  sectionId: string;
  headingPath: string[];
  units: AtomicChunkUnit[];
  tokens: number;
}

function isRecord(value: unknown): value is AnyNode {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function nodeContent(node: AnyNode): unknown[] {
  return Array.isArray(node.content) ? node.content : [];
}

function nodeAttrInt(node: AnyNode, name: string): number {
  const attrs = node.attrs;
  if (!isRecord(attrs)) return 0;
  const val = attrs[name];
  if (typeof val === "number" && Number.isFinite(val)) {
    return Math.trunc(val);
  }
  return 0;
}

function collectSubtreeIds(node: AnyNode, dst: Set<string>): void {
  if (typeof node.id === "string" && node.id) {
    dst.add(node.id);
  }
  for (const raw of nodeContent(node)) {
    if (isRecord(raw)) {
      collectSubtreeIds(raw, dst);
    }
  }
}

function equalStringArrays(a: string[], b: string[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

export function chunkDocument(
  doc: KDocDocument | Record<string, unknown> | null | undefined,
  options: ChunkOptions = {},
): RagChunk[] {
  if (!doc || !isRecord(doc)) return [];

  const maxTokens =
    options.maxTokens !== undefined &&
    Number.isFinite(options.maxTokens) &&
    options.maxTokens > 0
      ? Math.trunc(options.maxTokens)
      : DEFAULT_MAX_TOKENS;
  const minTokens =
    options.minTokens !== undefined &&
    Number.isFinite(options.minTokens) &&
    options.minTokens > 0
      ? Math.trunc(options.minTokens)
      : 0;
  const overlapBlocks =
    options.overlapBlocks !== undefined &&
    Number.isFinite(options.overlapBlocks) &&
    options.overlapBlocks > 0
      ? Math.trunc(options.overlapBlocks)
      : 0;
  const counter = options.tokenCounter ?? estimateTokens;
  const countTokens = (s: string): number => {
    const n = counter(s);
    return n < 0 ? 0 : n;
  };

  const idx = extractIndex(doc, { drawingTexts: options.drawingTexts });
  if (idx.blocks.length === 0) return [];

  let cursor = 0;
  let unitSeq = 0;
  const emitted: PendingChunk[] = [];
  let buf: AtomicChunkUnit[] = [];
  let bufTokens = 0;
  let bufSectionId = "";
  let bufHeadingPath: string[] = [];
  let headingStack: HeadingFrame[] = [];
  let prevEmitted: PendingChunk | null = null;

  const currentHeadingPath = (): string[] => headingStack.map((f) => f.text);

  const flush = () => {
    if (buf.length === 0) return;
    const chunk: PendingChunk = {
      sectionId: bufSectionId,
      headingPath: bufHeadingPath.slice(),
      units: buf.slice(),
      tokens: bufTokens,
    };
    emitted.push(chunk);
    prevEmitted = chunk;
    buf = [];
    bufTokens = 0;
    bufSectionId = "";
    bufHeadingPath = [];
  };

  const buildUnit = (
    node: AnyNode,
    sectionId: string,
  ): AtomicChunkUnit | null => {
    const unitIds = new Set<string>();
    collectSubtreeIds(node, unitIds);
    const entries: ExtractedBlock[] = [];
    while (
      cursor < idx.blocks.length &&
      unitIds.has(idx.blocks[cursor].blockId)
    ) {
      entries.push(idx.blocks[cursor]);
      cursor += 1;
    }
    if (entries.length === 0) return null;

    const texts: string[] = [];
    const blockIds: string[] = [];
    const blockTypes: string[] = [];
    const seenIds = new Set<string>();
    const seenTypes = new Set<string>();
    for (const e of entries) {
      texts.push(e.text);
      if (e.blockId && !seenIds.has(e.blockId)) {
        seenIds.add(e.blockId);
        blockIds.push(e.blockId);
      }
      if (e.blockType && !seenTypes.has(e.blockType)) {
        seenTypes.add(e.blockType);
        blockTypes.push(e.blockType);
      }
    }
    const joined = texts.join("\n");
    const isHeading = node.type === "heading";
    let level = 0;
    if (isHeading) {
      level = nodeAttrInt(node, "level");
      if (level <= 0) level = 1;
    }
    unitSeq += 1;
    return {
      seq: unitSeq,
      isHeading,
      headingLevel: level,
      headingText: joined,
      sectionId,
      topLevelBlockId: entries[0].topLevelBlockId,
      blockIds,
      blockTypes,
      text: joined,
      tokens: countTokens(joined),
    };
  };

  const processUnit = (node: AnyNode, sectionId: string) => {
    const unit = buildUnit(node, sectionId);
    if (!unit) return;

    if (unit.isHeading) {
      while (
        headingStack.length > 0 &&
        headingStack[headingStack.length - 1].level >= unit.headingLevel
      ) {
        headingStack.pop();
      }
      headingStack.push({ level: unit.headingLevel, text: unit.headingText });
      const hp = currentHeadingPath();
      const hasNonHeading = buf.some((u) => !u.isHeading);
      if (
        buf.length > 0 &&
        (hasNonHeading || bufTokens + unit.tokens > maxTokens)
      ) {
        flush();
      }
      if (buf.length === 0) {
        bufSectionId = sectionId;
      }
      bufHeadingPath = hp;
      buf.push(unit);
      bufTokens += unit.tokens;
      return;
    }

    const hp = currentHeadingPath();
    if (buf.length > 0 && bufTokens + unit.tokens > maxTokens) {
      flush();
      if (
        overlapBlocks > 0 &&
        prevEmitted !== null &&
        prevEmitted.sectionId === sectionId &&
        equalStringArrays(prevEmitted.headingPath, hp) &&
        unit.tokens <= maxTokens
      ) {
        const maxCarry = Math.min(overlapBlocks, prevEmitted.units.length - 1);
        const carryRev: AtomicChunkUnit[] = [];
        let carryTokens = 0;
        for (
          let i = prevEmitted.units.length - 1;
          i >= 0 && carryRev.length < maxCarry;
          i -= 1
        ) {
          const cand = prevEmitted.units[i];
          if (cand.isHeading) break;
          if (carryTokens + cand.tokens + unit.tokens > maxTokens) break;
          carryRev.push(cand);
          carryTokens += cand.tokens;
        }
        if (carryRev.length > 0) {
          for (let i = carryRev.length - 1; i >= 0; i -= 1) {
            buf.push(carryRev[i]);
          }
          bufTokens = carryTokens;
          bufSectionId = sectionId;
          bufHeadingPath = hp;
        }
      }
    }
    if (buf.length === 0) {
      bufSectionId = sectionId;
      bufHeadingPath = hp;
    }
    buf.push(unit);
    bufTokens += unit.tokens;
  };

  for (const raw of nodeContent(doc)) {
    if (!isRecord(raw)) continue;
    if (raw.type === "section") {
      flush();
      prevEmitted = null;
      headingStack = [];
      const sectionId = typeof raw.id === "string" ? raw.id : "";
      for (const childRaw of nodeContent(raw)) {
        if (isRecord(childRaw)) {
          processUnit(childRaw, sectionId);
        }
      }
      flush();
      prevEmitted = null;
      headingStack = [];
      continue;
    }
    processUnit(raw, "");
  }
  flush();

  if (minTokens > 0 && emitted.length >= 2) {
    const last = emitted[emitted.length - 1];
    const prev = emitted[emitted.length - 2];
    if (
      last.sectionId === prev.sectionId &&
      equalStringArrays(last.headingPath, prev.headingPath) &&
      last.tokens < minTokens
    ) {
      const seenSeq = new Set(prev.units.map((u) => u.seq));
      const extra: AtomicChunkUnit[] = [];
      let extraTokens = 0;
      for (const u of last.units) {
        if (seenSeq.has(u.seq)) continue;
        extra.push(u);
        extraTokens += u.tokens;
      }
      if (prev.tokens + extraTokens <= maxTokens) {
        prev.units = prev.units.concat(extra);
        prev.tokens += extraTokens;
        emitted.pop();
      }
    }
  }

  return emitted.map((pc, index) => {
    const texts: string[] = [];
    const topLevelBlockIds: string[] = [];
    const blockIds: string[] = [];
    const blockTypes: string[] = [];
    const seenTop = new Set<string>();
    const seenId = new Set<string>();
    const seenType = new Set<string>();
    for (const u of pc.units) {
      texts.push(u.text);
      if (u.topLevelBlockId && !seenTop.has(u.topLevelBlockId)) {
        seenTop.add(u.topLevelBlockId);
        topLevelBlockIds.push(u.topLevelBlockId);
      }
      for (const bid of u.blockIds) {
        if (!seenId.has(bid)) {
          seenId.add(bid);
          blockIds.push(bid);
        }
      }
      for (const bt of u.blockTypes) {
        if (!seenType.has(bt)) {
          seenType.add(bt);
          blockTypes.push(bt);
        }
      }
    }
    const chunk: RagChunk = {
      chunkIndex: index,
      headingPath: pc.headingPath.slice(),
      topLevelBlockId: topLevelBlockIds[0] ?? "",
      topLevelBlockIds,
      blockIds,
      blockTypes,
      text: texts.join("\n\n"),
      tokenCount: pc.tokens,
    };
    if (options.documentId) chunk.documentId = options.documentId;
    if (pc.sectionId) chunk.sectionId = pc.sectionId;
    if (pc.tokens > maxTokens) chunk.oversized = true;
    return chunk;
  });
}
