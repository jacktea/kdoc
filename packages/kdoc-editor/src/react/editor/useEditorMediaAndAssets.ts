import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type MutableRefObject,
} from "react";
import type { Editor, JSONContent } from "@tiptap/core";
import { NodeSelection } from "@tiptap/pm/state";
import {
  createExternalUrlResourceAdapter,
  resolveImageSrcPolicy,
  type KdocImageSourceMode,
  type KdocImageSrcPolicy,
  type KdocResourceAdapter,
} from "@jacktea/kdoc-renderer";
import {
  createAttachmentDisplayRef,
  createImageDisplayRef,
  describeUploadFailure,
  EXTERNAL_IMAGE_IMPORT_CONCURRENCY,
  extractDataUriImageFile,
  findNearestScrollParent,
  getImageImportSlotPos,
  imageImportPluginKey,
  insertKdocBlock,
  isSafeRenderImageSrc,
  newBlockId,
  resolveDefaultInsertWidth,
  resolveImageInsertPos,
  selectionDeepestBlockPos,
  validateUploadFile,
  type AttachmentDisplayRef,
  type BlockInsertPlacement,
  type ImageAssetSizeHint,
  type ImageDisplayRef,
  type KdocPreviewHostRef,
  type PastedExternalImage,
} from "../../core/index.ts";
import { shortId } from "../../core/shortId.ts";
import type { ImageCropTarget } from "../chrome/ImageCropModal.tsx";
import type { ImageLightboxTarget } from "../chrome/ImageLightbox.tsx";
import type { KdocEditorProps, UploadCard } from "./types.ts";

export interface UseEditorMediaAndAssetsOptions {
  resourceAdapter?: KdocResourceAdapter;
  imageSourceMode?: KdocImageSourceMode;
  allowLoopbackHttp?: boolean;
  allowedImageSchemes?: readonly string[];
  imageDisplayProp?: ImageDisplayRef;
  attachmentDisplayProp?: AttachmentDisplayRef;
  previewHost?: KdocPreviewHostRef;
  uploadImage?: KdocEditorProps["uploadImage"];
  importExternalImage?: KdocEditorProps["importExternalImage"];
  rootRef: MutableRefObject<HTMLDivElement | null>;
  effectivePreviewHostRef: KdocPreviewHostRef;
  setNotice: (msg: string) => void;
}

export function useEditorMediaAndAssets({
  resourceAdapter,
  imageSourceMode,
  allowLoopbackHttp,
  allowedImageSchemes,
  imageDisplayProp,
  attachmentDisplayProp,
  previewHost,
  uploadImage,
  importExternalImage,
  rootRef,
  effectivePreviewHostRef,
  setNotice,
}: UseEditorMediaAndAssetsOptions) {
  const effectiveImageSourceMode: KdocImageSourceMode =
    imageSourceMode ??
    (imageDisplayProp || previewHost ? "asset-only" : "external-allowed");

  const effectiveImageSrcPolicy = useMemo<KdocImageSrcPolicy>(
    () =>
      resolveImageSrcPolicy(
        { allowLoopbackHttp, allowedImageSchemes },
        resourceAdapter,
      ),
    [allowLoopbackHttp, allowedImageSchemes, resourceAdapter],
  );

  const defaultStandaloneAdapterRef = useRef<KdocResourceAdapter | null>(null);
  const defaultStandalonePolicyRef = useRef<string>("");
  const effectiveResourceAdapter = useMemo<
    KdocResourceAdapter | undefined
  >(() => {
    if (resourceAdapter) return resourceAdapter;
    if (!imageDisplayProp && !attachmentDisplayProp && !previewHost) {
      const policyKey = JSON.stringify({
        allowLoopbackHttp: effectiveImageSrcPolicy.allowLoopbackHttp ?? false,
        allowedImageSchemes: effectiveImageSrcPolicy.allowedImageSchemes ?? [],
      });
      if (
        !defaultStandaloneAdapterRef.current ||
        defaultStandalonePolicyRef.current !== policyKey
      ) {
        defaultStandalonePolicyRef.current = policyKey;
        const urlOnly = createExternalUrlResourceAdapter({
          allowHttp: true,
          allowRelative: true,
          allowDataUrl: true,
          ...effectiveImageSrcPolicy,
        });
        defaultStandaloneAdapterRef.current = {
          imageSourceMode: urlOnly.imageSourceMode,
          ...effectiveImageSrcPolicy,
          resolveImage: urlOnly.resolveImage,
          importExternalImage: urlOnly.importExternalImage,
        };
      }
      return defaultStandaloneAdapterRef.current;
    }
    return undefined;
  }, [
    attachmentDisplayProp,
    effectiveImageSrcPolicy,
    imageDisplayProp,
    previewHost,
    resourceAdapter,
  ]);

  const fallbackImageDisplayRef = useRef<ImageDisplayRef | null>(null);
  if (!fallbackImageDisplayRef.current) {
    fallbackImageDisplayRef.current = createImageDisplayRef(undefined, {
      resourceAdapter: effectiveResourceAdapter ?? null,
      imageSourceMode: effectiveImageSourceMode,
      ...effectiveImageSrcPolicy,
    });
  }
  const imageDisplay: ImageDisplayRef =
    imageDisplayProp ?? fallbackImageDisplayRef.current;
  imageDisplay.current.resourceAdapter =
    resourceAdapter ??
    imageDisplay.current.resourceAdapter ??
    effectiveResourceAdapter ??
    null;
  imageDisplay.current.imageSourceMode =
    imageSourceMode ??
    imageDisplay.current.imageSourceMode ??
    effectiveImageSourceMode;
  imageDisplay.current.allowLoopbackHttp =
    allowLoopbackHttp ??
    effectiveResourceAdapter?.allowLoopbackHttp ??
    (imageDisplayProp ? imageDisplay.current.allowLoopbackHttp : undefined);
  imageDisplay.current.allowedImageSchemes =
    allowedImageSchemes ??
    effectiveResourceAdapter?.allowedImageSchemes ??
    (imageDisplayProp ? imageDisplay.current.allowedImageSchemes : undefined);

  const fallbackAttachmentDisplayRef = useRef<AttachmentDisplayRef | null>(
    null,
  );
  if (!fallbackAttachmentDisplayRef.current) {
    fallbackAttachmentDisplayRef.current = createAttachmentDisplayRef(
      undefined,
      effectiveResourceAdapter ?? null,
    );
  }
  const attachmentDisplay: AttachmentDisplayRef =
    attachmentDisplayProp ?? fallbackAttachmentDisplayRef.current;
  attachmentDisplay.current.resourceAdapter =
    resourceAdapter ??
    attachmentDisplay.current.resourceAdapter ??
    effectiveResourceAdapter ??
    null;

  const effectiveUploadImage = useMemo(() => {
    if (uploadImage) return uploadImage;
    if (!effectiveResourceAdapter?.uploadImage) return undefined;
    const adapterUpload = effectiveResourceAdapter.uploadImage;
    return async (file: File) => {
      const res = await adapterUpload(file);
      return {
        assetId: res.assetId ?? "",
        assetVersion: 1,
        mediaType: res.mediaType,
        width: res.width,
        height: res.height,
        src: res.src,
      };
    };
  }, [effectiveResourceAdapter, uploadImage]);

  const effectiveImportExternalImage = useMemo(() => {
    if (importExternalImage) return importExternalImage;
    if (!effectiveResourceAdapter?.importExternalImage) return undefined;
    const adapterImport = effectiveResourceAdapter.importExternalImage;
    return async (input: { url: string; altText?: string }) => {
      const res = await adapterImport({
        url: input.url,
        ...(input.altText ? { altText: input.altText } : {}),
      });
      if (!res) {
        throw new Error("外部图片导入未返回资源信息");
      }
      return {
        assetId: res.assetId ?? "",
        assetVersion: 1,
        mediaType: res.mediaType,
        width: res.width,
        height: res.height,
        src: res.src,
      };
    };
  }, [effectiveResourceAdapter, importExternalImage]);

  const uploadRef = useRef(effectiveUploadImage);
  uploadRef.current = effectiveUploadImage;
  const importExternalImageRef = useRef(effectiveImportExternalImage);
  importExternalImageRef.current = effectiveImportExternalImage;
  const imageSourceModeRef = useRef(effectiveImageSourceMode);
  imageSourceModeRef.current = effectiveImageSourceMode;
  const resourceAdapterRef = useRef(effectiveResourceAdapter);
  resourceAdapterRef.current = effectiveResourceAdapter;
  const imageSrcPolicyRef = useRef<KdocImageSrcPolicy>(effectiveImageSrcPolicy);
  imageSrcPolicyRef.current = effectiveImageSrcPolicy;

  const [uploads, setUploads] = useState<UploadCard[]>([]);
  const uploadInputRef = useRef<HTMLInputElement>(null);
  const [lightbox, setLightbox] = useState<ImageLightboxTarget | null>(null);
  const [cropTarget, setCropTarget] = useState<ImageCropTarget | null>(null);
  const [externalImageDialogOpen, setExternalImageDialogOpen] = useState(false);
  const [externalImageError, setExternalImageError] = useState("");
  const cropTargetRef = useRef(cropTarget);
  cropTargetRef.current = cropTarget;

  const startImageUploadsRef = useRef<(files: File[]) => void>(() => {});
  const startExternalImageImportsRef = useRef<
    (items: PastedExternalImage[]) => void
  >(() => {});
  const previewDrawingRef = useRef<
    (target: {
      blockId: string;
      drawingId: string;
      version: number;
      title?: string;
      src?: string;
    }) => void
  >(() => {});

  useEffect(() => {
    imageDisplay.current.onPreview = (info) =>
      setLightbox(
        info.src && !info.assetId
          ? {
              assetId: "",
              altText: info.altText,
              blockId: info.blockId,
              directSrc: info.src,
              caliberLabel: "外部图片",
            }
          : info,
      );
    return () => {
      imageDisplay.current.onPreview = undefined;
    };
  }, [imageDisplay]);

  const bindEditorActions = (editor: Editor | null) => {
    const insertAnchorPos = (anchor?: number | null) =>
      anchor ?? (editor ? selectionDeepestBlockPos(editor) : 0);

    const insertBlockAt = (
      pos: number,
      content: JSONContent,
      placement: boolean | BlockInsertPlacement = false,
    ) => {
      if (!editor) return;
      insertKdocBlock(editor, content, pos, placement);
    };

    const editorContentWidth = (): number | null => {
      const dom = editor?.view?.dom;
      if (!dom) return null;
      const cs = window.getComputedStyle(dom);
      const padL = Number.parseFloat(cs.paddingLeft || "0") || 0;
      const padR = Number.parseFloat(cs.paddingRight || "0") || 0;
      const w = dom.clientWidth - padL - padR;
      return Number.isFinite(w) && w > 0 ? w : null;
    };

    const keepBlockInPlaceAfterReplace = (blockId: string) => {
      if (!editor) return () => {};
      const container = findNearestScrollParent(rootRef.current);
      const selector = `[data-block-id="${CSS.escape(blockId)}"]`;
      const beforeEl = editor.view.dom.querySelector<HTMLElement>(selector);
      const savedScrollTop = container?.scrollTop ?? window.scrollY;
      const savedScrollLeft = container?.scrollLeft ?? window.scrollX;
      let wasVisible = false;
      let beforeOffsetTop: number | null = null;
      if (beforeEl) {
        const rect = beforeEl.getBoundingClientRect();
        const viewTop = container ? container.getBoundingClientRect().top : 0;
        const viewBottom = container
          ? container.getBoundingClientRect().bottom
          : window.innerHeight;
        wasVisible = rect.bottom >= viewTop && rect.top <= viewBottom;
        beforeOffsetTop = rect.top - viewTop;
      }

      const restore = () => {
        if (editor.isDestroyed) return;
        const currentEl = editor.view.dom.querySelector<HTMLElement>(selector);
        if (container) {
          container.scrollTop = savedScrollTop;
          container.scrollLeft = savedScrollLeft;
          if (currentEl) {
            if (wasVisible && beforeOffsetTop !== null) {
              const delta =
                currentEl.getBoundingClientRect().top -
                container.getBoundingClientRect().top -
                beforeOffsetTop;
              if (Math.abs(delta) > 2) {
                container.scrollTop = Math.max(0, container.scrollTop + delta);
              }
            } else if (!wasVisible) {
              currentEl.scrollIntoView({ block: "center" });
            }
          }
        } else {
          window.scrollTo(savedScrollLeft, savedScrollTop);
          if (currentEl && !wasVisible) {
            currentEl.scrollIntoView({ block: "center" });
          }
        }
      };

      return () => {
        restore();
        requestAnimationFrame(() => {
          restore();
          requestAnimationFrame(restore);
        });
      };
    };

    const insertExternalImageAt = (
      src: string,
      altText: string | undefined,
      anchor?: number | null,
      sizeHint?: ImageAssetSizeHint,
      placement: boolean | BlockInsertPlacement = false,
    ) => {
      const safe = isSafeRenderImageSrc(src, {
        allowRelative: true,
        ...imageSrcPolicyRef.current,
      });
      if (!safe) return;
      const attrs: Record<string, unknown> = { id: newBlockId(), src: safe };
      if (altText !== undefined) attrs.altText = altText;
      const defaultWidth = resolveDefaultInsertWidth(
        editorContentWidth(),
        sizeHint,
      );
      if (defaultWidth !== undefined) attrs.width = defaultWidth;
      insertBlockAt(
        insertAnchorPos(anchor),
        { type: "image", attrs },
        placement,
      );
    };

    const insertImageAsset = (
      assetId: string,
      altText: string | undefined,
      assetVersion: number,
      anchor?: number | null,
      sizeHint?: ImageAssetSizeHint,
      placement: boolean | BlockInsertPlacement = false,
    ) => {
      const attrs: Record<string, unknown> = { id: newBlockId(), assetId };
      if (altText !== undefined) attrs.altText = altText;
      const defaultWidth = resolveDefaultInsertWidth(
        editorContentWidth(),
        sizeHint,
      );
      if (defaultWidth !== undefined) attrs.width = defaultWidth;
      imageDisplay.current.record.pin(
        attrs.id as string,
        assetId,
        assetVersion,
      );
      insertBlockAt(
        insertAnchorPos(anchor),
        { type: "image", attrs },
        placement,
      );
    };

    const runImageUploads = async (
      files: File[],
      anchor: number | null = null,
      placement: boolean | BlockInsertPlacement = false,
    ) => {
      const batch = files.map((file) => ({
        id: shortId(),
        name: file.name || "pasted-image",
        file,
      }));
      setUploads((prev) => [
        ...prev,
        ...batch.map(({ id, name }) => ({
          id,
          name,
          status: "uploading" as const,
        })),
      ]);
      for (const item of batch) {
        try {
          const validation = validateUploadFile(item.file);
          if (!validation.ok) {
            throw new Error(
              validation.reason === "too-large"
                ? "图片超过 8 MiB 上限"
                : validation.reason === "empty"
                  ? "空文件无法上传"
                  : "不是可显示的图片文件",
            );
          }
          if (!uploadRef.current) throw new Error("未配置图片上传");
          const uploaded = (await uploadRef.current(item.file)) as {
            assetId?: string;
            assetVersion?: number;
            src?: string;
            mediaType?: string;
            width?: number;
            height?: number;
          };
          const inferredMediaType =
            uploaded.mediaType ??
            (item.file.type === "image/svg+xml" ||
            item.file.name.toLowerCase().endsWith(".svg")
              ? "image/svg+xml"
              : undefined);
          const sizeHint = {
            mediaType: inferredMediaType,
            width: uploaded.width,
            height: uploaded.height,
          };
          if (uploaded.assetId) {
            insertImageAsset(
              uploaded.assetId,
              undefined,
              uploaded.assetVersion ?? 1,
              anchor,
              sizeHint,
              placement,
            );
          } else if (uploaded.src) {
            insertExternalImageAt(
              uploaded.src,
              undefined,
              anchor,
              sizeHint,
              placement,
            );
          } else {
            throw new Error("图片上传返回结果缺少 assetId 或 src");
          }
          setUploads((prev) => prev.filter((u) => u.id !== item.id));
        } catch (err) {
          setUploads((prev) =>
            prev.map((u) =>
              u.id === item.id
                ? {
                    ...u,
                    status: "failed" as const,
                    error: describeUploadFailure(err),
                  }
                : u,
            ),
          );
        }
      }
    };
    startImageUploadsRef.current = (files) => void runImageUploads(files);

    const runExternalImageImports = async (items: PastedExternalImage[]) => {
      if (items.length === 0) return;
      const canDirectExternal =
        imageSourceModeRef.current === "external-allowed";
      if (
        !uploadRef.current &&
        !importExternalImageRef.current &&
        !canDirectExternal
      )
        return;

      if (
        canDirectExternal &&
        !uploadRef.current &&
        !importExternalImageRef.current
      ) {
        if (!editor || editor.isDestroyed || !editor.isEditable) return;
        const imageType = editor.state.schema.nodes.image;
        if (!imageType) return;
        for (const item of items) {
          const safe = isSafeRenderImageSrc(item.src, {
            allowRelative: true,
            ...imageSrcPolicyRef.current,
          });
          const slotPos = getImageImportSlotPos(editor.state, item.slotId);
          const tr = editor.state.tr;
          if (safe) {
            const rawPos = slotPos ?? insertAnchorPos(null);
            const insertPos =
              resolveImageInsertPos(
                editor.state.doc,
                editor.state.schema,
                rawPos,
              ) ?? editor.state.doc.content.size;
            tr.insert(
              insertPos,
              imageType.create({
                id: newBlockId(),
                src: safe,
                ...(item.alt ? { altText: item.alt } : {}),
              }),
            );
          }
          tr.setMeta(imageImportPluginKey, {
            type: "remove",
            slotId: item.slotId,
          });
          editor.view.dispatch(tr);
        }
        return;
      }

      const batch = items.map((item) => ({ id: shortId(), item }));
      setUploads((prev) => [
        ...prev,
        ...batch.map(({ id, item }) => ({
          id,
          name: item.label || "外部图片",
          status: "uploading" as const,
        })),
      ]);

      type UploadedImage = {
        assetId?: string;
        assetVersion?: number;
        src?: string;
        mediaType?: string;
        width?: number;
        height?: number;
      };
      const inFlight = new Map<string, Promise<UploadedImage>>();

      const fetchAndUploadOne = (
        item: PastedExternalImage,
      ): Promise<UploadedImage> => {
        const existing = inFlight.get(item.src);
        if (existing) return existing;
        const promise = (async (): Promise<UploadedImage> => {
          if (item.src.startsWith("data:")) {
            const file = extractDataUriImageFile(item.src, item.label);
            if (!file) throw new Error("粘贴图片格式不受支持或超过 8 MiB 上限");
            const validation = validateUploadFile(file);
            if (!validation.ok) {
              throw new Error(
                validation.reason === "too-large"
                  ? "图片超过 8 MiB 上限"
                  : validation.reason === "empty"
                    ? "空文件无法上传"
                    : "不是可显示的图片文件",
              );
            }
            if (!uploadRef.current) throw new Error("未配置图片上传");
            return await uploadRef.current(file);
          }
          if (item.src.startsWith("blob:")) {
            const res = await fetch(item.src);
            if (!res.ok) throw new Error("读取粘贴图片失败");
            const blob = await res.blob();
            const file = new File([blob], item.label || "pasted-image", {
              type: blob.type || "image/png",
            });
            const validation = validateUploadFile(file);
            if (!validation.ok) {
              throw new Error(
                validation.reason === "too-large"
                  ? "图片超过 8 MiB 上限"
                  : validation.reason === "empty"
                    ? "空文件无法上传"
                    : "不是可显示的图片文件",
              );
            }
            if (!uploadRef.current) throw new Error("未配置图片上传");
            return await uploadRef.current(file);
          }
          if (importExternalImageRef.current) {
            return await importExternalImageRef.current({
              url: item.src,
              ...(item.alt ? { altText: item.alt } : {}),
            });
          }
          const res = await fetch(item.src);
          if (!res.ok) throw new Error("外部图片下载失败");
          const blob = await res.blob();
          const file = new File([blob], item.label || "pasted-image", {
            type: blob.type || "image/png",
          });
          const validation = validateUploadFile(file);
          if (!validation.ok) throw new Error("不是可显示的图片文件");
          if (!uploadRef.current) throw new Error("未配置图片上传");
          return await uploadRef.current(file);
        })();
        inFlight.set(item.src, promise);
        return promise;
      };

      const queue = [...batch];
      const workers = Array.from(
        { length: Math.min(EXTERNAL_IMAGE_IMPORT_CONCURRENCY, queue.length) },
        async () => {
          while (queue.length > 0) {
            const entry = queue.shift();
            if (!entry) break;
            const { id, item } = entry;
            try {
              const uploaded = await fetchAndUploadOne(item);
              if (!editor || editor.isDestroyed || !editor.isEditable) {
                if (editor && !editor.isDestroyed) {
                  editor.view.dispatch(
                    editor.view.state.tr.setMeta(imageImportPluginKey, {
                      type: "remove",
                      slotId: item.slotId,
                    }),
                  );
                }
                setUploads((prev) => prev.filter((u) => u.id !== id));
                continue;
              }
              const imageType = editor.state.schema.nodes.image;
              if (!imageType) throw new Error("当前文档不支持插入图片");

              const slotPos = getImageImportSlotPos(editor.state, item.slotId);
              const rawPos = slotPos ?? insertAnchorPos(null);
              const insertPos =
                resolveImageInsertPos(
                  editor.state.doc,
                  editor.state.schema,
                  rawPos,
                ) ?? editor.state.doc.content.size;

              const attrs: Record<string, unknown> = {
                id: newBlockId(),
                ...(uploaded.assetId
                  ? { assetId: uploaded.assetId }
                  : { src: uploaded.src }),
              };
              if (!uploaded.assetId && !uploaded.src) {
                throw new Error("外部图片导入结果缺少 assetId 或 src");
              }
              if (item.alt) attrs.altText = item.alt;
              const defaultWidth = resolveDefaultInsertWidth(
                editorContentWidth(),
                {
                  mediaType: uploaded.mediaType,
                  width: uploaded.width,
                  height: uploaded.height,
                },
              );
              if (defaultWidth !== undefined) attrs.width = defaultWidth;

              if (uploaded.assetId) {
                imageDisplay.current.record.pin(
                  attrs.id as string,
                  uploaded.assetId,
                  uploaded.assetVersion ?? 1,
                );
              }
              const tr = editor.state.tr.insert(
                insertPos,
                imageType.create(attrs),
              );
              tr.setMeta(imageImportPluginKey, {
                type: "remove",
                slotId: item.slotId,
              });
              editor.view.dispatch(tr);
              setUploads((prev) => prev.filter((u) => u.id !== id));
            } catch (err) {
              if (editor && !editor.isDestroyed) {
                editor.view.dispatch(
                  editor.view.state.tr.setMeta(imageImportPluginKey, {
                    type: "remove",
                    slotId: item.slotId,
                  }),
                );
              }
              setUploads((prev) =>
                prev.map((u) =>
                  u.id === id
                    ? {
                        ...u,
                        status: "failed" as const,
                        error: describeUploadFailure(err),
                      }
                    : u,
                ),
              );
            }
          }
        },
      );
      await Promise.all(workers);
    };
    startExternalImageImportsRef.current = (items) =>
      void runExternalImageImports(items);

    previewDrawingRef.current = (target) => {
      const directSrc =
        target.src ||
        effectivePreviewHostRef.current?.drawings?.getRevisionSvgUrl(
          target.drawingId,
          target.version,
        );
      if (!directSrc) return;
      setLightbox({
        assetId: target.drawingId,
        blockId: target.blockId,
        altText: target.title ?? "",
        directSrc,
        caliberLabel: `画板版本 v${target.version}`,
        lightSurface: true,
      });
    };

    const handleCropComplete = (target: ImageCropTarget, dataUrl: string) => {
      if (!editor) return;
      void (async () => {
        try {
          if (!uploadRef.current) throw new Error("未配置图片上传");
          const res = await fetch(dataUrl);
          const blob = await res.blob();
          const file = new File([blob], "cropped-image.png", {
            type: "image/png",
          });
          const uploaded = (await uploadRef.current(file)) as {
            assetId?: string;
            assetVersion?: number;
            src?: string;
          };
          const keepScroll = keepBlockInPlaceAfterReplace(target.blockId);
          let targetPos: number | null = null;
          let targetAttrs: Record<string, unknown> | null = null;
          editor.state.doc.descendants((node, pos) => {
            if (
              node.type.name === "image" &&
              node.attrs?.id === target.blockId
            ) {
              targetPos = pos;
              targetAttrs = node.attrs as Record<string, unknown>;
              return false;
            }
            return true;
          });
          const patchAttrs = uploaded.assetId
            ? { assetId: uploaded.assetId }
            : uploaded.src
              ? { src: uploaded.src, assetId: undefined }
              : null;
          if (!patchAttrs) throw new Error("图片裁剪上传缺少标识");
          if (targetPos !== null && targetAttrs) {
            const nextAttrs: Record<string, unknown> = {
              ...(targetAttrs as Record<string, unknown>),
              ...patchAttrs,
            };
            delete nextAttrs.width;
            delete nextAttrs.height;
            const tr = editor.state.tr.setNodeMarkup(
              targetPos,
              undefined,
              nextAttrs,
            );
            try {
              tr.setSelection(NodeSelection.create(tr.doc, targetPos));
            } catch {
              /* ignore */
            }
            editor.view.dispatch(tr);
          } else {
            editor.commands.updateAttributes("image", {
              ...patchAttrs,
              width: null,
              height: null,
            });
          }
          if (uploaded.assetId) {
            imageDisplay.current.record.pin(
              target.blockId,
              uploaded.assetId,
              uploaded.assetVersion ?? 1,
            );
          }
          keepScroll();
          setNotice("图片裁剪完成并已更新");
          setTimeout(() => setNotice(""), 2500);
        } catch {
          setNotice("图片裁剪应用失败");
        }
      })();
    };

    return {
      insertAnchorPos,
      insertBlockAt,
      editorContentWidth,
      keepBlockInPlaceAfterReplace,
      insertExternalImageAt,
      insertImageAsset,
      runImageUploads,
      handleCropComplete,
    };
  };

  return {
    effectiveImageSourceMode,
    effectiveImageSrcPolicy,
    effectiveResourceAdapter,
    imageDisplay,
    attachmentDisplay,
    effectiveUploadImage,
    effectiveImportExternalImage,
    uploadRef,
    importExternalImageRef,
    imageSourceModeRef,
    resourceAdapterRef,
    imageSrcPolicyRef,
    uploads,
    setUploads,
    uploadInputRef,
    lightbox,
    setLightbox,
    cropTarget,
    setCropTarget,
    cropTargetRef,
    externalImageDialogOpen,
    setExternalImageDialogOpen,
    externalImageError,
    setExternalImageError,
    startImageUploadsRef,
    startExternalImageImportsRef,
    previewDrawingRef,
    bindEditorActions,
  };
}
