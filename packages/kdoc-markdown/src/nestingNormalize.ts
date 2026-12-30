// Deterministic container-flattening normalization mirroring
// transfer/nesting_normalize.go so @jacktea/kdoc-markdown has zero dependency
// on @jacktea/kdoc-tiptap.

export const MAX_STRUCTURAL_NESTING_DEPTH = 3;

export const STRUCTURAL_CONTAINERS = new Set([
  "details",
  "tabs",
  "callout",
  "steps",
  "table",
  "blockquote",
  "columns",
]);

export interface NestingNormalizeStats {
  flattenedNestedTables: number;
  flattenedNestedTabs: number;
  flattenedNestedColumns: number;
  flattenedColumnsInTable: number;
  flattenedOverDepth: number;
}

export interface BlockIdAllocatorLike {
  nextBlockId(): string;
}

export interface NormalizableNode {
  type: string;
  id?: string;
  attrs?: Record<string, unknown>;
  content?: NormalizableNode[];
  text?: string;
  marks?: { type: string; attrs?: Record<string, unknown> }[];
}

export interface NormalizableDocument {
  schema: "kdoc";
  version: 1;
  type: "document";
  content: NormalizableNode[];
}

export function normalizeKDocNesting(
  doc: NormalizableDocument,
  ids: BlockIdAllocatorLike,
): NestingNormalizeStats {
  const stats: NestingNormalizeStats = {
    flattenedNestedTables: 0,
    flattenedNestedTabs: 0,
    flattenedNestedColumns: 0,
    flattenedColumnsInTable: 0,
    flattenedOverDepth: 0,
  };
  if (!Array.isArray(doc.content)) {
    doc.content = [];
    return stats;
  }
  doc.content = normalizeBlockList(
    doc.content,
    true,
    false,
    false,
    false,
    0,
    ids,
    stats,
  );
  return stats;
}

function normalizeBlockList(
  blocks: NormalizableNode[],
  topLevel: boolean,
  inTable: boolean,
  inTabs: boolean,
  inColumns: boolean,
  depth: number,
  ids: BlockIdAllocatorLike,
  stats: NestingNormalizeStats,
): NormalizableNode[] {
  const out: NormalizableNode[] = [];
  for (const blk of blocks) {
    if (!blk || typeof blk !== "object") continue;
    const blkType = blk.type;
    if (blkType === "column") {
      const inner = Array.isArray(blk.content) ? blk.content : [];
      out.push(
        ...normalizeBlockList(
          inner,
          false,
          inTable,
          inTabs,
          inColumns,
          depth,
          ids,
          stats,
        ),
      );
      continue;
    }
    if (blkType === "section" && !topLevel) {
      const inner = Array.isArray(blk.content) ? blk.content : [];
      out.push(
        ...normalizeBlockList(
          inner,
          false,
          inTable,
          inTabs,
          inColumns,
          depth,
          ids,
          stats,
        ),
      );
      continue;
    }
    const isStructural = STRUCTURAL_CONTAINERS.has(blkType);
    const isNestedTable = blkType === "table" && inTable;
    const isNestedTabs = blkType === "tabs" && inTabs;
    const isNestedColumns = blkType === "columns" && inColumns;
    const isColumnsInTable = blkType === "columns" && inTable;
    const isOverDepth =
      isStructural && depth + 1 > MAX_STRUCTURAL_NESTING_DEPTH;

    if (
      isNestedTable ||
      isNestedTabs ||
      isNestedColumns ||
      isColumnsInTable ||
      isOverDepth
    ) {
      if (isNestedTable) stats.flattenedNestedTables += 1;
      else if (isNestedTabs) stats.flattenedNestedTabs += 1;
      else if (isNestedColumns) stats.flattenedNestedColumns += 1;
      else if (isColumnsInTable) stats.flattenedColumnsInTable += 1;
      else stats.flattenedOverDepth += 1;

      const flattened = flattenStructuralBlock(blk, ids);
      out.push(
        ...normalizeBlockList(
          flattened,
          false,
          inTable,
          inTabs,
          inColumns,
          depth,
          ids,
          stats,
        ),
      );
      continue;
    }

    const nextInTable = inTable || blkType === "table";
    const nextInTabs = inTabs || blkType === "tabs";
    const nextInColumns = inColumns || blkType === "columns";
    const nextDepth = isStructural ? depth + 1 : depth;

    switch (blkType) {
      case "section": {
        const inner = Array.isArray(blk.content) ? blk.content : [];
        const normalized = normalizeBlockList(
          inner,
          false,
          inTable,
          inTabs,
          inColumns,
          depth,
          ids,
          stats,
        );
        blk.content = ensureMinOneBlock(normalized, ids);
        break;
      }
      case "table": {
        if (Array.isArray(blk.content)) {
          for (const row of blk.content) {
            if (!row || !Array.isArray(row.content)) continue;
            for (const cell of row.content) {
              if (!cell || typeof cell !== "object") continue;
              const cellBlocks = Array.isArray(cell.content)
                ? cell.content
                : [];
              const normalized = normalizeBlockList(
                cellBlocks,
                false,
                true,
                nextInTabs,
                nextInColumns,
                nextDepth,
                ids,
                stats,
              );
              cell.content = ensureMinOneBlock(normalized, ids);
            }
          }
        }
        break;
      }
      case "tabs": {
        if (Array.isArray(blk.content)) {
          for (const tab of blk.content) {
            if (!tab || typeof tab !== "object") continue;
            const tabBlocks = Array.isArray(tab.content) ? tab.content : [];
            const normalized = normalizeBlockList(
              tabBlocks,
              false,
              nextInTable,
              true,
              nextInColumns,
              nextDepth,
              ids,
              stats,
            );
            tab.content = ensureMinOneBlock(normalized, ids);
          }
        }
        break;
      }
      case "columns": {
        const rawCols = Array.isArray(blk.content) ? blk.content : [];
        const validCols: NormalizableNode[] = [];
        for (const col of rawCols) {
          if (!col || col.type !== "column") continue;
          const colBlocks = Array.isArray(col.content) ? col.content : [];
          const normalized = normalizeBlockList(
            colBlocks,
            false,
            nextInTable,
            nextInTabs,
            true,
            nextDepth,
            ids,
            stats,
          );
          col.content = ensureMinOneBlock(normalized, ids);
          validCols.push(col);
        }
        if (validCols.length === 0) continue;
        if (validCols.length < 2) {
          out.push(...(validCols[0].content ?? []));
          continue;
        }
        if (validCols.length > 6) {
          const sixthContent = [...(validCols[5].content ?? [])];
          for (const extra of validCols.slice(6)) {
            sixthContent.push(...(extra.content ?? []));
          }
          validCols[5].content = ensureMinOneBlock(sixthContent, ids);
          validCols.length = 6;
        }
        blk.content = validCols;
        break;
      }
      case "steps": {
        if (Array.isArray(blk.content)) {
          for (const step of blk.content) {
            if (!step || typeof step !== "object") continue;
            const stepBlocks = Array.isArray(step.content) ? step.content : [];
            const normalized = normalizeBlockList(
              stepBlocks,
              false,
              nextInTable,
              nextInTabs,
              nextInColumns,
              nextDepth,
              ids,
              stats,
            );
            step.content = ensureMinOneBlock(normalized, ids);
          }
        }
        break;
      }
      case "bulletList":
      case "orderedList":
      case "taskList": {
        if (Array.isArray(blk.content)) {
          for (const item of blk.content) {
            if (!item || typeof item !== "object") continue;
            const itemBlocks = Array.isArray(item.content) ? item.content : [];
            const normalized = normalizeBlockList(
              itemBlocks,
              false,
              nextInTable,
              nextInTabs,
              nextInColumns,
              depth,
              ids,
              stats,
            );
            item.content = ensureMinOneBlock(normalized, ids);
          }
        }
        break;
      }
      case "details":
      case "callout":
      case "blockquote": {
        const inner = Array.isArray(blk.content) ? blk.content : [];
        const normalized = normalizeBlockList(
          inner,
          false,
          nextInTable,
          nextInTabs,
          nextInColumns,
          nextDepth,
          ids,
          stats,
        );
        blk.content = ensureMinOneBlock(normalized, ids);
        break;
      }
      default:
        break;
    }

    out.push(blk);
  }
  return out;
}

function flattenStructuralBlock(
  blk: NormalizableNode,
  ids: BlockIdAllocatorLike,
): NormalizableNode[] {
  const collected: NormalizableNode[] = [];
  switch (blk.type) {
    case "table": {
      for (const row of blk.content ?? []) {
        if (!row || !Array.isArray(row.content)) continue;
        for (const cell of row.content) {
          if (!cell || !Array.isArray(cell.content)) continue;
          for (const cb of cell.content) {
            if (isEmptyParagraphBlock(cb)) continue;
            collected.push(cb);
          }
        }
      }
      break;
    }
    case "tabs": {
      for (const tab of blk.content ?? []) {
        if (!tab || typeof tab !== "object") continue;
        const label =
          typeof tab.attrs?.label === "string" ? tab.attrs.label.trim() : "";
        if (label && label !== "Tab") {
          collected.push(boldTextParagraph(label, ids));
        }
        collected.push(...(tab.content ?? []));
      }
      break;
    }
    case "steps": {
      for (const step of blk.content ?? []) {
        if (!step || typeof step !== "object") continue;
        collected.push(...(step.content ?? []));
      }
      break;
    }
    case "details": {
      const summary =
        typeof blk.attrs?.summary === "string" ? blk.attrs.summary.trim() : "";
      if (summary) {
        collected.push(boldTextParagraph(summary, ids));
      }
      collected.push(...(blk.content ?? []));
      break;
    }
    case "columns": {
      for (const col of blk.content ?? []) {
        if (!col || !Array.isArray(col.content)) continue;
        for (const cb of col.content) {
          if (isEmptyParagraphBlock(cb)) continue;
          collected.push(cb);
        }
      }
      break;
    }
    case "column":
      collected.push(...(blk.content ?? []));
      break;
    default:
      collected.push(...(blk.content ?? []));
      break;
  }
  return collected;
}

function boldTextParagraph(
  text: string,
  ids: BlockIdAllocatorLike,
): NormalizableNode {
  return {
    type: "paragraph",
    id: ids.nextBlockId(),
    content: [
      {
        type: "text",
        text,
        marks: [{ type: "bold" }],
      },
    ],
  };
}

function isEmptyParagraphBlock(blk: NormalizableNode): boolean {
  if (blk.type !== "paragraph") return false;
  return !Array.isArray(blk.content) || blk.content.length === 0;
}

function ensureMinOneBlock(
  blocks: NormalizableNode[],
  ids: BlockIdAllocatorLike,
): NormalizableNode[] {
  if (blocks.length > 0) return blocks;
  return [
    {
      type: "paragraph",
      id: ids.nextBlockId(),
      content: [],
    },
  ];
}

export function normalizeKDocArrays(value: unknown): void {
  if (!value || typeof value !== "object") return;
  if (Array.isArray(value)) {
    for (const item of value) normalizeKDocArrays(item);
    return;
  }
  const obj = value as Record<string, unknown>;
  for (const [key, child] of Object.entries(obj)) {
    if (child === null && (key === "content" || key === "marks")) {
      obj[key] = [];
    } else if (Array.isArray(child)) {
      for (const item of child) normalizeKDocArrays(item);
    } else if (typeof child === "object" && child !== null) {
      normalizeKDocArrays(child);
    }
  }
}
