import assert from "node:assert/strict";
import { describe, test } from "node:test";
import { createAnnotationThreadController } from "../../src/core/annotationThreadController.ts";
import type {
  AnnotationAnchor,
  AnnotationThreadInput,
  ResolvedAnnotationAnchor,
} from "../../src/core/annotationAnchor.ts";

const anchorA: AnnotationAnchor = {
  kind: "text_range",
  startBlockId: "b_1",
  endBlockId: "b_1",
  exactText: "Alpha",
  prefix: "",
  suffix: "",
  startOffset: 0,
  endOffset: 5,
};

const anchorB: AnnotationAnchor = {
  kind: "block",
  blockId: "b_2",
  blockType: "codeBlock",
  excerpt: "const x = 1;",
};

describe("annotationThreadController", () => {
  test("manages create, reply, resolve, reopen, deleteComment, deleteThread, active, draft, and filters", () => {
    let tick = 0;
    const controller = createAnnotationThreadController({
      now: () => `2026-12-30T00:00:0${tick++}Z`,
      generateId: (prefix) => `${prefix}_${tick}`,
    });

    const snapshots: Array<ReturnType<typeof controller.getSnapshot>> = [];
    const unsubscribe = controller.subscribe(() => {
      snapshots.push(controller.getSnapshot());
    });

    const initial = controller.getSnapshot();
    assert.equal(initial.threads.length, 0);
    assert.equal(initial.filter, "all");

    // Empty body is rejected without notifying subscribers.
    assert.throws(() =>
      controller.createThread({ anchor: anchorA, body: "   " }),
    );
    assert.equal(snapshots.length, 0);

    // Draft anchor state
    controller.setDraftAnchor(anchorA);
    assert.deepEqual(controller.getSnapshot().draftAnchor, anchorA);

    // Create thread clears draft anchor when matching (or always sets activeThreadId)
    const t1 = controller.createThread({
      anchor: anchorA,
      body: "需要补充边界条件",
      authorName: "Alice",
    });
    const t2 = controller.createThread({
      anchor: anchorB,
      body: "建议增加注释",
      authorName: "Bob",
    });

    // Directly compatible with AnnotationThreadInput
    const editorInput: readonly AnnotationThreadInput[] =
      controller.getSnapshot().threads;
    assert.equal(editorInput.length, 2);
    assert.equal(editorInput[0]?.threadId, t1.threadId);
    assert.equal(editorInput[0]?.status, "open");
    assert.deepEqual(editorInput[0]?.anchor, anchorA);

    // Reply
    const reply = controller.replyToThread(t1.threadId, {
      body: "已补充",
      authorName: "Carol",
    });
    assert.ok(reply);
    assert.equal(controller.getSnapshot().threads[0]?.comments.length, 2);
    assert.equal(controller.replyToThread("missing", { body: "x" }), null);

    // Active thread
    controller.setActiveThread(t2.threadId);
    assert.equal(controller.getSnapshot().activeThreadId, t2.threadId);

    // Resolve and reopen + filter counts
    assert.equal(controller.resolveThread(t1.threadId), true);
    assert.equal(controller.resolveThread(t1.threadId), false);
    assert.deepEqual(controller.getSnapshot().counts, {
      all: 2,
      open: 1,
      resolved: 1,
      detached: 0,
    });

    controller.setFilter("resolved");
    assert.deepEqual(
      controller.getSnapshot().filteredThreads.map((t) => t.threadId),
      [t1.threadId],
    );
    controller.setFilter("open");
    assert.deepEqual(
      controller.getSnapshot().filteredThreads.map((t) => t.threadId),
      [t2.threadId],
    );

    assert.equal(controller.reopenThread(t1.threadId), true);
    assert.deepEqual(controller.getSnapshot().counts, {
      all: 2,
      open: 2,
      resolved: 0,
      detached: 0,
    });

    // Delete single comment
    assert.equal(controller.deleteComment(t1.threadId, reply.id), true);
    assert.equal(controller.deleteComment(t1.threadId, "nope"), false);
    assert.equal(controller.getSnapshot().threads[0]?.comments.length, 1);

    // Delete thread clears activeThreadId if active
    assert.equal(controller.deleteThread(t2.threadId), true);
    assert.equal(controller.getSnapshot().activeThreadId, null);
    assert.equal(controller.deleteThread(t2.threadId), false);

    // Snapshot reference stability for useSyncExternalStore
    const snapA = controller.getSnapshot();
    const snapB = controller.getSnapshot();
    assert.equal(snapA, snapB);

    unsubscribe();
    const countBefore = snapshots.length;
    controller.setFilter("all");
    assert.equal(snapshots.length, countBefore);
  });

  test("tracks anchored/detached transitions, documentOrder, and text_deleted reason without redundant updates", () => {
    const controller = createAnnotationThreadController({
      initialThreads: [
        {
          threadId: "t_1",
          status: "open",
          anchor: anchorA,
          comments: [
            { id: "c_1", body: "one", createdAt: "2026-12-30T00:00:00Z" },
          ],
          createdAt: "2026-12-30T00:00:00Z",
          updatedAt: "2026-12-30T00:00:00Z",
          detached: false,
          documentOrder: 0,
        },
        {
          threadId: "t_2",
          status: "open",
          anchor: anchorB,
          comments: [
            { id: "c_2", body: "two", createdAt: "2026-12-30T00:00:00Z" },
          ],
          createdAt: "2026-12-30T00:00:00Z",
          updatedAt: "2026-12-30T00:00:00Z",
          detached: false,
          documentOrder: 0,
        },
      ],
    });

    let notifications = 0;
    controller.subscribe(() => {
      notifications += 1;
    });

    const resolved1: ResolvedAnnotationAnchor[] = [
      {
        thread: { threadId: "t_2", status: "open", anchor: anchorB },
        threadId: "t_2",
        status: "open",
        anchor: anchorB,
        resolvedState: "anchored",
        tier: "block",
        ranges: [{ blockId: "b_2", from: 10, to: 20, kind: "block" }],
        documentOrder: 10,
      },
      {
        thread: { threadId: "t_1", status: "open", anchor: anchorA },
        threadId: "t_1",
        status: "open",
        anchor: anchorA,
        resolvedState: "detached",
        tier: "L3",
        ranges: [],
        documentOrder: Number.POSITIVE_INFINITY,
      },
    ];

    controller.syncResolvedAnchors(resolved1);
    assert.equal(notifications, 1);
    const snap1 = controller.getSnapshot();
    assert.equal(snap1.counts.detached, 1);
    assert.equal(
      snap1.threads.find((t) => t.threadId === "t_1")?.detached,
      true,
    );
    assert.equal(
      snap1.threads.find((t) => t.threadId === "t_1")?.detachedReason,
      "anchor_missing",
    );
    assert.equal(
      snap1.threads.find((t) => t.threadId === "t_2")?.documentOrder,
      10,
    );

    // Repeating identical syncResolvedAnchors must NOT notify listeners.
    controller.syncResolvedAnchors(resolved1);
    assert.equal(notifications, 1);

    // markThreadsDetached updates reason to text_deleted
    controller.markThreadsDetached(["t_1"], "text_deleted");
    assert.equal(notifications, 2);
    assert.equal(
      controller.getSnapshot().threads.find((t) => t.threadId === "t_1")
        ?.detachedReason,
      "text_deleted",
    );

    // Re-anchoring restores detached=false and clears detachedReason
    controller.syncResolvedAnchors([
      {
        thread: { threadId: "t_1", status: "open", anchor: anchorA },
        threadId: "t_1",
        status: "open",
        anchor: anchorA,
        resolvedState: "anchored",
        tier: "L1",
        ranges: [{ blockId: "b_1", from: 2, to: 7, kind: "text_range" }],
        documentOrder: 2,
      },
    ]);
    const t1Restored = controller
      .getSnapshot()
      .threads.find((t) => t.threadId === "t_1");
    assert.equal(t1Restored?.detached, false);
    assert.equal(t1Restored?.detachedReason ?? null, null);
    assert.equal(t1Restored?.documentOrder, 2);

    controller.setFilter("detached");
    assert.equal(controller.getSnapshot().filteredThreads.length, 0);
  });
});
