// Single-pass document index extractor aligned 1:1 with kdoc/extract.go.

import type { KDocDocument } from "./index.ts";

export interface ExtractedBlock {
  blockId: string;
  topLevelBlockId: string;
  blockType: string;
  headingLevel?: number;
  text: string;
}

export interface HeadingItem {
  blockId: string;
  level: number;
  text: string;
}

export interface DocumentLinkRef {
  occurrenceId?: string;
  sourceBlockId: string;
  documentId: string;
  blockId?: string;
}

export interface DrawingRef {
  drawingId: string;
  version: number;
}

export interface ExtractOptions {
  /** Maps "<drawingId>:<version>" to preloaded searchable drawing text. */
  drawingTexts?: Record<string, string>;
}

export interface ExtractedIndex {
  plainText: string;
  blocks: ExtractedBlock[];
  headings: HeadingItem[];
  docLinks: DocumentLinkRef[];
  assetIds: string[];
  drawingRefs: DrawingRef[];
}

type AnyNode = Record<string, unknown>;

function isRecord(value: unknown): value is AnyNode {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function nodeContent(node: AnyNode): unknown[] {
  return Array.isArray(node.content) ? node.content : [];
}

function nodeAttrString(node: AnyNode, name: string): string {
  const attrs = node.attrs;
  if (!isRecord(attrs)) return "";
  return typeof attrs[name] === "string" ? (attrs[name] as string) : "";
}

function nodeAttrInt64(node: AnyNode, name: string): number {
  const attrs = node.attrs;
  if (!isRecord(attrs)) return 0;
  const val = attrs[name];
  if (typeof val === "number" && Number.isFinite(val)) {
    return Math.trunc(val);
  }
  return 0;
}

export function extractIndex(
  doc: KDocDocument | Record<string, unknown> | null | undefined,
  options: ExtractOptions = {},
): ExtractedIndex {
  const idx: ExtractedIndex = {
    plainText: "",
    blocks: [],
    headings: [],
    docLinks: [],
    assetIds: [],
    drawingRefs: [],
  };
  if (!doc || !isRecord(doc)) return idx;

  const plainParts: string[] = [];
  const seenAssets = new Set<string>();
  const seenDrawings = new Set<string>();
  const seenOccIds = new Set<string>();

  const recordAsset = (assetId: string) => {
    if (!assetId || seenAssets.has(assetId)) return;
    seenAssets.add(assetId);
    idx.assetIds.push(assetId);
  };

  const recordTextBlock = (
    blockId: string,
    topLevelBlockId: string,
    blockType: string,
    headingLevel: number,
    text: string,
  ) => {
    if (!text.trim()) return;
    const entry: ExtractedBlock = {
      blockId,
      topLevelBlockId,
      blockType,
      text,
    };
    if (headingLevel > 0) entry.headingLevel = headingLevel;
    idx.blocks.push(entry);
  };

  const walkInlines = (nodes: unknown[], sourceBlockId: string): string => {
    let text = "";
    let previousOccId = "";
    for (const raw of nodes) {
      if (!isRecord(raw)) continue;
      let occId = "";
      if (Array.isArray(raw.marks)) {
        for (const rawMark of raw.marks) {
          if (!isRecord(rawMark) || rawMark.type !== "documentLink") continue;
          const attrs = isRecord(rawMark.attrs) ? rawMark.attrs : undefined;
          const id =
            typeof attrs?.occurrenceId === "string" ? attrs.occurrenceId : "";
          const docId =
            typeof attrs?.documentId === "string" ? attrs.documentId : "";
          const targetBlockId =
            typeof attrs?.blockId === "string" ? attrs.blockId : "";
          occId = id;
          if (!docId) break;
          if (id) {
            if (previousOccId !== id && !seenOccIds.has(id)) {
              seenOccIds.add(id);
              const link: DocumentLinkRef = {
                occurrenceId: id,
                sourceBlockId,
                documentId: docId,
              };
              if (targetBlockId) link.blockId = targetBlockId;
              idx.docLinks.push(link);
            }
          } else {
            const link: DocumentLinkRef = {
              sourceBlockId,
              documentId: docId,
            };
            if (targetBlockId) link.blockId = targetBlockId;
            idx.docLinks.push(link);
          }
          break;
        }
      }
      previousOccId = occId;
      switch (raw.type) {
        case "text":
          if (typeof raw.text === "string") text += raw.text;
          break;
        case "hardBreak":
          text += "\n";
          break;
        case "inlineMath": {
          const latex = nodeAttrString(raw, "latex");
          if (latex) text += latex;
          break;
        }
        default:
          break;
      }
    }
    return text;
  };

  const walkBlocks = (nodes: unknown[], topLevelBlockId: string) => {
    for (const raw of nodes) {
      if (!isRecord(raw)) continue;
      const blockId = typeof raw.id === "string" ? raw.id : "";
      const topId = topLevelBlockId || blockId;
      const blockType = typeof raw.type === "string" ? raw.type : "";
      switch (blockType) {
        case "heading": {
          const text = walkInlines(nodeContent(raw), blockId);
          const level = nodeAttrInt64(raw, "level");
          idx.headings.push({ blockId, level, text });
          recordTextBlock(blockId, topId, blockType, level, text);
          plainParts.push(`${text}\n`);
          break;
        }
        case "paragraph": {
          const text = walkInlines(nodeContent(raw), blockId);
          recordTextBlock(blockId, topId, blockType, 0, text);
          plainParts.push(`${text}\n`);
          break;
        }
        case "codeBlock": {
          const parts: string[] = [];
          for (const child of nodeContent(raw)) {
            if (!isRecord(child)) continue;
            if (typeof child.text === "string") {
              parts.push(child.text);
              plainParts.push(`${child.text}\n`);
            }
          }
          if (parts.length > 0) {
            recordTextBlock(blockId, topId, blockType, 0, parts.join("\n"));
          }
          break;
        }
        case "mathBlock": {
          const latex = nodeAttrString(raw, "latex");
          if (latex) {
            plainParts.push(`${latex}\n`);
            recordTextBlock(blockId, topId, blockType, 0, latex);
          }
          break;
        }
        case "mermaidBlock": {
          const code = nodeAttrString(raw, "code");
          if (code) {
            plainParts.push(`${code}\n`);
            recordTextBlock(blockId, topId, blockType, 0, code);
          }
          break;
        }
        case "image": {
          recordAsset(nodeAttrString(raw, "assetId"));
          const alt = nodeAttrString(raw, "altText");
          if (alt) {
            plainParts.push(`${alt}\n`);
            recordTextBlock(blockId, topId, blockType, 0, alt);
          }
          break;
        }
        case "attachment":
          recordAsset(nodeAttrString(raw, "assetId"));
          break;
        case "drawingBlock": {
          const drawingId = nodeAttrString(raw, "drawingId");
          const version = nodeAttrInt64(raw, "version");
          if (drawingId && version >= 1) {
            const key = `${drawingId}:${version}`;
            if (!seenDrawings.has(key)) {
              seenDrawings.add(key);
              idx.drawingRefs.push({ drawingId, version });
            }
          }
          const parts: string[] = [];
          const title = nodeAttrString(raw, "title").trim();
          if (title) {
            plainParts.push(`${title}\n`);
            parts.push(title);
          }
          if (options.drawingTexts && drawingId && version >= 1) {
            const key = `${drawingId}:${version}`;
            const rawText = Object.hasOwn(options.drawingTexts, key)
              ? options.drawingTexts[key]
              : "";
            const extracted = typeof rawText === "string" ? rawText.trim() : "";
            if (extracted) {
              plainParts.push(`${extracted}\n`);
              parts.push(extracted);
            }
          }
          if (parts.length > 0) {
            idx.blocks.push({
              blockId,
              topLevelBlockId: topId,
              blockType,
              text: parts.join("\n"),
            });
          }
          break;
        }
        case "tab": {
          const label = nodeAttrString(raw, "label");
          if (label) {
            plainParts.push(`${label}\n`);
            recordTextBlock(blockId, topId, blockType, 0, label);
          }
          walkBlocks(nodeContent(raw), topId);
          break;
        }
        case "details": {
          const summary = nodeAttrString(raw, "summary");
          if (summary) {
            plainParts.push(`${summary}\n`);
            recordTextBlock(blockId, topId, blockType, 0, summary);
          }
          walkBlocks(nodeContent(raw), topId);
          break;
        }
        case "divider":
        case "snippetRef":
        case "documentRef":
        case "documentInclude":
        case "apiRef":
        case "embed":
          break;
        default:
          walkBlocks(nodeContent(raw), topId);
          break;
      }
    }
  };

  walkBlocks(nodeContent(doc), "");
  idx.plainText = plainParts.join("").replace(/\n+$/, "");
  return idx;
}

export * from "./chunk.ts";
