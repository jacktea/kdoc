import { useEffect, useMemo, useState } from "react";
import * as Y from "yjs";
import { KdocEditor } from "@jacktea/kdoc-editor";
import {
  createInMemoryCollabHub,
  createInMemoryCollabTransport,
  createKdocCollab,
  type KdocCollabBinding,
  type KdocCollabConnectionStatus,
  type KdocCollabPeerState,
  type KdocCollabTransport,
} from "@jacktea/kdoc-collab";
import {
  kdocToTiptap,
  validateKdocDocument,
  type KDocDocument,
  type KDocNode,
  type TiptapNode,
} from "@jacktea/kdoc-tiptap";

const INITIAL_COLLAB_DOC: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "collab-h1",
      attrs: { level: 1 },
      content: [{ type: "text", text: "实时协同编辑演练场（Yjs CRDT）" }],
    },
    {
      type: "paragraph",
      id: "collab-p1",
      content: [
        {
          type: "text",
          text: "在左侧 Alice 或右侧 Bob 窗口编辑正文，修改会通过 Yjs 实时同步并展示远端光标与块级聚焦态。",
        },
      ],
    },
    {
      type: "callout",
      id: "collab-callout",
      attrs: { kind: "info" },
      content: [
        {
          type: "paragraph",
          id: "collab-p2",
          content: [
            {
              type: "text",
              text: "提示：点击双方“离线”按钮后可同时拆分或编辑段落，再点击“同步/重连”观察确定性收敛。",
            },
          ],
        },
      ],
    },
  ],
};

function tiptapNodeToYElement(node: TiptapNode): Y.XmlElement {
  const el = new Y.XmlElement(node.type);
  if (node.attrs) {
    for (const [key, value] of Object.entries(node.attrs)) {
      if (value !== undefined && value !== null) {
        // y-prosemirror stores raw JSON attr values (numbers, booleans, strings).
        el.setAttribute(key, value as never);
      }
    }
  }
  if (Array.isArray(node.content) && node.content.length > 0) {
    const children: Array<Y.XmlElement | Y.XmlText> = [];
    for (const child of node.content) {
      if (child.type === "text") {
        const yt = new Y.XmlText();
        const markAttrs: Record<string, unknown> = {};
        if (Array.isArray(child.marks)) {
          for (const mark of child.marks) {
            markAttrs[mark.type] =
              "attrs" in mark && mark.attrs ? mark.attrs : {};
          }
        }
        yt.insert(
          0,
          child.text ?? "",
          Object.keys(markAttrs).length > 0 ? markAttrs : undefined,
        );
        children.push(yt);
      } else {
        children.push(tiptapNodeToYElement(child));
      }
    }
    el.insert(0, children);
  }
  return el;
}

function seedFragmentFromKdoc(
  doc: Y.Doc,
  fragment: Y.XmlFragment,
  kdocDoc: KDocDocument,
): void {
  if (fragment.length > 0) return;
  const converted = kdocToTiptap(kdocDoc);
  if (!converted.ok) return;
  doc.transact((tr) => {
    tr.meta.set("addToHistory", false);
    const nodes = (converted.value.content ?? []).map(tiptapNodeToYElement);
    fragment.insert(0, nodes);
  });
}

function collectIds(doc: KDocDocument): string[] {
  const ids: string[] = [];
  const walk = (node: KDocNode) => {
    if (typeof node.id === "string" && node.id.length > 0) {
      ids.push(node.id);
    }
    node.content?.forEach(walk);
  };
  doc.content.forEach(walk);
  return ids;
}

interface CollabSession {
  alice: KdocCollabBinding;
  bob: KdocCollabBinding;
  aliceTransport: KdocCollabTransport;
  bobTransport: KdocCollabTransport;
}

export interface CollabDemoPanelProps {
  theme: "light" | "dark";
}

interface CollabDemoWindowBridge {
  __kdocCollabDemo?: {
    getAliceKdoc: () => KDocDocument;
    getBobKdoc: () => KDocDocument;
    validateAlice: () => ReturnType<typeof validateKdocDocument>;
    validateBob: () => ReturnType<typeof validateKdocDocument>;
  };
}

export function CollabDemoPanel({ theme }: CollabDemoPanelProps) {
  const [session, setSession] = useState<CollabSession | null>(null);
  const [aliceStatus, setAliceStatus] =
    useState<KdocCollabConnectionStatus>("connected");
  const [bobStatus, setBobStatus] =
    useState<KdocCollabConnectionStatus>("connected");
  const [alicePeers, setAlicePeers] = useState<KdocCollabPeerState[]>([]);
  const [bobPeers, setBobPeers] = useState<KdocCollabPeerState[]>([]);
  const [aliceDoc, setAliceDoc] = useState<KDocDocument>(INITIAL_COLLAB_DOC);
  const [bobDoc, setBobDoc] = useState<KDocDocument>(INITIAL_COLLAB_DOC);
  const [repairedCount, setRepairedCount] = useState(0);
  const [healedCount, setHealedCount] = useState(0);

  useEffect(() => {
    const hub = createInMemoryCollabHub();
    const aliceDocY = new Y.Doc();
    const bobDocY = new Y.Doc();

    const alice = createKdocCollab({
      doc: aliceDocY,
      user: { id: "u-alice", name: "Alice", color: "#1a5e48" },
      onBlockIdRepaired: (ids) => setRepairedCount((c) => c + ids.length),
      onInvariantHealed: (evs) => setHealedCount((c) => c + evs.length),
    });
    const bob = createKdocCollab({
      doc: bobDocY,
      user: { id: "u-bob", name: "Bob", color: "#2563eb" },
      onBlockIdRepaired: (ids) => setRepairedCount((c) => c + ids.length),
      onInvariantHealed: (evs) => setHealedCount((c) => c + evs.length),
    });

    seedFragmentFromKdoc(alice.doc, alice.fragment, INITIAL_COLLAB_DOC);

    const aliceTransport = createInMemoryCollabTransport(hub, {
      doc: alice.doc,
      awareness: alice.awareness,
      onStatusChange: setAliceStatus,
    });
    const bobTransport = createInMemoryCollabTransport(hub, {
      doc: bob.doc,
      awareness: bob.awareness,
      onStatusChange: setBobStatus,
    });

    setAliceStatus(aliceTransport.status);
    setBobStatus(bobTransport.status);
    const unsubAlicePresence = alice.subscribePresence(setAlicePeers);
    const unsubBobPresence = bob.subscribePresence(setBobPeers);

    setSession({ alice, bob, aliceTransport, bobTransport });

    return () => {
      unsubAlicePresence();
      unsubBobPresence();
      aliceTransport.destroy();
      bobTransport.destroy();
      alice.destroy();
      bob.destroy();
      aliceDocY.destroy();
      bobDocY.destroy();
    };
  }, []);

  const metrics = useMemo(() => {
    const aliceValidation = validateKdocDocument(aliceDoc);
    const bobValidation = validateKdocDocument(bobDoc);
    const aliceIds = collectIds(aliceDoc);
    const bobIds = collectIds(bobDoc);
    const aliceDupes = aliceIds.length - new Set(aliceIds).size;
    const bobDupes = bobIds.length - new Set(bobIds).size;
    const converged = JSON.stringify(aliceDoc) === JSON.stringify(bobDoc);
    const valid = aliceValidation.ok && bobValidation.ok;
    return {
      converged,
      valid,
      aliceIds,
      bobIds,
      aliceDupes,
      bobDupes,
      aliceValidation,
      bobValidation,
    };
  }, [aliceDoc, bobDoc]);

  useEffect(() => {
    const win = window as unknown as CollabDemoWindowBridge;
    win.__kdocCollabDemo = {
      getAliceKdoc: () => aliceDoc,
      getBobKdoc: () => bobDoc,
      validateAlice: () => validateKdocDocument(aliceDoc),
      validateBob: () => validateKdocDocument(bobDoc),
    };
    return () => {
      delete win.__kdocCollabDemo;
    };
  }, [aliceDoc, bobDoc]);

  const toggleAlice = () => {
    if (!session) return;
    if (aliceStatus === "connected") {
      session.aliceTransport.disconnect();
    } else {
      session.aliceTransport.connect();
    }
  };

  const toggleBob = () => {
    if (!session) return;
    if (bobStatus === "connected") {
      session.bobTransport.disconnect();
    } else {
      session.bobTransport.connect();
    }
  };

  const syncAll = () => {
    if (!session) return;
    session.aliceTransport.connect();
    session.bobTransport.connect();
  };

  const peerSummary =
    alicePeers.length >= bobPeers.length ? alicePeers : bobPeers;

  return (
    <section className="pg-panel pg-collab-panel" data-testid="pg-collab-panel">
      <div className="pg-demo-bar">
        <div className="pg-collab-status-row">
          <span
            className={`pg-collab-badge${
              metrics.converged && metrics.valid ? " is-ok" : " is-warn"
            }`}
            data-testid="pg-collab-convergence-badge"
            data-converged={String(metrics.converged)}
            data-valid={String(metrics.valid)}
            data-duplicate-ids={String(metrics.aliceDupes + metrics.bobDupes)}
          >
            {metrics.converged && metrics.valid
              ? `已收敛 · KDoc V1 合法 (${metrics.aliceIds.length} 块, 0 重复)`
              : metrics.converged
                ? "已收敛 · 校验待修复"
                : "离线分叉 / 同步中"}
          </span>

          <span className="pg-collab-presence" data-testid="pg-collab-presence">
            {peerSummary.map((peer) => (
              <span key={peer.clientId} className="pg-collab-peer-chip">
                <span
                  className="pg-collab-peer-dot"
                  style={{ backgroundColor: peer.user.color }}
                />
                {peer.user.name}
                {peer.activeBlockId ? ` (${peer.activeBlockId})` : ""}
              </span>
            ))}
          </span>
        </div>

        <div className="pg-demo-actions">
          <span className="pg-collab-meta">
            ID 自愈：{repairedCount} · 不变量自愈：{healedCount}
          </span>
          <button
            type="button"
            data-testid="pg-collab-sync-all"
            onClick={syncAll}
          >
            同步 / 重连
          </button>
        </div>
      </div>

      {session ? (
        <div className="pg-collab-grid">
          <article
            className="pg-collab-pane"
            data-testid="pg-collab-alice-pane"
          >
            <header className="pg-collab-pane-header">
              <div className="pg-collab-pane-title">
                <span
                  className="pg-collab-peer-dot"
                  style={{ backgroundColor: "#1a5e48" }}
                />
                <strong>Alice</strong>
                <span
                  className={`pg-collab-conn-pill is-${aliceStatus}`}
                  data-testid="pg-collab-alice-status"
                >
                  {aliceStatus === "connected" ? "在线" : "离线"}
                </span>
              </div>
              <button
                type="button"
                data-testid="pg-collab-alice-toggle"
                onClick={toggleAlice}
              >
                {aliceStatus === "connected" ? "断开 Alice" : "重连 Alice"}
              </button>
            </header>
            <div className="pg-collab-editor-wrap">
              <KdocEditor
                defaultValue={INITIAL_COLLAB_DOC}
                variant="block"
                theme={theme}
                externalExtensions={session.alice.externalExtensions}
                onKdocChange={setAliceDoc}
              />
            </div>
          </article>

          <article className="pg-collab-pane" data-testid="pg-collab-bob-pane">
            <header className="pg-collab-pane-header">
              <div className="pg-collab-pane-title">
                <span
                  className="pg-collab-peer-dot"
                  style={{ backgroundColor: "#2563eb" }}
                />
                <strong>Bob</strong>
                <span
                  className={`pg-collab-conn-pill is-${bobStatus}`}
                  data-testid="pg-collab-bob-status"
                >
                  {bobStatus === "connected" ? "在线" : "离线"}
                </span>
              </div>
              <button
                type="button"
                data-testid="pg-collab-bob-toggle"
                onClick={toggleBob}
              >
                {bobStatus === "connected" ? "断开 Bob" : "重连 Bob"}
              </button>
            </header>
            <div className="pg-collab-editor-wrap">
              <KdocEditor
                defaultValue={INITIAL_COLLAB_DOC}
                variant="block"
                theme={theme}
                externalExtensions={session.bob.externalExtensions}
                onKdocChange={setBobDoc}
              />
            </div>
          </article>
        </div>
      ) : (
        <div className="pg-collab-loading">正在初始化协同编辑会话…</div>
      )}
    </section>
  );
}
