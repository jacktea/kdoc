import { expect, test } from "@playwright/test";
import {
  assertUniqueBlockIds,
  clickTextEdge,
  extractText,
  type KdocDocLike,
  type KdocValidateResultLike,
} from "./helpers.ts";

interface CollabWindowBridge {
  __kdocCollabDemo?: {
    getAliceKdoc: () => KdocDocLike;
    getBobKdoc: () => KdocDocLike;
    validateAlice: () => KdocValidateResultLike;
    validateBob: () => KdocValidateResultLike;
  };
}

test.describe("Real-time collaborative editing (#collab) @smoke", () => {
  test("syncs edits bidirectionally, shows remote peer focus/cursor, and converges offline concurrent splits @smoke", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    const reactConsoleErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    page.on("console", (msg) => {
      if (msg.type() === "error") {
        reactConsoleErrors.push(msg.text());
      }
    });

    await page.goto("/#collab");

    const alicePane = page.locator('[data-testid="pg-collab-alice-pane"]');
    const bobPane = page.locator('[data-testid="pg-collab-bob-pane"]');
    const badge = page.locator('[data-testid="pg-collab-convergence-badge"]');

    await expect(alicePane.locator(".tiptap")).toBeVisible();
    await expect(bobPane.locator(".tiptap")).toBeVisible();
    await expect(badge).toHaveAttribute("data-converged", "true");
    await expect(badge).toHaveAttribute("data-valid", "true");

    // 1. Alice -> Bob real-time typing
    const aliceP1 = alicePane.locator('[data-block-id="collab-p1"]');
    const bobP1 = bobPane.locator('[data-block-id="collab-p1"]');
    await clickTextEdge(page, aliceP1, "end");
    await page.keyboard.type(" Alice实时");
    await expect(bobP1).toContainText("Alice实时");

    // 2. Bob -> Alice real-time typing + remote focus/cursor indicator
    const bobP2 = bobPane.locator('[data-block-id="collab-p2"]');
    const aliceP2 = alicePane.locator('[data-block-id="collab-p2"]');
    await clickTextEdge(page, bobP2, "end");
    await page.keyboard.type(" Bob实时");
    await expect(aliceP2).toContainText("Bob实时");

    // Remote peer block focus & cursor should render inside Alice's editor
    await expect(
      alicePane.locator('[data-kdoc-collab-peer="Bob"]').first(),
    ).toBeVisible();
    const focusBoxShadow = await alicePane
      .locator('[data-kdoc-collab-peer="Bob"]')
      .first()
      .evaluate((el) => getComputedStyle(el).boxShadow);
    expect(focusBoxShadow).toBe("none");
    await expect(
      alicePane.locator(".kdoc-collab-cursor").first(),
    ).toBeVisible();

    // 3. Disconnect both Alice and Bob
    await page.locator('[data-testid="pg-collab-alice-toggle"]').click();
    await page.locator('[data-testid="pg-collab-bob-toggle"]').click();
    await expect(
      page.locator('[data-testid="pg-collab-alice-status"]'),
    ).toContainText("离线");
    await expect(
      page.locator('[data-testid="pg-collab-bob-status"]'),
    ).toContainText("离线");

    // 4. Concurrent offline split & edits on the exact same paragraph
    await clickTextEdge(page, aliceP1, "end");
    await page.keyboard.press("Enter");
    await page.keyboard.type("Alice新段");

    await clickTextEdge(page, bobP1, "end");
    await page.keyboard.press("Enter");
    await page.keyboard.type("Bob新段");

    await expect(badge).toHaveAttribute("data-converged", "false");

    // 5. Reconnect and assert exact convergence & KDoc V1 validity
    await page.locator('[data-testid="pg-collab-sync-all"]').click();
    await expect(
      page.locator('[data-testid="pg-collab-alice-status"]'),
    ).toContainText("在线");
    await expect(
      page.locator('[data-testid="pg-collab-bob-status"]'),
    ).toContainText("在线");
    await expect(badge).toHaveAttribute("data-converged", "true");
    await expect(badge).toHaveAttribute("data-valid", "true");
    await expect(badge).toHaveAttribute("data-duplicate-ids", "0");

    const snapshot = await page.evaluate(() => {
      const bridge = (window as unknown as CollabWindowBridge).__kdocCollabDemo;
      if (!bridge) return null;
      return {
        alice: bridge.getAliceKdoc(),
        bob: bridge.getBobKdoc(),
        aliceValid: bridge.validateAlice(),
        bobValid: bridge.validateBob(),
      };
    });
    expect(snapshot).not.toBeNull();
    expect(snapshot!.aliceValid.ok).toBe(true);
    expect(snapshot!.bobValid.ok).toBe(true);
    expect(JSON.stringify(snapshot!.alice)).toBe(JSON.stringify(snapshot!.bob));
    assertUniqueBlockIds(snapshot!.alice);

    const text = extractText(snapshot!.alice);
    expect(text).toContain("Alice实时");
    expect(text).toContain("Bob实时");
    expect(text).toContain("Alice新段");
    expect(text).toContain("Bob新段");

    expect(
      pageErrors,
      `Unexpected page errors: ${pageErrors.join("; ")}`,
    ).toEqual([]);
    expect(
      reactConsoleErrors,
      `Unexpected console errors: ${reactConsoleErrors.join("; ")}`,
    ).toEqual([]);
  });
});
