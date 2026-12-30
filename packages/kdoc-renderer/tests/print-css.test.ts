import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const styles = fs.readFileSync(
  path.resolve(__dirname, "../src/styles.css"),
  "utf8",
);

function extractPrintBlocks(css: string): string {
  const blocks: string[] = [];
  let searchFrom = 0;
  while (true) {
    const start = css.indexOf("@media print", searchFrom);
    if (start < 0) break;
    const open = css.indexOf("{", start);
    if (open < 0) break;
    let depth = 0;
    let end = open;
    for (; end < css.length; end += 1) {
      if (css[end] === "{") depth += 1;
      else if (css[end] === "}") {
        depth -= 1;
        if (depth === 0) break;
      }
    }
    blocks.push(css.slice(open + 1, end));
    searchFrom = end + 1;
  }
  return blocks.join("\n");
}

test("renderer @media print flattens scroll containers, expands details and tabs, and keeps clean pagination and color contrast", () => {
  const printCss = extractPrintBlocks(styles);
  assert.ok(printCss.length > 0, "expected @media print rules in styles.css");

  // Scroll containers flattened
  assert.match(printCss, /\.kdoc-table-scroll/);
  assert.match(printCss, /\.kdoc-code-scroll/);
  assert.match(printCss, /overflow:\s*visible\s*!important/);
  assert.match(printCss, /max-height:\s*none\s*!important/);

  // Details expanded and inactive tabs expanded with label shown & tab bar hidden
  assert.match(
    printCss,
    /details\.kdoc-details\s*>\s*\*\s*\{[^}]*display:\s*block/,
  );
  assert.match(printCss, /\.kdoc-tabs-bar\s*\{[^}]*display:\s*none/);
  assert.match(printCss, /\.kdoc-tab-label\s*\{[^}]*display:\s*block/);
  assert.match(printCss, /\.kdoc-tab\[hidden\]\s*\{[^}]*display:\s*block/);

  // Pagination & orphans/widows
  assert.match(printCss, /break-after:\s*avoid/);
  assert.match(printCss, /orphans:\s*3/);
  assert.match(printCss, /widows:\s*3/);
  assert.match(printCss, /break-inside:\s*avoid/);
  assert.match(printCss, /thead\s*\{[^}]*display:\s*table-header-group/);

  // High contrast print colors
  assert.match(printCss, /print-color-adjust:\s*exact/);
  for (const selector of [
    "tr",
    ".kdoc-callout",
    ".kdoc-code",
    ".kdoc-math-block",
    ".kdoc-mermaid-block",
    ".kdoc-image",
    "blockquote",
  ]) {
    assert.ok(
      printCss.includes(selector),
      `expected @media print to include ${selector}`,
    );
  }
});
