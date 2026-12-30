import { Mark } from "@tiptap/core";
import type { TagParseRule } from "@tiptap/pm/model";
import {
  highlightBackgroundStyle,
  parseContractTextColor,
  parseTextStyleFromElement,
} from "../color.ts";
import { parseRulesForMark } from "./helpers.ts";

const STANDARD_MARKS = {
  bold: "strong",
  italic: "em",
  underline: "u",
  strike: "s",
  code: "code",
  sub: "sub",
  sup: "sup",
  highlight: "mark",
  link: "a",
} as const;

export function createMarkExtensions() {
  return [
    ...Object.entries(STANDARD_MARKS).map(([name, tag]) =>
      Mark.create({
        name,
        ...(name === "code" ? { code: true } : {}),
        ...(name === "sub" ? { excludes: "sup" } : {}),
        ...(name === "sup" ? { excludes: "sub" } : {}),
        parseHTML: () => parseRulesForMark(name) as unknown as TagParseRule[],
        addAttributes: () =>
          name === "link"
            ? { href: { default: undefined, parseHTML: () => null } }
            : name === "highlight"
              ? {
                  color: {
                    default: null,
                    rendered: false,
                    parseHTML: () => null,
                  },
                  opacity: {
                    default: null,
                    rendered: false,
                    parseHTML: () => null,
                  },
                }
              : {},
        renderHTML: ({ HTMLAttributes, mark }) => [
          tag,
          {
            ...HTMLAttributes,
            ...(name === "code" ? { class: "kdoc-inline-code" } : {}),
            ...(name === "sub" ? { class: "kdoc-sub" } : {}),
            ...(name === "sup" ? { class: "kdoc-sup" } : {}),
            ...(name === "highlight" ? { class: "kdoc-mark" } : {}),
            ...(name === "link"
              ? {
                  class: "kdoc-link",
                  rel: "noopener noreferrer",
                  tabindex: "-1",
                }
              : {}),
            ...(name === "highlight"
              ? (() => {
                  const style = highlightBackgroundStyle(mark.attrs);
                  return style ? { style } : {};
                })()
              : {}),
          },
          0,
        ],
      }),
    ),
    Mark.create({
      name: "documentLink",
      inclusive: false,
      excludes: "documentLink link",
      addAttributes: () => ({
        occurrenceId: {
          default: null,
          rendered: false,
          parseHTML: () => null,
        },
        documentId: { default: null, rendered: false, parseHTML: () => null },
        blockId: { default: null, rendered: false, parseHTML: () => null },
      }),
      renderHTML: ({ mark }) => [
        "span",
        {
          class: "kdoc-link",
          "data-kdoc-document-id":
            typeof mark.attrs.documentId === "string"
              ? mark.attrs.documentId
              : undefined,
          "data-kdoc-document-block":
            typeof mark.attrs.blockId === "string"
              ? mark.attrs.blockId
              : undefined,
        },
        0,
      ],
    }),
    Mark.create({
      name: "textStyle",
      parseHTML: () => [
        {
          tag: "span",
          getAttrs: (element) => parseTextStyleFromElement(element),
        },
        {
          tag: "font[color]",
          getAttrs: (element) => {
            if (typeof element === "string") return false;
            const color = parseContractTextColor(
              element.getAttribute("color") ?? "",
            );
            return color ? { color, fontSize: null } : false;
          },
        },
      ],
      addAttributes: () => ({
        color: { default: null, rendered: false, parseHTML: () => null },
        fontSize: { default: null, rendered: false, parseHTML: () => null },
      }),
      renderHTML: ({ mark }) => {
        const style = [
          ...(typeof mark.attrs.color === "string"
            ? [`color: ${mark.attrs.color}`]
            : []),
          ...(typeof mark.attrs.fontSize === "number"
            ? [`font-size: ${mark.attrs.fontSize}px`]
            : []),
        ];
        return [
          "span",
          {
            class: "kdoc-text-style",
            ...(style.length ? { style: style.join("; ") } : {}),
          },
          0,
        ];
      },
    }),
  ];
}
