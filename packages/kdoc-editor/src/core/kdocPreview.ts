// Shared read-only KDoc preview preparation for admin surfaces that have live
// services but no publication manifest (editor snippet expansion, document
// references, revision full text). It resolves every reference the shared
// renderer needs, then renders the same canonical HTML as the site preview and
// the published reader.
//
// Image/attachment bytes go through the authorized service and the shared
// asset preview store (Blob URLs); nothing here writes the document.

import {
  KDOC_ZH_LABELS,
  MAX_INCLUDE_DEPTH,
  collectBlockRefs,
  kdocUiLabels,
  renderKdocHtml,
  resolveImageSrcPolicy,
  type KDocNode,
  type KdocApiRefResolution,
  type KdocImageSourceMode,
  type KdocImageSrcPolicy,
  type KdocIncludeResolution,
  type KdocRenderContext,
  type KdocResourceAdapter,
} from "@jacktea/kdoc-renderer";
import { assetPreviews } from "./assetPreviewStore.ts";
import {
  createAttachmentDisplayContext,
  resolveAttachmentMeta,
} from "./attachmentDisplay.ts";
import {
  advanceIncludeRecursionGuard,
  checkIncludeGuardViolation,
  createIncludeRecursionGuard,
  readDocumentIncludeTarget,
  type IncludeRecursionGuard,
} from "./documentIncludeState.ts";
import {
  createImageDisplayRecord,
  resolveImageNodeDisplay,
  type ImageDisplayContext,
} from "./imageDisplay.ts";
import type { KdocPreviewHost } from "./services.ts";

export type { KdocPreviewHost, KdocPreviewHostRef } from "./services.ts";

const MAX_SNIPPET_DEPTH = 32;

function collectDocumentIncludeNodes(nodes: readonly KDocNode[]): KDocNode[] {
  const result: KDocNode[] = [];
  const walk = (list: readonly KDocNode[]) => {
    for (const node of list) {
      if (node.type === "documentInclude") {
        result.push(node);
        continue;
      }
      if (Array.isArray(node.content) && node.content.length > 0) {
        walk(node.content);
      }
    }
  };
  walk(nodes);
  return result;
}

function collectApiRefNodes(nodes: readonly KDocNode[]): KDocNode[] {
  const result: KDocNode[] = [];
  const walk = (list: readonly KDocNode[]) => {
    for (const node of list) {
      if (node.type === "apiRef") {
        result.push(node);
        continue;
      }
      if (Array.isArray(node.content) && node.content.length > 0) {
        walk(node.content);
      }
    }
  };
  walk(nodes);
  return result;
}

export interface ResolvePreviewRenderContextOptions extends KdocImageSrcPolicy {
  resourceAdapter?: KdocResourceAdapter | null;
  imageSourceMode?: KdocImageSourceMode;
  signal?: AbortSignal;
  includeGuard?: IncludeRecursionGuard;
  resolveIncludes?: boolean;
}

export interface ResolvedPreviewRenderContext {
  context: KdocRenderContext;
  release(): void;
}

export interface PreparedKdocPreview {
  html: string;
  /** Release every Blob URL acquired while preparing the preview. */
  release(): void;
}

const attrString = (attrs: Record<string, unknown> | undefined, key: string) =>
  typeof attrs?.[key] === "string" ? (attrs[key] as string) : "";

const attrNumber = (attrs: Record<string, unknown> | undefined, key: string) =>
  typeof attrs?.[key] === "number" && Number.isInteger(attrs[key])
    ? (attrs[key] as number)
    : null;

/** Resolve every reference reachable from these nodes into one context. */
async function buildContext(
  nodes: KDocNode[],
  host: KdocPreviewHost,
  depth: number,
  acquired: string[],
  cleanups: Array<() => void>,
  options: ResolvePreviewRenderContextOptions,
  includeGuard: IncludeRecursionGuard = createIncludeRecursionGuard(),
): Promise<KdocRenderContext> {
  const refs = collectBlockRefs(nodes);
  const apiRefNodes = collectApiRefNodes(nodes);
  const includeNodes =
    options.resolveIncludes === false ? [] : collectDocumentIncludeNodes(nodes);
  const images = new Map<string, { src: string; alt: string }>();
  const drawings = new Map<string, { src: string; title?: string }>();
  const attachments = new Map<
    string,
    { href: string; name?: string; mediaType?: string; byteSize?: number }
  >();
  const snippets = new Map<
    string,
    { content: KDocNode[]; context: KdocRenderContext }
  >();
  const documents = new Map<string, { href: string; title: string }>();
  const apiRefs = new Map<string, KdocApiRefResolution>();
  const includes = new Map<string, KdocIncludeResolution>();

  const effectiveAdapter =
    options.resourceAdapter !== undefined
      ? options.resourceAdapter
      : (host.resourceAdapter ?? null);
  const effectiveImageSourceMode: KdocImageSourceMode =
    options.imageSourceMode ??
    host.imageSourceMode ??
    effectiveAdapter?.imageSourceMode ??
    "asset-only";
  const imageSrcPolicy = resolveImageSrcPolicy(options, host, effectiveAdapter);

  const imageContext: ImageDisplayContext = {
    assetService: effectiveAdapter ? null : host.assetService,
    resourceAdapter: effectiveAdapter,
    imageSourceMode: effectiveImageSourceMode,
    ...imageSrcPolicy,
    record: createImageDisplayRecord(),
  };
  const attachmentContext = createAttachmentDisplayContext(
    host.assetService,
    effectiveAdapter,
  );

  await Promise.all([
    ...refs.images.map(async (node) => {
      const blockId = node.id ?? "";
      const assetId = attrString(node.attrs, "assetId");
      const src = attrString(node.attrs, "src");
      if (!blockId || (!assetId && !src)) return;
      let state = await resolveImageNodeDisplay(
        imageContext,
        {
          ...(assetId ? { assetId } : {}),
          ...(src ? { src } : {}),
          ...(typeof node.attrs?.altText === "string"
            ? { altText: node.attrs.altText }
            : {}),
        },
        blockId,
      );
      if (
        state.kind !== "image" &&
        effectiveAdapter &&
        host.assetService &&
        assetId
      ) {
        state = await resolveImageNodeDisplay(
          {
            ...imageContext,
            assetService: host.assetService,
            resourceAdapter: null,
          },
          {
            assetId,
            ...(typeof node.attrs?.altText === "string"
              ? { altText: node.attrs.altText }
              : {}),
          },
          blockId,
        );
      }
      if (state.kind === "image") {
        if (state.source === "asset-service" && assetId) {
          acquired.push(`${assetId}:${state.version}`);
        } else if (state.release) {
          cleanups.push(state.release);
        }
        images.set(blockId, { src: state.url, alt: state.alt });
      }
    }),
    ...refs.drawings.map(async (node) => {
      const blockId = node.id ?? "";
      const drawingId = attrString(node.attrs, "drawingId");
      const version = attrNumber(node.attrs, "version");
      if (!blockId || !drawingId || version === null) return;
      try {
        if (effectiveAdapter?.resolveDrawing) {
          const preview = await effectiveAdapter.resolveDrawing(
            drawingId,
            version,
            options.signal,
          );
          if (preview?.src) {
            if (preview.release) cleanups.push(preview.release);
            drawings.set(blockId, {
              src: preview.src,
              ...(preview.title ? { title: preview.title } : {}),
            });
          }
          return;
        }
        if (!host.drawings) return;
        if (host.drawings.getDrawingPreview) {
          const preview = await host.drawings.getDrawingPreview(
            drawingId,
            version,
            options.signal,
          );
          if (preview?.src) {
            if (preview.release) cleanups.push(preview.release);
            drawings.set(blockId, {
              src: preview.src,
              ...(preview.title ? { title: preview.title } : {}),
            });
          }
          return;
        }
        const url = host.drawings.getRevisionSvgUrl(drawingId, version);
        if (url) {
          drawings.set(blockId, { src: url });
        }
      } catch {
        // Missing or inaccessible drawing renders the neutral placeholder.
      }
    }),
    ...refs.attachments.map(async (node) => {
      const blockId = node.id ?? "";
      const assetId = attrString(node.attrs, "assetId");
      if (!blockId || !assetId) return;
      if (effectiveAdapter?.resolveAttachment) {
        try {
          const resolved = await effectiveAdapter.resolveAttachment(
            { assetId },
            options.signal,
          );
          if (resolved?.href) {
            if (resolved.release) cleanups.push(resolved.release);
            attachments.set(blockId, {
              href: resolved.href,
              name: resolved.name,
              mediaType: resolved.mediaType,
              ...(resolved.byteSize !== undefined
                ? { byteSize: resolved.byteSize }
                : {}),
            });
            return;
          }
        } catch {
          // Fall back to assetService when available.
        }
      }
      if (!host.assetService) return;
      const state = await resolveAttachmentMeta(attachmentContext, assetId);
      if (state.kind !== "ready") return;
      const key = `${assetId}:${state.meta.version}`;
      try {
        await assetPreviews.load(key, () =>
          host.assetService.getAssetVersionContent(assetId, state.meta.version),
        );
        const entry = assetPreviews.acquire(key);
        if (!entry) return;
        acquired.push(key);
        attachments.set(blockId, {
          href: entry.url,
          name: state.meta.name,
          mediaType: state.meta.mediaType,
          ...(state.meta.byteSize !== undefined
            ? { byteSize: state.meta.byteSize }
            : {}),
        });
      } catch {
        // Unreachable bytes render the shared missing card.
      }
    }),
    ...refs.snippets.map(async (node) => {
      const blockId = node.id ?? "";
      const snippetId = attrString(node.attrs, "snippetId");
      const revision = attrNumber(node.attrs, "revision");
      if (!blockId || !snippetId || revision === null) return;
      if (depth >= MAX_SNIPPET_DEPTH) return;
      const snippet = effectiveAdapter?.resolveSnippet
        ? await effectiveAdapter.resolveSnippet(
            snippetId,
            host.locale,
            revision,
          )
        : await host.snippets.getSnippetRevision(
            snippetId,
            host.locale,
            revision,
          );
      if (!snippet) return;
      const content = snippet.body.content as KDocNode[];
      const context = await buildContext(
        content,
        host,
        depth + 1,
        acquired,
        cleanups,
        options,
        includeGuard,
      );
      snippets.set(blockId, { content, context });
    }),
    ...refs.documents.map(async (node) => {
      const blockId = node.id ?? "";
      const documentId = attrString(node.attrs, "documentId");
      if (!blockId || !documentId) return;
      try {
        const resolved = effectiveAdapter?.resolveDocumentTitle
          ? await effectiveAdapter.resolveDocumentTitle(documentId, host.locale)
          : await host.documentTitles.getDocumentTitle(documentId, host.locale);
        // The editor has no site route; the card is a stable visual reference.
        if (resolved)
          documents.set(blockId, { href: "#", title: resolved.title });
      } catch {
        // Unauthorized/missing targets render the shared missing card.
      }
    }),
    ...apiRefNodes.map(async (node) => {
      const blockId = node.id ?? "";
      const apiDefinitionId = attrString(node.attrs, "apiDefinitionId");
      const operationId = attrString(node.attrs, "operationId");
      if (!blockId || !apiDefinitionId || !operationId) return;
      try {
        const resolved = effectiveAdapter?.resolveApiRef
          ? await effectiveAdapter.resolveApiRef(apiDefinitionId, operationId)
          : host.apiRefs
            ? await host.apiRefs.resolve(apiDefinitionId, operationId)
            : null;
        if (resolved) {
          apiRefs.set(blockId, resolved);
        }
      } catch {
        // Unavailable API refs keep the standard fallback card.
      }
    }),
    ...includeNodes.map(async (node) => {
      const blockId = node.id ?? "";
      if (!blockId) return;
      const target = readDocumentIncludeTarget(
        (node.attrs ?? {}) as Record<string, unknown>,
      );
      if (!target) {
        includes.set(blockId, { content: [], unavailableReason: "missing" });
        return;
      }
      const blocked = checkIncludeGuardViolation(
        target,
        includeGuard,
        MAX_INCLUDE_DEPTH,
      );
      if (blocked) {
        includes.set(blockId, { content: [], unavailableReason: blocked });
        return;
      }
      if (!host.documentIncludes) {
        includes.set(blockId, { content: [], unavailableReason: "missing" });
        return;
      }
      try {
        const resolved = await host.documentIncludes.resolveInclude({
          documentId: target.documentId,
          ...(target.blockId ? { blockId: target.blockId } : {}),
          ...(target.revision !== undefined
            ? { revision: target.revision }
            : {}),
          locale: host.locale,
          ...(options.signal ? { signal: options.signal } : {}),
        });
        if (!resolved || resolved.unavailableReason) {
          includes.set(blockId, {
            content: [],
            unavailableReason: resolved?.unavailableReason ?? "missing",
          });
          return;
        }
        const childGuard = advanceIncludeRecursionGuard(includeGuard, target);
        const childContext = await buildContext(
          resolved.content,
          host,
          depth + 1,
          acquired,
          cleanups,
          options,
          childGuard,
        );
        includes.set(blockId, {
          title: resolved.title,
          content: resolved.content,
          ...(resolved.resolvedRevision !== undefined
            ? { resolvedRevision: resolved.resolvedRevision }
            : {}),
          isLive: resolved.isLive,
          context: childContext,
        });
      } catch {
        includes.set(blockId, { content: [], unavailableReason: "error" });
      }
    }),
  ]);

  return {
    resolveImage: (blockId) => images.get(blockId) ?? null,
    resolveDrawing: (blockId) => drawings.get(blockId) ?? null,
    resolveAttachment: (blockId) => attachments.get(blockId) ?? null,
    resolveSnippet: (blockId) => snippets.get(blockId) ?? null,
    resolveDocument: (blockId) => documents.get(blockId) ?? null,
    resolveApiRef: (blockId) => apiRefs.get(blockId) ?? null,
    resolveInclude: (blockId) => includes.get(blockId) ?? null,
  };
}

/** Resolve host resource context for a KDoc node list and return an idempotent release handle. */
export async function resolvePreviewRenderContext(
  nodes: KDocNode[],
  host: KdocPreviewHost,
  options: ResolvePreviewRenderContextOptions = {},
): Promise<ResolvedPreviewRenderContext> {
  const acquired: string[] = [];
  const cleanups: Array<() => void> = [];
  const context = await buildContext(
    nodes,
    host,
    0,
    acquired,
    cleanups,
    options,
    options.includeGuard,
  );
  let released = false;
  return {
    context,
    release() {
      if (released) return;
      released = true;
      for (const key of acquired) assetPreviews.release(key);
      for (const fn of cleanups) {
        try {
          fn();
        } catch {
          // ignore
        }
      }
    },
  };
}

export async function prepareKdocPreview(
  nodes: KDocNode[],
  host: KdocPreviewHost,
): Promise<PreparedKdocPreview> {
  const prepared = await resolvePreviewRenderContext(nodes, host);
  const labels = host.locale ? kdocUiLabels(host.locale) : KDOC_ZH_LABELS;
  const html = renderKdocHtml(nodes, {
    context: prepared.context,
    labels,
    imageSourceMode:
      host.imageSourceMode ?? host.resourceAdapter?.imageSourceMode,
    ...resolveImageSrcPolicy(host, host.resourceAdapter),
  });
  return {
    html,
    release: prepared.release,
  };
}
