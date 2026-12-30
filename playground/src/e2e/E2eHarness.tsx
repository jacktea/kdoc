import { useEffect, useMemo, useRef, useState } from "react";
import {
  KdocEditor,
  type KdocEditorHandle,
  type KdocEditorTheme,
} from "@jacktea/kdoc-editor";
import {
  defineKdocEditorElement,
  type KdocEditorElement,
} from "@jacktea/kdoc-editor/web-component";
import {
  buildKdocDocumentDiff,
  buildKdocThreeWayDiff,
  KdocDiffView,
  mergeKdocDiff,
  mergeKdocThreeWay,
  type KdocDiffMergeDecisions,
  type KdocThreeWayMergeDecisions,
} from "@jacktea/kdoc-diff";
import {
  defineKdocDiffElement,
  type KdocDiffElement,
} from "@jacktea/kdoc-diff/web-component";
import { validateKdocDocument, type KDocDocument } from "@jacktea/kdoc-tiptap";
import type { BlockPermissionConfig } from "@jacktea/kdoc-tiptap/permissions";
import "./e2eHarness.css";

interface ShadowEventEntry {
  name: string;
  detail: unknown;
  timestamp: number;
}

interface E2eDiffStatus {
  ok: boolean;
  message: string;
  mode: "two-way" | "three-way";
  mergedDoc: KDocDocument | null;
}

interface KdocE2eBridge {
  getKdoc: () => KDocDocument | null;
  getJSON: () => unknown;
  getHandle: () => KdocEditorHandle | null;
  getDiffStatus: () => E2eDiffStatus | null;
  getShadowEvents: () => readonly ShadowEventEntry[];
  getValidateResult: () => ReturnType<typeof validateKdocDocument> | null;
}

declare global {
  interface Window {
    __kdocE2e?: KdocE2eBridge;
  }
}

const READONLY_CALLOUT_ID = "callout-fr-readonly";
const DIFF_READONLY_ID = "callout-diff-readonly";

const DOC_IME: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "h-ime-1",
      attrs: { level: 2 },
      content: [{ type: "text", text: "IME 标题" }],
    },
    {
      type: "paragraph",
      id: "p-ime-1",
      content: [{ type: "text", text: "起点段落" }],
    },
    {
      type: "bulletList",
      id: "ul-ime-1",
      content: [
        {
          type: "listItem",
          id: "li-ime-1",
          content: [
            {
              type: "paragraph",
              id: "p-ime-li-1",
              content: [{ type: "text", text: "无序项一" }],
            },
          ],
        },
        {
          type: "listItem",
          id: "li-ime-2",
          content: [
            {
              type: "paragraph",
              id: "p-ime-li-2",
              content: [{ type: "text", text: "无序项二" }],
            },
          ],
        },
      ],
    },
    {
      type: "orderedList",
      id: "ol-ime-1",
      content: [
        {
          type: "listItem",
          id: "oli-ime-1",
          content: [
            {
              type: "paragraph",
              id: "p-ime-oli-1",
              content: [{ type: "text", text: "有序项一" }],
            },
          ],
        },
      ],
    },
  ],
};

const DOC_DRAG: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "paragraph",
      id: "drag-top-1",
      content: [{ type: "text", text: "顶层块 Alpha" }],
    },
    {
      type: "paragraph",
      id: "drag-top-2",
      content: [{ type: "text", text: "顶层块 Beta" }],
    },
    {
      type: "paragraph",
      id: "drag-top-3",
      content: [{ type: "text", text: "顶层块 Gamma" }],
    },
    {
      type: "callout",
      id: "drag-callout",
      attrs: { kind: "info" },
      content: [
        {
          type: "paragraph",
          id: "drag-inner-1",
          content: [{ type: "text", text: "容器子块 One" }],
        },
        {
          type: "paragraph",
          id: "drag-inner-2",
          content: [{ type: "text", text: "容器子块 Two" }],
        },
        {
          type: "paragraph",
          id: "drag-inner-3",
          content: [{ type: "text", text: "容器子块 Three" }],
        },
      ],
    },
    {
      type: "details",
      id: "drag-details",
      attrs: { summary: "可展开拖拽详情" },
      content: [
        {
          type: "paragraph",
          id: "drag-details-1",
          content: [{ type: "text", text: "详情子块 A" }],
        },
        {
          type: "paragraph",
          id: "drag-details-2",
          content: [{ type: "text", text: "详情子块 B" }],
        },
      ],
    },
  ],
};

const DOC_PASTE: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "paragraph",
      id: "paste-top-p",
      content: [{ type: "text", text: "在此处粘贴富文本或 Markdown" }],
    },
    {
      type: "callout",
      id: "paste-callout-l1",
      attrs: { kind: "info" },
      content: [
        {
          type: "blockquote",
          id: "paste-quote-l2",
          content: [
            {
              type: "details",
              id: "paste-details-l3",
              attrs: { summary: "三层嵌套目标详情" },
              content: [
                {
                  type: "paragraph",
                  id: "paste-deep-p",
                  content: [{ type: "text", text: "深层粘贴目标" }],
                },
              ],
            },
          ],
        },
      ],
    },
  ],
};

const DOC_TABLE: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "paragraph",
      id: "table-intro",
      content: [{ type: "text", text: "表格操作 E2E 夹具" }],
    },
    {
      type: "table",
      id: "e2e-table-1",
      content: [
        {
          type: "tableRow",
          id: "e2e-tr-1",
          content: [
            {
              type: "tableHeader",
              id: "e2e-th-1",
              attrs: { colwidth: [180] },
              content: [
                {
                  type: "paragraph",
                  id: "e2e-th-p1",
                  content: [{ type: "text", text: "列一" }],
                },
              ],
            },
            {
              type: "tableHeader",
              id: "e2e-th-2",
              attrs: { colwidth: [180] },
              content: [
                {
                  type: "paragraph",
                  id: "e2e-th-p2",
                  content: [{ type: "text", text: "列二" }],
                },
              ],
            },
            {
              type: "tableHeader",
              id: "e2e-th-3",
              attrs: { colwidth: [180] },
              content: [
                {
                  type: "paragraph",
                  id: "e2e-th-p3",
                  content: [{ type: "text", text: "列三" }],
                },
              ],
            },
          ],
        },
        {
          type: "tableRow",
          id: "e2e-tr-2",
          content: [
            {
              type: "tableCell",
              id: "e2e-td-21",
              attrs: { colwidth: [180] },
              content: [
                {
                  type: "paragraph",
                  id: "e2e-td-p21",
                  content: [{ type: "text", text: "R2C1" }],
                },
              ],
            },
            {
              type: "tableCell",
              id: "e2e-td-22",
              attrs: { colwidth: [180] },
              content: [
                {
                  type: "paragraph",
                  id: "e2e-td-p22",
                  content: [{ type: "text", text: "R2C2" }],
                },
              ],
            },
            {
              type: "tableCell",
              id: "e2e-td-23",
              attrs: { colwidth: [180] },
              content: [
                {
                  type: "paragraph",
                  id: "e2e-td-p23",
                  content: [{ type: "text", text: "R2C3" }],
                },
              ],
            },
          ],
        },
        {
          type: "tableRow",
          id: "e2e-tr-3",
          content: [
            {
              type: "tableCell",
              id: "e2e-td-31",
              attrs: { colwidth: [180] },
              content: [
                {
                  type: "paragraph",
                  id: "e2e-td-p31",
                  content: [{ type: "text", text: "R3C1" }],
                },
              ],
            },
            {
              type: "tableCell",
              id: "e2e-td-32",
              attrs: { colwidth: [180] },
              content: [
                {
                  type: "paragraph",
                  id: "e2e-td-p32",
                  content: [{ type: "text", text: "R3C2" }],
                },
              ],
            },
            {
              type: "tableCell",
              id: "e2e-td-33",
              attrs: { colwidth: [180] },
              content: [
                {
                  type: "paragraph",
                  id: "e2e-td-p33",
                  content: [{ type: "text", text: "R3C3" }],
                },
              ],
            },
          ],
        },
      ],
    },
  ],
};

const DOC_FIND_REPLACE: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "paragraph",
      id: "p-fr-top",
      content: [{ type: "text", text: "顶部可编辑段落：包含 KDoc 搜索词。" }],
    },
    {
      type: "callout",
      id: READONLY_CALLOUT_ID,
      attrs: { kind: "info" },
      content: [
        {
          type: "paragraph",
          id: "p-fr-ro",
          content: [
            { type: "text", text: "只读提示框中的 KDoc 搜索词应被跳过。" },
          ],
        },
      ],
    },
    {
      type: "details",
      id: "details-fr-collapsed",
      attrs: { summary: "折叠详情目标" },
      content: [
        {
          type: "paragraph",
          id: "p-fr-details",
          content: [
            { type: "text", text: "折叠区块中的 KDoc 搜索词应自动展开。" },
          ],
        },
      ],
    },
    {
      type: "tabs",
      id: "tabs-fr-demo",
      content: [
        {
          type: "tab",
          id: "tab-fr-active",
          attrs: { label: "激活页签" },
          content: [
            {
              type: "paragraph",
              id: "p-fr-tab-active",
              content: [{ type: "text", text: "激活页签说明文本。" }],
            },
          ],
        },
        {
          type: "tab",
          id: "tab-fr-inactive",
          attrs: { label: "隐藏页签" },
          content: [
            {
              type: "paragraph",
              id: "p-fr-tab-inactive",
              content: [
                {
                  type: "text",
                  text: "非激活页签中的 KDoc 搜索词应自动切换页签。",
                },
              ],
            },
          ],
        },
      ],
    },
  ],
};

const DOC_SHADOW_INITIAL: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "shadow-h1",
      attrs: { level: 2 },
      content: [{ type: "text", text: "Shadow DOM 编辑器" }],
    },
    {
      type: "paragraph",
      id: "shadow-p1",
      content: [{ type: "text", text: "Shadow 正文" }],
    },
  ],
};

const DIFF_TWO_WAY_LEFT: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "d2-h1",
      attrs: { level: 2 },
      content: [{ type: "text", text: "两方合并文档" }],
    },
    {
      type: "paragraph",
      id: "d2-p1",
      content: [{ type: "text", text: "左侧原始段落内容" }],
    },
  ],
};

const DIFF_TWO_WAY_RIGHT: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "d2-h1",
      attrs: { level: 2 },
      content: [{ type: "text", text: "两方合并文档" }],
    },
    {
      type: "paragraph",
      id: "d2-p1",
      content: [{ type: "text", text: "右侧修订段落内容" }],
    },
    {
      type: "paragraph",
      id: "d2-p2",
      content: [{ type: "text", text: "右侧新增段落" }],
    },
  ],
};

const DIFF_THREE_WAY_BASE: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "d3-h1",
      attrs: { level: 2 },
      content: [{ type: "text", text: "三方合并演示" }],
    },
    {
      type: "paragraph",
      id: "d3-auto",
      content: [{ type: "text", text: "基线：仅当前修改" }],
    },
    {
      type: "paragraph",
      id: "d3-conflict",
      content: [{ type: "text", text: "基线：冲突段落" }],
    },
    {
      type: "callout",
      id: DIFF_READONLY_ID,
      attrs: { kind: "info" },
      content: [
        {
          type: "paragraph",
          id: "d3-ro-p",
          content: [{ type: "text", text: "基线只读块内容" }],
        },
      ],
    },
  ],
};

const DIFF_THREE_WAY_CURRENT: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "d3-h1",
      attrs: { level: 2 },
      content: [{ type: "text", text: "三方合并演示" }],
    },
    {
      type: "paragraph",
      id: "d3-auto",
      content: [{ type: "text", text: "当前：已补充说明" }],
    },
    {
      type: "paragraph",
      id: "d3-conflict",
      content: [{ type: "text", text: "当前：保留方案 A" }],
    },
    {
      type: "callout",
      id: DIFF_READONLY_ID,
      attrs: { kind: "info" },
      content: [
        {
          type: "paragraph",
          id: "d3-ro-p",
          content: [{ type: "text", text: "基线只读块内容" }],
        },
      ],
    },
  ],
};

const DIFF_THREE_WAY_INCOMING: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "d3-h1",
      attrs: { level: 2 },
      content: [{ type: "text", text: "三方合并演示" }],
    },
    {
      type: "paragraph",
      id: "d3-auto",
      content: [{ type: "text", text: "基线：仅当前修改" }],
    },
    {
      type: "paragraph",
      id: "d3-conflict",
      content: [{ type: "text", text: "传入：采用方案 B" }],
    },
    {
      type: "callout",
      id: DIFF_READONLY_ID,
      attrs: { kind: "info" },
      content: [
        {
          type: "paragraph",
          id: "d3-ro-p",
          content: [{ type: "text", text: "传入篡改只读块" }],
        },
      ],
    },
  ],
};

const DOC_THEME_VISUAL: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "theme-h1",
      attrs: { level: 1 },
      content: [{ type: "text", text: "主题与打印视觉基准" }],
    },
    {
      type: "paragraph",
      id: "theme-p1",
      content: [
        { type: "text", text: "明暗主题切换应同步更新 Light DOM 与 " },
        { type: "text", text: "Shadow DOM", marks: [{ type: "bold" }] },
        { type: "text", text: " 表面 luminance 与 CSS 变量。" },
      ],
    },
    {
      type: "callout",
      id: "theme-callout",
      attrs: { kind: "info" },
      content: [
        {
          type: "paragraph",
          id: "theme-callout-p",
          content: [{ type: "text", text: "提示框表面对比度检查。" }],
        },
      ],
    },
    {
      type: "details",
      id: "theme-details-print",
      attrs: { summary: "打印展开折叠区块" },
      content: [
        {
          type: "paragraph",
          id: "theme-details-body",
          content: [{ type: "text", text: "打印媒体下此段内容必须展开可见。" }],
        },
      ],
    },
  ],
};

const FIND_REPLACE_PERMISSIONS: BlockPermissionConfig = {
  blocks: {
    [READONLY_CALLOUT_ID]: {
      edit: false,
      delete: false,
      move: false,
      insertBefore: false,
      insertAfter: false,
      insertChild: false,
    },
  },
};

function ShadowDomPanel({
  theme,
  isolateTheme,
  readOnly,
  editorElRef,
  onEvent,
}: {
  theme: KdocEditorTheme;
  isolateTheme: boolean;
  readOnly: boolean;
  editorElRef: React.MutableRefObject<KdocEditorElement | null>;
  onEvent: (name: string, detail: unknown) => void;
}) {
  const editorHostRef = useRef<HTMLDivElement>(null);
  const diffHostRef = useRef<HTMLDivElement>(null);
  const diffElRef = useRef<KdocDiffElement | null>(null);
  const onEventRef = useRef(onEvent);
  onEventRef.current = onEvent;

  useEffect(() => {
    defineKdocEditorElement();
    defineKdocDiffElement();

    const editorHost = editorHostRef.current;
    const diffHost = diffHostRef.current;
    if (!editorHost || !diffHost) return;

    const editorEl = document.createElement(
      "kdoc-editor",
    ) as unknown as KdocEditorElement;
    editorEl.setAttribute("data-testid", "wc-kdoc-editor");
    editorEl.setAttribute("theme", theme);
    if (isolateTheme) editorEl.setAttribute("isolate-theme", "");
    if (readOnly) editorEl.setAttribute("readonly", "");
    editorEl.value = DOC_SHADOW_INITIAL;

    const editorEvents = [
      "kdoc-ready",
      "kdoc-change",
      "kdoc-permission-denied",
      "kdoc-import-warnings",
    ];
    const cleanups: Array<() => void> = [];
    for (const evtName of editorEvents) {
      const listener = (ev: Event) => {
        onEventRef.current(evtName, (ev as CustomEvent).detail);
      };
      editorEl.addEventListener(evtName, listener);
      cleanups.push(() => editorEl.removeEventListener(evtName, listener));
    }
    editorHost.replaceChildren(editorEl);
    editorElRef.current = editorEl;

    const diffEl = document.createElement(
      "kdoc-diff",
    ) as unknown as KdocDiffElement;
    diffEl.setAttribute("data-testid", "wc-kdoc-diff");
    diffEl.setAttribute("theme", theme);
    diffEl.setAttribute("mode", "merge");
    diffEl.base = {
      format: "kdoc",
      label: "基线",
      content: DIFF_THREE_WAY_BASE,
    };
    diffEl.left = {
      format: "kdoc",
      label: "当前",
      content: DIFF_THREE_WAY_CURRENT,
    };
    diffEl.right = {
      format: "kdoc",
      label: "传入",
      content: DIFF_THREE_WAY_INCOMING,
    };
    diffEl.readonlyBlockIds = [DIFF_READONLY_ID];

    const diffEvents = [
      "kdoc-diff-decision-change",
      "kdoc-three-way-decision-change",
      "kdoc-diff-mode-change",
    ];
    for (const evtName of diffEvents) {
      const listener = (ev: Event) => {
        onEventRef.current(evtName, (ev as CustomEvent).detail);
      };
      diffEl.addEventListener(evtName, listener);
      cleanups.push(() => diffEl.removeEventListener(evtName, listener));
    }
    diffHost.replaceChildren(diffEl);
    diffElRef.current = diffEl;

    return () => {
      for (const fn of cleanups) fn();
      editorElRef.current = null;
      diffElRef.current = null;
      editorHost.replaceChildren();
      diffHost.replaceChildren();
    };
    // Mount once; theme/isolateTheme/readOnly sync in the effect below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const editorEl = editorElRef.current;
    if (editorEl) {
      editorEl.setAttribute("theme", theme);
      if (isolateTheme) {
        editorEl.setAttribute("isolate-theme", "");
      } else {
        editorEl.removeAttribute("isolate-theme");
      }
      if (readOnly) {
        editorEl.setAttribute("readonly", "");
      } else {
        editorEl.removeAttribute("readonly");
      }
    }
    const diffEl = diffElRef.current;
    if (diffEl) {
      diffEl.setAttribute("theme", theme);
    }
  }, [editorElRef, isolateTheme, readOnly, theme]);

  return (
    <div className="e2e-grid">
      <section className="e2e-panel">
        <h2 className="e2e-section-title">&lt;kdoc-editor&gt; (Shadow DOM)</h2>
        <div ref={editorHostRef} />
      </section>
      <section className="e2e-panel">
        <h2 className="e2e-section-title">&lt;kdoc-diff&gt; (Shadow DOM)</h2>
        <div ref={diffHostRef} />
      </section>
    </div>
  );
}

function ShadowEditorOnly({
  theme,
  editorElRef,
}: {
  theme: KdocEditorTheme;
  editorElRef: React.MutableRefObject<KdocEditorElement | null>;
}) {
  const hostRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    defineKdocEditorElement();
    const host = hostRef.current;
    if (!host) return;
    const editorEl = document.createElement(
      "kdoc-editor",
    ) as unknown as KdocEditorElement;
    editorEl.setAttribute("data-testid", "wc-theme-editor");
    editorEl.setAttribute("theme", theme);
    editorEl.value = DOC_SHADOW_INITIAL;
    host.replaceChildren(editorEl);
    editorElRef.current = editorEl;
    return () => {
      editorElRef.current = null;
      host.replaceChildren();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    editorElRef.current?.setAttribute("theme", theme);
  }, [editorElRef, theme]);

  return <div ref={hostRef} />;
}

export function E2eHarness({ scenario }: { scenario: string }) {
  const editorRef = useRef<KdocEditorHandle | null>(null);
  const shadowEditorRef = useRef<KdocEditorElement | null>(null);
  const shadowEventsRef = useRef<ShadowEventEntry[]>([]);
  const diffStatusRef = useRef<E2eDiffStatus | null>(null);

  const [theme, setTheme] = useState<KdocEditorTheme>("light");
  const [isolateTheme, setIsolateTheme] = useState(false);
  const [shadowReadOnly, setShadowReadOnly] = useState(false);
  const [shadowEvents, setShadowEvents] = useState<ShadowEventEntry[]>([]);
  const [diffMode, setDiffMode] = useState<"two-way" | "three-way">(
    "three-way",
  );
  const [twoWayDecisions, setTwoWayDecisions] =
    useState<KdocDiffMergeDecisions>({});
  const [threeWayDecisions, setThreeWayDecisions] =
    useState<KdocThreeWayMergeDecisions>({});
  const [diffStatus, setDiffStatus] = useState<E2eDiffStatus | null>(null);

  const recordShadowEvent = (name: string, detail: unknown) => {
    const entry: ShadowEventEntry = { name, detail, timestamp: Date.now() };
    shadowEventsRef.current = [...shadowEventsRef.current, entry];
    setShadowEvents(shadowEventsRef.current);
  };

  useEffect(() => {
    diffStatusRef.current = diffStatus;
  }, [diffStatus]);

  useEffect(() => {
    window.__kdocE2e = {
      getKdoc: () => {
        if (editorRef.current) return editorRef.current.getKdoc();
        if (shadowEditorRef.current) {
          try {
            return shadowEditorRef.current.getKdoc();
          } catch {
            return null;
          }
        }
        return null;
      },
      getJSON: () => {
        if (editorRef.current) return editorRef.current.getJSON();
        if (shadowEditorRef.current) return shadowEditorRef.current.getJSON();
        return null;
      },
      getHandle: () => editorRef.current,
      getDiffStatus: () => diffStatusRef.current,
      getShadowEvents: () => shadowEventsRef.current,
      getValidateResult: () => {
        const doc = window.__kdocE2e?.getKdoc();
        if (!doc) return null;
        return validateKdocDocument(doc);
      },
    };
    return () => {
      delete window.__kdocE2e;
    };
  }, []);

  const initialDoc = useMemo(() => {
    switch (scenario) {
      case "editor-ime":
        return DOC_IME;
      case "editor-drag":
        return DOC_DRAG;
      case "editor-paste":
        return DOC_PASTE;
      case "editor-table":
        return DOC_TABLE;
      case "find-replace-diff":
        return DOC_FIND_REPLACE;
      case "theme-visual":
        return DOC_THEME_VISUAL;
      default:
        return DOC_IME;
    }
  }, [scenario]);

  const handleMergeAndValidate = () => {
    try {
      if (diffMode === "two-way") {
        const diff = buildKdocDocumentDiff(
          DIFF_TWO_WAY_LEFT,
          DIFF_TWO_WAY_RIGHT,
        );
        const merged = mergeKdocDiff(
          DIFF_TWO_WAY_LEFT,
          DIFF_TWO_WAY_RIGHT,
          diff,
          twoWayDecisions,
        );
        const result = validateKdocDocument(merged);
        if (!result.ok) {
          setDiffStatus({
            ok: false,
            mode: "two-way",
            mergedDoc: null,
            message: `KDoc V1 校验失败：${result.issues[0]?.message ?? "unknown"}`,
          });
          return;
        }
        setDiffStatus({
          ok: true,
          mode: "two-way",
          mergedDoc: result.value,
          message: `2-Way 合并成功且通过 KDoc V1 校验（${result.value.content.length} 块）`,
        });
      } else {
        const diff = buildKdocThreeWayDiff(
          DIFF_THREE_WAY_BASE,
          DIFF_THREE_WAY_CURRENT,
          DIFF_THREE_WAY_INCOMING,
          { readonlyBlockIds: [DIFF_READONLY_ID] },
        );
        const merged = mergeKdocThreeWay(
          DIFF_THREE_WAY_BASE,
          DIFF_THREE_WAY_CURRENT,
          DIFF_THREE_WAY_INCOMING,
          diff,
          threeWayDecisions,
          { unresolvedConflictPolicy: "throw" },
        );
        const result = validateKdocDocument(merged);
        if (!result.ok) {
          setDiffStatus({
            ok: false,
            mode: "three-way",
            mergedDoc: null,
            message: `KDoc V1 校验失败：${result.issues[0]?.message ?? "unknown"}`,
          });
          return;
        }
        setDiffStatus({
          ok: true,
          mode: "three-way",
          mergedDoc: result.value,
          message: `3-Way 合并成功且通过 KDoc V1 校验（${result.value.content.length} 块）`,
        });
      }
    } catch (err) {
      setDiffStatus({
        ok: false,
        mode: diffMode,
        mergedDoc: null,
        message: err instanceof Error ? err.message : "合并失败",
      });
    }
  };

  return (
    <div
      className="e2e-shell"
      data-theme={theme}
      data-e2e-scenario={scenario}
      data-testid="e2e-shell"
    >
      <div className="e2e-toolbar">
        <strong>E2E Harness: {scenario}</strong>
        <button
          type="button"
          data-testid="e2e-theme-toggle"
          onClick={() =>
            setTheme((prev) => (prev === "light" ? "dark" : "light"))
          }
        >
          主题：{theme}
        </button>
        {scenario === "shadow-dom" && (
          <>
            <button
              type="button"
              data-testid="e2e-isolate-toggle"
              className={isolateTheme ? "is-active" : ""}
              onClick={() => setIsolateTheme((prev) => !prev)}
            >
              isolate-theme: {String(isolateTheme)}
            </button>
            <button
              type="button"
              data-testid="e2e-readonly-toggle"
              className={shadowReadOnly ? "is-active" : ""}
              onClick={() => setShadowReadOnly((prev) => !prev)}
            >
              readonly: {String(shadowReadOnly)}
            </button>
          </>
        )}
        {scenario === "find-replace-diff" && (
          <>
            <button
              type="button"
              data-testid="e2e-diff-mode-two-way"
              className={diffMode === "two-way" ? "is-active" : ""}
              onClick={() => {
                setDiffMode("two-way");
                setDiffStatus(null);
              }}
            >
              2-Way
            </button>
            <button
              type="button"
              data-testid="e2e-diff-mode-three-way"
              className={diffMode === "three-way" ? "is-active" : ""}
              onClick={() => {
                setDiffMode("three-way");
                setDiffStatus(null);
              }}
            >
              3-Way
            </button>
            <button
              type="button"
              data-testid="e2e-diff-merge-validate"
              onClick={handleMergeAndValidate}
            >
              合并并校验 KDoc V1
            </button>
          </>
        )}
      </div>

      {(scenario === "editor-ime" ||
        scenario === "editor-drag" ||
        scenario === "editor-paste" ||
        scenario === "editor-table") && (
        <section className="e2e-panel" data-testid="e2e-editor-panel">
          <KdocEditor
            ref={editorRef}
            value={initialDoc}
            valueFormat="kdoc"
            variant="block"
            theme={theme}
          />
        </section>
      )}

      {scenario === "shadow-dom" && (
        <>
          <ShadowDomPanel
            theme={theme}
            isolateTheme={isolateTheme}
            readOnly={shadowReadOnly}
            editorElRef={shadowEditorRef}
            onEvent={recordShadowEvent}
          />
          <pre className="e2e-event-log" data-testid="e2e-shadow-events">
            {shadowEvents.map((e) => `${e.name}`).join("\n") || "(no events)"}
          </pre>
        </>
      )}

      {scenario === "find-replace-diff" && (
        <div className="e2e-grid">
          <section className="e2e-panel" data-testid="e2e-editor-panel">
            <h2 className="e2e-section-title">查找与替换（含只读块）</h2>
            <KdocEditor
              ref={editorRef}
              value={initialDoc}
              valueFormat="kdoc"
              variant="block"
              theme={theme}
              blockPermissions={FIND_REPLACE_PERMISSIONS}
            />
          </section>
          <section className="e2e-panel" data-testid="e2e-diff-panel">
            <h2 className="e2e-section-title">
              文档语义合并（{diffMode === "two-way" ? "2-Way" : "3-Way"}）
            </h2>
            {diffMode === "two-way" ? (
              <KdocDiffView
                left={{
                  format: "kdoc",
                  label: "左侧",
                  content: DIFF_TWO_WAY_LEFT,
                }}
                right={{
                  format: "kdoc",
                  label: "右侧",
                  content: DIFF_TWO_WAY_RIGHT,
                }}
                mode="merge"
                decisions={twoWayDecisions}
                onDecisionChange={(next) => setTwoWayDecisions(next)}
                theme={theme}
              />
            ) : (
              <KdocDiffView
                base={{
                  format: "kdoc",
                  label: "基线",
                  content: DIFF_THREE_WAY_BASE,
                }}
                left={{
                  format: "kdoc",
                  label: "当前",
                  content: DIFF_THREE_WAY_CURRENT,
                }}
                right={{
                  format: "kdoc",
                  label: "传入",
                  content: DIFF_THREE_WAY_INCOMING,
                }}
                readonlyBlockIds={[DIFF_READONLY_ID]}
                mode="merge"
                threeWayDecisions={threeWayDecisions}
                onThreeWayDecisionChange={(next) => setThreeWayDecisions(next)}
                theme={theme}
              />
            )}
            {diffStatus && (
              <p
                className={`e2e-status ${diffStatus.ok ? "is-ok" : "is-err"}`}
                data-testid="e2e-diff-status"
              >
                {diffStatus.message}
              </p>
            )}
          </section>
        </div>
      )}

      {scenario === "theme-visual" && (
        <div className="e2e-grid">
          <section className="e2e-panel" data-testid="e2e-light-dom-panel">
            <h2 className="e2e-section-title">Light DOM &lt;KdocEditor&gt;</h2>
            <KdocEditor
              ref={editorRef}
              value={initialDoc}
              valueFormat="kdoc"
              variant="block"
              theme={theme}
            />
          </section>
          <section className="e2e-panel" data-testid="e2e-shadow-dom-panel">
            <h2 className="e2e-section-title">
              Shadow DOM &lt;kdoc-editor&gt;
            </h2>
            <ShadowEditorOnly theme={theme} editorElRef={shadowEditorRef} />
          </section>
          <section className="e2e-panel" data-testid="e2e-diff-theme-panel">
            <h2 className="e2e-section-title">&lt;KdocDiffView&gt;</h2>
            <KdocDiffView
              left={{
                format: "kdoc",
                label: "左侧",
                content: DIFF_TWO_WAY_LEFT,
              }}
              right={{
                format: "kdoc",
                label: "右侧",
                content: DIFF_TWO_WAY_RIGHT,
              }}
              theme={theme}
            />
          </section>
        </div>
      )}
    </div>
  );
}
