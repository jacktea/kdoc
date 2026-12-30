import type { ImportWarning } from "@jacktea/kdoc-markdown";
import type {
  KDocDocument,
  KdocHtmlImportWarning,
  KdocHtmlImportWarningCode,
  KdocImageSourceMode,
  KdocImageSrcPolicy,
  KdocResourceAdapter,
} from "@jacktea/kdoc-renderer";
import type { TiptapDocument } from "@jacktea/kdoc-tiptap";

export type KdocMarkdownImportWarningCode = ImportWarning["code"];

export type KdocDiffImportWarningCode =
  KdocHtmlImportWarningCode | KdocMarkdownImportWarningCode;

export interface KdocDiffImportWarning {
  code: KdocDiffImportWarningCode;
  tag?: string;
  detail?: string;
  count: number;
}

export type { KdocHtmlImportWarning };

/**
 * 与 Tiptap JSONContent 结构兼容的只读/对比节点类型，
 * 避免 `@jacktea/kdoc-diff` 引入编辑器运行时或外部类型依赖。
 */
export interface JSONContent {
  type?: string;
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  attrs?: Record<string, any> | undefined;
  content?: JSONContent[];
  marks?: {
    type: string;
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    attrs?: Record<string, any>;
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    [key: string]: any;
  }[];
  text?: string;
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  [key: string]: any;
}

export type KdocDiffViewMode = "unified" | "split" | "source";

export type KdocDiffInteractionMode = "review" | "merge";

export type KdocDiffMergeChoice = "left" | "right";

export type KdocDiffMergeDecisions = Readonly<
  Record<string, KdocDiffMergeChoice>
>;

export type KdocThreeWayBlockStatus =
  "unchanged" | "added" | "removed" | "modified" | "converged" | "conflict";

export type KdocThreeWayOrigin = "none" | "current" | "incoming" | "both";

export type KdocThreeWayMergeChoice = "current" | "incoming" | "base";

export type KdocThreeWayMergeDecisions = Readonly<
  Record<string, KdocThreeWayMergeChoice>
>;

export type KdocThreeWayUnresolvedPolicy =
  "throw" | "current" | "incoming" | "base";

export interface KdocThreeWayReadonlyViolation {
  code: "readonly_block_locked";
  blockId: string;
  message: string;
}

export type KdocDiffTheme = "light" | "dark" | "auto";

export type KdocDiffSideInput =
  | {
      label: string;
      format: "kdoc";
      content: KDocDocument | Record<string, unknown>;
    }
  | {
      label: string;
      format: "tiptap";
      content: TiptapDocument | readonly JSONContent[];
    }
  | { label: string; format: "html"; content: string }
  | { label: string; format: "markdown"; content: string }
  | { label: string; blocks: readonly JSONContent[] };

export interface NormalizeDiffInputOptions extends KdocImageSrcPolicy {
  side?: "left" | "right" | "base";
  resourceAdapter?: KdocResourceAdapter | null;
  imageSourceMode?: KdocImageSourceMode;
  allowHttpImages?: boolean;
  allowRelativeImages?: boolean;
  allowSvgImages?: boolean;
  maxInlineImageBytes?: number;
  onImportWarnings?: (
    side: "left" | "right",
    warnings: readonly KdocDiffImportWarning[],
  ) => void;
}

export interface NormalizedDiffSide {
  label: string;
  blocks: JSONContent[];
  warnings: KdocDiffImportWarning[];
  format: "kdoc" | "tiptap" | "html" | "markdown" | "blocks";
}
