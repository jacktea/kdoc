import { expect, test } from "@playwright/test";
import {
  clickTextEdge,
  expectValidKdoc,
  extractText,
  type KdocNodeLike,
  waitForEditorReady,
} from "./helpers.ts";

const STRUCTURAL_CONTAINERS = new Set([
  "details",
  "tabs",
  "callout",
  "steps",
  "table",
  "blockquote",
  "columns",
]);

function maxStructuralDepth(nodes: KdocNodeLike[], depth = 0): number {
  let max = depth;
  for (const node of nodes) {
    const nextDepth = STRUCTURAL_CONTAINERS.has(node.type) ? depth + 1 : depth;
    if (nextDepth > max) max = nextDepth;
    if (Array.isArray(node.content)) {
      const childMax = maxStructuralDepth(node.content, nextDepth);
      if (childMax > max) max = childMax;
    }
  }
  return max;
}

function findByType(nodes: KdocNodeLike[], targetType: string): KdocNodeLike[] {
  const found: KdocNodeLike[] = [];
  for (const node of nodes) {
    if (node.type === targetType) found.push(node);
    if (Array.isArray(node.content)) {
      found.push(...findByType(node.content, targetType));
    }
  }
  return found;
}

async function dispatchPaste(
  page: import("@playwright/test").Page,
  selector: string,
  payload: { html?: string; text?: string },
): Promise<void> {
  await page.evaluate(
    ({ sel, data }) => {
      const target = document.querySelector(sel);
      if (!target) throw new Error(`Paste target not found: ${sel}`);
      const dt = new DataTransfer();
      if (data.text !== undefined) dt.setData("text/plain", data.text);
      if (data.html !== undefined) dt.setData("text/html", data.html);
      const evt = new ClipboardEvent("paste", {
        bubbles: true,
        cancelable: true,
        clipboardData: dt,
      });
      target.dispatchEvent(evt);
    },
    { sel: selector, data: payload },
  );
}

test.describe("Clipboard paste sanitization, Markdown import, and nesting flatten", () => {
  test("rich HTML paste preserves safe formatting and strips script/iframe/javascript links", async ({
    page,
  }) => {
    await page.goto("/?e2e=editor-paste");
    await waitForEditorReady(page);

    const topP = page.locator('[data-block-id="paste-top-p"]');
    await clickTextEdge(page, topP, "end");
    await page.keyboard.press("Enter");

    const maliciousHtml = [
      "<h2>安全标题</h2>",
      '<p>正文包含 <strong>加粗重点</strong> 与 <a href="javascript:alert(1)">恶意链接</a></p>',
      '<script>window.__kdocXss = "pwned";</script>',
      '<iframe src="https://evil.example/embed"></iframe>',
      "<table><tr><th>表头A</th><th>表头B</th></tr><tr><td>值1</td><td>值2</td></tr></table>",
    ].join("");

    await dispatchPaste(page, ".tiptap", {
      html: maliciousHtml,
      text: "fallback",
    });

    await expect
      .poll(async () => {
        const doc = await expectValidKdoc(page);
        return extractText(doc);
      })
      .toContain("安全标题");

    const xssFlag = await page.evaluate(
      () => (window as unknown as { __kdocXss?: string }).__kdocXss ?? null,
    );
    expect(xssFlag).toBeNull();
    await expect(page.locator(".tiptap script")).toHaveCount(0);
    await expect(page.locator(".tiptap iframe")).toHaveCount(0);
    await expect(page.locator('.tiptap a[href^="javascript:"]')).toHaveCount(0);

    const doc = await expectValidKdoc(page);
    expect(findByType(doc.content, "heading").length).toBeGreaterThanOrEqual(1);
    expect(findByType(doc.content, "table").length).toBe(1);
    const jsonText = JSON.stringify(doc);
    expect(jsonText).not.toContain("javascript:");
    expect(jsonText).not.toContain("<script");
    expect(jsonText).not.toContain("<iframe");
    expect(jsonText).toContain('"type":"bold"');
  });

  test("Markdown plain-text paste converts to structured KDoc blocks", async ({
    page,
  }) => {
    await page.goto("/?e2e=editor-paste");
    await waitForEditorReady(page);

    const topP = page.locator('[data-block-id="paste-top-p"]');
    await clickTextEdge(page, topP, "end");
    await page.keyboard.press("Enter");

    const md = "## MD 标题\n\n带有 **加粗** 文本\n\n- 项一\n- 项二";
    await dispatchPaste(page, ".tiptap", { text: md });

    await expect
      .poll(async () => {
        const doc = await expectValidKdoc(page);
        return extractText(doc);
      })
      .toContain("MD 标题");

    const doc = await expectValidKdoc(page);
    const headings = findByType(doc.content, "heading");
    expect(headings.some((h) => extractText(h).includes("MD 标题"))).toBe(true);
    const lists = findByType(doc.content, "bulletList");
    expect(lists.length).toBeGreaterThanOrEqual(1);
    expect(JSON.stringify(doc)).toContain('"type":"bold"');
  });

  test("pasting nested containers inside depth-3 container auto-flattens to valid depth", async ({
    page,
  }) => {
    await page.goto("/?e2e=editor-paste");
    await waitForEditorReady(page);

    // Open the depth-3 details container inside callout > blockquote > details
    const summary = page.locator(
      '[data-block-id="paste-details-l3"] > summary',
    );
    await summary.click();

    const deepP = page.locator('[data-block-id="paste-deep-p"]');
    await expect(deepP).toBeVisible();
    await clickTextEdge(page, deepP, "end");

    await dispatchPaste(page, ".tiptap", {
      html: '<aside data-kind="warning"><blockquote><p>深层嵌套被展平</p></blockquote></aside>',
      text: "深层嵌套被展平",
    });

    await expect
      .poll(async () => {
        const doc = await expectValidKdoc(page);
        return extractText(doc);
      })
      .toContain("深层嵌套被展平");

    const doc = await expectValidKdoc(page);
    expect(maxStructuralDepth(doc.content)).toBeLessThanOrEqual(3);
    const details = findByType(doc.content, "details")[0];
    expect(details).toBeDefined();
    expect(findByType(details!.content ?? [], "callout")).toHaveLength(0);
    expect(findByType(details!.content ?? [], "blockquote")).toHaveLength(0);
  });
});
