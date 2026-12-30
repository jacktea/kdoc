import { Node } from "@tiptap/core";
import type { Node as ProseMirrorNode } from "@tiptap/pm/model";
import type { EditorView } from "@tiptap/pm/view";
import type { BlockChromeAdapter } from "../blockPermission.ts";
import { SectionNodeView } from "../sectionNodeView.ts";
import {
  attrs,
  createContainerNode,
  filterContainerEntries,
} from "./helpers.ts";
import type { ContainerNodeRenderContext, ContainerNodeSpec } from "./types.ts";

export const BASIC_CONTAINERS: Record<string, ContainerNodeSpec> = {
  paragraph: { content: "inline*", tag: "p", attrs: ["align", "indent"] },
  heading: {
    content: "inline*",
    tag: "h2",
    attrs: ["level", "align", "indent", "numbering", "numberingStart"],
    defaults: { level: 2 },
  },
  blockquote: { content: "block+", tag: "blockquote" },
  codeBlock: {
    content: "text*",
    tag: "pre",
    attrs: [
      "language",
      "wrap",
      "title",
      "collapsed",
      "height",
      "showLineNumbers",
      "highlightLines",
    ],
    defaults: { wrap: false, collapsed: false, showLineNumbers: false },
  },
  bulletList: { content: "listItem+", tag: "ul" },
  orderedList: {
    content: "listItem+",
    tag: "ol",
    attrs: ["start"],
    defaults: { start: 1 },
  },
  listItem: { content: "block+", tag: "li" },
  taskList: { content: "taskItem+", tag: "ul" },
  taskItem: {
    content: "block+",
    tag: "li",
    attrs: ["checked"],
    defaults: { checked: false },
  },
};

export interface BasicNodesOptions extends ContainerNodeRenderContext {
  docContentExpr: string;
  blockChrome?: BlockChromeAdapter;
}

export function createBasicNodes(options: BasicNodesOptions) {
  const { docContentExpr, blockChrome, restriction } = options;
  const containerEntries = filterContainerEntries(
    BASIC_CONTAINERS,
    restriction,
  );
  return [
    Node.create({ name: "doc", topNode: true, content: docContentExpr }),
    // 平铺分段容器 `section`：严禁加入 `block` group，从 Schema 层保持仅顶层平铺。
    Node.create({
      name: "section",
      content: "block+",
      defining: true,
      isolating: true,
      addAttributes: () => attrs(["id"], { id: null }),
      parseHTML: () => [
        { tag: "section.kdoc-section" },
        { tag: "section[data-node='section']" },
      ],
      addNodeView:
        () =>
        (props: {
          node: ProseMirrorNode;
          view: EditorView;
          getPos: () => number | undefined;
        }) =>
          new SectionNodeView({
            ...props,
            adapter: blockChrome,
          }),
      renderHTML: ({ node }) => [
        "section",
        {
          class: "kdoc-section",
          "data-node": "section",
          ...(node.attrs.id ? { "data-block-id": node.attrs.id } : {}),
        },
        ["div", { class: "kdoc-section-body" }, 0],
      ],
    }),
    Node.create({ name: "text", group: "inline" }),
    Node.create({
      name: "hardBreak",
      group: "inline",
      inline: true,
      renderHTML: () => ["br"],
      parseHTML: () => [{ tag: "br" }],
    }),
    ...containerEntries.map(([name, spec]) =>
      createContainerNode(name, spec, options),
    ),
    ...(restriction?.allowHorizontalRule === false
      ? []
      : [
          Node.create({
            name: "horizontalRule",
            group: "block",
            atom: true,
            addAttributes: () => attrs(["id"], { id: null }),
            parseHTML: () => [{ tag: "hr" }],
            renderHTML: ({ node }) => [
              "hr",
              { class: "kdoc-divider", "data-block-id": node.attrs.id },
            ],
          }),
        ]),
  ];
}
