import { useEffect, useMemo, useRef, useState } from "react";
import { markdownToKdoc } from "@jacktea/kdoc-markdown";
import {
  attachExcerptPopovers,
  attachKdocMermaid,
  attachKdocTabs,
  htmlToKdoc,
  renderKdocHtml,
  renderKdocToMarkdown,
  type KdocHtmlImportWarning,
} from "@jacktea/kdoc-renderer";
import {
  chunkDocument,
  validateKdocDocument,
  type KDocDocument,
} from "@jacktea/kdoc-tiptap";
import {
  CONVERTER_SAMPLE_HTML,
  CONVERTER_SAMPLE_MARKDOWN,
} from "../data/fixtures.ts";

type ConvertMode = "kdoc-export" | "markdown-roundtrip" | "html-import";

export interface ConverterPanelProps {
  doc: KDocDocument;
  onApplyDoc: (next: KDocDocument) => void;
}

export function ConverterPanel({ doc, onApplyDoc }: ConverterPanelProps) {
  const htmlPreviewRef = useRef<HTMLDivElement>(null);
  const [mode, setMode] = useState<ConvertMode>("kdoc-export");
  const [markdownInput, setMarkdownInput] = useState(CONVERTER_SAMPLE_MARKDOWN);
  const [htmlInput, setHtmlInput] = useState(CONVERTER_SAMPLE_HTML);
  const [maxTokens, setMaxTokens] = useState(128);
  const [overlapBlocks, setOverlapBlocks] = useState(0);
  const [notice, setNotice] = useState<string | null>(null);

  const conversion = useMemo(() => {
    if (mode === "kdoc-export") {
      const markdown = renderKdocToMarkdown(doc.content);
      const html = renderKdocHtml(doc.content);
      const warnings: Array<{ code: string; message: string; count?: number }> =
        [];
      return {
        activeDoc: doc,
        markdown,
        html,
        warnings,
        validation: validateKdocDocument(doc),
      };
    }
    if (mode === "markdown-roundtrip") {
      const parsed = markdownToKdoc(markdownInput);
      const candidate = parsed.document as unknown as KDocDocument;
      const canonical = renderKdocToMarkdown(candidate.content);
      const html = renderKdocHtml(candidate.content);
      const warnings: Array<{ code: string; message: string; count?: number }> =
        parsed.warnings.map((w) => ({
          code: w.code,
          message: `${w.path || "/"} ${w.message}`,
        }));
      return {
        activeDoc: candidate,
        markdown: canonical,
        html,
        warnings,
        validation: validateKdocDocument(candidate),
      };
    }
    const htmlRes = htmlToKdoc(htmlInput);
    const normalizedDoc = htmlRes.document as unknown as KDocDocument;
    const canonical = renderKdocToMarkdown(normalizedDoc.content);
    const html = renderKdocHtml(normalizedDoc.content);
    const warnings: Array<{ code: string; message: string; count?: number }> =
      htmlRes.warnings.map((w: KdocHtmlImportWarning) => ({
        code: w.code,
        count: w.count,
        message: [w.tag ? `<${w.tag}>` : "", w.detail ?? ""]
          .filter(Boolean)
          .join(" "),
      }));
    return {
      activeDoc: normalizedDoc,
      markdown: canonical,
      html,
      warnings,
      validation: validateKdocDocument(normalizedDoc),
    };
  }, [doc, htmlInput, markdownInput, mode]);

  const chunks = useMemo(
    () =>
      chunkDocument(conversion.activeDoc, {
        documentId: "playground-doc",
        maxTokens,
        overlapBlocks,
      }),
    [conversion.activeDoc, maxTokens, overlapBlocks],
  );

  useEffect(() => {
    if (mode !== "kdoc-export") return;
    const container = htmlPreviewRef.current;
    if (!container) return;
    const detachTabs = attachKdocTabs(container);
    const detachExcerpts = attachExcerptPopovers(container);
    const detachMermaid = attachKdocMermaid(container);
    return () => {
      detachTabs();
      detachExcerpts();
      detachMermaid();
    };
  }, [mode, conversion.html]);

  const handleLoadIntoEditor = () => {
    if (!conversion.validation.ok) {
      setNotice("当前转换产物未通过 KDoc V1 校验，无法载入编辑器。");
      return;
    }
    onApplyDoc(conversion.validation.value);
    setNotice("已将转换后的 KDoc V1 文档同步至共享编辑器。");
  };

  return (
    <div className="pg-panel">
      <div
        className="pg-demo-bar"
        role="toolbar"
        aria-label="格式转换与分块模式"
      >
        <button
          type="button"
          className={mode === "kdoc-export" ? "is-active" : ""}
          onClick={() => {
            setMode("kdoc-export");
            setNotice(null);
          }}
        >
          KDoc → Markdown &amp; HTML
        </button>
        <button
          type="button"
          className={mode === "markdown-roundtrip" ? "is-active" : ""}
          onClick={() => {
            setMode("markdown-roundtrip");
            setNotice(null);
          }}
        >
          Markdown → KDoc → Canonical MD
        </button>
        <button
          type="button"
          className={mode === "html-import" ? "is-active" : ""}
          onClick={() => {
            setMode("html-import");
            setNotice(null);
          }}
        >
          HTML → KDoc（含安全清洗）
        </button>
        {mode !== "kdoc-export" && (
          <>
            <span className="pg-sep" />
            <button
              type="button"
              className="is-active"
              disabled={!conversion.validation.ok}
              onClick={handleLoadIntoEditor}
            >
              载入编辑器
            </button>
          </>
        )}
        <span
          className={`pg-status-badge ${conversion.validation.ok ? "is-ok" : "is-error"}`}
        >
          {conversion.validation.ok
            ? `KDoc V1 合法 · ${conversion.activeDoc.content.length} 块`
            : `校验异常 · ${conversion.validation.issues.length} 项`}
        </span>
      </div>

      {notice && (
        <div className="pg-demo-status is-ok" role="status">
          {notice}
        </div>
      )}

      {mode === "kdoc-export" && (
        <div className="pg-split-layout">
          <section className="pg-card">
            <div className="pg-card-head">
              <h2>Canonical Markdown 导出</h2>
            </div>
            <pre className="pg-code-output">{conversion.markdown}</pre>
          </section>
          <section className="pg-card">
            <div className="pg-card-head">
              <h2>HTML 实时渲染与源码</h2>
            </div>
            <div
              ref={htmlPreviewRef}
              className="kdoc-body pg-html-preview"
              dangerouslySetInnerHTML={{ __html: conversion.html }}
            />
            <details className="pg-details-inline">
              <summary>查看原始 HTML 源码</summary>
              <pre className="pg-code-output">{conversion.html}</pre>
            </details>
          </section>
        </div>
      )}

      {mode === "markdown-roundtrip" && (
        <div className="pg-split-layout">
          <section className="pg-card">
            <div className="pg-card-head">
              <h2>输入 Markdown</h2>
              <button
                type="button"
                className="pg-mini-btn"
                onClick={() => setMarkdownInput(CONVERTER_SAMPLE_MARKDOWN)}
              >
                重置示例
              </button>
            </div>
            <textarea
              className="pg-plain-textarea"
              value={markdownInput}
              aria-label="Markdown 输入"
              onChange={(event) => setMarkdownInput(event.target.value)}
            />
          </section>
          <div className="pg-side-stack">
            <section className="pg-card">
              <div className="pg-card-head">
                <h2>Canonical Markdown 输出</h2>
              </div>
              <pre className="pg-code-output">{conversion.markdown}</pre>
            </section>
            <section className="pg-card">
              <div className="pg-card-head">
                <h2>KDoc V1 产物与告警</h2>
                <span className="pg-pill">
                  {conversion.warnings.length} 条告警
                </span>
              </div>
              {conversion.warnings.length > 0 && (
                <ul className="pg-warn-list">
                  {conversion.warnings.map((w, idx) => (
                    <li key={`${w.code}-${idx}`}>
                      <code>{w.code}</code> {w.message}
                    </li>
                  ))}
                </ul>
              )}
              <pre className="pg-code-output pg-compact-pre">
                {JSON.stringify(conversion.activeDoc, null, 2)}
              </pre>
            </section>
          </div>
        </div>
      )}

      {mode === "html-import" && (
        <div className="pg-split-layout">
          <section className="pg-card">
            <div className="pg-card-head">
              <h2>输入原始 HTML（含危险标签测试）</h2>
              <button
                type="button"
                className="pg-mini-btn"
                onClick={() => setHtmlInput(CONVERTER_SAMPLE_HTML)}
              >
                重置示例
              </button>
            </div>
            <textarea
              className="pg-plain-textarea"
              value={htmlInput}
              aria-label="HTML 输入"
              onChange={(event) => setHtmlInput(event.target.value)}
            />
          </section>
          <div className="pg-side-stack">
            <section className="pg-card">
              <div className="pg-card-head">
                <h2>清洗与展平告警</h2>
                <span className="pg-pill">{conversion.warnings.length} 项</span>
              </div>
              {conversion.warnings.length === 0 ? (
                <p className="pg-muted">无导入告警。</p>
              ) : (
                <ul className="pg-warn-list">
                  {conversion.warnings.map((w, idx) => (
                    <li key={`${w.code}-${idx}`}>
                      <span className="pg-layer-tag is-authoring">
                        {w.code}
                      </span>
                      {w.count !== undefined && (
                        <span className="pg-pill">×{w.count}</span>
                      )}{" "}
                      <span>{w.message}</span>
                    </li>
                  ))}
                </ul>
              )}
            </section>
            <section className="pg-card">
              <div className="pg-card-head">
                <h2>安全导入后的 KDoc V1 JSON</h2>
              </div>
              <pre className="pg-code-output pg-compact-pre">
                {JSON.stringify(conversion.activeDoc, null, 2)}
              </pre>
            </section>
          </div>
        </div>
      )}

      <section className="pg-card pg-chunk-section">
        <div className="pg-card-head">
          <div>
            <h2>结构感知 RAG 分块对比器（chunkDocument）</h2>
            <span className="pg-muted">
              与 Go 端 kdoc.ChunkDocument 逐字节对称，共生成 {chunks.length}{" "}
              个分块
            </span>
          </div>
          <div className="pg-chunk-controls">
            <label className="pg-inline-field">
              <span>maxTokens: {maxTokens}</span>
              <input
                type="range"
                min={32}
                max={512}
                step={16}
                value={maxTokens}
                onChange={(event) => setMaxTokens(Number(event.target.value))}
              />
            </label>
            <label className="pg-inline-field">
              <span>overlapBlocks</span>
              <select
                value={overlapBlocks}
                onChange={(event) =>
                  setOverlapBlocks(Number(event.target.value))
                }
              >
                <option value={0}>0</option>
                <option value={1}>1</option>
                <option value={2}>2</option>
              </select>
            </label>
          </div>
        </div>
        <div className="pg-chunk-grid">
          {chunks.map((chunk) => (
            <article
              key={chunk.chunkIndex}
              className={`pg-chunk-card${chunk.oversized ? " is-oversized" : ""}`}
            >
              <div className="pg-chunk-meta">
                <strong>#{chunk.chunkIndex}</strong>
                <span className="pg-pill">{chunk.tokenCount} tokens</span>
                {chunk.oversized && (
                  <span className="pg-layer-tag is-structural">oversized</span>
                )}
              </div>
              <div className="pg-chunk-path">
                <span>headingPath：</span>
                {chunk.headingPath.length > 0
                  ? chunk.headingPath.join(" › ")
                  : "（根部）"}
              </div>
              <div className="pg-chunk-ids">
                <span>blockIds：</span>
                {chunk.blockIds.map((id) => (
                  <code key={id}>{id}</code>
                ))}
              </div>
              <pre className="pg-chunk-text">{chunk.text}</pre>
            </article>
          ))}
        </div>
      </section>
    </div>
  );
}
