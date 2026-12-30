import { test } from "node:test";
import assert from "node:assert/strict";
import { validateKdocDocument } from "@jacktea/kdoc-tiptap";
import {
  areDiffNodesCanonicallyEqual,
  buildKdocThreeWayDiff,
  mergeKdocThreeWay,
  type JSONContent,
  type KdocThreeWayMergeDecisions,
} from "../dist/core/index.js";

const p = (id: string, text: string): JSONContent => ({
  type: "paragraph",
  attrs: { id },
  content: [{ type: "text", text }],
});

const kdocDoc = (
  content: Array<{
    type: "paragraph";
    id: string;
    content: Array<{ type: "text"; text: string }>;
  }>,
) => ({
  schema: "kdoc" as const,
  version: 1 as const,
  type: "document" as const,
  content,
});

test("areDiffNodesCanonicallyEqual compares canonical structure ignoring IDs and defaults", () => {
  assert.equal(
    areDiffNodesCanonicallyEqual(
      {
        type: "paragraph",
        attrs: { id: "a", align: "left", indent: 0 },
        content: [{ type: "text", text: "Hello" }],
      },
      {
        type: "paragraph",
        attrs: { id: "b" },
        content: [
          { type: "text", text: "Hel" },
          { type: "text", text: "lo" },
        ],
      },
    ),
    true,
  );
  assert.equal(
    areDiffNodesCanonicallyEqual(p("a", "Hello"), p("a", "World")),
    false,
  );
  assert.equal(areDiffNodesCanonicallyEqual(undefined, undefined), true);
  assert.equal(areDiffNodesCanonicallyEqual(p("a", "x"), undefined), false);
});

test("buildKdocThreeWayDiff and mergeKdocThreeWay auto-merge non-conflicting changes across kdoc/tiptap/html/markdown", () => {
  // 1) kdoc format: independent modify, delete, and adds at different positions
  const base = kdocDoc([
    { type: "paragraph", id: "p1", content: [{ type: "text", text: "Alpha" }] },
    { type: "paragraph", id: "p2", content: [{ type: "text", text: "Beta" }] },
    { type: "paragraph", id: "p3", content: [{ type: "text", text: "Gamma" }] },
  ]);
  const current = kdocDoc([
    {
      type: "paragraph",
      id: "p1",
      content: [{ type: "text", text: "Alpha (current)" }],
    },
    { type: "paragraph", id: "p2", content: [{ type: "text", text: "Beta" }] },
    { type: "paragraph", id: "p3", content: [{ type: "text", text: "Gamma" }] },
  ]);
  const incoming = kdocDoc([
    { type: "paragraph", id: "p1", content: [{ type: "text", text: "Alpha" }] },
    { type: "paragraph", id: "p3", content: [{ type: "text", text: "Gamma" }] },
    {
      type: "paragraph",
      id: "p4",
      content: [{ type: "text", text: "Delta (incoming)" }],
    },
  ]);

  const res = buildKdocThreeWayDiff(base, current, incoming);
  assert.equal(res.conflictAnchorIds.length, 0);
  assert.equal(res.stats.conflict, 0);
  assert.equal(res.stats.modified, 1);
  assert.equal(res.stats.removed, 1);
  assert.equal(res.stats.added, 1);
  assert.equal(res.stats.unchanged, 1);
  assert.equal(res.stats.autoMerged, 3);
  assert.equal(res.twoWayDiff.blocks.length >= 3, true);

  const merged = mergeKdocThreeWay(base, current, incoming, res);
  assert.equal(validateKdocDocument(merged).ok, true);
  assert.deepEqual(
    merged.content.map((n) => n.id),
    ["p1", "p3", "p4"],
  );
  assert.equal(merged.content[0]?.content?.[0]?.text, "Alpha (current)");
  assert.equal(merged.content[2]?.content?.[0]?.text, "Delta (incoming)");

  // 2) tiptap array input
  const resTiptap = buildKdocThreeWayDiff(
    [p("t1", "one"), p("t2", "two")],
    [p("t1", "one edited"), p("t2", "two")],
    [p("t1", "one"), p("t2", "two edited")],
  );
  assert.equal(resTiptap.stats.conflict, 0);
  const mergedTiptap = mergeKdocThreeWay(
    [p("t1", "one"), p("t2", "two")],
    [p("t1", "one edited"), p("t2", "two")],
    [p("t1", "one"), p("t2", "two edited")],
    resTiptap,
  );
  assert.equal(validateKdocDocument(mergedTiptap).ok, true);
  assert.equal(mergedTiptap.content[0]?.content?.[0]?.text, "one edited");
  assert.equal(mergedTiptap.content[1]?.content?.[0]?.text, "two edited");

  // 3) html input
  const resHtml = buildKdocThreeWayDiff(
    { label: "Base", format: "html", content: "<p>Intro</p><p>Body</p>" },
    {
      label: "Current",
      format: "html",
      content: "<p>Intro updated</p><p>Body</p>",
    },
    {
      label: "Incoming",
      format: "html",
      content: "<p>Intro</p><p>Body</p><p>Footer</p>",
    },
  );
  assert.equal(resHtml.stats.conflict, 0);
  const mergedHtml = mergeKdocThreeWay(
    { label: "Base", format: "html", content: "<p>Intro</p><p>Body</p>" },
    {
      label: "Current",
      format: "html",
      content: "<p>Intro updated</p><p>Body</p>",
    },
    {
      label: "Incoming",
      format: "html",
      content: "<p>Intro</p><p>Body</p><p>Footer</p>",
    },
    resHtml,
  );
  assert.equal(validateKdocDocument(mergedHtml).ok, true);
  assert.equal(mergedHtml.content.length, 3);
  assert.equal(mergedHtml.content[0]?.content?.[0]?.text, "Intro updated");
  assert.equal(mergedHtml.content[2]?.content?.[0]?.text, "Footer");

  // 4) markdown input
  const resMd = buildKdocThreeWayDiff(
    { label: "Base", format: "markdown", content: "First\n\nSecond\n" },
    {
      label: "Current",
      format: "markdown",
      content: "First edited\n\nSecond\n",
    },
    {
      label: "Incoming",
      format: "markdown",
      content: "First\n\nSecond\n\nThird\n",
    },
  );
  assert.equal(resMd.stats.conflict, 0);
  const mergedMd = mergeKdocThreeWay(
    { label: "Base", format: "markdown", content: "First\n\nSecond\n" },
    {
      label: "Current",
      format: "markdown",
      content: "First edited\n\nSecond\n",
    },
    {
      label: "Incoming",
      format: "markdown",
      content: "First\n\nSecond\n\nThird\n",
    },
    resMd,
  );
  assert.equal(validateKdocDocument(mergedMd).ok, true);
  assert.equal(mergedMd.content.length, 3);
  assert.equal(mergedMd.content[0]?.content?.[0]?.text, "First edited");
  assert.equal(mergedMd.content[2]?.content?.[0]?.text, "Third");
});

test("buildKdocThreeWayDiff marks identical dual-side edit, delete, and add as converged", () => {
  const base = [p("b1", "Keep"), p("b2", "Edit me"), p("b3", "Delete me")];
  const current = [
    p("b1", "Keep"),
    p("b2", "Same edit"),
    p("b4", "Same addition"),
  ];
  const incoming = [
    p("b1", "Keep"),
    p("b2", "Same edit"),
    p("b4", "Same addition"),
  ];

  const res = buildKdocThreeWayDiff(base, current, incoming);
  assert.equal(res.stats.conflict, 0);
  assert.equal(res.stats.converged, 3);
  assert.equal(res.stats.unchanged, 1);
  assert.equal(res.stats.autoMerged, 3);

  const byId = new Map(res.blocks.map((b) => [b.blockId, b]));
  assert.equal(byId.get("b2")?.status, "converged");
  assert.equal(byId.get("b2")?.origin, "both");
  assert.equal(byId.get("b2")?.autoResolved, true);
  assert.equal(byId.get("b3")?.status, "converged");
  assert.equal(byId.get("b4")?.status, "converged");

  const merged = mergeKdocThreeWay(
    base,
    current,
    incoming,
    res,
    {} satisfies KdocThreeWayMergeDecisions,
  );
  assert.equal(validateKdocDocument(merged).ok, true);
  assert.deepEqual(
    merged.content.map((n) => n.id),
    ["b1", "b2", "b4"],
  );
});

test("buildKdocThreeWayDiff detects modify/modify, modify/delete, delete/modify, and same-slot divergent adds as conflicts", () => {
  const base = [
    p("c1", "base 1"),
    p("c2", "base 2"),
    p("c3", "base 3"),
    p("c4", "anchor"),
  ];
  const current = [
    p("c1", "current 1"),
    p("c2", "current 2"),
    p("c4", "anchor"),
    p("add_cur", "current added here"),
  ];
  const incoming = [
    p("c1", "incoming 1"),
    p("c3", "incoming 3"),
    p("c4", "anchor"),
    p("add_inc", "incoming added here"),
  ];

  const res = buildKdocThreeWayDiff(base, current, incoming);
  assert.equal(res.stats.conflict, 4);
  assert.equal(res.conflictAnchorIds.length, 4);

  const byId = new Map(res.blocks.map((b) => [b.blockId, b]));
  assert.equal(byId.get("c1")?.status, "conflict");
  assert.equal(byId.get("c2")?.status, "conflict");
  assert.equal(byId.get("c3")?.status, "conflict");
  const addConflict = res.blocks.find(
    (b) => b.baseIndex === null && b.status === "conflict",
  );
  assert.ok(addConflict, "expected same-slot divergent add conflict");

  // Default unresolvedConflictPolicy === "throw" lists unresolved anchors
  assert.throws(
    () => mergeKdocThreeWay(base, current, incoming, res, {}),
    (err: unknown) => {
      assert.ok(err instanceof Error);
      for (const id of res.conflictAnchorIds) {
        assert.ok(err.message.includes(id), `missing anchor ${id} in error`);
      }
      return true;
    },
  );

  // Explicit per-block decisions across current / incoming / base
  const decisions: KdocThreeWayMergeDecisions = {
    [byId.get("c1")!.anchorId]: "base",
    [byId.get("c2")!.anchorId]: "incoming", // deletes c2
    [byId.get("c3")!.anchorId]: "incoming", // keeps incoming c3
    [addConflict.anchorId]: "incoming",
  };
  const merged = mergeKdocThreeWay(base, current, incoming, res, decisions);
  assert.equal(validateKdocDocument(merged).ok, true);
  assert.deepEqual(
    merged.content.map((n) => n.id),
    ["c1", "c3", "c4", "add_inc"],
  );
  assert.equal(merged.content[0]?.content?.[0]?.text, "base 1");
  assert.equal(merged.content[1]?.content?.[0]?.text, "incoming 3");
  assert.equal(merged.content[3]?.content?.[0]?.text, "incoming added here");

  // Explicit fallback policies
  const fallbackBase = mergeKdocThreeWay(
    base,
    current,
    incoming,
    res,
    {},
    {
      unresolvedConflictPolicy: "base",
    },
  );
  assert.deepEqual(
    fallbackBase.content.map((n) => n.id),
    ["c1", "c2", "c3", "c4"],
  );

  const fallbackCurrent = mergeKdocThreeWay(
    base,
    current,
    incoming,
    res,
    {},
    {
      unresolvedConflictPolicy: "current",
    },
  );
  assert.deepEqual(
    fallbackCurrent.content.map((n) => n.id),
    ["c1", "c2", "c4", "add_cur"],
  );

  const fallbackIncoming = mergeKdocThreeWay(
    base,
    current,
    incoming,
    res,
    {},
    {
      unresolvedConflictPolicy: "incoming",
    },
  );
  assert.deepEqual(
    fallbackIncoming.content.map((n) => n.id),
    ["c1", "c3", "c4", "add_inc"],
  );
});

test("buildKdocThreeWayDiff and mergeKdocThreeWay handle single-side moves, converged moves, and conflicting moves", () => {
  const base = [p("a", "A"), p("b", "B"), p("c", "C"), p("d", "D")];

  // 1) Incoming moves 'd' to top; current edits 'b' -> merged keeps 'd' at top AND 'b' edit
  const cur1 = [p("a", "A"), p("b", "B edited"), p("c", "C"), p("d", "D")];
  const inc1 = [p("d", "D"), p("a", "A"), p("b", "B"), p("c", "C")];
  const res1 = buildKdocThreeWayDiff(base, cur1, inc1);
  assert.equal(res1.stats.conflict, 0);
  const dBlk = res1.blocks.find((b) => b.blockId === "d");
  assert.equal(dBlk?.moved, true);
  assert.equal(dBlk?.origin, "incoming");
  const merged1 = mergeKdocThreeWay(base, cur1, inc1, res1);
  assert.deepEqual(
    merged1.content.map((n) => n.id),
    ["d", "a", "b", "c"],
  );
  assert.equal(merged1.content[2]?.content?.[0]?.text, "B edited");

  // 2) Current moves 'd' to top; incoming does not move -> merged keeps 'd' at top
  const cur2 = [p("d", "D"), p("a", "A"), p("b", "B"), p("c", "C")];
  const inc2 = [p("a", "A"), p("b", "B"), p("c", "C"), p("d", "D")];
  const res2 = buildKdocThreeWayDiff(base, cur2, inc2);
  assert.equal(res2.stats.conflict, 0);
  assert.equal(res2.blocks.find((b) => b.blockId === "d")?.moved, true);
  const merged2 = mergeKdocThreeWay(base, cur2, inc2, res2);
  assert.deepEqual(
    merged2.content.map((n) => n.id),
    ["d", "a", "b", "c"],
  );

  // 3) Both move 'd' to top -> converged
  const res3 = buildKdocThreeWayDiff(base, cur2, inc1);
  assert.equal(res3.stats.conflict, 0);
  const dConv = res3.blocks.find((b) => b.blockId === "d");
  assert.equal(dConv?.status, "converged");
  assert.equal(dConv?.moved, true);
  const merged3 = mergeKdocThreeWay(base, cur2, inc1, res3);
  assert.deepEqual(
    merged3.content.map((n) => n.id),
    ["d", "a", "b", "c"],
  );

  // 4) Conflicting move: current moves 'd' to top; incoming moves 'd' between 'a' and 'b'
  const inc4 = [p("a", "A"), p("d", "D"), p("b", "B"), p("c", "C")];
  const res4 = buildKdocThreeWayDiff(base, cur2, inc4);
  const dConf = res4.blocks.find((b) => b.blockId === "d");
  assert.equal(dConf?.status, "conflict");
  assert.equal(dConf?.moved, true);

  const mergedCur = mergeKdocThreeWay(base, cur2, inc4, res4, {
    [dConf!.anchorId]: "current",
  });
  assert.deepEqual(
    mergedCur.content.map((n) => n.id),
    ["d", "a", "b", "c"],
  );

  const mergedInc = mergeKdocThreeWay(base, cur2, inc4, res4, {
    [dConf!.anchorId]: "incoming",
  });
  assert.deepEqual(
    mergedInc.content.map((n) => n.id),
    ["a", "d", "b", "c"],
  );

  const mergedBase = mergeKdocThreeWay(base, cur2, inc4, res4, {
    [dConf!.anchorId]: "base",
  });
  assert.deepEqual(
    mergedBase.content.map((n) => n.id),
    ["a", "b", "c", "d"],
  );
});

test("buildKdocThreeWayDiff and mergeKdocThreeWay enforce readonlyBlockIds and blockPermissions protection", () => {
  const base = [
    p("ro_edit", "locked edit"),
    p("ro_del", "locked delete"),
    p("ro_move", "locked move"),
    p("free", "editable"),
  ];
  const current = [
    p("ro_edit", "locked edit"),
    p("ro_del", "locked delete"),
    p("ro_move", "locked move"),
    p("free", "editable"),
  ];
  const incoming = [
    p("ro_move", "locked move"),
    p("ro_edit", "tampered edit"),
    p("free", "incoming edit"),
  ];

  // 1) readonlyBlockIds
  const resIds = buildKdocThreeWayDiff(base, current, incoming, {
    readonlyBlockIds: ["ro_edit", "ro_del", "ro_move"],
  });
  const byId = new Map(resIds.blocks.map((b) => [b.blockId, b]));
  assert.equal(resIds.stats.readonlyViolations, 3);
  assert.equal(resIds.readonlyViolationAnchorIds.length, 3);

  for (const id of ["ro_edit", "ro_del", "ro_move"]) {
    const blk = byId.get(id)!;
    assert.equal(blk.readonlyLocked, true, `${id} should be readonlyLocked`);
    assert.equal(blk.readonlyViolation?.code, "readonly_block_locked");
    assert.equal(blk.readonlyViolation?.blockId, id);
    assert.notEqual(
      blk.autoChoice,
      "incoming",
      `${id} autoChoice must never be incoming`,
    );
  }
  assert.equal(byId.get("free")?.readonlyLocked, false);
  assert.equal(byId.get("free")?.autoChoice, "incoming");

  const mergedIds = mergeKdocThreeWay(base, current, incoming, resIds);
  assert.equal(validateKdocDocument(mergedIds).ok, true);
  assert.deepEqual(
    mergedIds.content.map((n) => n.id),
    ["ro_edit", "ro_del", "ro_move", "free"],
  );
  assert.equal(mergedIds.content[0]?.content?.[0]?.text, "locked edit");
  assert.equal(mergedIds.content[3]?.content?.[0]?.text, "incoming edit");

  // 2) blockPermissions (!edit, !delete, !move)
  const resPerm = buildKdocThreeWayDiff(base, current, incoming, {
    blockPermissions: {
      blocks: {
        ro_edit: { edit: false },
        ro_del: { delete: false },
        ro_move: { move: false },
      },
    },
  });
  assert.equal(resPerm.stats.readonlyViolations, 3);
  const permById = new Map(resPerm.blocks.map((b) => [b.blockId, b]));
  assert.equal(permById.get("ro_edit")?.readonlyLocked, true);
  assert.equal(permById.get("ro_del")?.readonlyLocked, true);
  assert.equal(permById.get("ro_move")?.readonlyLocked, true);

  // 3) Hard guard: picking "incoming" on a readonly-locked conflict MUST throw
  const conflictCurrent = [
    p("ro_edit", "current edit"),
    p("ro_del", "locked delete"),
    p("ro_move", "locked move"),
    p("free", "editable"),
  ];
  const resConflict = buildKdocThreeWayDiff(base, conflictCurrent, incoming, {
    blockPermissions: {
      blocks: { ro_edit: { edit: false } },
    },
  });
  const roEditConflict = resConflict.blocks.find(
    (b) => b.blockId === "ro_edit",
  )!;
  assert.equal(roEditConflict.status, "conflict");
  assert.equal(roEditConflict.readonlyLocked, true);
  assert.throws(
    () =>
      mergeKdocThreeWay(base, conflictCurrent, incoming, resConflict, {
        [roEditConflict.anchorId]: "incoming",
      }),
    /readonly|locked/i,
  );
  assert.throws(
    () =>
      mergeKdocThreeWay(
        base,
        conflictCurrent,
        incoming,
        resConflict,
        {},
        { unresolvedConflictPolicy: "incoming" },
      ),
    /readonly|locked/i,
  );
  const safeMerged = mergeKdocThreeWay(
    base,
    conflictCurrent,
    incoming,
    resConflict,
    { [roEditConflict.anchorId]: "current" },
  );
  assert.equal(
    safeMerged.content.find((n) => n.id === "ro_edit")?.content?.[0]?.text,
    "current edit",
  );

  // 4) Nested readonly child inside a section container
  const secBase = [
    {
      type: "section",
      attrs: { id: "sec1" },
      content: [p("sec_ro", "locked child"), p("sec_ok", "free child")],
    },
  ];
  const secIncoming = [
    {
      type: "section",
      attrs: { id: "sec1" },
      content: [p("sec_ro", "tampered child"), p("sec_ok", "free child")],
    },
  ];
  const resNested = buildKdocThreeWayDiff(secBase, secBase, secIncoming, {
    blockPermissions: {
      blocks: { sec_ro: { edit: false } },
    },
  });
  assert.equal(resNested.stats.readonlyViolations, 1);
  assert.equal(resNested.blocks[0]?.readonlyLocked, true);
  assert.equal(resNested.blocks[0]?.readonlyViolation?.blockId, "sec_ro");
  assert.equal(resNested.blocks[0]?.autoChoice, "current");
});

test("mergeKdocThreeWay deduplicates duplicate block IDs and documentLink occurrenceIds and always enforces KDoc V1 validation", () => {
  const baseDup: JSONContent[] = [p("anchor", "Base anchor")];
  const curDup: JSONContent[] = [
    {
      type: "paragraph",
      attrs: { id: "shared_id" },
      content: [
        {
          type: "text",
          text: "Cur link",
          marks: [
            {
              type: "documentLink",
              attrs: { documentId: "doc_1", occurrenceId: "occ_dup" },
            },
          ],
        },
      ],
    },
    p("anchor", "Base anchor"),
  ];
  const incDup: JSONContent[] = [
    p("anchor", "Base anchor"),
    {
      type: "paragraph",
      attrs: { id: "shared_id" },
      content: [
        {
          type: "text",
          text: "Inc ",
          marks: [
            {
              type: "documentLink",
              attrs: { documentId: "doc_2", occurrenceId: "occ_dup" },
            },
          ],
        },
        { type: "hardBreak" },
        {
          type: "text",
          text: "link",
          marks: [
            {
              type: "documentLink",
              attrs: { documentId: "doc_2", occurrenceId: "occ_dup" },
            },
          ],
        },
      ],
    },
    {
      type: "paragraph",
      attrs: { id: "shared_id" },
      content: [
        {
          type: "text",
          text: "Extra dup",
          marks: [
            {
              type: "documentLink",
              attrs: { documentId: "doc_3", occurrenceId: "occ_dup" },
            },
          ],
        },
      ],
    },
  ];

  const res = buildKdocThreeWayDiff(baseDup, curDup, incDup);
  const conflict = res.blocks.find((b) => b.status === "conflict");
  const decisions: KdocThreeWayMergeDecisions = conflict
    ? { [conflict.anchorId]: "incoming" }
    : {};
  const merged = mergeKdocThreeWay(baseDup, curDup, incDup, res, decisions);
  const check = validateKdocDocument(merged);
  assert.equal(check.ok, true, JSON.stringify(check.ok ? [] : check.issues));
  assert.equal(merged.content.length, 3);
  assert.equal(
    new Set(merged.content.map((n) => n.id)).size,
    3,
    "all block IDs must be unique",
  );

  // Invalid KDoc output (e.g. external-only image src without assetId) must throw
  const badBase: JSONContent[] = [];
  const badCur: JSONContent[] = [
    {
      type: "image",
      attrs: {
        id: "img1",
        src: "http://127.0.0.1:4321/local.png",
        altText: "loopback",
      },
    },
  ];
  const badInc: JSONContent[] = [];
  const badRes = buildKdocThreeWayDiff(badBase, badCur, badInc);
  assert.throws(
    () => mergeKdocThreeWay(badBase, badCur, badInc, badRes),
    /mergeKdocThreeWay produced invalid KDoc V1 document/,
  );
});
