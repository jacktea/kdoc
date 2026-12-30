import { test } from "node:test";
import assert from "node:assert/strict";
import { applyBlockOps, KdocPatchError } from "../src/patch.ts";
import type { KDocDocument } from "../src/index.ts";

function sampleDoc(): KDocDocument {
  return {
    schema: "kdoc",
    version: 1,
    type: "document",
    content: [
      {
        type: "heading",
        id: "h1",
        attrs: { level: 1 },
        content: [{ type: "text", text: "Intro" }],
      },
      {
        type: "paragraph",
        id: "p1",
        content: [{ type: "text", text: "First paragraph" }],
      },
      {
        type: "paragraph",
        id: "p2",
        content: [{ type: "text", text: "Second paragraph" }],
      },
    ],
  };
}

test("applyBlockOps inserts, replaces, moves, and deletes without mutating input", () => {
  const original = sampleDoc();
  const snapshot = structuredClone(original);

  const res = applyBlockOps(original, [
    {
      op: "insert_after",
      targetBlockId: "p1",
      markdown: "Inserted via **markdown**",
    },
    {
      op: "replace",
      targetBlockId: "p2",
      blocks: [
        {
          type: "paragraph",
          id: "p2",
          content: [{ type: "text", text: "Replaced reusing p2" }],
        },
      ],
    },
    {
      op: "move",
      targetBlockId: "p2",
      afterBlockId: "h1",
    },
    {
      op: "delete",
      targetBlockId: "p1",
    },
  ]);

  assert.deepEqual(original, snapshot);
  assert.deepEqual(
    res.doc.content.map((b) => b.id),
    ["h1", "p2", "b_imp_1"],
  );
  assert.deepEqual(res.affectedBlockIds, ["b_imp_1", "p2", "p1"]);
  assert.equal(KdocPatchError.prototype instanceof Error, true);
});

test("applyBlockOps covers append/prepend, same-container move, no-op move, and blk_N ID assignment", () => {
  const doc = sampleDoc();
  const res = applyBlockOps(doc, [
    {
      op: "insert_before",
      targetBlockId: "",
      blocks: [
        {
          type: "paragraph",
          id: "blk_1",
          content: [{ type: "text", id: "strip_me", text: "Prepend" } as never],
        },
      ],
    },
    {
      op: "insert_after",
      targetBlockId: "",
      blocks: [
        {
          type: "paragraph",
          content: [{ type: "text", text: "Append" }],
        },
      ],
    },
    {
      op: "move",
      targetBlockId: "p1",
      afterBlockId: "p1",
    },
  ]);

  assert.equal(res.doc.content[0].id, "blk_1");
  assert.equal(
    (res.doc.content[0].content?.[0] as { id?: string }).id,
    undefined,
  );
  assert.equal(res.doc.content[res.doc.content.length - 1].id, "blk_2");
  assert.deepEqual(res.affectedBlockIds, ["blk_1", "blk_2", "p1"]);
});

test("applyBlockOps reports all 10 PatchErrorCodes with enclosing block hints", () => {
  const expectErr = (
    fn: () => unknown,
    code: string,
    check?: (err: KdocPatchError) => void,
  ) => {
    let caught: unknown;
    try {
      fn();
    } catch (err) {
      caught = err;
    }
    assert.ok(
      caught instanceof KdocPatchError,
      `expected KdocPatchError(${code})`,
    );
    assert.equal(caught.code, code);
    check?.(caught);
  };

  // invalid_document
  expectErr(() => applyBlockOps(null, []), "invalid_document");
  // invalid_op
  expectErr(
    () =>
      applyBlockOps(sampleDoc(), [
        { op: "bogus" as never, targetBlockId: "p1" },
      ]),
    "invalid_op",
  );
  // invalid_payload (both empty, both set, markdownParser: null)
  expectErr(
    () =>
      applyBlockOps(sampleDoc(), [{ op: "insert_after", targetBlockId: "p1" }]),
    "invalid_payload",
  );
  expectErr(
    () =>
      applyBlockOps(sampleDoc(), [
        {
          op: "insert_after",
          targetBlockId: "p1",
          markdown: "hi",
          blocks: [{ type: "paragraph", id: "x", content: [] }],
        },
      ]),
    "invalid_payload",
  );
  expectErr(
    () =>
      applyBlockOps(
        sampleDoc(),
        [{ op: "insert_after", targetBlockId: "p1", markdown: "hi" }],
        { markdownParser: null },
      ),
    "invalid_payload",
  );
  // markdown_parse_failed
  expectErr(
    () =>
      applyBlockOps(
        sampleDoc(),
        [{ op: "insert_after", targetBlockId: "p1", markdown: "hi" }],
        { markdownParser: () => [] },
      ),
    "markdown_parse_failed",
  );
  // target_not_found
  expectErr(
    () =>
      applyBlockOps(sampleDoc(), [{ op: "delete", targetBlockId: "missing" }]),
    "target_not_found",
  );

  // protected_structural_node + empty_container + move_cycle
  const nestedDoc: KDocDocument = {
    schema: "kdoc",
    version: 1,
    type: "document",
    content: [
      {
        type: "table",
        id: "tbl_1",
        content: [
          {
            type: "tableRow",
            id: "row_1",
            content: [
              {
                type: "tableCell",
                id: "cell_1",
                content: [
                  {
                    type: "paragraph",
                    id: "cell_p",
                    content: [{ type: "text", text: "Cell" }],
                  },
                ],
              },
            ],
          },
        ],
      },
      {
        type: "callout",
        id: "co_1",
        attrs: { kind: "info" },
        content: [
          {
            type: "paragraph",
            id: "co_p",
            content: [{ type: "text", text: "Callout" }],
          },
        ],
      },
    ],
  };

  expectErr(
    () => applyBlockOps(nestedDoc, [{ op: "delete", targetBlockId: "cell_1" }]),
    "protected_structural_node",
    (err) => {
      assert.equal(err.enclosingBlockId, "tbl_1");
      assert.equal(err.enclosingBlockType, "table");
    },
  );
  expectErr(
    () => applyBlockOps(nestedDoc, [{ op: "delete", targetBlockId: "cell_p" }]),
    "empty_container",
    (err) => {
      assert.equal(err.enclosingBlockId, "tbl_1");
      assert.equal(err.enclosingBlockType, "table");
    },
  );
  expectErr(
    () =>
      applyBlockOps(nestedDoc, [
        { op: "move", targetBlockId: "co_1", afterBlockId: "co_p" },
      ]),
    "move_cycle",
  );
  // nesting_violation (table inside table cell)
  expectErr(
    () =>
      applyBlockOps(nestedDoc, [
        {
          op: "insert_after",
          targetBlockId: "cell_p",
          blocks: [
            {
              type: "table",
              id: "tbl_inner",
              content: [
                {
                  type: "tableRow",
                  id: "row_i",
                  content: [
                    {
                      type: "tableCell",
                      id: "cell_i",
                      content: [{ type: "paragraph", id: "pi", content: [] }],
                    },
                  ],
                },
              ],
            },
          ],
        },
      ]),
    "nesting_violation",
  );
  // validation_failed (invalid heading level)
  expectErr(
    () =>
      applyBlockOps(sampleDoc(), [
        {
          op: "insert_after",
          targetBlockId: "p1",
          blocks: [
            {
              type: "heading",
              id: "bad_h",
              attrs: { level: 9 },
              content: [],
            },
          ],
        },
      ]),
    "validation_failed",
  );
});

test("applyBlockOps rejects cyclic or excessively deep documents and op blocks with KdocPatchError", () => {
  const cyclicDoc = sampleDoc() as unknown as Record<string, unknown>;
  cyclicDoc.content = [cyclicDoc];
  assert.throws(
    () => applyBlockOps(cyclicDoc, []),
    (err: unknown) =>
      err instanceof KdocPatchError && err.code === "invalid_document",
  );

  const cyclicBlock: Record<string, unknown> = {
    type: "paragraph",
    id: "cyc_1",
    content: [],
  };
  cyclicBlock.content = [cyclicBlock];
  assert.throws(
    () =>
      applyBlockOps(sampleDoc(), [
        {
          op: "insert_after",
          targetBlockId: "p1",
          blocks: [cyclicBlock as never],
        },
      ]),
    (err: unknown) =>
      err instanceof KdocPatchError && err.code === "invalid_payload",
  );

  let deepDoc: Record<string, unknown> = {
    type: "paragraph",
    id: "leaf",
    content: [],
  };
  for (let i = 0; i < 130; i += 1) {
    deepDoc = { type: "blockquote", id: `d_${i}`, content: [deepDoc] };
  }
  const wrappedDoc = {
    schema: "kdoc",
    version: 1,
    type: "document",
    content: [deepDoc],
  };
  assert.throws(
    () => applyBlockOps(wrappedDoc, []),
    (err: unknown) =>
      err instanceof KdocPatchError && err.code === "invalid_document",
  );

  assert.throws(
    () =>
      applyBlockOps(sampleDoc(), [
        {
          op: "insert_after",
          targetBlockId: "p1",
          blocks: [deepDoc as never],
        },
      ]),
    (err: unknown) =>
      err instanceof KdocPatchError && err.code === "invalid_payload",
  );
});
