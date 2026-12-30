// 共享 KDoc 编辑器构建：外壳只声明内容、限制与回调，具体保存边界由宿主负责。
import { useEditor, type UseEditorOptions } from "@tiptap/react";
import type { Editor, JSONContent } from "@tiptap/core";
import {
  composeExternalExtensions,
  contentForEditor,
  createEditorExtensions,
  type EditorExtensionOptions,
  type KdocExternalExtensionConfig,
} from "../core/index.ts";

export interface KdocEditorOptions {
  content: JSONContent;
  editable?: boolean;
  extensionOptions?: EditorExtensionOptions;
  /** 受控外部行为扩展与插件注入配置（与 extensionOptions.externalExtensions 自动组合）。 */
  externalExtensions?: KdocExternalExtensionConfig;
  ariaLabel?: string;
  role?: string;
  multiline?: boolean;
  className?: string;
  /** 额外 DOM 属性（会覆盖默认属性）。 */
  attributes?: Record<string, string>;
  editorProps?: UseEditorOptions["editorProps"];
  callbacks?: Pick<
    UseEditorOptions,
    | "onCreate"
    | "onUpdate"
    | "onSelectionUpdate"
    | "onTransaction"
    | "onFocus"
    | "onBlur"
    | "onDestroy"
  >;
  /** 传给 Tiptap useEditor 的重建依赖。 */
  deps?: unknown[];
}

export function useKdocEditor({
  content,
  editable = true,
  extensionOptions,
  externalExtensions,
  ariaLabel,
  role,
  multiline = role === "textbox",
  className = "tiptap kdoc-body",
  attributes,
  editorProps,
  callbacks,
  deps = [],
}: KdocEditorOptions): Editor {
  const mergedExternal =
    externalExtensions || extensionOptions?.externalExtensions
      ? composeExternalExtensions(
          extensionOptions?.externalExtensions,
          externalExtensions,
        )
      : undefined;
  return useEditor(
    {
      extensions: createEditorExtensions({
        ...extensionOptions,
        ...(mergedExternal ? { externalExtensions: mergedExternal } : {}),
      }),
      content: contentForEditor(content),
      editable,
      enableContentCheck: true,
      editorProps: {
        ...editorProps,
        attributes: {
          class: className,
          ...(ariaLabel ? { "aria-label": ariaLabel } : {}),
          ...(role ? { role } : {}),
          ...(multiline ? { "aria-multiline": "true" } : {}),
          spellcheck: "false",
          ...attributes,
        },
      },
      ...callbacks,
    },
    deps,
  );
}
