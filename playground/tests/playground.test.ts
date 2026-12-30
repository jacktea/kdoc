import test from "node:test";
import assert from "node:assert/strict";
import {
  PLAYGROUND_TABS,
  formatHashRoute,
  parseDocsSectionFromHash,
  parseHashRoute,
} from "../src/utils/hashRoute.ts";
import {
  classifyIssueLayer,
  findJsonPointerLine,
} from "../src/utils/jsonPointer.ts";
import { tiptapToKdoc, validateKdocDocument } from "@jacktea/kdoc-tiptap";
import { buildKdocThreeWayDiff } from "@jacktea/kdoc-diff/core";
import {
  BASELINE_DOC,
  CUSTOM_BLOCK_INITIAL_DOC,
  DOC_PRESETS,
  INVALID_JSON_FIXTURES,
  PERMISSION_DEMO_DOC,
  THREE_WAY_SCENARIOS,
} from "../src/data/fixtures.ts";
import {
  CUSTOM_BLOCK_CORE_DEFS,
  findPrivateBlockTypes,
} from "../src/utils/customBlockDefs.ts";
import {
  convertKdocNodesWithCustomBlocks,
  convertTiptapCustomBlocksToKdocJson,
} from "@jacktea/kdoc-editor/core";

test("hashRoute maps all 8 playground tabs bidirectionally and falls back to editor", () => {
  assert.deepEqual(PLAYGROUND_TABS, [
    "editor",
    "json",
    "diff",
    "collab",
    "permissions",
    "custom-blocks",
    "convert",
    "docs",
  ]);
  for (const tab of PLAYGROUND_TABS) {
    assert.equal(parseHashRoute(formatHashRoute(tab)), tab);
    assert.equal(parseHashRoute(tab), tab);
  }
  assert.equal(parseHashRoute(""), "editor");
  assert.equal(parseHashRoute("#"), "editor");
  assert.equal(parseHashRoute("#unknown-route"), "editor");
  assert.equal(parseHashRoute("#DOCS"), "docs");
  assert.equal(parseHashRoute("#docs?section=cli"), "docs");
  assert.equal(parseDocsSectionFromHash("#docs?section=cli"), "cli");
  assert.equal(parseDocsSectionFromHash(formatHashRoute("docs", "mcp")), "mcp");
});

test("classifyIssueLayer categorizes structural, integrity, and authoring diagnostics", () => {
  assert.equal(
    classifyIssueLayer({
      path: "/content/0/type",
      code: "unknown_node",
      message: "Unsupported node",
    }),
    "structural",
  );
  assert.equal(
    classifyIssueLayer({
      path: "/content/0/extra",
      code: "unexpected_property",
      message: "Unexpected property",
    }),
    "structural",
  );
  assert.equal(
    classifyIssueLayer({
      path: "/content/0/attrs",
      code: "schema",
      message: "must have required property 'level'",
    }),
    "structural",
  );
  assert.equal(
    classifyIssueLayer({
      path: "/content/1/id",
      code: "duplicate_id",
      message: "Block ID must be unique: p-1",
    }),
    "integrity",
  );
  assert.equal(
    classifyIssueLayer({
      path: "/content/0/content/1/marks/0/attrs/occurrenceId",
      code: "schema",
      message: "documentLink occurrence must stay contiguous",
    }),
    "integrity",
  );
  assert.equal(
    classifyIssueLayer({
      path: "/content/0/attrs/blockId",
      code: "schema",
      message: "documentRef must carry a non-empty blockId",
    }),
    "authoring",
  );
  for (const code of [
    "nested_table",
    "nested_tabs",
    "nested_columns",
    "columns_in_table",
    "max_nesting_depth",
  ] as const) {
    assert.equal(
      classifyIssueLayer({ path: "/content/0", code, message: code }),
      "authoring",
    );
  }
});

test("findJsonPointerLine locates nested keys, array items, and escaped tokens", () => {
  const text = [
    "{", // 1
    '  "schema": "kdoc",', // 2
    '  "version": 1,', // 3
    '  "content": [', // 4
    "    {", // 5
    '      "type": "paragraph",', // 6
    '      "id": "p-1",', // 7
    '      "content": [{ "type": "text", "text": "hello { [ ] } \\"x\\"" }]', // 8
    "    },", // 9
    "    {", // 10
    '      "type": "documentRef",', // 11
    '      "id": "ref-1",', // 12
    '      "attrs": {', // 13
    '        "documentId": "doc-1"', // 14
    "      }", // 15
    "    }", // 16
    "  ],", // 17
    '  "a/b~c": 42', // 18
    "}", // 19
  ].join("\n");

  assert.equal(findJsonPointerLine(text, ""), 1);
  assert.equal(findJsonPointerLine(text, "/content/0/id"), 7);
  assert.equal(findJsonPointerLine(text, "/content/1/attrs/blockId"), 13);
  assert.equal(findJsonPointerLine(text, "/content/1/attrs/documentId"), 14);
  assert.equal(findJsonPointerLine(text, "/a~1b~0c"), 18);
  assert.equal(findJsonPointerLine("{ invalid json", "/content/0"), 1);
});

test("all valid document presets and 3-way scenarios pass KDoc V1 validation", () => {
  assert.ok(DOC_PRESETS.length >= 4);
  for (const preset of DOC_PRESETS) {
    const res = validateKdocDocument(preset.doc);
    assert.equal(
      res.ok,
      true,
      `preset ${preset.id} failed: ${res.ok ? "" : JSON.stringify(res.issues)}`,
    );
  }
  assert.equal(validateKdocDocument(BASELINE_DOC).ok, true);
  assert.equal(validateKdocDocument(PERMISSION_DEMO_DOC).ok, true);
  assert.equal(validateKdocDocument(CUSTOM_BLOCK_INITIAL_DOC).ok, true);

  assert.ok(THREE_WAY_SCENARIOS.length >= 3);
  for (const scenario of THREE_WAY_SCENARIOS) {
    if (scenario.format === "kdoc") {
      assert.equal(
        validateKdocDocument(scenario.base).ok,
        true,
        `${scenario.id}.base`,
      );
      assert.equal(
        validateKdocDocument(scenario.current).ok,
        true,
        `${scenario.id}.current`,
      );
      assert.equal(
        validateKdocDocument(scenario.incoming).ok,
        true,
        `${scenario.id}.incoming`,
      );
      const diff = buildKdocThreeWayDiff(
        scenario.base,
        scenario.current,
        scenario.incoming,
        {
          readonlyBlockIds: scenario.defaultReadonlyBlockIds,
        },
      );
      assert.ok(
        diff.stats.conflict >= 1,
        `scenario ${scenario.id} should include at least 1 conflict`,
      );
    }
  }
});

test("invalid JSON fault-injection fixtures trigger expected codes and layers", () => {
  const expected = [
    "duplicate-id",
    "unknown-node",
    "unexpected-property",
    "max-nesting-depth",
    "nested-table",
    "missing-doc-ref-block-id",
    "broken-document-link",
  ];
  assert.deepEqual(
    INVALID_JSON_FIXTURES.map((f) => f.id),
    expected,
  );
  for (const fixture of INVALID_JSON_FIXTURES) {
    const parsed = JSON.parse(fixture.json) as unknown;
    const res = validateKdocDocument(parsed);
    assert.equal(res.ok, false, `fixture ${fixture.id} must fail validation`);
    const match = res.issues.find(
      (item) =>
        item.code === fixture.expectedCode &&
        classifyIssueLayer(item) === fixture.expectedLayer,
    );
    assert.ok(
      match,
      `fixture ${fixture.id} expected ${fixture.expectedLayer}/${fixture.expectedCode}, got ${JSON.stringify(res.issues)}`,
    );
  }
});

test("custom block definitions (leaf + container) round-trip losslessly with zero private node leakage", () => {
  let seq = 0;
  const allocateId = () => {
    seq += 1;
    return `gen-${seq}`;
  };
  const tiptapContent = convertKdocNodesWithCustomBlocks(
    CUSTOM_BLOCK_INITIAL_DOC.content,
    CUSTOM_BLOCK_CORE_DEFS,
    allocateId,
  );
  assert.equal(
    tiptapContent.some((node) => node.type === "sampleRequirement"),
    true,
  );
  assert.equal(
    tiptapContent.some((node) => node.type === "decisionBox"),
    true,
  );

  const normalizedTiptap = convertTiptapCustomBlocksToKdocJson(
    { type: "doc", content: tiptapContent },
    CUSTOM_BLOCK_CORE_DEFS,
    allocateId,
  );
  const exported = tiptapToKdoc(normalizedTiptap);
  assert.equal(
    exported.ok,
    true,
    exported.ok ? "" : JSON.stringify(exported.issues),
  );
  assert.deepEqual(findPrivateBlockTypes(exported.value), []);
  const validation = validateKdocDocument(exported.value);
  assert.equal(
    validation.ok,
    true,
    validation.ok ? "" : JSON.stringify(validation.issues),
  );
  assert.deepEqual(exported.value, CUSTOM_BLOCK_INITIAL_DOC);
});
