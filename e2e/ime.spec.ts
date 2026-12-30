import { expect, test } from "@playwright/test";
import {
  clickTextEdge,
  expectValidKdoc,
  extractText,
  findNodeById,
  waitForEditorReady,
} from "./helpers.ts";

test.describe("IME composition and Enter/Backspace boundaries", () => {
  test("Chinese and Japanese IME commit/cancel produce no duplicate characters", async ({
    page,
  }) => {
    await page.goto("/?e2e=editor-ime");
    await waitForEditorReady(page);

    const cdp = await page.context().newCDPSession(page);
    const p = page.locator('[data-block-id="p-ime-1"]');
    await clickTextEdge(page, p, "end");

    // Chinese composition steps followed by commit
    await cdp.send("Input.imeSetComposition", {
      text: "ni",
      selectionStart: 2,
      selectionEnd: 2,
    });
    await cdp.send("Input.imeSetComposition", {
      text: "nihao",
      selectionStart: 5,
      selectionEnd: 5,
    });
    await cdp.send("Input.insertText", { text: "你好" });

    // Cancelled composition must leave zero residue
    await cdp.send("Input.imeSetComposition", {
      text: "pinyin",
      selectionStart: 6,
      selectionEnd: 6,
    });
    await cdp.send("Input.imeSetComposition", {
      text: "",
      selectionStart: 0,
      selectionEnd: 0,
    });

    // Japanese composition and commit
    await cdp.send("Input.imeSetComposition", {
      text: "にほんご",
      selectionStart: 4,
      selectionEnd: 4,
    });
    await cdp.send("Input.insertText", { text: "日本語" });

    const doc = await expectValidKdoc(page);
    const pNode = findNodeById(doc, "p-ime-1");
    expect(pNode).not.toBeNull();
    expect(extractText(pNode!)).toBe("起点段落你好日本語");
    await expect(p).toHaveText("起点段落你好日本語");
  });

  test("Enter splits paragraph, Backspace converts heading to paragraph, Enter splits list item", async ({
    page,
  }) => {
    await page.goto("/?e2e=editor-ime");
    await waitForEditorReady(page);

    // 1. Backspace at start of heading converts heading -> paragraph
    const heading = page.locator('[data-block-id="h-ime-1"]');
    await clickTextEdge(page, heading, "start");
    await page.keyboard.press("Backspace");

    await expect(page.locator('[data-block-id="h-ime-1"]')).toHaveCount(1);
    let doc = await expectValidKdoc(page);
    expect(doc.content[0]?.type).toBe("paragraph");
    expect(extractText(doc.content[0]!)).toBe("IME 标题");

    // 2. Enter in middle of paragraph splits into two distinct blocks with unique blockIds
    const p = page.locator('[data-block-id="p-ime-1"]');
    await clickTextEdge(page, p, "start");
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("Enter");

    doc = await expectValidKdoc(page);
    expect(extractText(doc.content[1]!)).toBe("起点");
    expect(extractText(doc.content[2]!)).toBe("段落");
    expect(doc.content[1]?.id).not.toBe(doc.content[2]?.id);

    // 3. Enter in middle of bullet list item splits listItem into two items
    const li1 = page.locator('[data-block-id="p-ime-li-1"]');
    await clickTextEdge(page, li1, "start");
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("Enter");

    doc = await expectValidKdoc(page);
    const bulletList = findNodeById(doc, "ul-ime-1");
    expect(bulletList?.type).toBe("bulletList");
    expect(bulletList?.content?.length).toBe(3);
    expect(extractText(bulletList!.content![0]!)).toBe("无序");
    expect(extractText(bulletList!.content![1]!)).toBe("项一");
    expect(extractText(bulletList!.content![2]!)).toBe("无序项二");
  });
});
