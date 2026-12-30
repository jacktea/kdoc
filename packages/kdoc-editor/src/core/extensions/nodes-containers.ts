import { Node } from "@tiptap/core";
import type { Node as ProseMirrorNode } from "@tiptap/pm/model";
import type { EditorView } from "@tiptap/pm/view";
import {
  buildCustomBlockNodeSpecMeta,
  CustomBlockNodeView,
  type KdocCustomBlockDefinition,
} from "../customBlock.ts";
import { createContainerNode, filterContainerEntries } from "./helpers.ts";
import type { ContainerNodeRenderContext, ContainerNodeSpec } from "./types.ts";

export const STRUCTURAL_CONTAINERS: Record<string, ContainerNodeSpec> = {
  callout: {
    content: "block+",
    tag: "aside",
    attrs: ["kind"],
    defaults: { kind: "info" },
  },
  steps: { content: "step+", tag: "ol" },
  step: { content: "block+", tag: "li" },
  tabs: { content: "tab+", tag: "section" },
  tab: {
    content: "block+",
    tag: "section",
    attrs: ["label"],
    defaults: { label: "标签" },
  },
  details: {
    content: "block+",
    tag: "section",
    attrs: ["summary"],
    defaults: { summary: "详情" },
  },
  columns: {
    content: "column+",
    tag: "div",
    attrs: ["gap"],
    defaults: { gap: null },
  },
  column: {
    content: "block+",
    tag: "div",
    attrs: ["width"],
    defaults: { width: null },
  },
};

export function createCustomBlockNodes(
  customBlocks: readonly KdocCustomBlockDefinition[],
) {
  return customBlocks.map((def) => {
    const isContainer = def.kind === "container";
    const attrSpecs = def.attrs ?? {};
    const specMeta = buildCustomBlockNodeSpecMeta(def);
    return Node.create({
      name: def.name,
      ...(def.placement === "root-only" ? {} : { group: "block" }),
      ...(isContainer ? { content: "block+" } : { atom: true }),
      defining: isContainer ? def.defining !== false : false,
      isolating: isContainer ? def.isolating !== false : false,
      addAttributes() {
        const result: Record<
          string,
          {
            default: unknown;
            rendered: false;
            parseHTML: (element: HTMLElement) => unknown;
          }
        > = {
          id: {
            default: null,
            rendered: false,
            parseHTML: () => null,
          },
        };
        for (const [key, spec] of Object.entries(attrSpecs)) {
          if (key === "id") continue;
          result[key] = {
            default: spec.default ?? null,
            rendered: false,
            parseHTML: spec.parseHTML ?? (() => null),
          };
        }
        return result;
      },
      extendNodeSchema(extension) {
        if ((extension as { name?: string }).name !== def.name) return {};
        return { kdocCustomBlock: specMeta };
      },
      parseHTML: () => [{ tag: `div[data-custom-block='${def.name}']` }],
      addNodeView:
        () =>
        (props: {
          node: ProseMirrorNode;
          view: EditorView;
          getPos: () => number | undefined;
        }) =>
          new CustomBlockNodeView({
            ...props,
            definition: def,
          }),
      renderHTML: ({ node }) => {
        const baseAttrs: Record<string, string> = {
          class: `kdoc-custom-block kdoc-custom-block--${def.kind}`,
          "data-node": def.name,
          "data-custom-block": def.name,
          ...(node.attrs?.id ? { "data-block-id": String(node.attrs.id) } : {}),
        };
        if (isContainer) {
          return [
            "div",
            baseAttrs,
            ["div", { class: "kdoc-custom-block-body" }, 0],
          ];
        }
        return ["div", baseAttrs];
      },
    });
  });
}

export function createContainerNodes(options: ContainerNodeRenderContext) {
  const containerEntries = filterContainerEntries(
    STRUCTURAL_CONTAINERS,
    options.restriction,
  );
  return containerEntries.map(([name, spec]) =>
    createContainerNode(name, spec, options),
  );
}
