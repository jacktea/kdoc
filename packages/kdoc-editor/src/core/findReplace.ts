// 权限感知的文档内查找与替换引擎（M2.4 / #15）。
// 全部高亮、配置变更与匹配步进事务显式 `addToHistory: false`，绝不污染撤销栈；
// 替换操作联动 `canEditBlockAt`，只读块自动跳过并反馈精确统计。
import type { Editor } from "@tiptap/core";
import type { Node as ProseMirrorNode } from "@tiptap/pm/model";
import { Plugin, type EditorState } from "@tiptap/pm/state";
import { getSharedPluginKey } from "./pluginKeyRegistry.ts";
import { Decoration, DecorationSet, type EditorView } from "@tiptap/pm/view";
import {
  canEditBlockAt,
  getBlockPermissionVersion,
} from "./blockPermission.ts";
import { revealDetailsElement } from "./detailsNodeView.ts";
import { revealTabSection } from "./tabsNodeView.ts";

export const MAX_FIND_REGEX_LENGTH = 256;
export const MAX_FIND_MATCHES = 5000;

export type FindReplaceErrorCode =
  "invalid_regex" | "unsafe_regex" | "pattern_too_long";

export interface FindReplaceError {
  code: FindReplaceErrorCode;
  message: string;
}

export interface FindReplaceQueryOptions {
  query: string;
  matchCase?: boolean;
  wholeWord?: boolean;
  useRegex?: boolean;
}

export type FindReplaceCompileResult =
  | { ok: true; regex: RegExp }
  | { ok: false; code: FindReplaceErrorCode; message: string };

export interface FindReplaceMatch {
  index: number;
  from: number;
  to: number;
  blockPos: number;
  blockId: string | null;
  text: string;
  editable: boolean;
}

export interface FindReplaceScanResult {
  matches: FindReplaceMatch[];
  truncated: boolean;
  error: FindReplaceError | null;
  readonlyCount: number;
}

export interface FindReplacePluginState {
  active: boolean;
  query: string;
  replacement: string;
  matchCase: boolean;
  wholeWord: boolean;
  useRegex: boolean;
  matches: FindReplaceMatch[];
  activeIndex: number;
  truncated: boolean;
  error: FindReplaceError | null;
  readonlyCount: number;
  permissionVersion: number;
}

export interface FindReplaceMetaPatch {
  active?: boolean;
  query?: string;
  replacement?: string;
  matchCase?: boolean;
  wholeWord?: boolean;
  useRegex?: boolean;
  activeIndex?: number;
}

export interface ReplaceCurrentFindMatchResult {
  replaced: boolean;
  skippedReadonly: boolean;
  matchIndex?: number;
  blockId?: string | null;
}

export interface ReplaceAllFindMatchesResult {
  replacedCount: number;
  skippedReadonlyCount: number;
  totalMatches: number;
}

export const findReplacePluginKey =
  getSharedPluginKey<FindReplacePluginState>("kdocFindReplace");

const REGEX_META_CHARS = /[.*+?^${}()|[\]\\]/g;

function escapeRegexLiteral(text: string): string {
  return text.replace(REGEX_META_CHARS, "\\$&");
}

function readQuantifierAt(
  source: string,
  pos: number,
): { end: number; repeatable: boolean } | null {
  const ch = source[pos];
  if (ch === "+" || ch === "*") {
    const end = source[pos + 1] === "?" ? pos + 2 : pos + 1;
    return { end, repeatable: true };
  }
  if (ch === "?") {
    const end = source[pos + 1] === "?" ? pos + 2 : pos + 1;
    return { end, repeatable: false };
  }
  if (ch === "{") {
    const slice = source.slice(pos);
    const m = /^\{(\d+)(?:,(\d*))?\}(\??)/.exec(slice);
    if (!m) return null;
    const min = Number.parseInt(m[1], 10);
    const maxRaw = m[2];
    const repeatable =
      maxRaw === undefined
        ? min > 1
        : maxRaw === "" || Number.parseInt(maxRaw, 10) > 1;
    return { end: pos + m[0].length, repeatable };
  }
  return null;
}

function hasAmbiguousAlternation(body: string): boolean {
  const branches: string[] = [];
  let depth = 0;
  let inClass = false;
  let start = 0;

  for (let i = 0; i < body.length; i += 1) {
    const ch = body[i];
    if (ch === "\\") {
      i += 1;
      continue;
    }
    if (inClass) {
      if (ch === "]") inClass = false;
      continue;
    }
    if (ch === "[") {
      inClass = true;
      continue;
    }
    if (ch === "(") {
      depth += 1;
      continue;
    }
    if (ch === ")") {
      if (depth > 0) depth -= 1;
      continue;
    }
    if (ch === "|" && depth === 0) {
      branches.push(body.slice(start, i));
      start = i + 1;
    }
  }
  branches.push(body.slice(start));
  if (branches.length < 2) return false;

  const isSimpleLiteral = (s: string) =>
    s.length > 0 && !/[.*+?^${}()|[\]\\]/.test(s);

  for (let i = 0; i < branches.length; i += 1) {
    const a = branches[i];
    if (a.length === 0) return true;
    if (/(?<!\\)[.+*?]/.test(a)) return true;
    for (let j = i + 1; j < branches.length; j += 1) {
      const b = branches[j];
      if (b.length === 0) return true;
      if (a === b) return true;
      if (isSimpleLiteral(a) && isSimpleLiteral(b)) {
        if (a.startsWith(b) || b.startsWith(a)) return true;
      } else {
        return true;
      }
    }
  }
  return false;
}

/**
 * 静态检测嵌套量词与带歧义分支的量词组，防止正则查找触发灾难性回溯（ReDoS）。
 */
function hasUnsafeRegexConstruct(source: string): boolean {
  interface GroupFrame {
    start: number;
    hasRepeatableQuantifier: boolean;
    hasAlternation: boolean;
  }
  const stack: GroupFrame[] = [];
  let inClass = false;
  let lastAtomWasRepeatableGroup = false;

  for (let i = 0; i < source.length; i += 1) {
    const ch = source[i];
    if (ch === "\\") {
      lastAtomWasRepeatableGroup = false;
      i += 1;
      continue;
    }
    if (inClass) {
      if (ch === "]") inClass = false;
      continue;
    }
    if (ch === "[") {
      lastAtomWasRepeatableGroup = false;
      inClass = true;
      continue;
    }
    if (ch === "(") {
      lastAtomWasRepeatableGroup = false;
      let contentStart = i + 1;
      if (source[contentStart] === "?") {
        if (source[contentStart + 1] === ":") {
          contentStart += 2;
        } else if (
          source[contentStart + 1] === "=" ||
          source[contentStart + 1] === "!"
        ) {
          contentStart += 2;
        } else if (
          source[contentStart + 1] === "<" &&
          (source[contentStart + 2] === "=" || source[contentStart + 2] === "!")
        ) {
          contentStart += 3;
        }
      }
      stack.push({
        start: contentStart,
        hasRepeatableQuantifier: false,
        hasAlternation: false,
      });
      continue;
    }
    if (ch === ")" && stack.length > 0) {
      const frame = stack.pop()!;
      const body = source.slice(frame.start, i);
      const q = readQuantifierAt(source, i + 1);
      if (q?.repeatable) {
        if (frame.hasRepeatableQuantifier) {
          return true;
        }
        if (frame.hasAlternation && hasAmbiguousAlternation(body)) {
          return true;
        }
        lastAtomWasRepeatableGroup = true;
      } else {
        lastAtomWasRepeatableGroup = false;
      }
      if (stack.length > 0) {
        const parent = stack[stack.length - 1];
        if (frame.hasRepeatableQuantifier || q?.repeatable) {
          parent.hasRepeatableQuantifier = true;
        }
      }
      if (q) {
        i = q.end - 1;
      }
      continue;
    }
    if (ch === "|" && stack.length > 0) {
      lastAtomWasRepeatableGroup = false;
      stack[stack.length - 1].hasAlternation = true;
      continue;
    }
    const q = readQuantifierAt(source, i);
    if (q) {
      if (q.repeatable) {
        if (lastAtomWasRepeatableGroup) return true;
        if (stack.length > 0) {
          stack[stack.length - 1].hasRepeatableQuantifier = true;
        }
      }
      i = q.end - 1;
      continue;
    }
    lastAtomWasRepeatableGroup = false;
  }

  return false;
}

/**
 * 安全编译文档查找正则：限制长度 <= 256、拦截嵌套量词/歧义交替 ReDoS 与语法错误。
 */
export function compileSafeSearchRegex(
  options: FindReplaceQueryOptions,
): FindReplaceCompileResult {
  const {
    query,
    matchCase = false,
    wholeWord = false,
    useRegex = false,
  } = options;

  if (!query) {
    return {
      ok: false,
      code: "invalid_regex",
      message: "查找内容不能为空",
    };
  }

  if (useRegex) {
    if (query.length > MAX_FIND_REGEX_LENGTH) {
      return {
        ok: false,
        code: "pattern_too_long",
        message: `正则表达式长度不能超过 ${MAX_FIND_REGEX_LENGTH} 个字符`,
      };
    }
    try {
      // 先验证语法，再做 ReDoS 静态检查，保证返回结构化错误码准确。
      new RegExp(query, matchCase ? "g" : "gi");
    } catch {
      return {
        ok: false,
        code: "invalid_regex",
        message: "正则表达式语法无效",
      };
    }
    if (hasUnsafeRegexConstruct(query)) {
      return {
        ok: false,
        code: "unsafe_regex",
        message: "检测到潜在高风险回溯正则（如嵌套量词），请简化表达式",
      };
    }
  }

  const core = useRegex ? query : escapeRegexLiteral(query);
  const source = wholeWord
    ? `(?<![A-Za-z0-9_])(?:${core})(?![A-Za-z0-9_])`
    : core;
  const flags = matchCase ? "g" : "gi";

  try {
    return { ok: true, regex: new RegExp(source, flags) };
  } catch {
    return {
      ok: false,
      code: "invalid_regex",
      message: "正则表达式语法无效",
    };
  }
}

interface TextSegment {
  pmFrom: number;
  pmTo: number;
  textStart: number;
  textEnd: number;
  isText: boolean;
}

function buildTextBlockMap(node: ProseMirrorNode, pos: number) {
  const contentStart = pos + 1;
  const contentEnd = pos + node.nodeSize - 1;
  const segments: TextSegment[] = [];
  let text = "";

  node.forEach((child, offset) => {
    const pmFrom = contentStart + offset;
    const pmTo = pmFrom + child.nodeSize;
    const piece = child.isText
      ? (child.text ?? "")
      : child.type.name === "hardBreak"
        ? "\n"
        : "\uFFFC";
    const textStart = text.length;
    text += piece;
    segments.push({
      pmFrom,
      pmTo,
      textStart,
      textEnd: text.length,
      isText: child.isText,
    });
  });

  const offsetToPmPos = (offset: number, side: "start" | "end"): number => {
    const clamped = Math.max(0, Math.min(text.length, offset));
    if (clamped === 0) return contentStart;
    if (clamped === text.length) return contentEnd;
    for (const seg of segments) {
      if (clamped <= seg.textStart) return seg.pmFrom;
      if (clamped < seg.textEnd) {
        if (seg.isText) return seg.pmFrom + (clamped - seg.textStart);
        return side === "start" ? seg.pmFrom : seg.pmTo;
      }
      if (clamped === seg.textEnd) return seg.pmTo;
    }
    return contentEnd;
  };

  return { text, offsetToPmPos };
}

/**
 * 在当前编辑器文档状态中执行纯只读查找扫描，计算每条命中的块权限与上限截断状态。
 */
export function findMatchesInState(
  state: EditorState,
  options: FindReplaceQueryOptions,
): FindReplaceScanResult {
  if (!options.query) {
    return { matches: [], truncated: false, error: null, readonlyCount: 0 };
  }
  const compiled = compileSafeSearchRegex(options);
  if (!compiled.ok) {
    return {
      matches: [],
      truncated: false,
      error: { code: compiled.code, message: compiled.message },
      readonlyCount: 0,
    };
  }

  const matches: FindReplaceMatch[] = [];
  let truncated = false;
  let readonlyCount = 0;

  state.doc.descendants((node, pos) => {
    if (truncated) return false;
    if (!node.isTextblock) return true;

    const { text, offsetToPmPos } = buildTextBlockMap(node, pos);
    if (!text) return false;

    const editable = canEditBlockAt(state, pos);
    const blockId =
      typeof node.attrs?.id === "string" && node.attrs.id
        ? node.attrs.id
        : null;
    const regex = new RegExp(compiled.regex.source, compiled.regex.flags);

    let m: RegExpExecArray | null;
    while ((m = regex.exec(text)) !== null) {
      if (m[0].length === 0) {
        regex.lastIndex += 1;
        if (regex.lastIndex > text.length) break;
        continue;
      }
      if (matches.length >= MAX_FIND_MATCHES) {
        truncated = true;
        return false;
      }
      const from = offsetToPmPos(m.index, "start");
      const to = offsetToPmPos(m.index + m[0].length, "end");
      if (to > from) {
        if (!editable) readonlyCount += 1;
        matches.push({
          index: matches.length,
          from,
          to,
          blockPos: pos,
          blockId,
          text: m[0],
          editable,
        });
      }
    }
    return false;
  });

  return { matches, truncated, error: null, readonlyCount };
}

function emptyPluginState(permissionVersion = 0): FindReplacePluginState {
  return {
    active: false,
    query: "",
    replacement: "",
    matchCase: false,
    wholeWord: false,
    useRegex: false,
    matches: [],
    activeIndex: -1,
    truncated: false,
    error: null,
    readonlyCount: 0,
    permissionVersion,
  };
}

function buildFindDecorations(
  doc: ProseMirrorNode,
  pluginState: FindReplacePluginState,
): DecorationSet {
  if (!pluginState.active || pluginState.matches.length === 0) {
    return DecorationSet.empty;
  }
  const docSize = doc.content.size;
  const decos: Decoration[] = [];
  for (let i = 0; i < pluginState.matches.length; i += 1) {
    const match = pluginState.matches[i];
    const from = Math.max(0, Math.min(docSize, match.from));
    const to = Math.max(from, Math.min(docSize, match.to));
    if (to <= from) continue;
    const isCurrent = i === pluginState.activeIndex;
    const classes = ["kdoc-find-match"];
    if (isCurrent) classes.push("kdoc-find-match-active");
    if (!match.editable) classes.push("kdoc-find-match-readonly");
    decos.push(
      Decoration.inline(from, to, {
        class: classes.join(" "),
        "data-find-match": "true",
        ...(isCurrent ? { "data-find-active": "true" } : {}),
        ...(match.editable ? {} : { "data-find-readonly": "true" }),
      }),
    );
  }
  return decos.length > 0
    ? DecorationSet.create(doc, decos)
    : DecorationSet.empty;
}

function recomputePluginState(
  state: EditorState,
  base: FindReplacePluginState,
  requestedIndex?: number,
): FindReplacePluginState {
  const permissionVersion = getBlockPermissionVersion(state);
  if (!base.active || !base.query) {
    return {
      ...base,
      matches: [],
      activeIndex: -1,
      truncated: false,
      error: null,
      readonlyCount: 0,
      permissionVersion,
    };
  }
  const scanned = findMatchesInState(state, {
    query: base.query,
    matchCase: base.matchCase,
    wholeWord: base.wholeWord,
    useRegex: base.useRegex,
  });
  let activeIndex = -1;
  if (scanned.matches.length > 0) {
    const candidate =
      requestedIndex !== undefined
        ? requestedIndex
        : base.activeIndex >= 0
          ? base.activeIndex
          : 0;
    activeIndex =
      ((candidate % scanned.matches.length) + scanned.matches.length) %
      scanned.matches.length;
  }
  return {
    ...base,
    matches: scanned.matches,
    activeIndex,
    truncated: scanned.truncated,
    error: scanned.error,
    readonlyCount: scanned.readonlyCount,
    permissionVersion,
  };
}

export function findReplacePlugin(): Plugin<FindReplacePluginState> {
  return new Plugin<FindReplacePluginState>({
    key: findReplacePluginKey,
    state: {
      init: (_config, instance) =>
        emptyPluginState(getBlockPermissionVersion(instance)),
      apply(tr, value, _oldState, newState) {
        const meta = tr.getMeta(findReplacePluginKey) as
          FindReplaceMetaPatch | undefined;
        const permVersion = getBlockPermissionVersion(newState);

        if (meta !== undefined) {
          const nextBase: FindReplacePluginState = {
            ...value,
            active: meta.active ?? value.active,
            query: meta.query ?? value.query,
            replacement: meta.replacement ?? value.replacement,
            matchCase: meta.matchCase ?? value.matchCase,
            wholeWord: meta.wholeWord ?? value.wholeWord,
            useRegex: meta.useRegex ?? value.useRegex,
          };
          const searchChanged =
            meta.active !== undefined ||
            meta.query !== undefined ||
            meta.matchCase !== undefined ||
            meta.wholeWord !== undefined ||
            meta.useRegex !== undefined ||
            tr.docChanged ||
            permVersion !== value.permissionVersion;

          if (!searchChanged && meta.activeIndex !== undefined) {
            if (value.matches.length === 0) {
              return {
                ...nextBase,
                activeIndex: -1,
                permissionVersion: permVersion,
              };
            }
            const wrapped =
              ((meta.activeIndex % value.matches.length) +
                value.matches.length) %
              value.matches.length;
            return {
              ...nextBase,
              activeIndex: wrapped,
              permissionVersion: permVersion,
            };
          }
          const nextIdx =
            meta.activeIndex !== undefined
              ? meta.activeIndex
              : meta.query !== undefined ||
                  meta.matchCase !== undefined ||
                  meta.wholeWord !== undefined ||
                  meta.useRegex !== undefined
                ? 0
                : undefined;
          return recomputePluginState(newState, nextBase, nextIdx);
        }

        if (
          value.active &&
          (tr.docChanged || permVersion !== value.permissionVersion)
        ) {
          return recomputePluginState(newState, value);
        }

        return value;
      },
    },
    props: {
      decorations(state) {
        const ps = findReplacePluginKey.getState(state);
        if (!ps) return DecorationSet.empty;
        return buildFindDecorations(state.doc, ps);
      },
    },
  });
}

export function getFindReplaceState(
  editorOrState: Editor | EditorState | null | undefined,
): FindReplacePluginState | undefined {
  if (!editorOrState) return undefined;
  const state = "state" in editorOrState ? editorOrState.state : editorOrState;
  return findReplacePluginKey.getState(state);
}

/**
 * 更新查找状态或高亮配置；显式 `addToHistory: false`，绝不产生撤销记录。
 */
export function setFindReplaceState(
  editor: Editor | null | undefined,
  patch: FindReplaceMetaPatch,
): FindReplacePluginState | undefined {
  if (!editor || editor.isDestroyed || !editor.view) return undefined;
  const tr = editor.view.state.tr
    .setMeta(findReplacePluginKey, patch)
    .setMeta("addToHistory", false);
  editor.view.dispatch(tr);
  return findReplacePluginKey.getState(editor.view.state);
}

export function closeFindReplace(editor: Editor | null | undefined): void {
  if (!editor || editor.isDestroyed || !editor.view) return;
  setFindReplaceState(editor, { active: false });
}

function resolveMatchElement(
  view: EditorView,
  match: FindReplaceMatch,
): Element | null {
  const activeEl = view.dom.querySelector('[data-find-active="true"]');
  if (activeEl) return activeEl;

  try {
    const pos = Math.max(
      0,
      Math.min(match.from + 1, view.state.doc.content.size),
    );
    const domAt = view.domAtPos(pos);
    const node = domAt.node;
    if (node && (node as { nodeType?: number }).nodeType === 1) {
      return node as Element;
    }
    if (node?.parentElement) return node.parentElement;
  } catch {
    // 忽略离屏或动态挂载期间的坐标异常，回退到块节点。
  }
  try {
    const nodeDom = view.nodeDOM(match.blockPos);
    if (nodeDom && (nodeDom as { nodeType?: number }).nodeType === 1) {
      return nodeDom as Element;
    }
  } catch {
    // ignore
  }
  return null;
}

/**
 * 展开包裹目标命中的所有隐藏容器（嵌套 `details` 与非激活 `tab`）并滚动定位。
 */
export function revealMatchInView(
  view: EditorView,
  match: FindReplaceMatch,
): boolean {
  const el = resolveMatchElement(view, match);
  if (!el) return false;

  let current: Element | null = el;
  while (current && current !== view.dom) {
    if (current.classList?.contains("kdoc-tab")) {
      revealTabSection(current);
    }
    current = current.parentElement;
  }
  revealDetailsElement(el);

  const scrollTarget =
    view.dom.querySelector('[data-find-active="true"]') ?? el;
  if (typeof (scrollTarget as HTMLElement).scrollIntoView === "function") {
    (scrollTarget as HTMLElement).scrollIntoView({ block: "center" });
  }
  return true;
}

export function goToFindMatch(
  editor: Editor | null | undefined,
  index: number,
): FindReplaceMatch | null {
  if (!editor || editor.isDestroyed || !editor.view) return null;
  const nextState = setFindReplaceState(editor, { activeIndex: index });
  if (!nextState || nextState.activeIndex < 0) return null;
  const match = nextState.matches[nextState.activeIndex] ?? null;
  if (match) {
    revealMatchInView(editor.view, match);
  }
  return match;
}

export function stepFindMatch(
  editor: Editor | null | undefined,
  delta: 1 | -1,
): FindReplaceMatch | null {
  if (!editor || editor.isDestroyed || !editor.view) return null;
  const current = findReplacePluginKey.getState(editor.view.state);
  if (!current || !current.active || current.matches.length === 0) return null;
  const base = current.activeIndex >= 0 ? current.activeIndex : 0;
  const nextIndex = base + delta;
  return goToFindMatch(editor, nextIndex);
}

function computeReplacementText(
  matchText: string,
  replacement: string,
  ps: FindReplacePluginState,
): string {
  if (!ps.useRegex) return replacement;
  const compiled = compileSafeSearchRegex({
    query: ps.query,
    matchCase: ps.matchCase,
    wholeWord: ps.wholeWord,
    useRegex: true,
  });
  if (!compiled.ok) return replacement;
  const single = new RegExp(compiled.regex.source, ps.matchCase ? "" : "i");
  return matchText.replace(single, replacement);
}

/**
 * 替换当前激活匹配；若命中位于只读块则拒绝写入并返回 `skippedReadonly: true`。
 */
export function replaceCurrentFindMatch(
  editor: Editor | null | undefined,
  replacementOverride?: string,
): ReplaceCurrentFindMatchResult {
  if (!editor || editor.isDestroyed || !editor.view) {
    return { replaced: false, skippedReadonly: false };
  }
  const ps = findReplacePluginKey.getState(editor.view.state);
  if (!ps || !ps.active || ps.matches.length === 0 || ps.activeIndex < 0) {
    return { replaced: false, skippedReadonly: false };
  }
  const match = ps.matches[ps.activeIndex];
  if (!match) {
    return { replaced: false, skippedReadonly: false };
  }
  if (!match.editable || !canEditBlockAt(editor.view.state, match.blockPos)) {
    return { replaced: false, skippedReadonly: true };
  }

  const replacement = replacementOverride ?? ps.replacement;
  const nextText = computeReplacementText(match.text, replacement, ps);
  const tr = editor.view.state.tr;
  if (nextText.length > 0) {
    tr.insertText(nextText, match.from, match.to);
  } else {
    tr.delete(match.from, match.to);
  }
  const prevDoc = editor.view.state.doc;
  editor.view.dispatch(tr.scrollIntoView());
  if (editor.view.state.doc === prevDoc) {
    return { replaced: false, skippedReadonly: true };
  }
  return {
    replaced: true,
    skippedReadonly: false,
    matchIndex: match.index,
    blockId: match.blockId,
  };
}

/**
 * 在单个可撤销事务中批量替换全部可写匹配，自动跳过只读块并返回统计。
 */
export function replaceAllFindMatches(
  editor: Editor | null | undefined,
  replacementOverride?: string,
): ReplaceAllFindMatchesResult {
  if (!editor || editor.isDestroyed || !editor.view) {
    return { replacedCount: 0, skippedReadonlyCount: 0, totalMatches: 0 };
  }
  const ps = findReplacePluginKey.getState(editor.view.state);
  if (!ps || !ps.active || ps.matches.length === 0) {
    return { replacedCount: 0, skippedReadonlyCount: 0, totalMatches: 0 };
  }

  const totalMatches = ps.matches.length;
  const editableMatches: FindReplaceMatch[] = [];
  let skippedReadonlyCount = 0;

  for (const match of ps.matches) {
    if (match.editable && canEditBlockAt(editor.view.state, match.blockPos)) {
      editableMatches.push(match);
    } else {
      skippedReadonlyCount += 1;
    }
  }

  if (editableMatches.length === 0) {
    return {
      replacedCount: 0,
      skippedReadonlyCount,
      totalMatches,
    };
  }

  const replacement = replacementOverride ?? ps.replacement;
  const sortedDesc = [...editableMatches].sort((a, b) => b.from - a.from);
  const tr = editor.view.state.tr;
  for (const match of sortedDesc) {
    const nextText = computeReplacementText(match.text, replacement, ps);
    if (nextText.length > 0) {
      tr.insertText(nextText, match.from, match.to);
    } else {
      tr.delete(match.from, match.to);
    }
  }
  const prevDoc = editor.view.state.doc;
  editor.view.dispatch(tr);
  if (editor.view.state.doc === prevDoc) {
    return {
      replacedCount: 0,
      skippedReadonlyCount: totalMatches,
      totalMatches,
    };
  }

  return {
    replacedCount: editableMatches.length,
    skippedReadonlyCount,
    totalMatches,
  };
}
