import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import zlib from "node:zlib";
import {
  SDK_PACKAGES,
  evaluateSdkSizes,
  formatSdkSizeMarkdown,
  measurePackageDist,
} from "./check-sdk-size.mjs";

test("measurePackageDist splits JS, CSS, and asset gzip bytes accurately", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "kdoc-size-test-"));
  try {
    fs.mkdirSync(path.join(dir, "core"), { recursive: true });
    const jsContent = "export const hello = 'world';\n".repeat(20);
    const cssContent = ".kdoc-body { color: #222; padding: 8px; }\n".repeat(10);
    const jsonContent = JSON.stringify({ title: "KDoc V1" });
    fs.writeFileSync(path.join(dir, "core/index.js"), jsContent);
    fs.writeFileSync(path.join(dir, "styles.css"), cssContent);
    fs.writeFileSync(path.join(dir, "schema.json"), jsonContent);
    fs.writeFileSync(path.join(dir, "core/index.d.ts"), "export {};\n");
    fs.writeFileSync(path.join(dir, "core/index.js.map"), "{}");

    const measured = measurePackageDist(dir);
    assert.equal(measured.jsRawBytes, Buffer.byteLength(jsContent));
    assert.equal(
      measured.jsGzipBytes,
      zlib.gzipSync(Buffer.from(jsContent), { level: 9 }).length,
    );
    assert.equal(measured.cssRawBytes, Buffer.byteLength(cssContent));
    assert.equal(
      measured.cssGzipBytes,
      zlib.gzipSync(Buffer.from(cssContent), { level: 9 }).length,
    );
    assert.equal(
      measured.totalGzipBytes,
      measured.jsGzipBytes + measured.cssGzipBytes,
    );
    assert.equal(measured.assetRawBytes, Buffer.byteLength(jsonContent));
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("evaluateSdkSizes fails when JS, CSS, or total gzip budget is exceeded", () => {
  assert.deepEqual(SDK_PACKAGES, [
    "kdoc-markdown",
    "kdoc-tiptap",
    "kdoc-renderer",
    "kdoc-diff",
    "kdoc-editor",
    "kdoc-collab",
  ]);

  const budget = {
    packages: {
      "kdoc-markdown": {
        jsGzipBytes: 1000,
        cssGzipBytes: 0,
        totalGzipBytes: 1000,
      },
      "kdoc-renderer": {
        jsGzipBytes: 5000,
        cssGzipBytes: 2000,
        totalGzipBytes: 6500,
      },
    },
  };

  const passResult = evaluateSdkSizes(
    {
      "kdoc-markdown": {
        jsRawBytes: 3000,
        jsGzipBytes: 900,
        cssRawBytes: 0,
        cssGzipBytes: 0,
        totalGzipBytes: 900,
        assetRawBytes: 0,
        assetGzipBytes: 0,
        fileCount: 2,
      },
      "kdoc-renderer": {
        jsRawBytes: 15000,
        jsGzipBytes: 4500,
        cssRawBytes: 6000,
        cssGzipBytes: 1800,
        totalGzipBytes: 6300,
        assetRawBytes: 0,
        assetGzipBytes: 0,
        fileCount: 4,
      },
    },
    budget,
  );
  assert.equal(passResult.passed, true);
  assert.equal(passResult.failures.length, 0);
  assert.match(formatSdkSizeMarkdown(passResult), /\| Package \|/);

  const failResult = evaluateSdkSizes(
    {
      "kdoc-markdown": {
        jsRawBytes: 3500,
        jsGzipBytes: 1100,
        cssRawBytes: 0,
        cssGzipBytes: 0,
        totalGzipBytes: 1100,
        assetRawBytes: 0,
        assetGzipBytes: 0,
        fileCount: 2,
      },
      "kdoc-renderer": {
        jsRawBytes: 15000,
        jsGzipBytes: 4900,
        cssRawBytes: 6000,
        cssGzipBytes: 1900,
        totalGzipBytes: 6800,
        assetRawBytes: 0,
        assetGzipBytes: 0,
        fileCount: 4,
      },
    },
    budget,
  );
  assert.equal(failResult.passed, false);
  assert.equal(failResult.failures.length, 3);
  assert.match(failResult.failures[0], /kdoc-markdown/);
  assert.match(failResult.failures[2], /total gzip/i);
});
