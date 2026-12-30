import { useEffect, useMemo, useState } from "react";
import { DOC_SECTIONS } from "../data/docsContent.ts";
import type { PlaygroundTab } from "../utils/hashRoute.ts";

export interface DocsHubPanelProps {
  initialSectionId?: string | null;
  onSelectSection?: (sectionId: string) => void;
  onNavigate: (tab: PlaygroundTab) => void;
}

export function DocsHubPanel({
  initialSectionId,
  onSelectSection,
  onNavigate,
}: DocsHubPanelProps) {
  const [query, setQuery] = useState("");
  const [activeId, setActiveId] = useState<string>(() => {
    if (
      initialSectionId &&
      DOC_SECTIONS.some((section) => section.id === initialSectionId)
    ) {
      return initialSectionId;
    }
    return DOC_SECTIONS[0].id;
  });
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  useEffect(() => {
    if (
      initialSectionId &&
      DOC_SECTIONS.some((section) => section.id === initialSectionId)
    ) {
      setActiveId(initialSectionId);
    }
  }, [initialSectionId]);

  const filteredSections = useMemo(() => {
    const trimmed = query.trim().toLowerCase();
    if (!trimmed) return DOC_SECTIONS;
    return DOC_SECTIONS.filter(
      (section) =>
        section.title.toLowerCase().includes(trimmed) ||
        section.summary.toLowerCase().includes(trimmed) ||
        section.highlights.some((item) => item.toLowerCase().includes(trimmed)),
    );
  }, [query]);

  const activeSection = useMemo(
    () =>
      filteredSections.find((item) => item.id === activeId) ??
      DOC_SECTIONS.find((item) => item.id === activeId) ??
      DOC_SECTIONS[0],
    [activeId, filteredSections],
  );

  const handleSelect = (id: string) => {
    setActiveId(id);
    onSelectSection?.(id);
  };

  const handleCopy = async (key: string, code: string) => {
    try {
      await navigator.clipboard.writeText(code);
      setCopiedKey(key);
      window.setTimeout(() => {
        setCopiedKey((prev) => (prev === key ? null : prev));
      }, 1500);
    } catch {
      setCopiedKey(null);
    }
  };

  return (
    <div className="pg-panel pg-docs-layout">
      <aside className="pg-docs-sidebar" aria-label="文档导航">
        <input
          type="search"
          className="pg-docs-search"
          placeholder="搜索文档主题…"
          value={query}
          aria-label="搜索文档主题"
          onChange={(event) => setQuery(event.target.value)}
        />
        <nav className="pg-docs-nav">
          {filteredSections.map((section) => (
            <button
              key={section.id}
              type="button"
              className={section.id === activeSection.id ? "is-active" : ""}
              onClick={() => handleSelect(section.id)}
            >
              {section.shortTitle}
            </button>
          ))}
          {filteredSections.length === 0 && (
            <p className="pg-muted">无匹配主题。</p>
          )}
        </nav>
      </aside>

      <article className="pg-docs-article pg-card">
        <header className="pg-docs-article-head">
          <h1>{activeSection.title}</h1>
          <div className="pg-docs-try-row">
            {activeSection.tryLinks.map((link) => (
              <button
                key={`${link.tab}-${link.label}`}
                type="button"
                className="pg-try-btn"
                onClick={() => onNavigate(link.tab)}
              >
                {link.label} →
              </button>
            ))}
          </div>
        </header>

        <p className="pg-docs-summary">{activeSection.summary}</p>

        <ul className="pg-docs-highlights">
          {activeSection.highlights.map((item, idx) => (
            <li key={idx}>{item}</li>
          ))}
        </ul>

        {activeSection.table && (
          <div className="pg-docs-table-wrap">
            <table className="pg-docs-table">
              <thead>
                <tr>
                  {activeSection.table.headers.map((header) => (
                    <th key={header}>{header}</th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {activeSection.table.rows.map((row, rowIdx) => (
                  <tr key={rowIdx}>
                    {row.map((cell, cellIdx) => (
                      <td key={cellIdx}>{cell}</td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}

        {activeSection.codeBlocks.map((block, idx) => {
          const copyKey = `${activeSection.id}-${idx}`;
          return (
            <div key={copyKey} className="pg-doc-code-card">
              <div className="pg-doc-code-head">
                <span>
                  {block.title}{" "}
                  <code className="pg-muted">{block.language}</code>
                </span>
                <button
                  type="button"
                  className="pg-mini-btn"
                  onClick={() => {
                    void handleCopy(copyKey, block.code);
                  }}
                >
                  {copiedKey === copyKey ? "已复制" : "复制"}
                </button>
              </div>
              <pre className="pg-code-output">{block.code}</pre>
            </div>
          );
        })}
      </article>
    </div>
  );
}
