import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  EDITABLE_PERMISSION,
  READONLY_PERMISSION,
  canonicalBlockSignature,
  resolveBlockPermissions,
  validateBlockPermissionChanges,
  type BlockPermissionBits,
  type BlockPermissionConfig,
  type KdocStructureConstraint,
} from "../src/permissions.ts";
import type { KDocNode } from "../src/index.ts";

interface ExpectedViolation {
  blockId: string | null;
  code: string;
  path: string;
}

interface PermissionFixtureEntry {
  name: string;
  policy: BlockPermissionConfig;
  baseDoc: unknown;
  nextDoc: unknown;
  expectResolved?: Record<string, BlockPermissionBits>;
  expectViolations: ExpectedViolation[];
}

const matrix = JSON.parse(
  readFileSync(
    new URL("../fixtures/permissions-cases.json", import.meta.url),
    "utf8",
  ),
) as { entries: PermissionFixtureEntry[] };

test("permission preset constants are frozen and expose all 6 bits", () => {
  assert.deepEqual(EDITABLE_PERMISSION, {
    edit: true,
    delete: true,
    move: true,
    insertBefore: true,
    insertAfter: true,
    insertChild: true,
  });
  assert.deepEqual(READONLY_PERMISSION, {
    edit: false,
    delete: false,
    move: false,
    insertBefore: false,
    insertAfter: false,
    insertChild: false,
  });
  assert.equal(Object.isFrozen(EDITABLE_PERMISSION), true);
  assert.equal(Object.isFrozen(READONLY_PERMISSION), true);
});

for (const entry of matrix.entries) {
  test(`shared permissions fixture: ${entry.name}`, () => {
    if (entry.expectResolved) {
      const resolved = resolveBlockPermissions(entry.baseDoc, entry.policy);
      assert.deepEqual(resolved, entry.expectResolved);
    }
    const result = validateBlockPermissionChanges(
      entry.baseDoc,
      entry.nextDoc,
      entry.policy,
    );
    assert.equal(result.ok, entry.expectViolations.length === 0);
    assert.deepEqual(
      result.violations.map((v) => ({
        blockId: v.blockId,
        code: v.code,
        path: v.path,
      })),
      entry.expectViolations,
    );
  });
}

test("dynamic resolver overrides static blocks and supports sessionCreatedRootIds newBlockPolicy", () => {
  const doc = {
    schema: "kdoc",
    version: 1,
    type: "document",
    content: [
      {
        type: "paragraph",
        id: "p_static_then_dyn",
        content: [{ type: "text", text: "a" }],
      },
      {
        type: "paragraph",
        id: "p_session_new",
        content: [{ type: "text", text: "b" }],
      },
    ],
  };

  const resolvedInherit = resolveBlockPermissions(
    doc,
    {
      defaultPermission: "readonly",
      blocks: { p_static_then_dyn: "readonly" },
      resolve(ctx) {
        if (ctx.blockId === "p_static_then_dyn") return { edit: true };
        return undefined;
      },
    },
    { sessionCreatedRootIds: new Set(["p_session_new"]) },
  );
  assert.equal(resolvedInherit.p_static_then_dyn.edit, true);
  assert.equal(resolvedInherit.p_static_then_dyn.delete, false);
  assert.equal(resolvedInherit.p_session_new.edit, false);
  assert.equal(resolvedInherit.p_session_new.delete, true);
  assert.equal(resolvedInherit.p_session_new.move, true);
  assert.equal(resolvedInherit.p_session_new.insertBefore, true);
  assert.equal(resolvedInherit.p_session_new.insertAfter, true);
  assert.equal(resolvedInherit.p_session_new.insertChild, false);

  const resolvedEditable = resolveBlockPermissions(
    doc,
    {
      defaultPermission: "readonly",
      newBlockPolicy: "editable",
    },
    { sessionCreatedRootIds: ["p_session_new"] },
  );
  assert.deepEqual(resolvedEditable.p_session_new, EDITABLE_PERMISSION);

  const resolvedDefault = resolveBlockPermissions(
    doc,
    {
      defaultPermission: "readonly",
      newBlockPolicy: "default",
    },
    { sessionCreatedRootIds: ["p_session_new"] },
  );
  assert.deepEqual(resolvedDefault.p_session_new, READONLY_PERMISSION);

  // Explicit host override cancels session exemption immediately
  const resolvedCancelled = resolveBlockPermissions(
    doc,
    {
      defaultPermission: "readonly",
      newBlockPolicy: "editable",
      blocks: { p_session_new: "readonly" },
    },
    { sessionCreatedRootIds: ["p_session_new"] },
  );
  assert.deepEqual(resolvedCancelled.p_session_new, READONLY_PERMISSION);
});

test("validateBlockPermissionChanges rejects invalid KDoc, duplicate IDs, and merges structureConstraint violations", () => {
  const validDoc = {
    schema: "kdoc",
    version: 1,
    type: "document",
    content: [
      {
        type: "section",
        id: "s1",
        content: [
          {
            type: "heading",
            id: "h1",
            attrs: { level: 1 },
            content: [{ type: "text", text: "One" }],
          },
          {
            type: "heading",
            id: "h2",
            attrs: { level: 2 },
            content: [{ type: "text", text: "Two" }],
          },
        ],
      },
    ],
  };

  const dupDoc = {
    schema: "kdoc",
    version: 1,
    type: "document",
    content: [
      { type: "paragraph", id: "dup", content: [] },
      { type: "paragraph", id: "dup", content: [] },
    ],
  };
  const dupResult = validateBlockPermissionChanges(dupDoc, validDoc, {});
  assert.equal(dupResult.ok, false);
  assert.ok(dupResult.violations.some((v) => v.code === "duplicate_id"));

  const invalidResult = validateBlockPermissionChanges(
    { bad: true },
    validDoc,
    {},
  );
  assert.equal(invalidResult.ok, false);
  assert.ok(invalidResult.violations.some((v) => v.code === "schema"));

  const constraint: KdocStructureConstraint = {
    validateStructure(doc) {
      const d = doc as typeof validDoc;
      const out = [];
      for (let i = 0; i < d.content.length; i += 1) {
        const sec = d.content[i];
        if (sec.type === "section") {
          const headings = sec.content.filter((c) => c.type === "heading");
          if (headings.length > 1) {
            out.push({
              code: "custom_heading_limit",
              message: "too many headings in section",
              path: `/content/${i}/content/1`,
              blockId: headings[1].id,
            });
          }
        }
      }
      return out;
    },
  };
  const checked = validateBlockPermissionChanges(
    validDoc,
    validDoc,
    {},
    { structureConstraint: constraint },
  );
  assert.equal(checked.ok, false);
  assert.deepEqual(
    checked.violations.map((v) => ({
      blockId: v.blockId,
      code: v.code,
      path: v.path,
    })),
    [
      {
        blockId: "h2",
        code: "custom_heading_limit",
        path: "/content/0/content/1",
      },
    ],
  );
});

interface CanonicalNormalizationEntry {
  name: string;
  kdocValid: boolean;
  expectEqual: boolean;
  leftBlock: KDocNode;
  rightBlock: KDocNode;
}

const canonicalCases = JSON.parse(
  readFileSync(
    new URL("../fixtures/canonical-normalization-cases.json", import.meta.url),
    "utf8",
  ),
) as { entries: CanonicalNormalizationEntry[] };

for (const entry of canonicalCases.entries) {
  test(`shared canonical normalization fixture: ${entry.name}`, () => {
    const leftSig = canonicalBlockSignature(entry.leftBlock);
    const rightSig = canonicalBlockSignature(entry.rightBlock);
    assert.equal(leftSig === rightSig, entry.expectEqual);

    if (entry.kdocValid) {
      const baseDoc = {
        schema: "kdoc",
        version: 1,
        type: "document",
        content: [entry.leftBlock],
      };
      const nextDoc = {
        schema: "kdoc",
        version: 1,
        type: "document",
        content: [entry.rightBlock],
      };
      const checked = validateBlockPermissionChanges(baseDoc, nextDoc, {
        defaultPermission: "readonly",
      });
      assert.equal(checked.ok, entry.expectEqual);
    }
  });
}
