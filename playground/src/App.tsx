import { useEffect, useState } from "react";
import type { KDocDocument } from "@jacktea/kdoc-tiptap";
import { INITIAL_DOC } from "./data/fixtures.ts";
import { CollabDemoPanel } from "./panels/CollabDemoPanel.tsx";
import { ConverterPanel } from "./panels/ConverterPanel.tsx";
import { CustomBlockLabPanel } from "./panels/CustomBlockLabPanel.tsx";
import { DiffSandboxPanel } from "./panels/DiffSandboxPanel.tsx";
import { DocsHubPanel } from "./panels/DocsHubPanel.tsx";
import { EditorPanel } from "./panels/EditorPanel.tsx";
import { JsonInspectorPanel } from "./panels/JsonInspectorPanel.tsx";
import { PermissionsDebuggerPanel } from "./panels/PermissionsDebuggerPanel.tsx";
import {
  formatHashRoute,
  parseDocsSectionFromHash,
  parseHashRoute,
  type PlaygroundTab,
} from "./utils/hashRoute.ts";

interface NavItem {
  id: PlaygroundTab;
  label: string;
  testId: string;
}

const NAV_ITEMS: readonly NavItem[] = [
  { id: "editor", label: "编辑器", testId: "pg-nav-editor" },
  { id: "json", label: "JSON 诊断", testId: "pg-nav-json" },
  { id: "diff", label: "Diff 合并", testId: "pg-nav-diff" },
  { id: "collab", label: "协同编辑", testId: "pg-nav-collab" },
  { id: "permissions", label: "块权限", testId: "pg-nav-permissions" },
  { id: "custom-blocks", label: "自定义块", testId: "pg-nav-custom-blocks" },
  { id: "convert", label: "转换 & RAG", testId: "pg-nav-convert" },
  { id: "docs", label: "文档站", testId: "pg-nav-docs" },
];

export function App() {
  const [tab, setTab] = useState<PlaygroundTab>(() =>
    typeof window !== "undefined"
      ? parseHashRoute(window.location.hash)
      : "editor",
  );
  const [docsSectionId, setDocsSectionId] = useState<string | null>(() =>
    typeof window !== "undefined"
      ? parseDocsSectionFromHash(window.location.hash)
      : null,
  );
  const [theme, setTheme] = useState<"light" | "dark">("light");
  const [mobileMenuOpen, setMobileMenuOpen] = useState(false);
  const [doc, setDoc] = useState<KDocDocument>(INITIAL_DOC);
  const [editorResetKey, setEditorResetKey] = useState(0);
  const [editorStatus, setEditorStatus] = useState<string | null>(null);

  useEffect(() => {
    const handleHashChange = () => {
      setTab(parseHashRoute(window.location.hash));
      setDocsSectionId(parseDocsSectionFromHash(window.location.hash));
    };
    window.addEventListener("hashchange", handleHashChange);
    return () => window.removeEventListener("hashchange", handleHashChange);
  }, []);

  const navigate = (nextTab: PlaygroundTab, section?: string | null) => {
    setTab(nextTab);
    if (nextTab === "docs" && section !== undefined) {
      setDocsSectionId(section);
    }
    setMobileMenuOpen(false);
    const nextHash = formatHashRoute(nextTab, section);
    if (typeof window !== "undefined" && window.location.hash !== nextHash) {
      window.location.hash = nextHash;
    }
  };

  const handleReplaceDoc = (nextDoc: KDocDocument, message?: string) => {
    setDoc(nextDoc);
    setEditorResetKey((prev) => prev + 1);
    if (message) {
      setEditorStatus(message);
    }
  };

  return (
    <div className="pg-shell" data-theme={theme}>
      <header className="pg-header">
        <div className="pg-brand-group">
          <button
            type="button"
            className="pg-brand"
            onClick={() => navigate("editor")}
          >
            KDoc Docs &amp; Playground
          </button>
          <span className="pg-version-chip">v0.0.3</span>
        </div>

        <button
          type="button"
          className="pg-menu-toggle"
          aria-expanded={mobileMenuOpen}
          aria-label="切换导航菜单"
          onClick={() => setMobileMenuOpen((prev) => !prev)}
        >
          {mobileMenuOpen ? "关闭菜单" : "导航菜单"}
        </button>

        <nav
          className={`pg-controls${mobileMenuOpen ? " is-open" : ""}`}
          aria-label="Playground navigation"
        >
          {NAV_ITEMS.map((item) => (
            <button
              key={item.id}
              type="button"
              data-testid={item.testId}
              className={tab === item.id ? "is-active" : ""}
              aria-current={tab === item.id ? "page" : undefined}
              onClick={() => navigate(item.id)}
            >
              {item.label}
            </button>
          ))}
          <span className="pg-sep" />
          <button
            type="button"
            data-testid="pg-theme-toggle"
            onClick={() =>
              setTheme((prev) => (prev === "light" ? "dark" : "light"))
            }
          >
            主题：{theme === "light" ? "亮色" : "暗色"}
          </button>
        </nav>
      </header>

      <main className="pg-main">
        {tab === "editor" && (
          <EditorPanel
            doc={doc}
            onDocChange={setDoc}
            editorResetKey={editorResetKey}
            onLoadPreset={(nextDoc, label) =>
              handleReplaceDoc(nextDoc, `已载入预设文档：${label}。`)
            }
            theme={theme}
            statusMessage={editorStatus}
            onStatusMessageChange={setEditorStatus}
            onNavigate={(nextTab) => navigate(nextTab)}
          />
        )}
        {tab === "json" && (
          <JsonInspectorPanel
            doc={doc}
            onApplyDoc={(nextDoc) => {
              handleReplaceDoc(nextDoc, "已从 JSON 诊断面板同步最新文档。");
            }}
          />
        )}
        {tab === "diff" && (
          <DiffSandboxPanel
            doc={doc}
            theme={theme}
            onLoadMergedIntoEditor={(merged) => {
              handleReplaceDoc(merged, "已将 3-Way 合并产物载入编辑器。");
              navigate("editor");
            }}
          />
        )}
        {tab === "collab" && <CollabDemoPanel theme={theme} />}
        {tab === "permissions" && <PermissionsDebuggerPanel theme={theme} />}
        {tab === "custom-blocks" && <CustomBlockLabPanel theme={theme} />}
        {tab === "convert" && (
          <ConverterPanel
            doc={doc}
            onApplyDoc={(nextDoc) => {
              handleReplaceDoc(nextDoc, "已从格式转换器载入 KDoc V1 文档。");
              navigate("editor");
            }}
          />
        )}
        {tab === "docs" && (
          <DocsHubPanel
            initialSectionId={docsSectionId}
            onSelectSection={(sectionId) => {
              setDocsSectionId(sectionId);
              const nextHash = formatHashRoute("docs", sectionId);
              if (
                typeof window !== "undefined" &&
                window.location.hash !== nextHash
              ) {
                window.location.hash = nextHash;
              }
            }}
            onNavigate={(nextTab) => navigate(nextTab)}
          />
        )}
      </main>

      <footer className="pg-footer">
        <span>KDoc SDK v0.0.3 · AGPL-3.0-only</span>
        <span>纯静态离线可托管 · Node &gt;= 20.19.0 · Go 1.24+</span>
      </footer>
    </div>
  );
}
