import assert from "node:assert/strict";
import { describe, test } from "node:test";
import { Window } from "happy-dom";
import { getSchema } from "@tiptap/core";
import { undo, undoDepth } from "@tiptap/pm/history";
import { EditorState } from "@tiptap/pm/state";
import { EditorView } from "@tiptap/pm/view";
import {
  DetailsNodeView,
  revealDetailsElement,
} from "../../src/core/detailsNodeView.ts";
import { TabsNodeView } from "../../src/core/tabsNodeView.ts";
import {
  MAX_FIND_MATCHES,
  MAX_FIND_REGEX_LENGTH,
  closeFindReplace,
  compileSafeSearchRegex,
  findMatchesInState,
  findReplacePluginKey,
  getFindReplaceState,
  replaceAllFindMatches,
  replaceCurrentFindMatch,
  setFindReplaceState,
  stepFindMatch,
} from "../../src/core/findReplace.ts";
import {
  editorExtensions,
  editorStatePlugins,
} from "../../src/core/extensions.ts";
import type { BlockPermissionConfig } from "@jacktea/kdoc-tiptap/permissions";

const schema = getSchema(editorExtensions);

function withDom(run: () => void | Promise<void>) {
  const win = new Window({ url: "https://example.test/" });
  const prev = new Map<string, PropertyDescriptor | undefined>();
  const keys = [
    "window",
    "document",
    "Node",
    "Element",
    "HTMLElement",
    "HTMLDetailsElement",
    "MouseEvent",
    "CustomEvent",
    "MutationObserver",
    "getComputedStyle",
  ];
  for (const key of keys) {
    prev.set(key, Object.getOwnPropertyDescriptor(globalThis, key));
    Object.defineProperty(globalThis, key, {
      configurable: true,
      writable: true,
      value: (win as unknown as Record<string, unknown>)[key],
    });
  }
  return Promise.resolve(run()).finally(() => {
    for (const [key, desc] of prev.entries()) {
      if (desc) Object.defineProperty(globalThis, key, desc);
      else delete (globalThis as Record<string, unknown>)[key];
    }
    win.close();
  });
}

function makeFakeEditor(
  docJson: Record<string, unknown>,
  blockPermissions?: BlockPermissionConfig,
) {
  const state = EditorState.create({
    doc: schema.nodeFromJSON(docJson),
    schema,
    plugins: editorStatePlugins({}, {}, { blockPermissions }),
  });
  const mount = document.createElement("div");
  document.body.appendChild(mount);
  const view = new EditorView(mount, {
    state,
    nodeViews: {
      details: (node, v, getPos) =>
        new DetailsNodeView({ node, view: v, getPos }),
      tabs: (node, v, getPos) => new TabsNodeView({ node, view: v, getPos }),
    },
  });
  const editor = {
    isDestroyed: false,
    view,
    get state() {
      return view.state;
    },
  };
  return {
    editor: editor as unknown as import("@tiptap/core").Editor,
    view,
    mount,
    destroy() {
      view.destroy();
      mount.remove();
    },
  };
}

describe("compileSafeSearchRegex", () => {
  test("validates length, syntax, and ReDoS nested/overlapping quantifiers", () => {
    const ok = compileSafeSearchRegex({
      query: "foo\\d+",
      useRegex: true,
      matchCase: true,
    });
    assert.equal(ok.ok, true);

    const tooLong = compileSafeSearchRegex({
      query: "a".repeat(MAX_FIND_REGEX_LENGTH + 1),
      useRegex: true,
    });
    assert.deepEqual(
      { ok: tooLong.ok, code: tooLong.ok ? null : tooLong.code },
      { ok: false, code: "pattern_too_long" },
    );

    const invalid = compileSafeSearchRegex({
      query: "[unclosed",
      useRegex: true,
    });
    assert.deepEqual(
      { ok: invalid.ok, code: invalid.ok ? null : invalid.code },
      { ok: false, code: "invalid_regex" },
    );

    for (const pattern of [
      "(a+)+",
      "(.*)*",
      "([a-z]+)+",
      "(a|aa)+",
      "(a+?)+$",
    ]) {
      const unsafe = compileSafeSearchRegex({ query: pattern, useRegex: true });
      assert.deepEqual(
        { ok: unsafe.ok, code: unsafe.ok ? null : unsafe.code },
        { ok: false, code: "unsafe_regex" },
        `expected unsafe_regex for ${pattern}`,
      );
    }

    const safeAlt = compileSafeSearchRegex({
      query: "(foo|bar)",
      useRegex: true,
    });
    assert.equal(safeAlt.ok, true);
  });
});

describe("findReplace core plugin and commands", () => {
  test("supports plain, matchCase, wholeWord, regex, zero-width guard, and 5000 match cap", () =>
    withDom(() => {
      const doc = {
        type: "doc",
        content: [
          {
            type: "paragraph",
            attrs: { id: "p1" },
            content: [{ type: "text", text: "Foo foo foobar FOO foo1" }],
          },
          {
            type: "paragraph",
            attrs: { id: "p2" },
            content: [{ type: "text", text: "id-123 and id-456" }],
          },
        ],
      };
      const ctx = makeFakeEditor(doc);
      try {
        // case-insensitive plain
        let res = findMatchesInState(ctx.view.state, {
          query: "foo",
          matchCase: false,
        });
        assert.equal(res.matches.length, 5);
        assert.equal(res.truncated, false);

        // matchCase
        res = findMatchesInState(ctx.view.state, {
          query: "foo",
          matchCase: true,
        });
        assert.equal(res.matches.length, 3);

        // wholeWord + matchCase
        res = findMatchesInState(ctx.view.state, {
          query: "foo",
          matchCase: true,
          wholeWord: true,
        });
        assert.equal(res.matches.length, 1);
        assert.equal(res.matches[0]?.text, "foo");

        // regex
        res = findMatchesInState(ctx.view.state, {
          query: "id-\\d+",
          useRegex: true,
        });
        assert.deepEqual(
          res.matches.map((m) => m.text),
          ["id-123", "id-456"],
        );

        // zero-width regex must terminate cleanly without hanging or empty decorations
        res = findMatchesInState(ctx.view.state, {
          query: "z*",
          useRegex: true,
        });
        assert.equal(res.error, null);
        assert.equal(res.matches.length, 0);

        // 5000 match cap
        const many = "x ".repeat(MAX_FIND_MATCHES + 20);
        const bigState = EditorState.create({
          doc: schema.nodeFromJSON({
            type: "doc",
            content: [
              {
                type: "paragraph",
                attrs: { id: "p_big" },
                content: [{ type: "text", text: many }],
              },
            ],
          }),
          schema,
          plugins: editorStatePlugins(),
        });
        const capped = findMatchesInState(bigState, { query: "x" });
        assert.equal(capped.matches.length, MAX_FIND_MATCHES);
        assert.equal(capped.truncated, true);
      } finally {
        ctx.destroy();
      }
    }));

  test("respects blockPermissions on replaceCurrent and replaceAll with undo and zero history pollution for search", () =>
    withDom(() => {
      const doc = {
        type: "doc",
        content: [
          {
            type: "paragraph",
            attrs: { id: "p_ro" },
            content: [{ type: "text", text: "token readonly token" }],
          },
          {
            type: "paragraph",
            attrs: { id: "p_rw" },
            content: [{ type: "text", text: "token editable token" }],
          },
        ],
      };
      const ctx = makeFakeEditor(doc, {
        blocks: { p_ro: "readonly" },
      });
      try {
        setFindReplaceState(ctx.editor, {
          active: true,
          query: "token",
          replacement: "VALUE",
        });
        // Search/highlight never pollutes undo history.
        assert.equal(undoDepth(ctx.view.state), 0);

        const st = getFindReplaceState(ctx.editor);
        assert.ok(st);
        assert.equal(st.matches.length, 4);
        assert.equal(st.readonlyCount, 2);
        assert.equal(st.matches[0]?.editable, false);
        assert.equal(st.matches[2]?.editable, true);

        // First match is inside readonly block -> refused!
        const r1 = replaceCurrentFindMatch(ctx.editor);
        assert.deepEqual(r1, { replaced: false, skippedReadonly: true });
        assert.equal(
          ctx.view.state.doc.child(0).textContent,
          "token readonly token",
        );

        // Step twice to match index 2 (first editable match); still zero history!
        stepFindMatch(ctx.editor, 1);
        stepFindMatch(ctx.editor, 1);
        assert.equal(undoDepth(ctx.view.state), 0);

        const r2 = replaceCurrentFindMatch(ctx.editor);
        assert.equal(r2.replaced, true);
        assert.equal(r2.skippedReadonly, false);
        assert.equal(
          ctx.view.state.doc.child(1).textContent,
          "VALUE editable token",
        );
        assert.equal(undoDepth(ctx.view.state), 1);

        // Undo single replace
        assert.equal(undo(ctx.view.state, ctx.view.dispatch), true);
        assert.equal(
          ctx.view.state.doc.child(1).textContent,
          "token editable token",
        );

        // ReplaceAll replaces only the 2 editable matches in ONE undoable transaction
        setFindReplaceState(ctx.editor, {
          active: true,
          query: "token",
          replacement: "DONE",
        });
        const allRes = replaceAllFindMatches(ctx.editor);
        assert.deepEqual(allRes, {
          replacedCount: 2,
          skippedReadonlyCount: 2,
          totalMatches: 4,
        });
        assert.equal(
          ctx.view.state.doc.child(0).textContent,
          "token readonly token",
        );
        assert.equal(
          ctx.view.state.doc.child(1).textContent,
          "DONE editable DONE",
        );
        assert.equal(undoDepth(ctx.view.state), 1);

        // Single undo restores both replaced matches in p_rw
        assert.equal(undo(ctx.view.state, ctx.view.dispatch), true);
        assert.equal(
          ctx.view.state.doc.child(1).textContent,
          "token editable token",
        );

        // Close clears decorations and does not touch history
        closeFindReplace(ctx.editor);
        const closed = findReplacePluginKey.getState(ctx.view.state);
        assert.equal(closed?.active, false);
        assert.equal(closed?.matches.length, 0);
      } finally {
        ctx.destroy();
      }
    }));

  test("expands collapsed details (including nested) and switches inactive tabs when stepping to hidden match", () =>
    withDom(() => {
      const doc = {
        type: "doc",
        content: [
          {
            type: "paragraph",
            attrs: { id: "p_top" },
            content: [{ type: "text", text: "intro" }],
          },
          {
            type: "details",
            attrs: { id: "det_outer", summary: "外层" },
            content: [
              {
                type: "details",
                attrs: { id: "det_inner", summary: "内层" },
                content: [
                  {
                    type: "paragraph",
                    attrs: { id: "p_in_det" },
                    content: [{ type: "text", text: "NEEDLE_DETAILS" }],
                  },
                ],
              },
            ],
          },
          {
            type: "tabs",
            attrs: { id: "tabs_1" },
            content: [
              {
                type: "tab",
                attrs: { id: "tab_1", label: "第一页" },
                content: [
                  {
                    type: "paragraph",
                    attrs: { id: "p_tab_1" },
                    content: [{ type: "text", text: "first page" }],
                  },
                ],
              },
              {
                type: "tab",
                attrs: { id: "tab_2", label: "第二页" },
                content: [
                  {
                    type: "paragraph",
                    attrs: { id: "p_tab_2" },
                    content: [{ type: "text", text: "NEEDLE_TAB" }],
                  },
                ],
              },
            ],
          },
        ],
      };

      const ctx = makeFakeEditor(doc);
      try {
        const outerDetails = ctx.mount.querySelector<HTMLDetailsElement>(
          'details.kdoc-details[data-block-id="det_outer"]',
        );
        const innerDetails = ctx.mount.querySelector<HTMLDetailsElement>(
          'details.kdoc-details[data-block-id="det_inner"]',
        );
        const tabsEl = ctx.mount.querySelector<HTMLElement>(
          '.kdoc-tabs[data-block-id="tabs_1"]',
        );
        assert.ok(outerDetails && innerDetails && tabsEl);
        assert.equal(outerDetails.open, false);
        assert.equal(innerDetails.open, false);
        assert.equal(tabsEl.getAttribute("data-kdoc-tabs-active"), "0");

        let syncEvents = 0;
        ctx.mount.addEventListener("kdoc-editor-visibility-sync", () => {
          syncEvents += 1;
        });

        const scrolled: Element[] = [];
        const origScroll = HTMLElement.prototype.scrollIntoView;
        HTMLElement.prototype.scrollIntoView = function () {
          scrolled.push(this);
        };
        try {
          setFindReplaceState(ctx.editor, { active: true, query: "NEEDLE_" });
          // activeIndex defaults to 0 (inside nested collapsed details); step reveals or calling reveal via step:
          stepFindMatch(ctx.editor, 1); // wraps/moves to index 1 (tab 2)
          assert.equal(tabsEl.getAttribute("data-kdoc-tabs-active"), "1");
          stepFindMatch(ctx.editor, -1); // moves back to index 0 (nested details)
          assert.equal(outerDetails.open, true);
          assert.equal(innerDetails.open, true);
          assert.ok(syncEvents >= 1);
          assert.ok(scrolled.length >= 2);
          // Second call to revealDetailsElement when already open returns false.
          const insideP = innerDetails.querySelector("p")!;
          assert.equal(revealDetailsElement(insideP), false);
        } finally {
          HTMLElement.prototype.scrollIntoView = origScroll;
        }
      } finally {
        ctx.destroy();
      }
    }));
});
