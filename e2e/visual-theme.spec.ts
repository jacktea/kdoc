import { expect, test } from "@playwright/test";
import { waitForEditorReady } from "./helpers.ts";

function parseRgbLuminance(color: string): number {
  const match = color.match(/rgba?\((\d+),\s*(\d+),\s*(\d+)/);
  if (!match) {
    throw new Error(`Unable to parse RGB color: ${color}`);
  }
  const r = Number(match[1]) / 255;
  const g = Number(match[2]) / 255;
  const b = Number(match[3]) / 255;
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

test.describe("Theme switching, print media, and Playground smoke @smoke", () => {
  test("light/dark theme toggles luminance & CSS vars on Light DOM and Shadow DOM with zero round-trip drift @smoke", async ({
    page,
  }, testInfo) => {
    await page.goto("/?e2e=theme-visual");
    await waitForEditorReady(page);
    await expect(
      page.locator('[data-testid="wc-theme-editor"] .tiptap'),
    ).toBeVisible();

    const readThemeSnapshot = async () =>
      page.evaluate(() => {
        const shell = document.querySelector('[data-testid="e2e-shell"]');
        const lightEditor = document.querySelector(
          '[data-testid="e2e-light-dom-panel"] [data-kdoc-editor]',
        );
        const wcHost = document.querySelector(
          '[data-testid="wc-theme-editor"]',
        );
        const shadowEditor =
          wcHost?.shadowRoot?.querySelector("[data-kdoc-editor]") ?? null;
        return {
          shellBg: shell ? getComputedStyle(shell).backgroundColor : "",
          lightBg: lightEditor
            ? getComputedStyle(lightEditor).backgroundColor
            : "",
          lightVar: lightEditor
            ? getComputedStyle(lightEditor)
                .getPropertyValue("--kdoc-editor-page")
                .trim()
            : "",
          shadowBg: shadowEditor
            ? getComputedStyle(shadowEditor).backgroundColor
            : "",
          shadowVar: shadowEditor
            ? getComputedStyle(shadowEditor)
                .getPropertyValue("--kdoc-editor-page")
                .trim()
            : "",
        };
      });

    const lightState1 = await readThemeSnapshot();
    expect(parseRgbLuminance(lightState1.shellBg)).toBeGreaterThan(0.7);
    expect(lightState1.lightVar).not.toBe("");
    expect(lightState1.shadowVar).not.toBe("");

    const captureCleanFullPage = async () => {
      await page.mouse.move(0, 0);
      await page.evaluate(
        () =>
          new Promise<void>((resolve) => {
            if (document.activeElement instanceof HTMLElement) {
              document.activeElement.blur();
            }
            requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
          }),
      );
      return page.screenshot({ fullPage: true, animations: "disabled" });
    };

    const light1Png = await captureCleanFullPage();
    await testInfo.attach("theme-light-1", {
      body: light1Png,
      contentType: "image/png",
    });

    // Toggle to dark
    const toggleBtn = page.locator('[data-testid="e2e-theme-toggle"]');
    await toggleBtn.click();
    await expect(page.locator('[data-testid="e2e-shell"]')).toHaveAttribute(
      "data-theme",
      "dark",
    );

    const darkState = await readThemeSnapshot();
    expect(parseRgbLuminance(darkState.shellBg)).toBeLessThan(0.25);
    expect(darkState.lightVar).not.toBe(lightState1.lightVar);
    expect(darkState.shadowVar).not.toBe(lightState1.shadowVar);

    const darkPng = await captureCleanFullPage();
    await testInfo.attach("theme-dark", {
      body: darkPng,
      contentType: "image/png",
    });
    expect(Buffer.compare(light1Png, darkPng)).not.toBe(0);

    // Toggle back to light: verify CSS vars & full-page pixels return cleanly with zero drift
    await toggleBtn.click();
    await expect(page.locator('[data-testid="e2e-shell"]')).toHaveAttribute(
      "data-theme",
      "light",
    );

    const lightState2 = await readThemeSnapshot();
    expect(lightState2).toEqual(lightState1);

    const light2Png = await captureCleanFullPage();
    await testInfo.attach("theme-light-2", {
      body: light2Png,
      contentType: "image/png",
    });
    expect(Buffer.compare(light1Png, light2Png)).toBe(0);
  });

  test("print media hides editing chrome and expands collapsed details @smoke", async ({
    page,
  }, testInfo) => {
    await page.goto("/?e2e=theme-visual");
    await waitForEditorReady(page);

    // Hover a paragraph so block handle mounts before switching to print media
    await page.locator('[data-block-id="theme-p1"]').hover();

    // Confirm details starts collapsed in screen media
    const detailsEl = page.locator('[data-block-id="theme-details-print"]');
    expect(
      await detailsEl.evaluate((el) => (el as HTMLDetailsElement).open),
    ).toBe(false);

    await page.emulateMedia({ media: "print" });

    // Editing chrome must be hidden in print media
    await expect(page.locator(".e2e-toolbar")).toBeHidden();
    const blockHandles = page.locator(".block-handle");
    const handleCount = await blockHandles.count();
    for (let i = 0; i < handleCount; i += 1) {
      await expect(blockHandles.nth(i)).toBeHidden();
    }

    // Details body inside collapsed <details> must be rendered & visible in print media
    const detailsBody = page.locator('[data-block-id="theme-details-body"]');
    const bodyDisplay = await detailsBody.evaluate(
      (el) => getComputedStyle(el.parentElement ?? el).display,
    );
    expect(bodyDisplay).toBe("block");
    await expect(detailsBody).toBeVisible();
    const detailsBodyBox = await detailsBody.boundingBox();
    expect(detailsBodyBox?.height ?? 0).toBeGreaterThan(0);

    const printPng = await page.screenshot({ fullPage: true });
    await testInfo.attach("theme-print", {
      body: printPng,
      contentType: "image/png",
    });
  });

  test("main Playground root loads cleanly without console errors or pageerrors @smoke", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    const consoleErrors: string[] = [];

    page.on("pageerror", (err) => pageErrors.push(err.message));
    page.on("console", (msg) => {
      if (msg.type() === "error") consoleErrors.push(msg.text());
    });

    await page.goto("/");
    await expect(page.locator(".tiptap").first()).toBeVisible();

    // Gracefully verify optional #17 testids if present
    const navEditor = page.locator('[data-testid="pg-nav-editor"]');
    if ((await navEditor.count()) > 0) {
      await expect(navEditor).toBeVisible();
    }
    const themeToggle = page.locator('[data-testid="pg-theme-toggle"]');
    if ((await themeToggle.count()) > 0) {
      await expect(themeToggle).toBeVisible();
    }

    expect(
      pageErrors,
      `Unexpected page errors: ${pageErrors.join("; ")}`,
    ).toEqual([]);
    expect(
      consoleErrors,
      `Unexpected console errors: ${consoleErrors.join("; ")}`,
    ).toEqual([]);
  });

  test("main Playground annotation sidebar sits beside content without overlap and active buttons retain high-contrast hover @smoke", async ({
    page,
  }) => {
    await page.goto("/#editor");
    await expect(page.locator(".tiptap").first()).toBeVisible();

    // 1. Open annotation sidebar and confirm zero horizontal overlap with editor content
    await page.getByRole("button", { name: /批注侧栏/ }).click();
    const sidebar = page.locator('[data-testid="annotation-thread-sidebar"]');
    await expect(sidebar).toBeVisible();
    const [editorBox, sidebarBox] = await Promise.all([
      page.locator(".tiptap").first().boundingBox(),
      sidebar.boundingBox(),
    ]);
    expect(editorBox).not.toBeNull();
    expect(sidebarBox).not.toBeNull();
    expect(editorBox!.x + editorBox!.width).toBeLessThanOrEqual(
      sidebarBox!.x + 1,
    );

    // 2. Hover active accent buttons in nav and demo bar; background must stay dark accent (not light gray)
    const activeDemoBtn = page.locator(".pg-demo-bar button.is-active").first();
    await activeDemoBtn.hover();
    await expect
      .poll(async () => {
        const hoverBg = await activeDemoBtn.evaluate(
          (el) => getComputedStyle(el).backgroundColor,
        );
        return parseRgbLuminance(hoverBg);
      })
      .toBeLessThan(0.35);

    // 3. Custom blocks lab cards use uniform 1px borders without thick left accent bars
    await page.goto("/#custom-blocks");
    const reqCard = page.locator(".pg-custom-block").first();
    const decisionCard = page
      .locator('.kdoc-custom-block[data-custom-block="decisionBox"]')
      .first();
    await expect(reqCard).toBeVisible();
    await expect(decisionCard).toBeVisible();
    expect(
      await reqCard.evaluate((el) => getComputedStyle(el).borderLeftWidth),
    ).toBe("1px");
    expect(
      await decisionCard.evaluate((el) => getComputedStyle(el).borderLeftWidth),
    ).toBe("1px");

    // 4. Permissions debugger syncs locked bits to menu buttons and uses uniform 1px callout border
    await page.goto("/#permissions");
    const calloutBlock = page.locator('[data-block-id="perm-callout"]');
    await expect(calloutBlock).toBeVisible();
    expect(
      await calloutBlock.evaluate((el) => getComputedStyle(el).borderLeftWidth),
    ).toBe("1px");

    await page
      .locator(".pg-perm-row")
      .nth(2)
      .locator("label")
      .filter({ hasText: "insertBefore" })
      .click();
    await page
      .locator(".pg-perm-row")
      .nth(2)
      .locator("label")
      .filter({ hasText: "insertAfter" })
      .click();
    await page
      .locator(".pg-perm-row")
      .nth(3)
      .locator("label")
      .filter({ hasText: "insertAfter" })
      .click();

    await page.locator('[data-block-id="perm-callout-child"]').hover();
    await expect(
      page.locator(".block-handle--outer.is-visible.is-readonly"),
    ).toBeVisible();
    await page
      .locator(".block-handle--inner.is-visible button.block-handle-btn")
      .click();
    const menuButtons = await page.evaluate(() =>
      Object.fromEntries(
        Array.from(document.querySelectorAll(".editor-block-menu button"))
          .map((el) => [
            el.textContent?.trim() ?? "",
            (el as HTMLButtonElement).disabled,
          ])
          .filter(([k]) => Boolean(k)),
      ),
    );
    expect(menuButtons["缩进和对齐"]).toBe(true);
    expect(menuButtons["剪切"]).toBe(true);
    expect(menuButtons["创建副本"]).toBe(true);
    expect(menuButtons["删除"]).toBe(true);
    expect(menuButtons["在上方添加"]).toBe(true);
    expect(menuButtons["在下方添加"]).toBe(true);
  });
});
