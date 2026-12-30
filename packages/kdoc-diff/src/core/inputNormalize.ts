import {
  markdownToKdoc,
  type ImportImageRef,
  type ImportWarning,
  type KDocNodeLike,
} from "@jacktea/kdoc-markdown";
import {
  htmlToKdoc,
  type KdocImageSourceMode,
  type KDocNode,
} from "@jacktea/kdoc-renderer";
import { kdocToTiptap } from "@jacktea/kdoc-tiptap";
import type {
  JSONContent,
  KdocDiffImportWarning,
  KdocDiffSideInput,
  NormalizedDiffSide,
  NormalizeDiffInputOptions,
} from "./types.ts";

/**
 * 将 KDoc 节点树（含允许外部图片 `src` 的 EmbedKdocDocument）无损转换为 Diff 所需 Tiptap `JSONContent[]`。
 */
export function kdocNodesToDiffBlocks(
  nodes: readonly KDocNode[],
): JSONContent[] {
  return nodes.map((node) => {
    const { id, attrs, content, ...rest } = node;
    const out: JSONContent = {
      ...rest,
      type: node.type === "divider" ? "horizontalRule" : node.type,
    };
    if (id !== undefined || attrs !== undefined) {
      out.attrs = {
        ...(attrs ?? {}),
        ...(id !== undefined ? { id } : {}),
      };
    }
    if (Array.isArray(content)) {
      out.content = kdocNodesToDiffBlocks(content);
    }
    return out;
  });
}

function isKdocDocumentLike(
  value: unknown,
): value is { content: readonly KDocNode[] } {
  return (
    typeof value === "object" &&
    value !== null &&
    Array.isArray((value as { content?: unknown }).content)
  );
}

function mapMarkdownWarnings(
  warnings: readonly ImportWarning[],
): KdocDiffImportWarning[] {
  const grouped = new Map<string, KdocDiffImportWarning>();
  for (const w of warnings) {
    const code = w.code;
    const detail = w.path ? `${w.path}: ${w.message}` : w.message;
    const key = `${code}\0${detail}`;
    const existing = grouped.get(key);
    if (existing) {
      existing.count += 1;
    } else {
      grouped.set(key, { code, detail, count: 1 });
    }
  }
  return Array.from(grouped.values());
}

function applyMarkdownImagePolicy(
  nodes: readonly KDocNodeLike[],
  imageByPlaceholder: ReadonlyMap<string, ImportImageRef>,
  imageSourceMode: KdocImageSourceMode,
  warnings: KdocDiffImportWarning[],
): KDocNodeLike[] {
  const out: KDocNodeLike[] = [];
  for (const node of nodes) {
    if (node.type === "image") {
      const assetId =
        typeof node.attrs?.assetId === "string" ? node.attrs.assetId : "";
      const ref = imageByPlaceholder.get(assetId);
      if (ref && ref.kind === "external") {
        if (imageSourceMode === "external-allowed") {
          const nextAttrs: Record<string, unknown> = {
            ...(node.attrs ?? {}),
            src: ref.sourceRef,
          };
          delete nextAttrs.assetId;
          out.push({ ...node, attrs: nextAttrs });
        } else {
          const existing = warnings.find(
            (w) => w.code === "image_dropped_asset_only",
          );
          if (existing) {
            existing.count += 1;
          } else {
            warnings.push({
              code: "image_dropped_asset_only",
              tag: "img",
              detail: ref.sourceRef,
              count: 1,
            });
          }
        }
        continue;
      }
      out.push(node);
      continue;
    }
    if (Array.isArray(node.content)) {
      out.push({
        ...node,
        content: applyMarkdownImagePolicy(
          node.content,
          imageByPlaceholder,
          imageSourceMode,
          warnings,
        ),
      });
    } else {
      out.push(node);
    }
  }
  return out;
}

/**
 * 将任意受支持格式的对比侧输入（`kdoc` / `tiptap` / `html` / `markdown` / 向后兼容 `{ label, blocks }`）
 * 统一归一化为结构化 Diff 引擎消费的 `{ label, blocks, warnings, format }`。
 */
export function normalizeDiffInput(
  side: KdocDiffSideInput | null | undefined,
  options: NormalizeDiffInputOptions = {},
): NormalizedDiffSide {
  if (!side || typeof side !== "object") {
    return { label: "", blocks: [], warnings: [], format: "blocks" };
  }

  const label = typeof side.label === "string" ? side.label : "";

  if (!("format" in side)) {
    const legacy = side as { blocks?: readonly JSONContent[] };
    return {
      label,
      blocks: Array.isArray(legacy.blocks) ? [...legacy.blocks] : [],
      warnings: [],
      format: "blocks",
    };
  }

  if (side.format === "tiptap") {
    const raw = side.content;
    if (Array.isArray(raw)) {
      return {
        label,
        blocks: [...(raw as readonly JSONContent[])],
        warnings: [],
        format: "tiptap",
      };
    }
    const doc = raw as { content?: readonly JSONContent[] } | null | undefined;
    const blocks =
      doc && typeof doc === "object" && Array.isArray(doc.content)
        ? [...doc.content]
        : [];
    return { label, blocks, warnings: [], format: "tiptap" };
  }

  if (side.format === "kdoc") {
    const converted = kdocToTiptap(side.content);
    if (converted.ok) {
      return {
        label,
        blocks: (converted.value.content ?? []) as JSONContent[],
        warnings: [],
        format: "kdoc",
      };
    }
    const imageSourceMode: KdocImageSourceMode =
      options.imageSourceMode ??
      options.resourceAdapter?.imageSourceMode ??
      "external-allowed";
    if (
      imageSourceMode === "external-allowed" &&
      isKdocDocumentLike(side.content)
    ) {
      return {
        label,
        blocks: kdocNodesToDiffBlocks(side.content.content),
        warnings: [],
        format: "kdoc",
      };
    }
    return { label, blocks: [], warnings: [], format: "kdoc" };
  }

  if (side.format === "html") {
    const imageSourceMode: KdocImageSourceMode =
      options.imageSourceMode ??
      options.resourceAdapter?.imageSourceMode ??
      "external-allowed";
    const result = htmlToKdoc(
      typeof side.content === "string" ? side.content : "",
      {
        imageSourceMode,
        resourceAdapter: options.resourceAdapter,
        allowHttpImages: options.allowHttpImages,
        allowRelativeImages: options.allowRelativeImages,
        allowSvgImages: options.allowSvgImages,
        maxInlineImageBytes: options.maxInlineImageBytes,
        allowLoopbackHttp: options.allowLoopbackHttp,
        allowedImageSchemes: options.allowedImageSchemes,
      },
    );
    const warnings: KdocDiffImportWarning[] = result.warnings;
    if (
      warnings.length > 0 &&
      options.onImportWarnings &&
      options.side !== "base"
    ) {
      options.onImportWarnings(options.side ?? "left", warnings);
    }
    return {
      label,
      blocks: kdocNodesToDiffBlocks(result.document.content),
      warnings,
      format: "html",
    };
  }

  if (side.format === "markdown") {
    const imageSourceMode: KdocImageSourceMode =
      options.imageSourceMode ??
      options.resourceAdapter?.imageSourceMode ??
      "external-allowed";
    const result = markdownToKdoc(
      typeof side.content === "string" ? side.content : "",
    );
    const warnings = mapMarkdownWarnings(result.warnings);
    const imageByPlaceholder = new Map(
      result.images.map((ref) => [ref.placeholderAssetId, ref] as const),
    );
    const policyNodes = applyMarkdownImagePolicy(
      result.document.content,
      imageByPlaceholder,
      imageSourceMode,
      warnings,
    );
    if (
      warnings.length > 0 &&
      options.onImportWarnings &&
      options.side !== "base"
    ) {
      options.onImportWarnings(options.side ?? "left", warnings);
    }
    return {
      label,
      blocks: kdocNodesToDiffBlocks(
        policyNodes as unknown as readonly KDocNode[],
      ),
      warnings,
      format: "markdown",
    };
  }

  return { label, blocks: [], warnings: [], format: "blocks" };
}
