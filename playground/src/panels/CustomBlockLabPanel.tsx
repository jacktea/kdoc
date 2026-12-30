import { useEffect, useMemo, useRef, useState } from "react";
import { KdocEditor, type KdocEditorHandle } from "@jacktea/kdoc-editor";
import {
  attachExcerptPopovers,
  attachKdocMermaid,
  attachKdocTabs,
  renderKdocHtml,
} from "@jacktea/kdoc-renderer";
import { validateKdocDocument, type KDocDocument } from "@jacktea/kdoc-tiptap";
import { CUSTOM_BLOCK_INITIAL_DOC } from "../data/fixtures.ts";
import { findPrivateBlockTypes } from "../utils/customBlockDefs.ts";
import { LAB_CUSTOM_BLOCKS } from "../utils/customBlocks.tsx";

export interface CustomBlockLabPanelProps {
  theme: "light" | "dark";
}

export function CustomBlockLabPanel({ theme }: CustomBlockLabPanelProps) {
  const editorRef = useRef<KdocEditorHandle>(null);
  const previewRef = useRef<HTMLElement>(null);
  const seqRef = useRef(200);
  const [exportedDoc, setExportedDoc] = useState<KDocDocument>(
    CUSTOM_BLOCK_INITIAL_DOC,
  );
  const [resetKey, setResetKey] = useState(0);
  const [previewTab, setPreviewTab] = useState<"json" | "html">("json");

  const validation = useMemo(
    () => validateKdocDocument(exportedDoc),
    [exportedDoc],
  );
  const leakedTypes = useMemo(
    () => findPrivateBlockTypes(exportedDoc),
    [exportedDoc],
  );
  const renderedHtml = useMemo(
    () => renderKdocHtml(exportedDoc.content),
    [exportedDoc],
  );

  useEffect(() => {
    if (previewTab !== "html") return;
    const container = previewRef.current;
    if (!container) return;
    const detachTabs = attachKdocTabs(container);
    const detachExcerpts = attachExcerptPopovers(container);
    const detachMermaid = attachKdocMermaid(container);
    return () => {
      detachTabs();
      detachExcerpts();
      detachMermaid();
    };
  }, [previewTab, renderedHtml]);

  const appendStandardBackedBlock = (kind: "leaf" | "container") => {
    seqRef.current += 1;
    const seq = seqRef.current;
    const current = editorRef.current?.getKdoc() ?? exportedDoc;
    const nextDoc: KDocDocument = {
      ...current,
      content: [
        ...current.content,
        kind === "leaf"
          ? {
              type: "paragraph",
              id: `req-lab-${seq}`,
              content: [
                {
                  type: "text",
                  text: `[REQ-${seq}][P1] 新增自定义需求叶子块（可点击优先级切换）`,
                },
              ],
            }
          : {
              type: "callout",
              id: `decision-lab-${seq}`,
              attrs: { kind: "info" },
              content: [
                {
                  type: "paragraph",
                  id: `decision-lab-${seq}-meta`,
                  content: [
                    {
                      type: "text",
                      text: "[决策记录 · proposed · 负责人：产品组]",
                    },
                  ],
                },
                {
                  type: "paragraph",
                  id: `decision-lab-${seq}-body`,
                  content: [
                    {
                      type: "text",
                      text: "可在此容器块内部嵌套编辑段落、列表、代码块等标准 KDoc 块。",
                    },
                  ],
                },
              ],
            },
      ],
    };
    setExportedDoc(nextDoc);
    setResetKey((prev) => prev + 1);
  };

  const handleReset = () => {
    setExportedDoc(CUSTOM_BLOCK_INITIAL_DOC);
    setResetKey((prev) => prev + 1);
  };

  return (
    <div className="pg-panel">
      <div
        className="pg-demo-bar"
        role="toolbar"
        aria-label="自定义业务块实验室工具栏"
      >
        <button type="button" onClick={() => appendStandardBackedBlock("leaf")}>
          + 插入需求块（leaf）
        </button>
        <button
          type="button"
          onClick={() => appendStandardBackedBlock("container")}
        >
          + 插入决策容器（container）
        </button>
        <button type="button" onClick={handleReset}>
          重置示例
        </button>
        <span className="pg-sep" />
        <span
          className={`pg-status-badge ${validation.ok && leakedTypes.length === 0 ? "is-ok" : "is-error"}`}
        >
          {validation.ok && leakedTypes.length === 0
            ? "KDoc V1 校验通过 · 零私有节点泄漏"
            : leakedTypes.length > 0
              ? `检测到泄漏节点：${leakedTypes.join(", ")}`
              : !validation.ok
                ? `校验失败：${validation.issues.length} 项`
                : "校验未通过"}
        </span>
      </div>

      <div className="pg-split-layout">
        <section className="pg-card">
          <div className="pg-card-head">
            <h2>自定义块交互编辑区</h2>
            <span className="pg-muted">支持斜杠菜单「/需求」「/决策」</span>
          </div>
          <p className="pg-lab-hint">
            左侧编辑宿主私有业务卡片（<code>sampleRequirement</code> /{" "}
            <code>decisionBox</code>），右侧实时无损导出为标准 KDoc V1
            JSON，零私有节点泄漏。可切换决策状态、修改负责人或在决策容器内回车插入列表。
          </p>
          <KdocEditor
            ref={editorRef}
            resetKey={resetKey}
            defaultValue={exportedDoc}
            variant="block"
            theme={theme}
            customBlocks={LAB_CUSTOM_BLOCKS}
            onKdocChange={setExportedDoc}
          />
        </section>

        <section className="pg-card">
          <div className="pg-card-head">
            <h2>无损导出预览</h2>
            <div className="pg-segmented">
              <button
                type="button"
                className={previewTab === "json" ? "is-active" : ""}
                onClick={() => setPreviewTab("json")}
              >
                KDoc V1 JSON
              </button>
              <button
                type="button"
                className={previewTab === "html" ? "is-active" : ""}
                onClick={() => setPreviewTab("html")}
              >
                HTML 渲染
              </button>
            </div>
          </div>
          {previewTab === "json" ? (
            <pre className="pg-code-output">
              {JSON.stringify(exportedDoc, null, 2)}
            </pre>
          ) : (
            <section
              ref={previewRef}
              className="kdoc-body pg-html-preview"
              dangerouslySetInnerHTML={{ __html: renderedHtml }}
            />
          )}
        </section>
      </div>
    </div>
  );
}
