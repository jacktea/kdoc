// Thin compatibility re-export from @jacktea/kdoc-diff/core (P2-T133).
// Preserves @jacktea/kdoc-editor/core callers until P2-T136 migrates admin-web.
export {
  collectKdocDiffAssetRefs,
  imageDiffCacheKey,
  renderBlockDiffHtml,
  renderSourceDiffHtml,
  renderSplitSideBlockHtml,
  safeDrawingSrc,
  safeImageSrc,
  type KdocDiffAssetRefs,
  type KdocDiffRenderOptions,
  type KdocDiffRenderSide,
  type KdocDiffResolvedAssets,
  type KdocDiffResolvedAttachment,
  type KdocDiffResolvedDocument,
  type KdocDiffResolvedDrawing,
  type KdocDiffResolvedImage,
  type KdocDiffResolvedSnippet,
} from "@jacktea/kdoc-diff/core";
