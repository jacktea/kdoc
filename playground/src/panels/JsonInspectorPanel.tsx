import { useEffect, useMemo, useRef, useState } from "react";
import {
  extractIndex,
  validateKdocDocument,
  type AdapterIssue,
  type KDocDocument,
} from "@jacktea/kdoc-tiptap";
import { INVALID_JSON_FIXTURES } from "../data/fixtures.ts";
import {
  classifyIssueLayer,
  findJsonPointerLine,
  type ValidationLayer,
} from "../utils/jsonPointer.ts";

const LAYER_LABELS: Record<ValidationLayer, string> = {
  structural: "Structural",
  integrity: "Integrity",
  authoring: "Authoring",
};

interface DiagnosticItem {
  issue: AdapterIssue;
  layer: ValidationLayer;
  line: number;
}

export interface JsonInspectorPanelProps {
  doc: KDocDocument;
  onApplyDoc: (next: KDocDocument) => void;
}

export function JsonInspectorPanel({
  doc,
  onApplyDoc,
}: JsonInspectorPanelProps) {
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const gutterRef = useRef<HTMLDivElement>(null);
  const [text, setText] = useState(() => JSON.stringify(doc, null, 2));
  const [lastSyncedDoc, setLastSyncedDoc] = useState<KDocDocument>(doc);
  const [activeFixtureId, setActiveFixtureId] = useState<string | null>(null);
  const [highlightedLine, setHighlightedLine] = useState<number | null>(null);
  const [syncNotice, setSyncNotice] = useState<string | null>(null);

  useEffect(() => {
    if (doc !== lastSyncedDoc) {
      setLastSyncedDoc(doc);
      setText(JSON.stringify(doc, null, 2));
      setActiveFixtureId(null);
      setHighlightedLine(null);
    }
  }, [doc, lastSyncedDoc]);

  const analysis = useMemo(() => {
    let parsed: unknown;
    try {
      parsed = JSON.parse(text);
    } catch (error) {
      const message =
        error instanceof Error ? error.message : "JSON 语法解析失败";
      const lineMatch = /line\s+(\d+)/i.exec(message);
      const posMatch = /position\s+(\d+)/i.exec(message);
      let line = 1;
      if (lineMatch) {
        line = Math.max(1, Number(lineMatch[1]));
      } else if (posMatch) {
        const pos = Number(posMatch[1]);
        line = text.slice(0, pos).split("\n").length;
      }
      return {
        parseError: message,
        validDoc: null as KDocDocument | null,
        diagnostics: [
          {
            issue: { path: "", code: "invalid_json", message },
            layer: "structural",
            line,
          },
        ] satisfies DiagnosticItem[],
      };
    }

    const result = validateKdocDocument(parsed);
    if (!result.ok) {
      return {
        parseError: null as string | null,
        validDoc: null as KDocDocument | null,
        diagnostics: result.issues.map((issue) => ({
          issue,
          layer: classifyIssueLayer(issue),
          line: findJsonPointerLine(text, issue.path),
        })),
      };
    }
    return {
      parseError: null as string | null,
      validDoc: result.value,
      diagnostics: [] as DiagnosticItem[],
    };
  }, [text]);

  const indexSummary = useMemo(() => {
    if (!analysis.validDoc) return null;
    return extractIndex(analysis.validDoc);
  }, [analysis.validDoc]);

  const errorLineSet = useMemo(
    () => new Set(analysis.diagnostics.map((item) => item.line)),
    [analysis.diagnostics],
  );

  const lines = useMemo(() => text.split("\n"), [text]);

  const jumpToLine = (line: number) => {
    const el = textareaRef.current;
    if (!el) return;
    setHighlightedLine(line);
    const targetIdx = Math.max(0, Math.min(lines.length - 1, line - 1));
    let startOffset = 0;
    for (let i = 0; i < targetIdx; i += 1) {
      startOffset += lines[i].length + 1;
    }
    const endOffset = startOffset + (lines[targetIdx]?.length ?? 0);
    el.focus();
    el.setSelectionRange(startOffset, endOffset);
    const lineHeight = 20;
    el.scrollTop = Math.max(0, (targetIdx - 3) * lineHeight);
    if (gutterRef.current) gutterRef.current.scrollTop = el.scrollTop;
  };

  const handleFormat = () => {
    try {
      const parsed = JSON.parse(text) as unknown;
      setText(JSON.stringify(parsed, null, 2));
      setSyncNotice("已按 2 空格缩进格式化 JSON。");
    } catch {
      setSyncNotice("JSON 存在语法错误，无法格式化。");
    }
  };

  const handleReset = () => {
    setText(JSON.stringify(doc, null, 2));
    setActiveFixtureId(null);
    setHighlightedLine(null);
    setSyncNotice("已重置为当前共享编辑器文档。");
  };

  const handleApplyToEditor = () => {
    if (!analysis.validDoc) return;
    setLastSyncedDoc(analysis.validDoc);
    onApplyDoc(analysis.validDoc);
    setActiveFixtureId(null);
    setSyncNotice("已将合法 KDoc V1 JSON 同步至共享编辑器文档。");
  };

  const handleInjectFixture = (fixtureId: string) => {
    const fixture = INVALID_JSON_FIXTURES.find((item) => item.id === fixtureId);
    if (!fixture) return;
    setText(fixture.json);
    setActiveFixtureId(fixtureId);
    setHighlightedLine(null);
    setSyncNotice(`已注入故障案例：${fixture.label}（${fixture.description}）`);
  };

  return (
    <div className="pg-panel">
      <div
        className="pg-demo-bar"
        role="toolbar"
        aria-label="JSON 诊断与故障注入工具栏"
      >
        <span className="pg-bar-label">故障注入：</span>
        {INVALID_JSON_FIXTURES.map((fixture) => (
          <button
            key={fixture.id}
            type="button"
            className={activeFixtureId === fixture.id ? "is-active" : ""}
            onClick={() => handleInjectFixture(fixture.id)}
            title={fixture.description}
          >
            {fixture.label}
          </button>
        ))}
        <span className="pg-sep" />
        <button type="button" onClick={handleFormat}>
          格式化
        </button>
        <button type="button" onClick={handleReset}>
          重置为当前文档
        </button>
        <button
          type="button"
          className="is-active"
          disabled={!analysis.validDoc}
          onClick={handleApplyToEditor}
        >
          同步至编辑器
        </button>
      </div>

      {syncNotice && (
        <div className="pg-demo-status" role="status">
          {syncNotice}
        </div>
      )}

      <div className="pg-split-layout">
        <section className="pg-card pg-json-editor-card">
          <div className="pg-card-head">
            <h2>KDoc V1 JSON 双向编辑器</h2>
            <span
              className={`pg-pill ${analysis.validDoc ? "is-ok" : "is-error"}`}
            >
              {analysis.validDoc
                ? "校验通过"
                : `${analysis.diagnostics.length} 个问题`}
            </span>
          </div>
          <div className="pg-code-editor">
            <div className="pg-code-gutter" ref={gutterRef} aria-hidden="true">
              {lines.map((_, idx) => {
                const lineNo = idx + 1;
                const isError = errorLineSet.has(lineNo);
                const isHighlighted = highlightedLine === lineNo;
                return (
                  <div
                    key={lineNo}
                    className={`pg-gutter-line${isError ? " is-error" : ""}${isHighlighted ? " is-highlighted" : ""}`}
                  >
                    {lineNo}
                  </div>
                );
              })}
            </div>
            <textarea
              ref={textareaRef}
              className="pg-json-textarea"
              value={text}
              spellCheck={false}
              aria-label="KDoc V1 JSON 编辑器"
              onChange={(event) => {
                setText(event.target.value);
                setActiveFixtureId(null);
              }}
              onScroll={(event) => {
                if (gutterRef.current) {
                  gutterRef.current.scrollTop = event.currentTarget.scrollTop;
                }
              }}
            />
          </div>
        </section>

        <div className="pg-side-stack">
          <section className="pg-card">
            <div className="pg-card-head">
              <h2>三层校验诊断</h2>
              <span className="pg-muted">点击 Pointer 跳转行号</span>
            </div>
            {analysis.diagnostics.length === 0 ? (
              <div className="pg-empty-ok">
                通过 Structural、Integrity 与 Authoring
                全部三层校验，可直接同步至编辑器。
              </div>
            ) : (
              <ul className="pg-diag-list">
                {analysis.diagnostics.map((item, idx) => (
                  <li key={`${item.issue.path}-${item.issue.code}-${idx}`}>
                    <div className="pg-diag-meta">
                      <span className={`pg-layer-tag is-${item.layer}`}>
                        {LAYER_LABELS[item.layer]}
                      </span>
                      <code className="pg-diag-code">{item.issue.code}</code>
                      <button
                        type="button"
                        className="pg-pointer-btn"
                        onClick={() => jumpToLine(item.line)}
                      >
                        {item.issue.path || "/"} (L{item.line})
                      </button>
                    </div>
                    <p className="pg-diag-msg">{item.issue.message}</p>
                  </li>
                ))}
              </ul>
            )}
          </section>

          <section className="pg-card">
            <div className="pg-card-head">
              <h2>Document Index 摘要（extractIndex）</h2>
            </div>
            {!indexSummary ? (
              <p className="pg-muted">
                修复校验错误后可实时提取文档索引与大纲。
              </p>
            ) : (
              <div className="pg-index-summary">
                <div className="pg-stat-grid">
                  <div className="pg-stat">
                    <span>纯文本字符</span>
                    <strong>{indexSummary.plainText.length}</strong>
                  </div>
                  <div className="pg-stat">
                    <span>文本块</span>
                    <strong>{indexSummary.blocks.length}</strong>
                  </div>
                  <div className="pg-stat">
                    <span>标题</span>
                    <strong>{indexSummary.headings.length}</strong>
                  </div>
                  <div className="pg-stat">
                    <span>链接 / 素材 / 画板</span>
                    <strong>
                      {indexSummary.docLinks.length} /{" "}
                      {indexSummary.assetIds.length} /{" "}
                      {indexSummary.drawingRefs.length}
                    </strong>
                  </div>
                </div>
                {indexSummary.headings.length > 0 && (
                  <div className="pg-sub-section">
                    <h3>标题大纲</h3>
                    <ul className="pg-outline-list">
                      {indexSummary.headings.map((heading) => (
                        <li
                          key={`${heading.blockId}-${heading.level}`}
                          style={{
                            paddingLeft: `${Math.max(0, heading.level - 1) * 14}px`,
                          }}
                        >
                          <span className="pg-heading-lvl">
                            H{heading.level}
                          </span>
                          <span>{heading.text || "（空标题）"}</span>
                          <code>{heading.blockId}</code>
                        </li>
                      ))}
                    </ul>
                  </div>
                )}
                {(indexSummary.docLinks.length > 0 ||
                  indexSummary.assetIds.length > 0 ||
                  indexSummary.drawingRefs.length > 0) && (
                  <div className="pg-sub-section">
                    <h3>引用清单</h3>
                    <ul className="pg-ref-list">
                      {indexSummary.docLinks.map((link, idx) => (
                        <li key={`link-${idx}`}>
                          <span className="pg-pill">documentLink</span>{" "}
                          <code>{link.documentId}</code>
                          {link.blockId ? (
                            <>
                              {" "}
                              #<code>{link.blockId}</code>
                            </>
                          ) : null}
                        </li>
                      ))}
                      {indexSummary.assetIds.map((assetId) => (
                        <li key={`asset-${assetId}`}>
                          <span className="pg-pill">asset</span>{" "}
                          <code>{assetId}</code>
                        </li>
                      ))}
                      {indexSummary.drawingRefs.map((drawing) => (
                        <li
                          key={`drawing-${drawing.drawingId}:${drawing.version}`}
                        >
                          <span className="pg-pill">drawing</span>{" "}
                          <code>
                            {drawing.drawingId}@v{drawing.version}
                          </code>
                        </li>
                      ))}
                    </ul>
                  </div>
                )}
              </div>
            )}
          </section>
        </div>
      </div>
    </div>
  );
}
