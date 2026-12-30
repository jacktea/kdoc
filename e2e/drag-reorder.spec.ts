import { expect, test } from "@playwright/test";
import {
  expectValidKdoc,
  findNodeById,
  MOD_KEY,
  waitForEditorReady,
} from "./helpers.ts";

test.describe("Block drag reorder and undo/redo", () => {
  test("top-level block drag reorders DOM and KDoc with stable blockIds and undo/redo", async ({
    page,
  }) => {
    await page.goto("/?e2e=editor-drag");
    await waitForEditorReady(page);

    const top1 = page.locator('[data-block-id="drag-top-1"]');
    const top3 = page.locator('[data-block-id="drag-top-3"]');
    await top1.hover();

    const outerHandle = page
      .locator(
        '.block-handle--outer.is-visible .block-handle-btn[draggable="true"]',
      )
      .first();
    await expect(outerHandle).toBeVisible();

    const targetBox = await top3.boundingBox();
    expect(targetBox).not.toBeNull();

    // Drag handle below the vertical midline of drag-top-3
    await outerHandle.dragTo(top3, {
      targetPosition: {
        x: Math.max(20, targetBox!.width / 2),
        y: Math.max(2, targetBox!.height - 3),
      },
    });

    await expect
      .poll(async () => {
        const doc = await expectValidKdoc(page);
        return doc.content.slice(0, 3).map((n) => n.id);
      })
      .toEqual(["drag-top-2", "drag-top-3", "drag-top-1"]);

    const domOrder = await page.evaluate(() => {
      const root = document.querySelector(".tiptap");
      if (!root) return [];
      return Array.from(root.children)
        .map((el) => el.getAttribute("data-block-id"))
        .filter((id): id is string => Boolean(id))
        .slice(0, 3);
    });
    expect(domOrder).toEqual(["drag-top-2", "drag-top-3", "drag-top-1"]);

    // Focus editor canvas then undo / redo
    await page.locator('[data-block-id="drag-top-2"]').click();
    await page.keyboard.press(`${MOD_KEY}+z`);
    await expect
      .poll(async () => {
        const doc = await expectValidKdoc(page);
        return doc.content.slice(0, 3).map((n) => n.id);
      })
      .toEqual(["drag-top-1", "drag-top-2", "drag-top-3"]);

    await page.keyboard.press(`${MOD_KEY}+Shift+z`);
    await expect
      .poll(async () => {
        const doc = await expectValidKdoc(page);
        return doc.content.slice(0, 3).map((n) => n.id);
      })
      .toEqual(["drag-top-2", "drag-top-3", "drag-top-1"]);
  });

  test("nested block drag inside callout container reorders children and supports undo/redo", async ({
    page,
  }) => {
    await page.goto("/?e2e=editor-drag");
    await waitForEditorReady(page);

    const inner1 = page.locator('[data-block-id="drag-inner-1"]');
    const inner3 = page.locator('[data-block-id="drag-inner-3"]');
    await inner1.hover();

    const nestedHandle = page
      .locator(
        '[data-testid="nested-block-handle"].is-visible .block-handle-btn[draggable="true"]',
      )
      .first();
    await expect(nestedHandle).toBeVisible();

    const targetBox = await inner3.boundingBox();
    expect(targetBox).not.toBeNull();

    await nestedHandle.dragTo(inner3, {
      targetPosition: {
        x: Math.max(20, targetBox!.width / 2),
        y: Math.max(2, targetBox!.height - 3),
      },
    });

    await expect
      .poll(async () => {
        const doc = await expectValidKdoc(page);
        const callout = findNodeById(doc, "drag-callout");
        return (callout?.content ?? []).map((n) => n.id);
      })
      .toEqual(["drag-inner-2", "drag-inner-3", "drag-inner-1"]);

    const nestedDomOrder = await page.evaluate(() => {
      const callout = document.querySelector('[data-block-id="drag-callout"]');
      if (!callout) return [];
      return Array.from(callout.querySelectorAll("[data-block-id]")).map((el) =>
        el.getAttribute("data-block-id"),
      );
    });
    expect(nestedDomOrder).toEqual([
      "drag-inner-2",
      "drag-inner-3",
      "drag-inner-1",
    ]);

    // Undo / Redo
    await page.locator('[data-block-id="drag-inner-2"]').click();
    await page.keyboard.press(`${MOD_KEY}+z`);
    await expect
      .poll(async () => {
        const doc = await expectValidKdoc(page);
        const callout = findNodeById(doc, "drag-callout");
        return (callout?.content ?? []).map((n) => n.id);
      })
      .toEqual(["drag-inner-1", "drag-inner-2", "drag-inner-3"]);

    await page.keyboard.press(`${MOD_KEY}+Shift+z`);
    await expect
      .poll(async () => {
        const doc = await expectValidKdoc(page);
        const callout = findNodeById(doc, "drag-callout");
        return (callout?.content ?? []).map((n) => n.id);
      })
      .toEqual(["drag-inner-2", "drag-inner-3", "drag-inner-1"]);
  });
});
