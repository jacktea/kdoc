import { Extension } from "@tiptap/core";
import { Plugin, type EditorState } from "@tiptap/pm/state";
import { getSharedPluginKey } from "../pluginKeyRegistry.ts";
import { Decoration, DecorationSet } from "@tiptap/pm/view";
import {
  createContainerNode,
  displayOnlyCellAttrs,
  filterContainerEntries,
  tableBorderAttrs,
} from "./helpers.ts";
import type { ContainerNodeRenderContext, ContainerNodeSpec } from "./types.ts";

// P2-T024: prosemirror-tables（@tiptap/pm/tables）按 node.type.spec.tableRole
// 识别表格节点。角色词汇为 table/row/cell/header_cell，须经 extendNodeSchema 注入。
const TABLE_ROLES: Record<string, string> = {
  table: "table",
  tableRow: "row",
  tableCell: "cell",
  tableHeader: "header_cell",
};

export const TABLE_CONTAINERS: Record<string, ContainerNodeSpec> = {
  table: {
    content: "tableRow+",
    tag: "table",
    attrs: ["borderStyle", "borderWidth", "borderColor", "borderOpacity"],
    defaults: tableBorderAttrs,
  },
  tableRow: { content: "(tableCell | tableHeader)+", tag: "tr" },
  tableCell: {
    content: "block+",
    tag: "td",
    attrs: [
      "colspan",
      "rowspan",
      "colwidth",
      "backgroundColor",
      "backgroundOpacity",
      "borderStyle",
      "borderWidth",
      "borderColor",
      "borderOpacity",
      "align",
    ],
    defaults: displayOnlyCellAttrs,
  },
  tableHeader: {
    content: "block+",
    tag: "th",
    attrs: [
      "colspan",
      "rowspan",
      "colwidth",
      "backgroundColor",
      "backgroundOpacity",
      "borderStyle",
      "borderWidth",
      "borderColor",
      "borderOpacity",
      "align",
    ],
    defaults: displayOnlyCellAttrs,
  },
};

export const tableScrollTabIndexKey = getSharedPluginKey<{
  enabled: boolean;
  decorations: DecorationSet | null;
}>("kdocTableScrollTabIndex");

function buildTableScrollTabIndexDecorations(
  state: EditorState,
): DecorationSet | null {
  const decos: Decoration[] = [];
  state.doc.descendants((node, pos) => {
    if (node.type.name === "table") {
      decos.push(Decoration.node(pos, pos + node.nodeSize, { tabindex: "0" }));
      return false;
    }
    return true;
  });
  return decos.length > 0 ? DecorationSet.create(state.doc, decos) : null;
}

export function tableScrollTabIndexPlugin() {
  return new Plugin<{
    enabled: boolean;
    decorations: DecorationSet | null;
  }>({
    key: tableScrollTabIndexKey,
    state: {
      init: () => ({
        enabled: false,
        decorations: null,
      }),
      apply(tr, value, _oldState, newState) {
        const next = tr.getMeta(tableScrollTabIndexKey);
        if (typeof next === "boolean") {
          return {
            enabled: next,
            decorations: next
              ? buildTableScrollTabIndexDecorations(newState)
              : null,
          };
        }
        if (!tr.docChanged || !value.enabled) return value;
        return {
          enabled: value.enabled,
          decorations: buildTableScrollTabIndexDecorations(newState),
        };
      },
    },
    props: {
      decorations(state) {
        return tableScrollTabIndexKey.getState(state)?.decorations ?? null;
      },
    },
  });
}

export function createTableExtensions(options: ContainerNodeRenderContext) {
  const containerEntries = filterContainerEntries(
    TABLE_CONTAINERS,
    options.restriction,
  );
  return [
    Extension.create({
      name: "tableNodeRoles",
      extendNodeSchema: (extension) => {
        const role = TABLE_ROLES[(extension as { name: string }).name];
        return role ? { tableRole: role } : {};
      },
    }),
    ...containerEntries.map(([name, spec]) =>
      createContainerNode(name, spec, options),
    ),
  ];
}
