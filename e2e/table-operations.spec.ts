import { expect, test } from "@playwright/test";
import {
  expectValidKdoc,
  findNodeById,
  waitForEditorReady,
} from "./helpers.ts";

test.describe("Table operations: cell merge/split, column resize, floating toolbar", () => {
  test("select multiple cells, verify floating toolbar bounds, merge and split cells", async ({
    page,
  }) => {
    await page.goto("/?e2e=editor-table");
    await waitForEditorReady(page);

    const cell21 = page.locator('[data-block-id="e2e-td-21"]');
    const cell22 = page.locator('[data-block-id="e2e-td-22"]');
    const box21 = await cell21.boundingBox();
    const box22 = await cell22.boundingBox();
    expect(box21).not.toBeNull();
    expect(box22).not.toBeNull();

    // Drag across two adjacent cells to form a ProseMirror CellSelection
    await page.mouse.move(
      box21!.x + box21!.width / 2,
      box21!.y + box21!.height / 2,
    );
    await page.mouse.down();
    await page.mouse.move(
      box22!.x + box22!.width / 2,
      box22!.y + box22!.height / 2,
      { steps: 8 },
    );
    await page.mouse.up();

    // Verify floating table toolbar is visible and within viewport bounds
    const toolbar = page.locator(".table-pop-toolbar");
    await expect(toolbar).toBeVisible();
    const tbBox = await toolbar.boundingBox();
    expect(tbBox).not.toBeNull();
    const viewport = page.viewportSize()!;
    expect(tbBox!.x).toBeGreaterThanOrEqual(0);
    expect(tbBox!.y).toBeGreaterThanOrEqual(0);
    expect(tbBox!.x + tbBox!.width).toBeLessThanOrEqual(viewport.width);
    expect(tbBox!.y + tbBox!.height).toBeLessThanOrEqual(viewport.height);

    // Merge cells
    const mergeSplitBtn = toolbar.locator(
      'button[aria-label="合并或拆分单元格"]',
    );
    await expect(mergeSplitBtn).toBeEnabled();
    await expect(mergeSplitBtn).toHaveAttribute("title", "合并单元格");
    await mergeSplitBtn.click();

    await expect
      .poll(async () => {
        const doc = await expectValidKdoc(page);
        const row2 = findNodeById(doc, "e2e-tr-2");
        return row2?.content?.[0]?.attrs?.colspan ?? 1;
      })
      .toBe(2);

    let doc = await expectValidKdoc(page);
    const mergedRow = findNodeById(doc, "e2e-tr-2");
    expect(mergedRow?.content?.length).toBe(2);

    // Split cells back
    await expect(mergeSplitBtn).toBeEnabled();
    await expect(mergeSplitBtn).toHaveAttribute("title", "拆分单元格");
    await mergeSplitBtn.click();

    await expect
      .poll(async () => {
        const nextDoc = await expectValidKdoc(page);
        const row2 = findNodeById(nextDoc, "e2e-tr-2");
        return row2?.content?.length ?? 0;
      })
      .toBe(3);

    doc = await expectValidKdoc(page);
    const splitRow = findNodeById(doc, "e2e-tr-2");
    expect(splitRow?.content?.[0]?.attrs?.colspan ?? 1).toBe(1);
  });

  test("drag column resize handle persists integer colwidth in KDoc", async ({
    page,
  }) => {
    await page.goto("/?e2e=editor-table");
    await waitForEditorReady(page);

    const beforeDoc = await expectValidKdoc(page);
    const beforeRow = findNodeById(beforeDoc, "e2e-tr-1");
    const beforeWidth = (
      beforeRow?.content?.[0]?.attrs?.colwidth as number[]
    )[0];
    expect(beforeWidth).toBe(180);

    // Focus table so handles are active and interactive
    await page.locator('[data-block-id="e2e-th-1"]').click();
    const handle = page
      .locator('.column-resize-handle[data-column="0"]')
      .first();
    await expect(handle).toBeAttached();
    const handleBox = await handle.boundingBox();
    expect(handleBox).not.toBeNull();

    const startX = handleBox!.x + handleBox!.width / 2;
    const startY = handleBox!.y + handleBox!.height / 2;
    await page.mouse.move(startX, startY);
    await page.mouse.down();
    await page.mouse.move(startX + 70, startY, { steps: 10 });
    await page.mouse.up();

    await expect
      .poll(async () => {
        const doc = await expectValidKdoc(page);
        const row = findNodeById(doc, "e2e-tr-1");
        const cw = row?.content?.[0]?.attrs?.colwidth;
        return Array.isArray(cw) ? cw[0] : null;
      })
      .not.toBe(beforeWidth);

    const afterDoc = await expectValidKdoc(page);
    const afterRow = findNodeById(afterDoc, "e2e-tr-1");
    const colwidths = afterRow?.content?.[0]?.attrs?.colwidth as number[];
    expect(Array.isArray(colwidths)).toBe(true);
    expect(colwidths.length).toBe(1);
    expect(Number.isInteger(colwidths[0])).toBe(true);
    expect(colwidths[0]).toBeGreaterThan(beforeWidth);
    expect(colwidths[0]).toBeLessThanOrEqual(2000);
  });
});
