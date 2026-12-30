import { expect, test } from "@playwright/test";
import {
  clickTextEdge,
  expectValidKdoc,
  extractText,
  findNodeById,
  type KdocE2eWindow,
  MOD_KEY,
} from "./helpers.ts";

test.describe("Shadow DOM Web Components @smoke", () => {
  test("<kdoc-editor> mounts isolated shadow styles, supports typing, shortcuts, in-shadow find panel, and emits kdoc-change @smoke", async ({
    page,
  }) => {
    await page.goto("/?e2e=shadow-dom");

    const editorHost = page.locator('[data-testid="wc-kdoc-editor"]');
    await expect(editorHost).toBeVisible();

    const styleChecks = await page.evaluate(() => {
      const editorEl = document.querySelector('[data-testid="wc-kdoc-editor"]');
      const diffEl = document.querySelector('[data-testid="wc-kdoc-diff"]');
      const editorStyle = editorEl?.shadowRoot?.querySelector(
        "style[data-kdoc-editor-shadow-style]",
      );
      const diffStyle = diffEl?.shadowRoot?.querySelector(
        "style[data-kdoc-diff-styles]",
      );
      return {
        hasEditorShadow: Boolean(editorEl?.shadowRoot),
        editorCssLength: editorStyle?.textContent?.length ?? 0,
        hasDiffShadow: Boolean(diffEl?.shadowRoot),
        diffCssLength: diffStyle?.textContent?.length ?? 0,
      };
    });
    expect(styleChecks.hasEditorShadow).toBe(true);
    expect(styleChecks.editorCssLength).toBeGreaterThan(1000);
    expect(styleChecks.hasDiffShadow).toBe(true);
    expect(styleChecks.diffCssLength).toBeGreaterThan(1000);

    // Wait for Shadow DOM editor content to mount
    const shadowParagraph = editorHost.locator('[data-block-id="shadow-p1"]');
    await expect(shadowParagraph).toBeVisible();
    await clickTextEdge(page, shadowParagraph, "end");
    await page.keyboard.type(" 测试输入");

    await expect
      .poll(async () => {
        const doc = await expectValidKdoc(page);
        const pNode = findNodeById(doc, "shadow-p1");
        return pNode ? extractText(pNode) : "";
      })
      .toContain("测试输入");

    // Confirm kdoc-change custom event fired and composed out of ShadowRoot
    await expect
      .poll(async () => {
        return page.evaluate(() => {
          const events =
            (window as unknown as KdocE2eWindow).__kdocE2e?.getShadowEvents() ??
            [];
          return events.filter((e) => e.name === "kdoc-change").length;
        });
      })
      .toBeGreaterThan(0);

    // Test Mod-b bold shortcut on selected text
    await page.keyboard.press("Shift+ArrowLeft");
    await page.keyboard.press("Shift+ArrowLeft");
    await page.keyboard.press(`${MOD_KEY}+b`);
    await expect
      .poll(async () => {
        const doc = await expectValidKdoc(page);
        return JSON.stringify(doc).includes('"type":"bold"');
      })
      .toBe(true);

    // Test Mod-z undo removes bold formatting
    await page.keyboard.press(`${MOD_KEY}+z`);
    await expect
      .poll(async () => {
        const doc = await expectValidKdoc(page);
        return JSON.stringify(doc).includes('"type":"bold"');
      })
      .toBe(false);

    // Test Mod-f opens find/replace panel INSIDE ShadowRoot without leaking to document.body
    await page.keyboard.press(`${MOD_KEY}+f`);
    const shadowFindPanel = editorHost.locator(
      '[data-testid="find-replace-panel"]',
    );
    await expect(shadowFindPanel).toBeVisible();

    const leakage = await page.evaluate(() => {
      const bodyDirectFind = document.body.querySelector(
        '[data-testid="find-replace-panel"]',
      );
      const bodyPortals = document.body.querySelectorAll(
        ":scope > [data-kdoc-editor-portal]",
      ).length;
      const editorEl = document.querySelector('[data-testid="wc-kdoc-editor"]');
      const insideShadow = Boolean(
        editorEl?.shadowRoot?.querySelector(
          '[data-testid="find-replace-panel"]',
        ),
      );
      return {
        bodyHasFindPanel: Boolean(bodyDirectFind),
        bodyPortals,
        insideShadow,
      };
    });
    expect(leakage.insideShadow).toBe(true);
    expect(leakage.bodyHasFindPanel).toBe(false);
    expect(leakage.bodyPortals).toBe(0);

    // Verify Escape closes find panel inside ShadowRoot once search input receives focus
    const searchInput = shadowFindPanel.locator('input[type="search"]');
    await expect(searchInput).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(shadowFindPanel).toBeHidden();

    // Verify attribute toggling (isolate-theme, readonly)
    await page.locator('[data-testid="e2e-isolate-toggle"]').click();
    await expect(editorHost).toHaveAttribute("isolate-theme", "");
    await page.locator('[data-testid="e2e-readonly-toggle"]').click();
    await expect(editorHost).toHaveAttribute("readonly", "");
    await expect(editorHost.locator(".tiptap")).toHaveAttribute(
      "contenteditable",
      "false",
    );
  });

  test("<kdoc-diff> handles 3-way merge interaction and readonly lock inside ShadowRoot @smoke", async ({
    page,
  }) => {
    await page.goto("/?e2e=shadow-dom");

    const diffHost = page.locator('[data-testid="wc-kdoc-diff"]');
    await expect(diffHost).toBeVisible();
    await expect(diffHost.locator("[data-diff-three-way-bar]")).toBeVisible();

    // Readonly block incoming choice button must be disabled
    const readonlyIncomingBtn = diffHost.locator(
      '.is-three-way-readonly button[data-diff-three-way-pick="incoming"]',
    );
    await expect(readonlyIncomingBtn).toBeDisabled();

    // Pick incoming for the conflict block and verify custom event fires
    const conflictIncomingBtn = diffHost
      .locator(
        '.is-three-way-conflict:not(.is-three-way-readonly) button[data-diff-three-way-pick="incoming"]',
      )
      .first();
    await expect(conflictIncomingBtn).toBeEnabled();
    await conflictIncomingBtn.click();
    await expect(conflictIncomingBtn).toHaveAttribute("aria-pressed", "true");

    await expect
      .poll(async () => {
        return page.evaluate(() => {
          const events =
            (window as unknown as KdocE2eWindow).__kdocE2e?.getShadowEvents() ??
            [];
          return events.some(
            (e) => e.name === "kdoc-three-way-decision-change",
          );
        });
      })
      .toBe(true);
  });
});
