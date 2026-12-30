import { expect, test } from "@playwright/test";
import {
  expectValidKdoc,
  extractText,
  findNodeById,
  type KdocE2eWindow,
  MOD_KEY,
  waitForEditorReady,
} from "./helpers.ts";

test.describe("Permission-aware find/replace and 2-Way/3-Way diff merge @smoke", () => {
  test("Mod-h reveals collapsed details and inactive tab, skips readonly callout on replace-all, and undoes in one step @smoke", async ({
    page,
  }) => {
    await page.goto("/?e2e=find-replace-diff");
    await waitForEditorReady(page);

    const topP = page.locator('[data-block-id="p-fr-top"]');
    await topP.click();
    await page.keyboard.press(`${MOD_KEY}+h`);

    const panel = page.locator('[data-testid="find-replace-panel"]');
    await expect(panel).toBeVisible();
    await expect(panel).toHaveAttribute("data-mode", "replace");

    const queryInput = panel.locator('input[aria-label="查找内容"]');
    await queryInput.fill("KDoc");
    await expect(panel).toContainText("1 / 4（含 1 处只读）");

    // Step through matches: 1 (top) -> 2 (readonly callout) -> 3 (collapsed details) -> 4 (inactive tab)
    const nextBtn = panel.locator('button[aria-label="下一个匹配"]');
    await nextBtn.click();
    await expect(panel).toContainText("2 / 4");

    await nextBtn.click();
    await expect(panel).toContainText("3 / 4");
    const detailsOpen = await page
      .locator('[data-block-id="details-fr-collapsed"]')
      .evaluate((el) => (el as HTMLDetailsElement).open);
    expect(detailsOpen).toBe(true);
    await expect(page.locator('[data-block-id="p-fr-details"]')).toBeVisible();

    await nextBtn.click();
    await expect(panel).toContainText("4 / 4");
    await expect(
      page.locator('[data-block-id="p-fr-tab-inactive"]'),
    ).toBeVisible();

    // Replace all must skip readonly callout
    const replaceInput = panel.locator('input[aria-label="替换为"]');
    await replaceInput.fill("KDOC2");
    await panel.getByRole("button", { name: "全部替换", exact: true }).click();
    await expect(panel).toContainText("已替换 3 处，跳过 1 处只读");

    let doc = await expectValidKdoc(page);
    expect(extractText(findNodeById(doc, "p-fr-top")!)).toContain("KDOC2");
    expect(extractText(findNodeById(doc, "p-fr-details")!)).toContain("KDOC2");
    expect(extractText(findNodeById(doc, "p-fr-tab-inactive")!)).toContain(
      "KDOC2",
    );
    expect(extractText(findNodeById(doc, "p-fr-ro")!)).toContain("KDoc");
    expect(extractText(findNodeById(doc, "p-fr-ro")!)).not.toContain("KDOC2");

    // Single-step undo reverts all 3 replaced matches
    await page.getByRole("button", { name: "关闭查找面板" }).click();
    await expect(panel).toBeHidden();
    await topP.click();
    await page.keyboard.press(`${MOD_KEY}+z`);

    await expect
      .poll(async () => {
        const nextDoc = await expectValidKdoc(page);
        return [
          extractText(findNodeById(nextDoc, "p-fr-top")!),
          extractText(findNodeById(nextDoc, "p-fr-details")!),
          extractText(findNodeById(nextDoc, "p-fr-tab-inactive")!),
        ].every((text) => text.includes("KDoc") && !text.includes("KDOC2"));
      })
      .toBe(true);

    doc = await expectValidKdoc(page);
    expect(extractText(findNodeById(doc, "p-fr-ro")!)).toContain("KDoc");
  });

  test("3-Way and 2-Way diff merge flows enforce readonly lock, conflict resolution, and pass KDoc V1 validation @smoke", async ({
    page,
  }) => {
    await page.goto("/?e2e=find-replace-diff");
    await waitForEditorReady(page);

    const diffPanel = page.locator('[data-testid="e2e-diff-panel"]');
    await expect(diffPanel.locator("[data-diff-three-way-bar]")).toBeVisible();

    // Toggle conflicts-only filter on
    const conflictsOnlyBtn = diffPanel.locator("[data-diff-conflicts-only]");
    await conflictsOnlyBtn.click();
    await expect(conflictsOnlyBtn).toHaveAttribute("aria-pressed", "true");
    await expect(diffPanel).not.toContainText("已补充说明");
    await expect(diffPanel.locator(".is-three-way-conflict")).toBeVisible();
    await expect(diffPanel).toContainText("方案");

    // Step conflict button works
    const nextConflictBtn = diffPanel.getByRole("button", {
      name: "下一处冲突",
    });
    if (await nextConflictBtn.isEnabled()) {
      await nextConflictBtn.click();
    }

    // Show all blocks again so readonly-locked block is also verified
    await conflictsOnlyBtn.click();
    await expect(conflictsOnlyBtn).toHaveAttribute("aria-pressed", "false");
    await expect(diffPanel).toContainText("已补充说明");

    // Readonly lock disables incoming pick
    const readonlyIncomingBtn = diffPanel.locator(
      '.is-three-way-readonly button[data-diff-three-way-pick="incoming"]',
    );
    await expect(readonlyIncomingBtn).toBeDisabled();

    // Merging before resolving conflict fails
    await page.locator('[data-testid="e2e-diff-merge-validate"]').click();
    const status = page.locator('[data-testid="e2e-diff-status"]');
    await expect(status).toHaveClass(/is-err/);

    // Resolve the conflict by picking incoming version
    const conflictIncomingBtn = diffPanel
      .locator(
        '.is-three-way-conflict:not(.is-three-way-readonly) button[data-diff-three-way-pick="incoming"]',
      )
      .first();
    await conflictIncomingBtn.click();
    await expect(conflictIncomingBtn).toHaveAttribute("aria-pressed", "true");

    // Merge and validate 3-Way result
    await page.locator('[data-testid="e2e-diff-merge-validate"]').click();
    await expect(status).toHaveClass(/is-ok/);
    await expect(status).toContainText("3-Way 合并成功且通过 KDoc V1 校验");
    const threeWayOk = await page.evaluate(
      () =>
        (window as unknown as KdocE2eWindow).__kdocE2e?.getDiffStatus()?.ok ??
        false,
    );
    expect(threeWayOk).toBe(true);

    // Switch to 2-Way merge flow
    await page.locator('[data-testid="e2e-diff-mode-two-way"]').click();
    await expect(diffPanel).toContainText("右侧新增段落");

    const acceptRightButtons = diffPanel.locator(
      'button[data-diff-merge-pick="right"]',
    );
    const count = await acceptRightButtons.count();
    expect(count).toBeGreaterThanOrEqual(1);
    for (let i = 0; i < count; i += 1) {
      await acceptRightButtons.nth(i).click();
    }

    await page.locator('[data-testid="e2e-diff-merge-validate"]').click();
    await expect(status).toHaveClass(/is-ok/);
    await expect(status).toContainText("2-Way 合并成功且通过 KDoc V1 校验");
  });
});
