import { useMemo, useRef, useState } from "react";
import { KdocEditor, type KdocEditorHandle } from "@jacktea/kdoc-editor";
import type { KDocNode } from "@jacktea/kdoc-tiptap";
import {
  resolveBlockPermissions,
  type BlockPermissionBits,
  type BlockPermissionConfig,
  type BlockPermissionPreset,
} from "@jacktea/kdoc-tiptap/permissions";
import { PERMISSION_DEMO_DOC } from "../data/fixtures.ts";

const PERMISSION_BIT_KEYS: readonly (keyof BlockPermissionBits)[] = [
  "edit",
  "delete",
  "move",
  "insertBefore",
  "insertAfter",
  "insertChild",
];

const BIT_LABELS: Record<keyof BlockPermissionBits, string> = {
  edit: "edit",
  delete: "delete",
  move: "move",
  insertBefore: "insertBefore",
  insertAfter: "insertAfter",
  insertChild: "insertChild",
};

interface BlockEntry {
  id: string;
  type: string;
  label: string;
  depth: number;
}

interface DeniedLogEntry {
  id: number;
  time: string;
  action: string;
  blockId: string | null;
  requiredPermission: string;
  source: string;
  reason: string;
}

function collectBlocks(nodes: readonly KDocNode[], depth = 0): BlockEntry[] {
  const result: BlockEntry[] = [];
  for (const node of nodes) {
    if (node.id) {
      const label =
        node.type === "callout"
          ? "Callout 容器"
          : node.type === "heading"
            ? "标题"
            : node.id;
      result.push({ id: node.id, type: node.type, label, depth });
    }
    if (Array.isArray(node.content)) {
      result.push(...collectBlocks(node.content, depth + 1));
    }
  }
  return result;
}

function createAllBits(value: boolean): BlockPermissionBits {
  return {
    edit: value,
    delete: value,
    move: value,
    insertBefore: value,
    insertAfter: value,
    insertChild: value,
  };
}

function buildDefaultState(): Record<string, BlockPermissionBits> {
  return {
    "perm-callout": {
      edit: false,
      delete: false,
      move: false,
      insertBefore: true,
      insertAfter: true,
      insertChild: false,
    },
  };
}

export interface PermissionsDebuggerPanelProps {
  theme: "light" | "dark";
}

export function PermissionsDebuggerPanel({
  theme,
}: PermissionsDebuggerPanelProps) {
  const editorRef = useRef<KdocEditorHandle>(null);
  const logSeqRef = useRef(0);
  const blocks = useMemo(() => collectBlocks(PERMISSION_DEMO_DOC.content), []);
  const [defaultPermission, setDefaultPermission] =
    useState<BlockPermissionPreset>("editable");
  const [overrides, setOverrides] =
    useState<Record<string, BlockPermissionBits>>(buildDefaultState);
  const [logs, setLogs] = useState<DeniedLogEntry[]>([]);

  const permissionConfig = useMemo<BlockPermissionConfig>(
    () => ({
      defaultPermission,
      blocks: overrides,
    }),
    [defaultPermission, overrides],
  );

  const effectivePermissions = useMemo(
    () => resolveBlockPermissions(PERMISSION_DEMO_DOC, permissionConfig),
    [permissionConfig],
  );

  const getEffectiveDisplayBits = (blockId: string): BlockPermissionBits =>
    effectivePermissions[blockId] ??
    createAllBits(defaultPermission === "editable");

  const handleToggleBit = (blockId: string, bit: keyof BlockPermissionBits) => {
    const currentEffective = getEffectiveDisplayBits(blockId);
    setOverrides((prev) => ({
      ...prev,
      [blockId]: {
        ...currentEffective,
        ...(prev[blockId] ?? {}),
        [bit]: !currentEffective[bit],
      },
    }));
  };

  const applyPreset = (
    preset:
      "all-editable" | "callout-readonly" | "whitelist" | "container-lock",
  ) => {
    if (preset === "all-editable") {
      setDefaultPermission("editable");
      setOverrides({});
      return;
    }
    if (preset === "callout-readonly") {
      setDefaultPermission("editable");
      setOverrides(buildDefaultState());
      return;
    }
    if (preset === "whitelist") {
      setDefaultPermission("readonly");
      setOverrides({
        "perm-editable": createAllBits(true),
      });
      return;
    }
    setDefaultPermission("editable");
    setOverrides({
      "perm-callout": {
        edit: true,
        delete: false,
        move: false,
        insertBefore: true,
        insertAfter: true,
        insertChild: false,
      },
    });
  };

  return (
    <div className="pg-panel">
      <div
        className="pg-demo-bar"
        role="toolbar"
        aria-label="块权限调试策略预设"
      >
        <span className="pg-bar-label">策略预设：</span>
        <button type="button" onClick={() => applyPreset("callout-readonly")}>
          Callout 只读
        </button>
        <button type="button" onClick={() => applyPreset("whitelist")}>
          白名单模式（默认只读）
        </button>
        <button type="button" onClick={() => applyPreset("container-lock")}>
          容器禁插子块
        </button>
        <button type="button" onClick={() => applyPreset("all-editable")}>
          全部可编辑
        </button>
        <span className="pg-sep" />
        <button
          type="button"
          className="is-active"
          onClick={() => editorRef.current?.openFindReplace("replace")}
        >
          触发查找替换（验证只读跳过）
        </button>
        <button type="button" onClick={() => setLogs([])}>
          清空日志
        </button>
      </div>

      <div className="pg-split-layout pg-perm-layout">
        <div className="pg-side-stack">
          <section className="pg-card">
            <div className="pg-card-head">
              <h2>6 位块权限矩阵</h2>
              <span className="pg-pill">default: {defaultPermission}</span>
            </div>
            <p className="pg-perm-hint">
              提示：在容器内部新增子块需同时开启父容器 <code>insertChild</code>{" "}
              与目标块的 <code>insertBefore</code> / <code>insertAfter</code>。
            </p>
            <div className="pg-perm-matrix">
              {blocks.map((block) => {
                const bits = getEffectiveDisplayBits(block.id);
                return (
                  <div
                    key={block.id}
                    className="pg-perm-row"
                    style={{ paddingLeft: `${block.depth * 14 + 8}px` }}
                  >
                    <div className="pg-perm-block-meta">
                      <code>{block.id}</code>
                      <span className="pg-muted">
                        {block.type} · {block.label}
                      </span>
                    </div>
                    <div className="pg-perm-bits">
                      {PERMISSION_BIT_KEYS.map((bit) => (
                        <label
                          key={bit}
                          className={`pg-bit-toggle${bits[bit] ? " is-on" : ""}`}
                        >
                          <input
                            type="checkbox"
                            checked={bits[bit]}
                            onChange={() => handleToggleBit(block.id, bit)}
                          />
                          <span>{BIT_LABELS[bit]}</span>
                        </label>
                      ))}
                    </div>
                  </div>
                );
              })}
            </div>
          </section>

          <section className="pg-card">
            <div className="pg-card-head">
              <h2>onPermissionDenied 实时拦截日志</h2>
              <span className="pg-pill">{logs.length} 条</span>
            </div>
            {logs.length === 0 ? (
              <p className="pg-muted">
                在右侧编辑器中尝试编辑、删除或移动受限块，拦截事件将实时记录在此。
              </p>
            ) : (
              <ul className="pg-log-list">
                {logs.map((entry) => (
                  <li key={entry.id}>
                    <div className="pg-diag-meta">
                      <span className="pg-layer-tag is-authoring">
                        {entry.action}
                      </span>
                      <code>block={entry.blockId ?? "root"}</code>
                      <code>req={entry.requiredPermission}</code>
                      <span className="pg-muted">{entry.source}</span>
                      <span className="pg-muted">{entry.time}</span>
                    </div>
                    <p className="pg-diag-msg">{entry.reason}</p>
                  </li>
                ))}
              </ul>
            )}
          </section>
        </div>

        <section className="pg-card">
          <div className="pg-card-head">
            <h2>受控编辑器沙盒</h2>
            <span className="pg-muted">搜索「KDoc」测试替换跳过</span>
          </div>
          <KdocEditor
            ref={editorRef}
            defaultValue={PERMISSION_DEMO_DOC}
            variant="block"
            theme={theme}
            blockPermissions={permissionConfig}
            onPermissionDenied={(ev) => {
              logSeqRef.current += 1;
              const entry: DeniedLogEntry = {
                id: logSeqRef.current,
                time: new Date().toLocaleTimeString(),
                action: ev.action,
                blockId: ev.blockId,
                requiredPermission: ev.requiredPermission,
                source: ev.source,
                reason: ev.reason,
              };
              setLogs((prev) => [entry, ...prev].slice(0, 40));
            }}
          />
        </section>
      </div>
    </div>
  );
}
