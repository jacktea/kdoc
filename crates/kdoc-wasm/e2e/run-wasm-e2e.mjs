#!/usr/bin/env node
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { chromium } from "@playwright/test";

const repoRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../..",
);
const distRoot = path.join(repoRoot, "crates/kdoc-wasm/dist");
const harnessPath = path.join(repoRoot, "crates/kdoc-wasm/e2e/harness.html");
const samplePngPath = path.join(
  repoRoot,
  "transfer/docxroundtrip/testdata/sample-asset.png",
);

async function loadRolldown() {
  const pnpmDir = path.join(repoRoot, "node_modules/.pnpm");
  for (const entry of fs.readdirSync(pnpmDir)) {
    if (entry.startsWith("rolldown@")) {
      const entryFile = path.join(
        pnpmDir,
        entry,
        "node_modules/rolldown/dist/index.mjs",
      );
      if (fs.existsSync(entryFile)) {
        return import(pathToFileURL(entryFile).href);
      }
    }
  }
  throw new Error("Could not find rolldown in node_modules/.pnpm");
}

function findRegistryAsset(relSuffix) {
  const cargoHome = process.env.CARGO_HOME || path.join(os.homedir(), ".cargo");
  const cacheRoot = path.join(cargoHome, "registry/src");
  if (!fs.existsSync(cacheRoot)) return null;
  for (const reg of fs.readdirSync(cacheRoot)) {
    const candidate = path.join(cacheRoot, reg, relSuffix);
    if (fs.existsSync(candidate)) return candidate;
  }
  return null;
}

function findCjkFont() {
  const candidates = [
    process.env.KDOC_TEST_CJK_FONT,
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
  ].filter(Boolean);
  return candidates.find((p) => fs.existsSync(p)) ?? null;
}

function cjkFontFamilyForPath(fontPath) {
  if (fontPath.includes("Noto")) return "Noto Sans CJK SC";
  if (fontPath.toLowerCase().includes("wqy")) return "WenQuanYi Zen Hei";
  return "Hiragino Sans GB";
}

function mimeTypeFor(p) {
  if (p.endsWith(".html")) return "text/html; charset=utf-8";
  if (p.endsWith(".js") || p.endsWith(".mjs"))
    return "application/javascript; charset=utf-8";
  if (p.endsWith(".wasm")) return "application/wasm";
  if (p.endsWith(".css")) return "text/css; charset=utf-8";
  if (p.endsWith(".json")) return "application/json; charset=utf-8";
  if (p.endsWith(".png")) return "image/png";
  if (p.endsWith(".otf") || p.endsWith(".ttf") || p.endsWith(".ttc"))
    return "application/octet-stream";
  return "application/octet-stream";
}

async function buildTempDiffBundle(outFile) {
  const { rolldown } = await loadRolldown();
  const entry = path.join(
    repoRoot,
    "packages/kdoc-diff/dist/web-component/index.js",
  );
  if (!fs.existsSync(entry)) {
    throw new Error(
      "Missing packages/kdoc-diff/dist/web-component/index.js (run pnpm run build:packages)",
    );
  }
  const bundle = await rolldown({
    input: entry,
    platform: "browser",
  });
  await bundle.write({
    file: outFile,
    format: "esm",
  });
  await bundle.close();
}

async function main() {
  if (
    !fs.existsSync(
      path.join(distRoot, "kdoc-codecs-wasm/kdoc_codecs_wasm_bg.wasm"),
    )
  ) {
    throw new Error(
      "Missing built WASM bundles; run `node scripts/build-kdoc-wasm.mjs` first",
    );
  }

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "kdoc-wasm-e2e-"));
  const diffBundlePath = path.join(tmpDir, "kdoc-diff-wc.js");
  await buildTempDiffBundle(diffBundlePath);

  const latinFontPath = findRegistryAsset(
    "typst-assets-0.15.1/files/fonts/LibertinusSerif-Regular.otf",
  );
  const mathFontPath = findRegistryAsset(
    "typst-assets-0.15.1/files/fonts/NewCMMath-Regular.otf",
  );
  const cjkFontPath = findCjkFont();
  const samplePngBase64 = fs.readFileSync(samplePngPath).toString("base64");

  const fontRequests = new Map();
  const server = http.createServer((req, res) => {
    const reqUrl = (req.url ?? "/").split("?")[0];
    if (reqUrl === "/" || reqUrl === "/harness.html") {
      res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      fs.createReadStream(harnessPath).pipe(res);
      return;
    }
    if (reqUrl === "/kdoc-diff-wc.js") {
      res.writeHead(200, {
        "content-type": "application/javascript; charset=utf-8",
      });
      fs.createReadStream(diffBundlePath).pipe(res);
      return;
    }
    if (reqUrl.startsWith("/fonts/")) {
      const name = path.basename(reqUrl);
      const map = {
        "latin.otf": latinFontPath,
        "math.otf": mathFontPath,
        "cjk.ttc": cjkFontPath,
      };
      const target = map[name];
      if (!target || !fs.existsSync(target)) {
        res.writeHead(404);
        res.end("Font not available");
        return;
      }
      fontRequests.set(name, (fontRequests.get(name) ?? 0) + 1);
      res.writeHead(200, {
        "content-type": "application/octet-stream",
        "cache-control": "no-store",
      });
      fs.createReadStream(target).pipe(res);
      return;
    }
    const rel = reqUrl.replace(/^\/+/, "");
    const resolved = path.resolve(distRoot, rel);
    if (!resolved.startsWith(distRoot) || !fs.existsSync(resolved)) {
      res.writeHead(404);
      res.end("Not found");
      return;
    }
    res.writeHead(200, { "content-type": mimeTypeFor(resolved) });
    fs.createReadStream(resolved).pipe(res);
  });

  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const addr = server.address();
  const baseUrl = `http://127.0.0.1:${addr.port}`;

  let browser;
  try {
    browser = await chromium.launch({ headless: true });
    const context = await browser.newContext();
    const page = await context.newPage();
    page.on("pageerror", (err) => console.error("[pageerror]", err));
    page.on("console", (msg) => {
      if (msg.type() === "error") console.error("[console.error]", msg.text());
    });

    await page.goto(`${baseUrl}/harness.html`, { waitUntil: "networkidle" });
    await page.waitForFunction(() => window.__kdocWasmReady === true);

    // 1. kdoc-codecs-wasm Web Worker E2E (.dfpkg / DOCX / Round-Trip + OffscreenCanvas + <kdoc-diff> / EPUB / ReqIF / Confluence / Notion / OpenAPI)
    const codecsResult = await page.evaluate(
      async ({ baseUrl, samplePngBase64 }) => {
        const api = window.__kdocWasmApi;
        const codecs = api.createKdocCodecsClient({
          workerUrl: `${baseUrl}/js/codecs.worker.js`,
          wasmUrl: `${baseUrl}/kdoc-codecs-wasm/kdoc_codecs_wasm_bg.wasm`,
        });
        try {
          const doc = {
            schema: "kdoc",
            version: 1,
            type: "document",
            content: [
              {
                type: "section",
                id: "sec-1",
                content: [
                  {
                    type: "heading",
                    id: "h-1",
                    attrs: { level: 2 },
                    content: [{ type: "text", text: "REQ-001 WASM 往返测试" }],
                  },
                  {
                    type: "paragraph",
                    id: "p-1",
                    content: [
                      {
                        type: "text",
                        text: "支持浏览器离线 DOCX 往返与 Diff 预览。",
                      },
                    ],
                  },
                  {
                    type: "image",
                    id: "img-svg",
                    attrs: { assetId: "svg-1", altText: "badge" },
                  },
                ],
              },
            ],
          };

          // .dfpkg pack + inspect
          const dfpkgBytes = await codecs.packDfpkg({
            kind: "document",
            scope: "document",
            contentMode: "working_copy",
            documents: [
              {
                document: {
                  originalId: "doc-e2e",
                  slug: "doc-e2e",
                  kind: "kdoc",
                  defaultLocale: "zh-CN",
                },
                variants: [
                  {
                    locale: "zh-CN",
                    title: "E2E 文档",
                    audience: "Internal",
                    sourceState: "working_copy",
                    body: doc,
                  },
                ],
              },
            ],
            assets: [
              {
                assetId: "a-png",
                filename: "sample.png",
                mediaType: "image/png",
                dataBase64: samplePngBase64,
              },
            ],
          });
          const dfpkgInfo = await codecs.inspectDfpkg(dfpkgBytes);

          // DOCX export + parse
          const docxBytes = await codecs.exportDocx({
            documentId: "doc-e2e",
            locale: "zh-CN",
            title: "E2E DOCX",
            body: doc,
            assets: [],
          });
          const parsedDocx = await codecs.parseDocx(docxBytes);

          // Round-Trip export with SVG rasterized by browser OffscreenCanvas
          const svgText =
            '<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="#2563eb"/><circle cx="16" cy="16" r="8" fill="#ffffff"/></svg>';
          const svgBytes = new TextEncoder().encode(svgText);
          const svgBase64 = api.bytesToBase64(svgBytes);

          const rtOut = await codecs.exportDocxRoundtrip({
            exportId: "exp-e2e-1",
            mode: "collaboration",
            scopeId: "spec-e2e",
            title: "Spec E2E",
            locale: "zh-CN",
            baseRevision: 1,
            createdAt: "2026-01-01T00:00:00Z",
            document: doc,
            sectionMeta: {
              "sec-1": {
                sectionId: "sec-1",
                objectId: "obj-1",
                roleKind: "requirement",
                sourceSpecId: "spec-e2e",
                foreignKey: "REQ-001",
              },
            },
            assets: [
              {
                assetId: "svg-1",
                filename: "badge.svg",
                mediaType: "image/svg+xml",
                dataBase64: svgBase64,
              },
            ],
          });

          const dHashes = Object.values(
            rtOut.snapshot.assetFingerprints ?? {},
          ).map((fp) => fp.dHash);

          const analyzed = await codecs.analyzeDocxRoundtrip(rtOut.docxBytes, {
            snapshot: rtOut.snapshot,
            scopeId: "spec-e2e",
            currentDocument: doc,
            currentRevision: 1,
          });

          // Bind straight to real <kdoc-diff> Web Component and verify Shadow DOM render.
          const diffEl = document.getElementById("rt-diff");
          api.bindRoundtripToKdocDiff(diffEl, analyzed);
          await new Promise((r) => setTimeout(r, 150));
          const shadowTextLen = diffEl.shadowRoot?.textContent?.length ?? 0;

          // EPUB / ReqIF / Confluence / Notion / OpenAPI checks
          const epubBytes = await codecs.exportEpub({
            documentId: "doc-e2e",
            locale: "zh-CN",
            title: "E2E EPUB",
            body: doc,
            assets: [],
          });
          const reqifXml = new TextEncoder().encode(
            `<?xml version="1.0" encoding="UTF-8"?><REQ-IF xmlns="http://www.omg.org/spec/ReqIF/20110401/reqif.xsd"><THE-HEADER><REQ-IF-HEADER IDENTIFIER="h1"><REQ-IF-VERSION>1.0</REQ-IF-VERSION><TITLE>T</TITLE></REQ-IF-HEADER></THE-HEADER><CORE-CONTENT><REQ-IF-CONTENT><DATATYPES><DATATYPE-DEFINITION-STRING IDENTIFIER="dt-s" LONG-NAME="Str" MAX-LENGTH="255"/></DATATYPES><SPEC-TYPES><SPEC-OBJECT-TYPE IDENTIFIER="t-req" LONG-NAME="Requirement"><SPEC-ATTRIBUTES><ATTRIBUTE-DEFINITION-STRING IDENTIFIER="a-name" LONG-NAME="ReqIF.Name"><TYPE><DATATYPE-DEFINITION-STRING-REF>dt-s</DATATYPE-DEFINITION-STRING-REF></TYPE></ATTRIBUTE-DEFINITION-STRING></SPEC-ATTRIBUTES></SPEC-OBJECT-TYPE></SPEC-TYPES><SPEC-OBJECTS><SPEC-OBJECT IDENTIFIER="o1"><TYPE><SPEC-OBJECT-TYPE-REF>t-req</SPEC-OBJECT-TYPE-REF></TYPE><VALUES><ATTRIBUTE-VALUE-STRING THE-VALUE="Req 1"><DEFINITION><ATTRIBUTE-DEFINITION-STRING-REF>a-name</ATTRIBUTE-DEFINITION-STRING-REF></DEFINITION></ATTRIBUTE-VALUE-STRING></VALUES></SPEC-OBJECT></SPEC-OBJECTS><SPECIFICATIONS/></REQ-IF-CONTENT></CORE-CONTENT></REQ-IF>`,
          );
          const reqifOut = await codecs.importReqif(reqifXml);
          const confOut = await codecs.importConfluence(
            new TextEncoder().encode("<h1>C</h1><p>Hi</p>"),
            "c.html",
          );
          const notionOut = await codecs.importNotionMarkdown(
            new TextEncoder().encode("# N\n\nBody"),
            "N abcdef1234567890abcdef1234567890.md",
          );
          const oapiOut = await codecs.importOpenApi(
            new TextEncoder().encode(
              '{"openapi":"3.0.3","info":{"title":"T","version":"1.0.0"},"paths":{"/h":{"get":{"operationId":"h","responses":{"200":{"description":"ok"}}}}}}',
            ),
            "api-e2e",
          );

          return {
            dfpkgBytesLen: dfpkgBytes.byteLength,
            dfpkgDocCount: dfpkgInfo.documentCount,
            dfpkgBlobCount: dfpkgInfo.blobCount,
            docxBytesLen: docxBytes.byteLength,
            docxHasContent: Array.isArray(parsedDocx.body?.content),
            dHashes,
            hasKdocDiffBlocks:
              Array.isArray(analyzed.kdocDiff?.base?.blocks) &&
              Array.isArray(analyzed.kdocDiff?.right?.blocks),
            shadowTextLen,
            epubBytesLen: epubBytes.byteLength,
            reqifObjectCount: reqifOut.objects?.length ?? 0,
            confHasBody: Array.isArray(confOut.body?.content),
            notionPageId: notionOut.notionPageId,
            oapiOpCount: oapiOut.operationCount,
          };
        } finally {
          codecs.terminate();
        }
      },
      { baseUrl, samplePngBase64 },
    );

    console.log("[kdoc-codecs-wasm E2E]", JSON.stringify(codecsResult));
    if (codecsResult.dfpkgDocCount !== 1 || codecsResult.dfpkgBlobCount !== 1) {
      throw new Error("dfpkg roundtrip assertion failed");
    }
    if (!codecsResult.docxHasContent || codecsResult.docxBytesLen < 100) {
      throw new Error("DOCX roundtrip assertion failed");
    }
    if (!codecsResult.dHashes.some((h) => String(h).startsWith("v2:canvas:"))) {
      throw new Error(
        `Expected v2:canvas: SVG dHash, got ${JSON.stringify(codecsResult.dHashes)}`,
      );
    }
    if (!codecsResult.hasKdocDiffBlocks || codecsResult.shadowTextLen === 0) {
      throw new Error("<kdoc-diff> Web Component binding assertion failed");
    }
    if (
      codecsResult.epubBytesLen < 100 ||
      codecsResult.reqifObjectCount !== 1 ||
      !codecsResult.confHasBody ||
      codecsResult.notionPageId !== "abcdef1234567890abcdef1234567890" ||
      codecsResult.oapiOpCount !== 1
    ) {
      throw new Error("Secondary codecs E2E assertions failed");
    }

    // 2. kdoc-typst-wasm Web Worker E2E (CacheStorage & OPFS on-demand fonts + Chinese + Math + PNG PDF)
    const fontSpecs = [];
    if (latinFontPath) {
      fontSpecs.push({
        id: "latin-libertinus",
        group: "latin",
        family: "Libertinus Serif",
        url: `${baseUrl}/fonts/latin.otf`,
      });
    }
    if (mathFontPath) {
      fontSpecs.push({
        id: "math-newcm",
        group: "math",
        family: "New Computer Modern Math",
        url: `${baseUrl}/fonts/math.otf`,
      });
    }
    if (cjkFontPath) {
      fontSpecs.push({
        id: "cjk-system",
        group: "cjk",
        family: cjkFontFamilyForPath(cjkFontPath),
        url: `${baseUrl}/fonts/cjk.ttc`,
      });
    }

    for (const storageMode of ["cache-storage", "opfs"]) {
      fontRequests.clear();
      const typstRes = await page.evaluate(
        async ({ baseUrl, fontSpecs, samplePngBase64, storageMode }) => {
          const api = window.__kdocWasmApi;
          const doc = {
            documentId: "doc-wasm-pdf",
            locale: "zh-CN",
            title: "WASM PDF 原型",
            body: {
              schema: "kdoc",
              version: 1,
              type: "document",
              content: [
                {
                  type: "heading",
                  id: "h1",
                  attrs: { level: 1 },
                  content: [
                    { type: "text", text: "浏览器端 Typst + MiTeX 原型" },
                  ],
                },
                {
                  type: "paragraph",
                  id: "p1",
                  content: [
                    { type: "text", text: "中文正文与行内公式 " },
                    { type: "inlineMath", attrs: { latex: "E = mc^2" } },
                    { type: "text", text: "。" },
                  ],
                },
                {
                  type: "mathBlock",
                  id: "m1",
                  attrs: {
                    latex:
                      "\\sum_{i=1}^{n} i = \\frac{n(n+1)}{2}, \\quad \\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}",
                  },
                },
                {
                  type: "image",
                  id: "img1",
                  attrs: { assetId: "a1", altText: "Sample" },
                },
              ],
            },
            assets: [
              {
                assetId: "a1",
                filename: "sample.png",
                mediaType: "image/png",
                dataBase64: samplePngBase64,
              },
            ],
          };

          const client1 = api.createKdocTypstClient({
            workerUrl: `${baseUrl}/js/typst.worker.js`,
            wasmUrl: `${baseUrl}/kdoc-typst-wasm/kdoc_typst_wasm_bg.wasm`,
            fontSpecs,
            fontStorage: storageMode,
          });
          await client1.clearFontCache();
          const first = await client1.compileKdocToPdf(doc, {
            coverDate: "2026-01-01",
            strictMode: true,
          });
          const header1 = new TextDecoder().decode(first.pdf.subarray(0, 5));
          client1.terminate();

          // Second client simulates a reload: must hit CacheStorage/OPFS with zero network font fetches.
          const client2 = api.createKdocTypstClient({
            workerUrl: `${baseUrl}/js/typst.worker.js`,
            wasmUrl: `${baseUrl}/kdoc-typst-wasm/kdoc_typst_wasm_bg.wasm`,
            fontSpecs,
            fontStorage: storageMode,
          });
          const second = await client2.compileKdocToPdf(doc, {
            coverDate: "2026-01-01",
            strictMode: true,
          });
          const header2 = new TextDecoder().decode(second.pdf.subarray(0, 5));
          client2.terminate();

          return {
            storageMode,
            header1,
            header2,
            pdfBytes: first.pdf.byteLength,
            pageCount: first.meta.pageCount,
            usesNativeMitex: first.meta.usesNativeMitex,
            firstCompileMs: Number(first.compileMs.toFixed(2)),
            secondCompileMs: Number(second.compileMs.toFixed(2)),
            firstLoadedFonts: first.loadedFonts,
            secondLoadedFonts: second.loadedFonts,
          };
        },
        { baseUrl, fontSpecs, samplePngBase64, storageMode },
      );

      const reqCounts = Object.fromEntries(fontRequests.entries());
      console.log(
        `[kdoc-typst-wasm E2E (${storageMode})]`,
        JSON.stringify({ ...typstRes, httpFontRequests: reqCounts }),
      );
      if (typstRes.header1 !== "%PDF-" || typstRes.header2 !== "%PDF-") {
        throw new Error(`Invalid PDF output in ${storageMode}`);
      }
      if (typstRes.pageCount < 1 || !typstRes.usesNativeMitex) {
        throw new Error(`Unexpected PDF meta in ${storageMode}`);
      }
      for (const [name, count] of Object.entries(reqCounts)) {
        if (count !== 1) {
          throw new Error(
            `Expected exactly 1 HTTP fetch for font ${name} under ${storageMode}, got ${count}`,
          );
        }
      }
      if (
        typstRes.secondLoadedFonts.some(
          (f) => !f.cacheHit || f.storage !== storageMode,
        )
      ) {
        throw new Error(
          `Expected cacheHit=true and storage=${storageMode} on second load, got ${JSON.stringify(typstRes.secondLoadedFonts)}`,
        );
      }
    }

    console.log("ALL WASM Browser/Worker E2E assertions PASSED.");
  } finally {
    if (browser) await browser.close();
    server.close();
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
