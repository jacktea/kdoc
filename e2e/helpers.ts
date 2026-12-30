import { expect, type Locator, type Page } from "@playwright/test";

export const MOD_KEY = process.platform === "darwin" ? "Meta" : "Control";

/**
 * Click precisely at the start or end edge of the text inside a block element,
 * avoiding macOS/Linux headless differences in Home/End/Meta+Arrow behavior.
 */
export async function clickTextEdge(
  page: Page,
  locator: Locator,
  edge: "start" | "end",
): Promise<void> {
  await locator.scrollIntoViewIfNeeded();
  const point = await locator.evaluate((el, targetEdge) => {
    const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    const textNodes: Text[] = [];
    let current = walker.nextNode();
    while (current) {
      if ((current.textContent ?? "").length > 0) {
        textNodes.push(current as Text);
      }
      current = walker.nextNode();
    }
    if (textNodes.length === 0) {
      const box = el.getBoundingClientRect();
      return {
        x: targetEdge === "start" ? box.left + 2 : box.right - 2,
        y: box.top + box.height / 2,
      };
    }
    const target =
      targetEdge === "start" ? textNodes[0] : textNodes[textNodes.length - 1];
    const range = document.createRange();
    const offset = targetEdge === "start" ? 0 : target.length;
    range.setStart(target, offset);
    range.setEnd(target, offset);
    const rect = range.getBoundingClientRect();
    if (rect.height > 0) {
      return {
        x: rect.left + (targetEdge === "start" ? 0 : 1),
        y: rect.top + rect.height / 2,
      };
    }
    const fallback = el.getBoundingClientRect();
    return {
      x: targetEdge === "start" ? fallback.left + 2 : fallback.right - 2,
      y: fallback.top + fallback.height / 2,
    };
  }, edge);
  await page.mouse.click(point.x, point.y);
}

export interface KdocNodeLike {
  type: string;
  id?: string;
  attrs?: Record<string, unknown>;
  text?: string;
  marks?: Array<{ type: string; attrs?: Record<string, unknown> }>;
  content?: KdocNodeLike[];
}

export interface KdocDocLike {
  schema: "kdoc";
  version: number;
  type: "document";
  content: KdocNodeLike[];
}

export interface KdocValidateResultLike {
  ok: boolean;
  issues?: Array<{ path?: string; message?: string; code?: string }>;
}

export interface KdocE2eWindow {
  __kdocE2e?: {
    getKdoc: () => KdocDocLike | null;
    getJSON: () => unknown;
    getHandle: () => unknown;
    getDiffStatus: () => {
      ok: boolean;
      message: string;
      mode: "two-way" | "three-way";
      mergedDoc: KdocDocLike | null;
    } | null;
    getShadowEvents: () => Array<{
      name: string;
      detail: unknown;
      timestamp: number;
    }>;
    getValidateResult: () => KdocValidateResultLike | null;
  };
}

export async function waitForEditorReady(page: Page): Promise<void> {
  await page.locator(".tiptap").first().waitFor({ state: "visible" });
  await page.waitForFunction(() => {
    const bridge = (window as unknown as KdocE2eWindow).__kdocE2e;
    return Boolean(bridge && bridge.getKdoc());
  });
}

export async function getKdoc(page: Page): Promise<KdocDocLike> {
  const doc = await page.evaluate(() => {
    return (window as unknown as KdocE2eWindow).__kdocE2e?.getKdoc() ?? null;
  });
  expect(doc).not.toBeNull();
  return doc as KdocDocLike;
}

export async function expectValidKdoc(page: Page): Promise<KdocDocLike> {
  const result = await page.evaluate(() => {
    return (
      (window as unknown as KdocE2eWindow).__kdocE2e?.getValidateResult() ??
      null
    );
  });
  expect(result, "window.__kdocE2e.getValidateResult() must exist").not.toBe(
    null,
  );
  expect(
    result?.ok,
    `KDoc V1 validation failed: ${JSON.stringify(result?.issues ?? [])}`,
  ).toBe(true);
  const doc = await getKdoc(page);
  assertUniqueBlockIds(doc);
  return doc;
}

export function collectBlockIds(doc: KdocDocLike): string[] {
  const ids: string[] = [];
  const walk = (node: KdocNodeLike) => {
    if (typeof node.id === "string" && node.id.length > 0) {
      ids.push(node.id);
    }
    if (Array.isArray(node.content)) {
      for (const child of node.content) walk(child);
    }
  };
  for (const child of doc.content) walk(child);
  return ids;
}

export function assertUniqueBlockIds(doc: KdocDocLike): void {
  const ids = collectBlockIds(doc);
  const unique = new Set(ids);
  expect(unique.size, `Duplicate blockIds detected: ${ids.join(", ")}`).toBe(
    ids.length,
  );
}

export function findNodeById(
  node: KdocDocLike | KdocNodeLike,
  targetId: string,
): KdocNodeLike | null {
  if ("id" in node && node.id === targetId) return node;
  if (Array.isArray(node.content)) {
    for (const child of node.content) {
      const found = findNodeById(child, targetId);
      if (found) return found;
    }
  }
  return null;
}

export function extractText(node: KdocDocLike | KdocNodeLike): string {
  let out = "";
  if ("text" in node && typeof node.text === "string") {
    out += node.text;
  }
  if (Array.isArray(node.content)) {
    for (const child of node.content) {
      out += extractText(child);
    }
  }
  return out;
}
