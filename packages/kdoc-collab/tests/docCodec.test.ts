import test from "node:test";
import assert from "node:assert/strict";
import * as Y from "yjs";
import { Schema } from "@tiptap/pm/model";
import { EditorState } from "@tiptap/pm/state";
import { ySyncPlugin, ySyncPluginKey } from "y-prosemirror";
import type { KDocDocument } from "@jacktea/kdoc-tiptap";
import { isYjsRemoteTransaction, seedKdocYFragment } from "../src/docCodec.ts";

const testSchema = new Schema({
  nodes: {
    doc: { content: "block+" },
    paragraph: {
      group: "block",
      content: "inline*",
      attrs: { id: { default: null } },
      toDOM: () => ["p", 0],
    },
    text: { group: "inline" },
  },
});

const docV1: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "paragraph",
      id: "p-1",
      content: [{ type: "text", text: "Hello KDoc" }],
    },
  ],
};

const docV2: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "paragraph",
      id: "p-2",
      content: [{ type: "text", text: "Must Not Overwrite" }],
    },
  ],
};

test("seedKdocYFragment initializes empty fragment once and refuses to overwrite existing content", () => {
  const ydoc = new Y.Doc();
  const fragment = ydoc.getXmlFragment("kdoc");

  const first = seedKdocYFragment(ydoc, fragment, docV1, testSchema);
  assert.equal(first, true);
  assert.equal(fragment.length, 1);

  const el = fragment.get(0) as Y.XmlElement;
  assert.equal(el.nodeName, "paragraph");
  assert.equal(el.getAttribute("id"), "p-1");

  const second = seedKdocYFragment(ydoc, fragment, docV2, testSchema);
  assert.equal(second, false);
  assert.equal(fragment.length, 1);
  assert.equal((fragment.get(0) as Y.XmlElement).getAttribute("id"), "p-1");
  ydoc.destroy();
});

test("isYjsRemoteTransaction accurately distinguishes ySyncPlugin remote meta from local edits", () => {
  const ydoc = new Y.Doc();
  const fragment = ydoc.getXmlFragment("kdoc");
  const state = EditorState.create({
    schema: testSchema,
    plugins: [ySyncPlugin(fragment)],
  });

  const localTr = state.tr.insertText("local");
  assert.equal(isYjsRemoteTransaction(localTr), false);

  const nonOriginTr = state.tr.setMeta(ySyncPluginKey, {
    isChangeOrigin: false,
  });
  assert.equal(isYjsRemoteTransaction(nonOriginTr), false);

  const remoteTr = state.tr.setMeta(ySyncPluginKey, {
    isChangeOrigin: true,
    isUndoRedoOperation: false,
  });
  assert.equal(isYjsRemoteTransaction(remoteTr), true);

  ydoc.destroy();
});
