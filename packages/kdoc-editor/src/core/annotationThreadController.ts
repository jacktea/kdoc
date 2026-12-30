// Headless 批注线程状态机控制器（M2.4 / #15）。
// 零 React / 零 DOM 依赖，绝不写入 KDoc JSON；线程记录直接兼容 `AnnotationThreadInput`。
import type {
  AnnotationAnchor,
  AnnotationThreadInput,
  AnnotationThreadStatus,
  ResolvedAnnotationAnchor,
} from "./annotationAnchor.ts";
import { shortId } from "./shortId.ts";

export type AnnotationThreadFilter = "all" | "open" | "resolved" | "detached";
export type AnnotationDetachedReason = "anchor_missing" | "text_deleted";

export interface AnnotationComment {
  id: string;
  body: string;
  authorId?: string;
  authorName?: string;
  createdAt: string;
}

export interface AnnotationThreadRecord extends AnnotationThreadInput {
  threadId: string;
  status: AnnotationThreadStatus;
  anchor: AnnotationAnchor;
  comments: readonly AnnotationComment[];
  createdAt: string;
  updatedAt: string;
  resolvedAt?: string | null;
  detached: boolean;
  detachedReason?: AnnotationDetachedReason | null;
  documentOrder: number;
}

export interface AnnotationThreadCounts {
  all: number;
  open: number;
  resolved: number;
  detached: number;
}

export interface AnnotationThreadSnapshot {
  threads: readonly AnnotationThreadRecord[];
  filteredThreads: readonly AnnotationThreadRecord[];
  activeThreadId: string | null;
  draftAnchor: AnnotationAnchor | null;
  filter: AnnotationThreadFilter;
  counts: AnnotationThreadCounts;
  version: number;
}

export interface CreateAnnotationThreadInput {
  threadId?: string;
  anchor: AnnotationAnchor;
  body: string;
  authorId?: string;
  authorName?: string;
  createdAt?: string;
}

export interface ReplyAnnotationThreadInput {
  commentId?: string;
  body: string;
  authorId?: string;
  authorName?: string;
  createdAt?: string;
}

export interface AnnotationThreadControllerOptions {
  initialThreads?: readonly AnnotationThreadRecord[];
  initialFilter?: AnnotationThreadFilter;
  initialActiveThreadId?: string | null;
  now?: () => string;
  generateId?: (prefix: string) => string;
}

export interface AnnotationThreadController {
  createThread(input: CreateAnnotationThreadInput): AnnotationThreadRecord;
  replyToThread(
    threadId: string,
    input: ReplyAnnotationThreadInput,
  ): AnnotationComment | null;
  resolveThread(threadId: string): boolean;
  reopenThread(threadId: string): boolean;
  deleteThread(threadId: string): boolean;
  deleteComment(threadId: string, commentId: string): boolean;
  syncResolvedAnchors(resolved: readonly ResolvedAnnotationAnchor[]): void;
  markThreadsDetached(
    threadIds: readonly string[],
    reason?: AnnotationDetachedReason,
  ): void;
  setActiveThread(threadId: string | null): void;
  setDraftAnchor(anchor: AnnotationAnchor | null): void;
  setFilter(filter: AnnotationThreadFilter): void;
  getSnapshot(): AnnotationThreadSnapshot;
  subscribe(listener: () => void): () => void;
}

function cloneComment(comment: AnnotationComment): AnnotationComment {
  return { ...comment };
}

function cloneThread(thread: AnnotationThreadRecord): AnnotationThreadRecord {
  return {
    ...thread,
    anchor: { ...thread.anchor },
    comments: thread.comments.map(cloneComment),
    detached: Boolean(thread.detached),
    detachedReason: thread.detachedReason ?? null,
    documentOrder:
      typeof thread.documentOrder === "number"
        ? thread.documentOrder
        : Number.POSITIVE_INFINITY,
  };
}

function computeCounts(
  threads: readonly AnnotationThreadRecord[],
): AnnotationThreadCounts {
  let open = 0;
  let resolved = 0;
  let detached = 0;
  for (const t of threads) {
    if (t.status === "resolved") resolved += 1;
    else open += 1;
    if (t.detached) detached += 1;
  }
  return { all: threads.length, open, resolved, detached };
}

function applyFilter(
  threads: readonly AnnotationThreadRecord[],
  filter: AnnotationThreadFilter,
): AnnotationThreadRecord[] {
  switch (filter) {
    case "open":
      return threads.filter((t) => t.status === "open");
    case "resolved":
      return threads.filter((t) => t.status === "resolved");
    case "detached":
      return threads.filter((t) => t.detached);
    case "all":
    default:
      return [...threads];
  }
}

function buildSnapshot(
  threads: readonly AnnotationThreadRecord[],
  activeThreadId: string | null,
  draftAnchor: AnnotationAnchor | null,
  filter: AnnotationThreadFilter,
  version: number,
): AnnotationThreadSnapshot {
  return {
    threads,
    filteredThreads: applyFilter(threads, filter),
    activeThreadId,
    draftAnchor,
    filter,
    counts: computeCounts(threads),
    version,
  };
}

/**
 * 创建与框架无关的批注线程状态机，兼容 `useSyncExternalStore`。
 */
export function createAnnotationThreadController(
  options: AnnotationThreadControllerOptions = {},
): AnnotationThreadController {
  const now = options.now ?? (() => new Date().toISOString());
  const generateId =
    options.generateId ?? ((prefix: string) => `${prefix}_${shortId()}`);

  let threads: readonly AnnotationThreadRecord[] = (
    options.initialThreads ?? []
  ).map(cloneThread);
  let activeThreadId: string | null = options.initialActiveThreadId ?? null;
  let draftAnchor: AnnotationAnchor | null = null;
  let filter: AnnotationThreadFilter = options.initialFilter ?? "all";
  let version = 0;
  let snapshot = buildSnapshot(
    threads,
    activeThreadId,
    draftAnchor,
    filter,
    version,
  );
  const listeners = new Set<() => void>();

  const commit = () => {
    version += 1;
    snapshot = buildSnapshot(
      threads,
      activeThreadId,
      draftAnchor,
      filter,
      version,
    );
    for (const listener of listeners) {
      listener();
    }
  };

  return {
    createThread(input) {
      const body = input.body.trim();
      if (!body) {
        throw new Error("批注内容不能为空");
      }
      const createdAt = input.createdAt ?? now();
      const threadId = input.threadId ?? generateId("at");
      const comment: AnnotationComment = {
        id: generateId("ac"),
        body,
        ...(input.authorId !== undefined ? { authorId: input.authorId } : {}),
        ...(input.authorName !== undefined
          ? { authorName: input.authorName }
          : {}),
        createdAt,
      };
      const record: AnnotationThreadRecord = {
        threadId,
        status: "open",
        anchor: { ...input.anchor },
        comments: [comment],
        createdAt,
        updatedAt: createdAt,
        resolvedAt: null,
        detached: false,
        detachedReason: null,
        documentOrder: Number.POSITIVE_INFINITY,
      };
      threads = [...threads, record];
      activeThreadId = threadId;
      draftAnchor = null;
      commit();
      return record;
    },

    replyToThread(threadId, input) {
      const body = input.body.trim();
      if (!body) return null;
      const idx = threads.findIndex((t) => t.threadId === threadId);
      if (idx < 0) return null;
      const createdAt = input.createdAt ?? now();
      const comment: AnnotationComment = {
        id: input.commentId ?? generateId("ac"),
        body,
        ...(input.authorId !== undefined ? { authorId: input.authorId } : {}),
        ...(input.authorName !== undefined
          ? { authorName: input.authorName }
          : {}),
        createdAt,
      };
      const prev = threads[idx];
      const nextThread: AnnotationThreadRecord = {
        ...prev,
        comments: [...prev.comments, comment],
        updatedAt: createdAt,
      };
      threads = threads.map((t, i) => (i === idx ? nextThread : t));
      commit();
      return comment;
    },

    resolveThread(threadId) {
      const idx = threads.findIndex((t) => t.threadId === threadId);
      if (idx < 0) return false;
      const prev = threads[idx];
      if (prev.status === "resolved") return false;
      const ts = now();
      const nextThread: AnnotationThreadRecord = {
        ...prev,
        status: "resolved",
        resolvedAt: ts,
        updatedAt: ts,
      };
      threads = threads.map((t, i) => (i === idx ? nextThread : t));
      commit();
      return true;
    },

    reopenThread(threadId) {
      const idx = threads.findIndex((t) => t.threadId === threadId);
      if (idx < 0) return false;
      const prev = threads[idx];
      if (prev.status === "open") return false;
      const ts = now();
      const nextThread: AnnotationThreadRecord = {
        ...prev,
        status: "open",
        resolvedAt: null,
        updatedAt: ts,
      };
      threads = threads.map((t, i) => (i === idx ? nextThread : t));
      commit();
      return true;
    },

    deleteThread(threadId) {
      const exists = threads.some((t) => t.threadId === threadId);
      if (!exists) return false;
      threads = threads.filter((t) => t.threadId !== threadId);
      if (activeThreadId === threadId) {
        activeThreadId = null;
      }
      commit();
      return true;
    },

    deleteComment(threadId, commentId) {
      const idx = threads.findIndex((t) => t.threadId === threadId);
      if (idx < 0) return false;
      const prev = threads[idx];
      const nextComments = prev.comments.filter((c) => c.id !== commentId);
      if (nextComments.length === prev.comments.length) return false;
      const nextThread: AnnotationThreadRecord = {
        ...prev,
        comments: nextComments,
        updatedAt: now(),
      };
      threads = threads.map((t, i) => (i === idx ? nextThread : t));
      commit();
      return true;
    },

    syncResolvedAnchors(resolved) {
      if (resolved.length === 0) return;
      const byId = new Map(resolved.map((item) => [item.threadId, item]));
      let changed = false;
      const nextThreads = threads.map((thread) => {
        const entry = byId.get(thread.threadId);
        if (!entry) return thread;
        const nextDetached = entry.resolvedState === "detached";
        const nextOrder = entry.documentOrder;
        const nextReason: AnnotationDetachedReason | null = nextDetached
          ? (thread.detachedReason ?? "anchor_missing")
          : null;
        if (
          thread.detached === nextDetached &&
          thread.documentOrder === nextOrder &&
          (thread.detachedReason ?? null) === nextReason
        ) {
          return thread;
        }
        changed = true;
        return {
          ...thread,
          detached: nextDetached,
          detachedReason: nextReason,
          documentOrder: nextOrder,
        };
      });
      if (!changed) return;
      threads = nextThreads;
      commit();
    },

    markThreadsDetached(threadIds, reason = "anchor_missing") {
      if (threadIds.length === 0) return;
      const idSet = new Set(threadIds);
      let changed = false;
      const nextThreads = threads.map((thread) => {
        if (!idSet.has(thread.threadId)) return thread;
        if (
          thread.detached &&
          thread.detachedReason === reason &&
          thread.documentOrder === Number.POSITIVE_INFINITY
        ) {
          return thread;
        }
        changed = true;
        return {
          ...thread,
          detached: true,
          detachedReason: reason,
          documentOrder: Number.POSITIVE_INFINITY,
        };
      });
      if (!changed) return;
      threads = nextThreads;
      commit();
    },

    setActiveThread(threadId) {
      if (activeThreadId === threadId) return;
      activeThreadId = threadId;
      commit();
    },

    setDraftAnchor(anchor) {
      if (draftAnchor === anchor) return;
      draftAnchor = anchor ? { ...anchor } : null;
      commit();
    },

    setFilter(nextFilter) {
      if (filter === nextFilter) return;
      filter = nextFilter;
      commit();
    },

    getSnapshot() {
      return snapshot;
    },

    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}
