import assert from "node:assert/strict";
import test from "node:test";
import { composeKdocDocuments, decomposeKdocDocument } from "../src/compose.ts";
import { validateKdocDocument, type KDocDocument } from "../src/index.ts";
import { validateBlockPermissionChanges } from "../src/permissions.ts";

const KDOC_ID_RE = /^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/;

function makeDoc(content: KDocDocument["content"]): KDocDocument {
  return {
    schema: "kdoc",
    version: 1,
    type: "document",
    content,
  };
}

test("composes multiple sources and reused module with flat sections, deterministic unique blockIds, and bidirectional sourceMap", () => {
  const sharedModule = makeDoc([
    {
      type: "section",
      id: "req-1",
      content: [
        {
          type: "heading",
          id: "h-1",
          attrs: { level: 1 },
          content: [{ type: "text", text: "Shared Requirement" }],
        },
        {
          type: "paragraph",
          id: "p-1",
          content: [{ type: "text", text: "Must be reliable." }],
        },
      ],
    },
  ]);

  const longId = "x".repeat(120);
  const specialSource = "mod:alpha/v2";
  const otherSourceDoc = makeDoc([
    {
      type: "paragraph",
      id: "req-1",
      content: [{ type: "text", text: "Colliding paragraph id" }],
    },
    {
      type: "paragraph",
      id: longId,
      content: [{ type: "text", text: "Very long id first" }],
    },
  ]);
  const longCollisionDoc = makeDoc([
    {
      type: "paragraph",
      id: longId,
      content: [{ type: "text", text: "Very long id duplicate" }],
    },
  ]);

  const result = composeKdocDocuments([
    {
      sourceId: "m1",
      documentId: "mod-shared",
      document: sharedModule,
      headerSection: {
        type: "section",
        id: "hdr-1",
        content: [
          {
            type: "heading",
            id: "hdr-h1",
            attrs: { level: 1 },
            content: [{ type: "text", text: "Module 1" }],
          },
        ],
      },
    },
    {
      sourceId: "m2",
      documentId: "mod-shared",
      document: sharedModule,
    },
    {
      sourceId: specialSource,
      documentId: "mod-other",
      document: otherSourceDoc,
    },
    {
      sourceId: "very-long-source-identifier-for-collision-check",
      documentId: "mod-long",
      document: longCollisionDoc,
    },
  ]);

  // Valid KDoc with flat top-level sections and zero duplicate or invalid IDs.
  const validated = validateKdocDocument(result.document);
  assert.equal(validated.ok, true);
  assert.equal(result.document.content[0]?.type, "section");
  assert.equal(result.document.content[0]?.id, "hdr-1");
  assert.equal(result.document.content[1]?.type, "section");
  assert.equal(result.document.content[1]?.id, "req-1");
  assert.equal(result.document.content[2]?.type, "section");
  for (const top of result.document.content) {
    assert.ok(top.id && KDOC_ID_RE.test(top.id));
    if (top.type === "section") {
      for (const child of top.content ?? []) {
        assert.notEqual(child.type, "section");
      }
    }
  }

  // First occurrence keeps original id; collisions get deterministic valid namespaced ids.
  assert.equal(result.sourceMap.bySourceKey["m1::req-1"], "req-1");
  assert.equal(result.sourceMap.bySourceKey["m1::h-1"], "h-1");
  assert.equal(result.sourceMap.bySourceKey["m1::hdr-1"], "hdr-1");
  assert.equal(
    result.sourceMap.byCompositeId["hdr-1"]?.isSyntheticHeader,
    true,
  );

  const m2ReqId = result.sourceMap.bySourceKey["m2::req-1"];
  assert.equal(m2ReqId, "m2__req-1");
  assert.equal(
    result.sourceMap.byCompositeId[m2ReqId]?.originalBlockId,
    "req-1",
  );
  assert.equal(result.sourceMap.byCompositeId[m2ReqId]?.sourceId, "m2");

  const otherReqId = result.sourceMap.bySourceKey[`${specialSource}::req-1`];
  assert.ok(otherReqId && KDOC_ID_RE.test(otherReqId));
  assert.notEqual(otherReqId, "req-1");
  assert.notEqual(otherReqId, m2ReqId);

  const longFirst = result.sourceMap.bySourceKey[`${specialSource}::${longId}`];
  const longSecond =
    result.sourceMap.bySourceKey[
      `very-long-source-identifier-for-collision-check::${longId}`
    ];
  assert.equal(longFirst, longId);
  assert.ok(longSecond && KDOC_ID_RE.test(longSecond));
  assert.ok(longSecond.length <= 128);
  assert.notEqual(longSecond, longFirst);

  // Determinism across repeated runs.
  const rerun = composeKdocDocuments([
    {
      sourceId: "m1",
      documentId: "mod-shared",
      document: sharedModule,
      headerSection: {
        type: "section",
        id: "hdr-1",
        content: [
          {
            type: "heading",
            id: "hdr-h1",
            attrs: { level: 1 },
            content: [{ type: "text", text: "Module 1" }],
          },
        ],
      },
    },
    {
      sourceId: "m2",
      documentId: "mod-shared",
      document: sharedModule,
    },
    {
      sourceId: specialSource,
      documentId: "mod-other",
      document: otherSourceDoc,
    },
    {
      sourceId: "very-long-source-identifier-for-collision-check",
      documentId: "mod-long",
      document: longCollisionDoc,
    },
  ]);
  assert.deepEqual(rerun.sourceMap, result.sourceMap);
  assert.deepEqual(rerun.document, result.document);

  // Round-trip decompose drops synthetic header and restores original IDs.
  const decomposed = decomposeKdocDocument(result.document, result.sourceMap);
  assert.equal(decomposed.ok, true);
  assert.equal(decomposed.unassignedBlockIds.length, 0);
  assert.deepEqual(decomposed.sources[0]?.document, sharedModule);
  assert.deepEqual(decomposed.sources[1]?.document, sharedModule);
  assert.deepEqual(decomposed.sources[2]?.document, otherSourceDoc);
  assert.deepEqual(decomposed.sources[3]?.document, longCollisionDoc);
  assert.equal(decomposed.sources[0]?.changed, false);
});

test("locks pinned revision and readOnly sources, applies headingOffset, and restores original heading levels losslessly", () => {
  const pinnedDoc = makeDoc([
    {
      type: "section",
      id: "pin-sec",
      content: [
        {
          type: "heading",
          id: "pin-h1",
          attrs: { level: 1 },
          content: [{ type: "text", text: "Pinned title" }],
        },
        {
          type: "heading",
          id: "pin-h5",
          attrs: { level: 5 },
          content: [{ type: "text", text: "Deep pinned heading" }],
        },
      ],
    },
  ]);

  const editableDoc = makeDoc([
    {
      type: "section",
      id: "ed-sec",
      content: [
        {
          type: "heading",
          id: "ed-h2",
          attrs: { level: 2 },
          content: [{ type: "text", text: "Editable title" }],
        },
        {
          type: "heading",
          id: "ed-h5",
          attrs: { level: 5 },
          content: [{ type: "text", text: "Clamped heading" }],
        },
        {
          type: "paragraph",
          id: "ed-p1",
          content: [{ type: "text", text: "Original body" }],
        },
      ],
    },
  ]);

  const composed = composeKdocDocuments([
    {
      sourceId: "pinned",
      documentId: "doc-pinned",
      revision: 3,
      document: pinnedDoc,
      headerSection: {
        type: "section",
        id: "pin-hdr",
        content: [
          {
            type: "heading",
            id: "pin-hdr-h",
            attrs: { level: 2 },
            content: [{ type: "text", text: "Pinned Header" }],
          },
        ],
      },
      headingOffset: 1,
    },
    {
      sourceId: "editable",
      documentId: "doc-editable",
      document: editableDoc,
      headingOffset: 2,
      blockPermissions: {
        blocks: {
          "ed-h2": { edit: false, delete: false, move: false },
        },
      },
    },
  ]);

  // Pinned source and its synthetic header are strictly locked readonly.
  // Because editable immediately follows pinned with default boundary policy,
  // pin-sec exposes insertAfter: true strictly to allow prepending into editable.
  assert.equal(composed.permissionPolicy.blocks?.["pin-hdr"], "readonly");
  assert.deepEqual(composed.permissionPolicy.blocks?.["pin-sec"], {
    edit: false,
    delete: false,
    move: false,
    insertBefore: false,
    insertAfter: true,
    insertChild: false,
  });
  assert.equal(composed.permissionPolicy.blocks?.["pin-h1"], "readonly");

  // Under boundaryInsertPolicy="reject", pin-sec remains strictly "readonly".
  const composedReject = composeKdocDocuments(
    [
      {
        sourceId: "pinned",
        documentId: "doc-pinned",
        revision: 3,
        document: pinnedDoc,
      },
      {
        sourceId: "editable",
        documentId: "doc-editable",
        document: editableDoc,
      },
    ],
    { boundaryInsertPolicy: "reject" },
  );
  assert.equal(composedReject.permissionPolicy.blocks?.["pin-sec"], "readonly");

  // Headings offset with clamp(level + offset, 1, 6); synthetic header stays unshifted.
  assert.equal(composed.document.content[0]?.content?.[0]?.attrs?.level, 2);
  assert.equal(composed.document.content[1]?.content?.[0]?.attrs?.level, 2);
  assert.equal(composed.document.content[1]?.content?.[1]?.attrs?.level, 6);
  assert.equal(composed.document.content[2]?.content?.[0]?.attrs?.level, 4);
  assert.equal(composed.document.content[2]?.content?.[1]?.attrs?.level, 6);

  // Edit body paragraph in editable source and insert a new heading inside it.
  const edited = structuredClone(composed.document);
  edited.content[2].content![2].content = [
    { type: "text", text: "Updated body" },
  ];
  edited.content[2].content!.push({
    type: "heading",
    id: "new-h",
    attrs: { level: 5 },
    content: [{ type: "text", text: "New child heading" }],
  });

  const decomposed = decomposeKdocDocument(edited, composed.sourceMap, {
    baseDocuments: {
      pinned: pinnedDoc,
      editable: editableDoc,
    },
    validateWithPolicy: {
      editable: {
        blocks: {
          "ed-h2": { edit: false, delete: false, move: false },
        },
      },
    },
  });

  assert.equal(decomposed.ok, true);
  assert.equal(decomposed.sources[0]?.changed, false);
  assert.deepEqual(decomposed.sources[0]?.document, pinnedDoc);
  assert.equal(decomposed.sources[1]?.changed, true);
  assert.deepEqual(decomposed.sources[1]?.insertedBlockIds, ["new-h"]);
  // Clamped heading h5 -> h6 restores back to original h5!
  assert.equal(
    decomposed.sources[1]?.document.content[0]?.content?.[1]?.attrs?.level,
    5,
  );
  // Newly created heading reverses headingOffset (5 - 2 = 3).
  assert.equal(
    decomposed.sources[1]?.document.content[0]?.content?.[3]?.attrs?.level,
    3,
  );

  // Tampering with pinned source is caught by validateBlockPermissionChanges during decompose.
  const tampered = structuredClone(composed.document);
  tampered.content[1].content![0].content = [
    { type: "text", text: "Tampered pinned title" },
  ];
  const tamperResult = decomposeKdocDocument(tampered, composed.sourceMap, {
    baseDocuments: { pinned: pinnedDoc, editable: editableDoc },
  });
  assert.equal(tamperResult.ok, false);
  assert.equal(
    tamperResult.violations.some(
      (v) => v.blockId === "pin-h1" && v.code === "edit_forbidden",
    ),
    true,
  );
});

test("blocks cross-boundary drag/merge and enforces boundaryInsertPolicy and attachTo ownership", () => {
  const docA = makeDoc([
    {
      type: "section",
      id: "a-sec-1",
      content: [
        {
          type: "paragraph",
          id: "a-p1",
          content: [{ type: "text", text: "A1" }],
        },
      ],
    },
    {
      type: "section",
      id: "a-sec-2",
      content: [
        {
          type: "paragraph",
          id: "a-p2",
          content: [{ type: "text", text: "A2" }],
        },
      ],
    },
  ]);
  const docB = makeDoc([
    {
      type: "section",
      id: "b-sec-1",
      content: [
        {
          type: "paragraph",
          id: "b-p1",
          content: [{ type: "text", text: "B1" }],
        },
      ],
    },
  ]);

  const rejected = composeKdocDocuments(
    [
      { sourceId: "A", documentId: "doc-a", document: docA },
      { sourceId: "B", documentId: "doc-b", document: docB },
    ],
    { boundaryInsertPolicy: "reject" },
  );

  // canInsertAt blocks dragging a-sec-1 across B boundary and merging a-p1 into b-sec-1.
  const crossDrag = rejected.structureConstraint.canInsertAt?.({
    doc: rejected.document,
    parentType: "doc",
    parentId: null,
    parentPos: null,
    index: 3,
    candidateType: "section",
    candidateNode: rejected.document.content[0],
    source: "drop",
  });
  assert.equal(
    typeof crossDrag === "object" && crossDrag.allowed === false,
    true,
  );

  const crossMerge = rejected.structureConstraint.canInsertAt?.({
    doc: rejected.document,
    parentType: "section",
    parentId: "b-sec-1",
    parentPos: 0,
    index: 0,
    candidateType: "paragraph",
    candidateNode: rejected.document.content[0].content?.[0],
    source: "drop",
  });
  assert.equal(
    typeof crossMerge === "object" && crossMerge.allowed === false,
    true,
  );

  // New block at boundary between A and B is rejected under boundaryInsertPolicy="reject".
  const boundaryInsert = rejected.structureConstraint.canInsertAt?.({
    doc: rejected.document,
    parentType: "doc",
    parentId: null,
    parentPos: null,
    index: 2,
    candidateType: "paragraph",
    candidateNode: {
      type: "paragraph",
      id: "new-boundary",
      content: [{ type: "text", text: "x" }],
    },
    source: "menu",
  });
  assert.equal(
    typeof boundaryInsert === "object" && boundaryInsert.allowed === false,
    true,
  );

  // Interleaving top-level sections fails validateStructure.
  const interleaved = makeDoc([
    rejected.document.content[0],
    rejected.document.content[2],
    rejected.document.content[1],
  ]);
  const interleaveViolations =
    rejected.structureConstraint.validateStructure?.(interleaved) ?? [];
  assert.equal(
    interleaveViolations.some(
      (v) => v.code === "cross_boundary_move_forbidden",
    ),
    true,
  );

  // Cross-source child nesting (merge) fails validateStructure & decompose.
  const merged = structuredClone(rejected.document);
  merged.content[2].content!.push(merged.content[0].content!.pop()!);
  merged.content[0].content!.push({
    type: "paragraph",
    id: "a-filler",
    content: [{ type: "text", text: "filler" }],
  });
  const mergeViolations =
    rejected.structureConstraint.validateStructure?.(merged) ?? [];
  assert.equal(
    mergeViolations.some((v) => v.code === "cross_boundary_move_forbidden"),
    true,
  );

  // Decompose boundary insertion policies: internal -> auto assign; boundary -> attachTo / ambiguity / reject.
  const withInternalNew = structuredClone(rejected.document);
  withInternalNew.content.splice(1, 0, {
    type: "paragraph",
    id: "internal-new",
    content: [{ type: "text", text: "Inside A" }],
  });
  const internalRes = decomposeKdocDocument(
    withInternalNew,
    rejected.sourceMap,
  );
  assert.equal(internalRes.ok, true);
  assert.deepEqual(internalRes.sources[0]?.insertedBlockIds, ["internal-new"]);
  assert.deepEqual(internalRes.sources[1]?.insertedBlockIds, []);

  const withBoundaryNew = structuredClone(rejected.document);
  withBoundaryNew.content.splice(2, 0, {
    type: "paragraph",
    id: "boundary-new",
    content: [{ type: "text", text: "Between A and B" }],
  });

  // Both writable without explicit attachTo -> ambiguous rejection.
  const ambiguous = decomposeKdocDocument(withBoundaryNew, rejected.sourceMap);
  assert.equal(ambiguous.ok, false);
  assert.deepEqual(ambiguous.unassignedBlockIds, ["boundary-new"]);

  // Explicit attachTo: "reject" rejects.
  const explicitReject = decomposeKdocDocument(
    withBoundaryNew,
    rejected.sourceMap,
    { attachTo: "reject" },
  );
  assert.equal(explicitReject.ok, false);
  assert.deepEqual(explicitReject.unassignedBlockIds, ["boundary-new"]);

  // Explicit attachTo: "previous" assigns to A; "next" assigns to B.
  const prevRes = decomposeKdocDocument(withBoundaryNew, rejected.sourceMap, {
    attachTo: "previous",
  });
  assert.equal(prevRes.ok, true);
  assert.deepEqual(prevRes.sources[0]?.insertedBlockIds, ["boundary-new"]);

  const nextRes = decomposeKdocDocument(withBoundaryNew, rejected.sourceMap, {
    attachTo: "next",
  });
  assert.equal(nextRes.ok, true);
  assert.deepEqual(nextRes.sources[1]?.insertedBlockIds, ["boundary-new"]);

  // Default inference picks the unique allowed side based on insertAfter / insertBefore.
  const inferred = decomposeKdocDocument(withBoundaryNew, rejected.sourceMap, {
    baseDocuments: { A: docA, B: docB },
    validateWithPolicy: {
      A: { blocks: { "a-sec-2": { insertAfter: false } } },
      B: { blocks: { "b-sec-1": { insertBefore: true } } },
    },
  });
  assert.equal(inferred.ok, true);
  assert.deepEqual(inferred.sources[1]?.insertedBlockIds, ["boundary-new"]);
});

test("validateStructure accepts nested children inside a top-level synthetic headerSection while rejecting misplaced synthetic headers", () => {
  const composed = composeKdocDocuments([
    {
      sourceId: "live",
      documentId: "doc-live",
      headerSection: {
        type: "section",
        id: "hdr-live",
        content: [
          {
            type: "heading",
            id: "hdr-live-h",
            attrs: { level: 1 },
            content: [{ type: "text", text: "Live Header" }],
          },
        ],
      },
      document: makeDoc([
        {
          type: "section",
          id: "req-1",
          content: [
            {
              type: "paragraph",
              id: "req-1-p",
              content: [{ type: "text", text: "Body" }],
            },
          ],
        },
      ]),
    },
  ]);

  const initialViolations =
    composed.structureConstraint.validateStructure?.(composed.document) ?? [];
  assert.deepEqual(initialViolations, []);

  // Moving the synthetic heading child out into a normal body section must still be rejected.
  const misplaced = structuredClone(composed.document);
  const movedChild = misplaced.content[0].content!.pop()!;
  misplaced.content[0].content!.push({
    type: "paragraph",
    id: "hdr-filler",
    content: [{ type: "text", text: "filler" }],
  });
  misplaced.content[1].content!.push(movedChild);
  const misplacedViolations =
    composed.structureConstraint.validateStructure?.(misplaced) ?? [];
  assert.equal(
    misplacedViolations.some((v) => v.code === "synthetic_header_misplaced"),
    true,
  );
});

test("preserves user edits to existing heading levels with and without headingOffset", () => {
  const zeroOffsetDoc = makeDoc([
    {
      type: "heading",
      id: "h-zero",
      attrs: { level: 2 },
      content: [{ type: "text", text: "Zero offset" }],
    },
  ]);
  const shiftedDoc = makeDoc([
    {
      type: "heading",
      id: "h-shift",
      attrs: { level: 2 },
      content: [{ type: "text", text: "Shifted" }],
    },
    {
      type: "heading",
      id: "h-clamped",
      attrs: { level: 5 },
      content: [{ type: "text", text: "Clamped" }],
    },
  ]);
  const roDoc = makeDoc([
    {
      type: "heading",
      id: "h-ro",
      attrs: { level: 2 },
      content: [{ type: "text", text: "Readonly" }],
    },
  ]);

  const composed = composeKdocDocuments([
    {
      sourceId: "zero",
      documentId: "doc-zero",
      document: zeroOffsetDoc,
      headingOffset: 0,
    },
    {
      sourceId: "shift",
      documentId: "doc-shift",
      document: shiftedDoc,
      headingOffset: 1,
    },
    {
      sourceId: "clamped",
      documentId: "doc-clamped",
      document: makeDoc([
        {
          type: "heading",
          id: "h-clamp-edit",
          attrs: { level: 5 },
          content: [{ type: "text", text: "Clamp edit" }],
        },
        {
          type: "heading",
          id: "h-clamp-keep",
          attrs: { level: 5 },
          content: [{ type: "text", text: "Clamp keep" }],
        },
      ]),
      headingOffset: 2,
    },
    {
      sourceId: "ro",
      documentId: "doc-ro",
      readOnly: true,
      document: roDoc,
    },
  ]);

  const edited = structuredClone(composed.document);
  // h-zero: H2 -> H3 (offset 0 must NOT roll back to H2)
  edited.content[0].attrs!.level = 3;
  // h-shift: composed H3 -> H5 (offset 1 -> restored H4)
  edited.content[1].attrs!.level = 5;
  // h-clamped: composed H6 -> untouched -> restored H5
  // h-clamp-edit: composed H6 (orig 5 + offset 2) -> edited to H4 -> restored H2 (4 - 2)
  edited.content[3].attrs!.level = 4;
  // h-clamp-keep: composed H6 -> untouched -> restored H5

  const res = decomposeKdocDocument(edited, composed.sourceMap, {
    baseDocuments: { zero: zeroOffsetDoc, shift: shiftedDoc, ro: roDoc },
  });
  assert.equal(res.ok, true);
  assert.equal(res.sources[0]?.document.content[0]?.attrs?.level, 3);
  assert.equal(res.sources[1]?.document.content[0]?.attrs?.level, 4);
  assert.equal(res.sources[1]?.document.content[1]?.attrs?.level, 5);
  assert.equal(res.sources[2]?.document.content[0]?.attrs?.level, 2);
  assert.equal(res.sources[2]?.document.content[1]?.attrs?.level, 5);

  // Tampering heading level in a read-only source is caught as edit_forbidden.
  const tamperedRo = structuredClone(composed.document);
  tamperedRo.content[5].attrs!.level = 4;
  const tamperedRes = decomposeKdocDocument(tamperedRo, composed.sourceMap, {
    baseDocuments: { ro: roDoc },
  });
  assert.equal(tamperedRes.ok, false);
  assert.equal(
    tamperedRes.violations.some(
      (v) => v.blockId === "h-ro" && v.code === "edit_forbidden",
    ),
    true,
  );
});

test("aligns boundaryInsertPolicy across canInsertAt, validateStructure, permissionPolicy, and decompose", () => {
  const docA = makeDoc([
    {
      type: "paragraph",
      id: "a1",
      content: [{ type: "text", text: "A1" }],
    },
  ]);
  const docB = makeDoc([
    {
      type: "paragraph",
      id: "b1",
      content: [{ type: "text", text: "B1" }],
    },
  ]);
  const newBlock = {
    type: "paragraph" as const,
    id: "new-mid",
    content: [{ type: "text" as const, text: "Mid" }],
  };

  // 1. Default policy between two writable sources rejects consistently (ambiguous).
  const amb = composeKdocDocuments([
    { sourceId: "A", documentId: "doc-a", document: docA },
    { sourceId: "B", documentId: "doc-b", document: docB },
  ]);
  const ambInsert = amb.structureConstraint.canInsertAt?.({
    doc: amb.document,
    parentType: "doc",
    parentId: null,
    parentPos: null,
    index: 1,
    candidateType: "paragraph",
    candidateNode: newBlock,
    source: "menu",
  });
  assert.equal(
    typeof ambInsert === "object" && ambInsert.allowed === false,
    true,
  );
  const ambEdited = structuredClone(amb.document);
  ambEdited.content.splice(1, 0, newBlock);
  assert.equal(
    (amb.structureConstraint.validateStructure?.(ambEdited) ?? []).some(
      (v) => v.code === "boundary_insert_forbidden",
    ),
    true,
  );
  assert.equal(decomposeKdocDocument(ambEdited, amb.sourceMap).ok, false);

  // 2. Explicit previous / next policies allow across all 4 layers.
  for (const policy of ["previous", "next"] as const) {
    const comp = composeKdocDocuments(
      [
        { sourceId: "A", documentId: "doc-a", document: docA },
        { sourceId: "B", documentId: "doc-b", document: docB },
      ],
      { boundaryInsertPolicy: policy },
    );
    const allowed = comp.structureConstraint.canInsertAt?.({
      doc: comp.document,
      parentType: "doc",
      parentId: null,
      parentPos: null,
      index: 1,
      candidateType: "paragraph",
      candidateNode: newBlock,
      source: "menu",
    });
    assert.equal(allowed, true);
    const nextDoc = structuredClone(comp.document);
    nextDoc.content.splice(1, 0, newBlock);
    assert.deepEqual(
      comp.structureConstraint.validateStructure?.(nextDoc) ?? [],
      [],
    );
    assert.equal(
      validateBlockPermissionChanges(
        comp.document,
        nextDoc,
        comp.permissionPolicy,
        { structureConstraint: comp.structureConstraint },
      ).ok,
      true,
    );
    const dec = decomposeKdocDocument(nextDoc, comp.sourceMap, {
      attachTo: policy,
    });
    assert.equal(dec.ok, true);
    assert.deepEqual(
      dec.sources[policy === "previous" ? 0 : 1]?.insertedBlockIds,
      ["new-mid"],
    );
  }

  // 3. Readonly neighbor + writable neighbor seamlessly permits boundary insert for writable side.
  const roWritable = composeKdocDocuments([
    { sourceId: "RO", documentId: "doc-ro", readOnly: true, document: docA },
    { sourceId: "WR", documentId: "doc-wr", document: docB },
  ]);
  const rwDoc = structuredClone(roWritable.document);
  rwDoc.content.splice(1, 0, newBlock);
  assert.equal(
    roWritable.structureConstraint.canInsertAt?.({
      doc: roWritable.document,
      parentType: "doc",
      parentId: null,
      parentPos: null,
      index: 1,
      candidateType: "paragraph",
      candidateNode: newBlock,
      source: "menu",
    }),
    true,
  );
  assert.equal(
    validateBlockPermissionChanges(
      roWritable.document,
      rwDoc,
      roWritable.permissionPolicy,
      { structureConstraint: roWritable.structureConstraint },
    ).ok,
    true,
  );
  const rwDec = decomposeKdocDocument(rwDoc, roWritable.sourceMap);
  assert.equal(rwDec.ok, true);
  assert.deepEqual(rwDec.sources[1]?.insertedBlockIds, ["new-mid"]);
});

test("allows inserting first item directly below a writable synthetic header while blocking inserts above it", () => {
  const headerOf = (id: string, title: string) => ({
    type: "section" as const,
    id,
    content: [
      {
        type: "heading" as const,
        id: `${id}-h`,
        attrs: { level: 1 },
        content: [{ type: "text" as const, text: title }],
      },
    ],
  });

  const nonEmpty = makeDoc([
    {
      type: "paragraph",
      id: "first-p",
      content: [{ type: "text", text: "Existing" }],
    },
  ]);
  const lockedFirst = makeDoc([
    {
      type: "paragraph",
      id: "locked-first-p",
      content: [{ type: "text", text: "Locked first" }],
    },
  ]);
  const emptyDoc = makeDoc([]);

  const composed = composeKdocDocuments([
    {
      sourceId: "s-open",
      documentId: "d-open",
      headerSection: headerOf("hdr-open", "Open"),
      document: nonEmpty,
    },
    {
      sourceId: "s-locked-first",
      documentId: "d-locked",
      headerSection: headerOf("hdr-locked", "Locked First"),
      document: lockedFirst,
      blockPermissions: {
        blocks: { "locked-first-p": { insertBefore: false } },
      },
    },
    {
      sourceId: "s-empty",
      documentId: "d-empty",
      headerSection: headerOf("hdr-empty", "Empty"),
      document: emptyDoc,
    },
  ]);

  // Writable synthetic header opens insertAfter: true while keeping edit/delete/move/insertBefore/insertChild locked.
  assert.deepEqual(composed.permissionPolicy.blocks?.["hdr-open"], {
    edit: false,
    delete: false,
    move: false,
    insertBefore: false,
    insertAfter: true,
    insertChild: false,
  });
  assert.equal(composed.permissionPolicy.blocks?.["hdr-open-h"], "readonly");

  // Inserting directly under hdr-open (index 1) passes all layers and assigns to s-open.
  const firstInsertDoc = structuredClone(composed.document);
  firstInsertDoc.content.splice(1, 0, {
    type: "paragraph",
    id: "new-first",
    content: [{ type: "text", text: "New first item" }],
  });
  assert.equal(
    validateBlockPermissionChanges(
      composed.document,
      firstInsertDoc,
      composed.permissionPolicy,
      { structureConstraint: composed.structureConstraint },
    ).ok,
    true,
  );
  const firstDec = decomposeKdocDocument(firstInsertDoc, composed.sourceMap);
  assert.equal(firstDec.ok, true);
  assert.deepEqual(firstDec.sources[0]?.insertedBlockIds, ["new-first"]);

  // Inserting above hdr-open (index 0) is rejected.
  const aboveHeader = composed.structureConstraint.canInsertAt?.({
    doc: composed.document,
    parentType: "doc",
    parentId: null,
    parentPos: null,
    index: 0,
    candidateType: "paragraph",
    candidateNode: { type: "paragraph", id: "above", content: [] },
    source: "menu",
  });
  assert.equal(
    typeof aboveHeader === "object" && aboveHeader.allowed === false,
    true,
  );
  const aboveHeaderDoc = structuredClone(composed.document);
  aboveHeaderDoc.content.splice(0, 0, {
    type: "paragraph",
    id: "above",
    content: [],
  });
  assert.equal(
    decomposeKdocDocument(aboveHeaderDoc, composed.sourceMap, {
      attachTo: "next",
    }).ok,
    false,
  );

  // First block with explicit insertBefore: false still blocks prepending beneath hdr-locked.
  const underLocked = structuredClone(composed.document);
  underLocked.content.splice(3, 0, {
    type: "paragraph",
    id: "blocked-before-locked",
    content: [],
  });
  assert.equal(
    validateBlockPermissionChanges(
      composed.document,
      underLocked,
      composed.permissionPolicy,
      { structureConstraint: composed.structureConstraint },
    ).violations.some((v) => v.code === "insert_before_forbidden"),
    true,
  );

  // Empty source accepts its first block directly below hdr-empty.
  const underEmpty = structuredClone(composed.document);
  underEmpty.content.push({
    type: "paragraph",
    id: "empty-first",
    content: [{ type: "text", text: "First in empty" }],
  });
  assert.equal(
    validateBlockPermissionChanges(
      composed.document,
      underEmpty,
      composed.permissionPolicy,
      { structureConstraint: composed.structureConstraint },
    ).ok,
    true,
  );
  const emptyDec = decomposeKdocDocument(underEmpty, composed.sourceMap);
  assert.equal(emptyDec.ok, true);
  assert.deepEqual(emptyDec.sources[2]?.insertedBlockIds, ["empty-first"]);
});

test("rejects whole-source reordering and blocks moved above their own synthetic header", () => {
  const docA = makeDoc([
    { type: "paragraph", id: "a1", content: [{ type: "text", text: "A1" }] },
  ]);
  const docB = makeDoc([
    { type: "paragraph", id: "b1", content: [{ type: "text", text: "B1" }] },
  ]);
  const composed = composeKdocDocuments([
    {
      sourceId: "A",
      documentId: "doc-a",
      headerSection: {
        type: "section",
        id: "hdr-a",
        content: [
          {
            type: "heading",
            id: "hdr-a-h",
            attrs: { level: 1 },
            content: [{ type: "text", text: "A Header" }],
          },
        ],
      },
      document: docA,
    },
    { sourceId: "B", documentId: "doc-b", document: docB },
  ]);

  // Swap whole sources: [B, A]
  const swapped = makeDoc([
    composed.document.content[2],
    composed.document.content[0],
    composed.document.content[1],
  ]);
  assert.equal(
    (composed.structureConstraint.validateStructure?.(swapped) ?? []).some(
      (v) => v.code === "cross_boundary_move_forbidden",
    ),
    true,
  );
  const swappedDec = decomposeKdocDocument(swapped, composed.sourceMap);
  assert.equal(swappedDec.ok, false);
  assert.equal(
    swappedDec.violations.some(
      (v) => v.code === "cross_boundary_move_forbidden",
    ),
    true,
  );

  // Move a block above its own synthetic header.
  const aboveOwnHeader = makeDoc([
    composed.document.content[1],
    composed.document.content[0],
    composed.document.content[2],
  ]);
  assert.equal(
    (
      composed.structureConstraint.validateStructure?.(aboveOwnHeader) ?? []
    ).some((v) => v.code === "synthetic_header_misplaced"),
    true,
  );
  assert.equal(
    decomposeKdocDocument(aboveOwnHeader, composed.sourceMap).violations.some(
      (v) => v.code === "synthetic_header_misplaced",
    ),
    true,
  );

  // When allowCrossBoundaryMove: true, whole-source reordering is permitted.
  const movable = composeKdocDocuments([
    {
      sourceId: "M1",
      documentId: "doc-m1",
      allowCrossBoundaryMove: true,
      document: docA,
    },
    { sourceId: "M2", documentId: "doc-m2", document: docB },
  ]);
  const movedWhole = makeDoc([
    movable.document.content[1],
    movable.document.content[0],
  ]);
  assert.deepEqual(
    movable.structureConstraint.validateStructure?.(movedWhole) ?? [],
    [],
  );
  assert.equal(decomposeKdocDocument(movedWhole, movable.sourceMap).ok, true);
});

test("previous_fallback_next falls back to next writable source after a pinned read-only source", () => {
  const pinnedDoc = makeDoc([
    {
      type: "section",
      id: "pin-sec-1",
      content: [
        {
          type: "paragraph",
          id: "pin-p1",
          content: [{ type: "text", text: "Pinned baseline item" }],
        },
      ],
    },
  ]);
  const liveDoc = makeDoc([
    {
      type: "section",
      id: "live-sec-1",
      content: [
        {
          type: "paragraph",
          id: "live-p1",
          content: [{ type: "text", text: "Live editable item" }],
        },
      ],
    },
  ]);

  const composed = composeKdocDocuments(
    [
      {
        sourceId: "src-pinned",
        documentId: "spec-sub-a",
        revision: 42, // pinned baseline -> forced readOnly
        document: pinnedDoc,
      },
      {
        sourceId: "src-live",
        documentId: "spec-sub-b",
        document: liveDoc,
      },
    ],
    { boundaryInsertPolicy: "previous_fallback_next" },
  );

  // Inserting at boundary index 1 (immediately after pinned source, before live source) must succeed and attach to src-live.
  const canInsert = composed.structureConstraint.canInsertAt?.({
    doc: composed.document,
    parentType: "doc",
    parentId: null,
    parentPos: null,
    index: 1,
    candidateType: "section",
    candidateNode: {
      type: "section",
      id: "new-sec",
      content: [{ type: "paragraph", id: "new-p", content: [] }],
    },
    source: "menu",
  });
  assert.equal(canInsert, true);

  const edited = structuredClone(composed.document);
  edited.content.splice(1, 0, {
    type: "section",
    id: "new-sec",
    content: [
      {
        type: "paragraph",
        id: "new-p",
        content: [{ type: "text", text: "Added after pinned" }],
      },
    ],
  });

  const permCheck = validateBlockPermissionChanges(
    composed.document,
    edited,
    composed.permissionPolicy,
    { structureConstraint: composed.structureConstraint },
  );
  assert.equal(permCheck.ok, true, JSON.stringify(permCheck.violations));

  const decomposed = decomposeKdocDocument(edited, composed.sourceMap, {
    attachTo: "previous_fallback_next",
    baseDocuments: {
      "src-pinned": pinnedDoc,
      "src-live": liveDoc,
    },
  });
  assert.equal(decomposed.ok, true, JSON.stringify(decomposed.violations));
  assert.equal(decomposed.sources[0]?.changed, false);
  assert.deepEqual(decomposed.sources[1]?.insertedBlockIds, [
    "new-sec",
    "new-p",
  ]);
  assert.equal(decomposed.sources[1]?.document.content[0]?.id, "new-sec");

  // Explicit attachTo: "previous" must still reject attaching into the pinned read-only source even without baseDocuments.
  const prevIntoReadOnly = decomposeKdocDocument(edited, composed.sourceMap, {
    attachTo: "previous",
  });
  assert.equal(prevIntoReadOnly.ok, false);
  assert.deepEqual(prevIntoReadOnly.unassignedBlockIds, ["new-sec"]);

  // Under reject or ambiguous undefined policy, permissionPolicy closes cross-source edge bits on writable boundary blocks.
  const ambComposed = composeKdocDocuments([
    { sourceId: "W1", documentId: "doc-w1", document: liveDoc },
    { sourceId: "W2", documentId: "doc-w2", document: pinnedDoc },
  ]);
  const w1Edge = ambComposed.permissionPolicy.blocks?.["live-sec-1"];
  const w2Edge = ambComposed.permissionPolicy.blocks?.["pin-sec-1"];
  assert.equal(
    typeof w1Edge === "object" && w1Edge.insertAfter === false,
    true,
  );
  assert.equal(
    typeof w2Edge === "object" && w2Edge.insertBefore === false,
    true,
  );

  // Without baseDocuments, validateWithPolicy must still respect block insertAfter: false when falling back.
  const fallbackWithPolicy = composeKdocDocuments(
    [
      {
        sourceId: "A",
        documentId: "doc-a",
        document: liveDoc,
        blockPermissions: { blocks: { "live-sec-1": { insertAfter: false } } },
      },
      { sourceId: "B", documentId: "doc-b", document: pinnedDoc },
    ],
    { boundaryInsertPolicy: "previous_fallback_next" },
  );
  const editedFallback = structuredClone(fallbackWithPolicy.document);
  editedFallback.content.splice(1, 0, {
    type: "section",
    id: "mid-sec",
    content: [
      {
        type: "paragraph",
        id: "mid-p",
        content: [{ type: "text", text: "Falls back to B" }],
      },
    ],
  });
  const decFallback = decomposeKdocDocument(
    editedFallback,
    fallbackWithPolicy.sourceMap,
    {
      attachTo: "previous_fallback_next",
      validateWithPolicy: {
        A: { blocks: { "live-sec-1": { insertAfter: false } } },
        B: { defaultPermission: "editable" },
      },
    },
  );
  assert.equal(decFallback.ok, true, JSON.stringify(decFallback.violations));
  assert.deepEqual(decFallback.sources[0]?.insertedBlockIds, []);
  assert.deepEqual(decFallback.sources[1]?.insertedBlockIds, [
    "mid-sec",
    "mid-p",
  ]);

  // When next source has a synthetic headerSection, inserting above that synthetic header is still blocked,
  // while inserting directly beneath the synthetic header attaches cleanly to the next source.
  const withHeader = composeKdocDocuments(
    [
      {
        sourceId: "src-pinned",
        documentId: "spec-sub-a",
        revision: 42,
        document: pinnedDoc,
      },
      {
        sourceId: "src-live",
        documentId: "spec-sub-b",
        headerSection: {
          type: "section",
          id: "hdr-live",
          content: [
            {
              type: "heading",
              id: "hdr-live-h",
              attrs: { level: 1 },
              content: [{ type: "text", text: "Live Sub Spec" }],
            },
          ],
        },
        document: liveDoc,
      },
    ],
    { boundaryInsertPolicy: "previous_fallback_next" },
  );
  const aboveHdrEdited = structuredClone(withHeader.document);
  aboveHdrEdited.content.splice(1, 0, {
    type: "section",
    id: "above-hdr",
    content: [{ type: "paragraph", id: "above-hdr-p", content: [] }],
  });
  assert.equal(
    decomposeKdocDocument(aboveHdrEdited, withHeader.sourceMap, {
      attachTo: "previous_fallback_next",
    }).ok,
    false,
  );
  const belowHdrEdited = structuredClone(withHeader.document);
  belowHdrEdited.content.splice(2, 0, {
    type: "section",
    id: "below-hdr",
    content: [{ type: "paragraph", id: "below-hdr-p", content: [] }],
  });
  const belowHdrDec = decomposeKdocDocument(
    belowHdrEdited,
    withHeader.sourceMap,
    { attachTo: "previous_fallback_next" },
  );
  assert.equal(belowHdrDec.ok, true, JSON.stringify(belowHdrDec.violations));
  assert.deepEqual(belowHdrDec.sources[1]?.insertedBlockIds, [
    "below-hdr",
    "below-hdr-p",
  ]);
});
