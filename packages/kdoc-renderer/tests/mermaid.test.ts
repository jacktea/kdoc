import { test, before, after, afterEach } from "node:test";
import assert from "node:assert/strict";
import { Window } from "happy-dom";
import {
  attachKdocMermaid,
  getRegisteredMermaidLoader,
  hashMermaidCodeSha256,
  registerMermaidLoader,
  renderMermaidInBrowser,
  renderMermaidToHtml,
  type MermaidApiLike,
  type MermaidLoader,
} from "../src/index.ts";

let win: Window;
let origDocumentDesc: PropertyDescriptor | undefined;
let origDOMParserDesc: PropertyDescriptor | undefined;

before(() => {
  win = new Window({ url: "http://reader.example.test/" });
  origDocumentDesc = Object.getOwnPropertyDescriptor(globalThis, "document");
  origDOMParserDesc = Object.getOwnPropertyDescriptor(globalThis, "DOMParser");
  Object.defineProperty(globalThis, "document", {
    configurable: true,
    value: win.document,
  });
  Object.defineProperty(globalThis, "DOMParser", {
    configurable: true,
    value: win.DOMParser,
  });
});

afterEach(() => {
  registerMermaidLoader(null);
});

after(() => {
  if (origDocumentDesc) {
    Object.defineProperty(globalThis, "document", origDocumentDesc);
  } else {
    Reflect.deleteProperty(globalThis, "document");
  }
  if (origDOMParserDesc) {
    Object.defineProperty(globalThis, "DOMParser", origDOMParserDesc);
  } else {
    Reflect.deleteProperty(globalThis, "DOMParser");
  }
  void win.happyDOM.close();
});

const PIE_CODE = 'pie title Pets\n  "Dogs" : 40\n  "Cats" : 60';

function createStubMermaid(label: string) {
  const initCalls: Array<Record<string, unknown>> = [];
  const renderCalls: Array<{ id: string; code: string }> = [];
  const api: MermaidApiLike = {
    initialize(config) {
      initCalls.push(config);
    },
    async render(id, code) {
      renderCalls.push({ id, code });
      return {
        svg: `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><title>${label}</title></svg>`,
      };
    },
  };
  return { api, initCalls, renderCalls };
}

test("registerMermaidLoader injects extended diagram renderer and resets init when replaced", async () => {
  assert.equal(getRegisteredMermaidLoader(), null);

  const first = createStubMermaid("first");
  const firstLoader: MermaidLoader = async () => ({ default: first.api });
  registerMermaidLoader(firstLoader);
  assert.equal(getRegisteredMermaidLoader(), firstLoader);

  const res1 = await renderMermaidInBrowser(PIE_CODE, { dark: false });
  assert.equal(res1.ok, true);
  assert.match(res1.svg, /<title>first<\/title>/);
  assert.equal(first.initCalls.length, 1);
  assert.equal(first.initCalls[0]?.theme, "default");

  // Same loader + same theme reuses initialized instance.
  const res1Again = await renderMermaidInBrowser(PIE_CODE, { dark: false });
  assert.equal(res1Again.ok, true);
  assert.equal(first.initCalls.length, 1);

  // Replacing loader resets initialization state even when theme matches.
  const second = createStubMermaid("second");
  const secondLoader: MermaidLoader = async () => second.api;
  registerMermaidLoader(secondLoader);

  const res2 = await renderMermaidInBrowser(PIE_CODE, { dark: false });
  assert.equal(res2.ok, true);
  assert.match(res2.svg, /<title>second<\/title>/);
  assert.equal(second.initCalls.length, 1);
  assert.equal(second.initCalls[0]?.theme, "default");

  // Per-call override takes precedence over the registered loader.
  const override = createStubMermaid("override");
  const res3 = await renderMermaidInBrowser(PIE_CODE, {
    dark: true,
    mermaidLoader: async () => override.api,
  });
  assert.equal(res3.ok, true);
  assert.match(res3.svg, /<title>override<\/title>/);
  assert.equal(override.initCalls.length, 1);
  assert.equal(override.initCalls[0]?.theme, "dark");
});

test("core diagram types render synchronously without any mermaid loader", () => {
  const samples = [
    "flowchart LR\n  A --> B",
    "sequenceDiagram\n  Alice->>Bob: Hi",
    "stateDiagram-v2\n  [*] --> Idle",
    "classDiagram\n  class Doc",
    "erDiagram\n  USER ||--o{ DOC : writes",
    "xychart-beta\n  x-axis [a, b]\n  bar [1, 2]",
  ];
  for (const sample of samples) {
    const res = renderMermaidToHtml(sample);
    assert.equal(res.ok, true, `expected core diagram ok for:\n${sample}`);
    assert.match(res.svg, /<svg\b[^>]*>/);
  }
});

test("missing optional mermaid degrades gracefully without unhandled rejection", async () => {
  const res = await renderMermaidInBrowser(PIE_CODE);
  assert.equal(res.ok, false);
  assert.equal(res.svg, "");
  assert.equal(res.pendingBrowser, false);
  assert.match(res.error ?? "", /mermaid/i);
  assert.match(res.error ?? "", /registerMermaidLoader/);
});

test("attachKdocMermaid hydrates pending blocks using injected mermaidLoader", async () => {
  win.document.body.innerHTML = `<div class="kdoc-mermaid-block" data-mermaid-pending="true" data-mermaid-code='${PIE_CODE}'><div class="kdoc-mermaid-render"></div><div class="kdoc-mermaid-error-msg" hidden></div></div>`;
  const stub = createStubMermaid("hydrated");
  attachKdocMermaid(win.document.body as unknown as ParentNode, {
    mermaidLoader: async () => stub.api,
  });

  await new Promise((resolve) => setTimeout(resolve, 20));
  const block = win.document.querySelector(".kdoc-mermaid-block")!;
  assert.equal(block.hasAttribute("data-mermaid-pending"), false);
  assert.equal(block.hasAttribute("data-mermaid-error"), false);
  assert.match(block.innerHTML, /<title>hydrated<\/title>/);
  assert.equal(stub.initCalls.length, 1);
});

test("hashMermaidCodeSha256 fallback matches Web Crypto digest when crypto.subtle is unavailable", async () => {
  const sample = "flowchart LR\r\n  A --> B  ";
  const expected = await hashMermaidCodeSha256(sample);
  const origCryptoDesc = Object.getOwnPropertyDescriptor(globalThis, "crypto");
  Object.defineProperty(globalThis, "crypto", {
    configurable: true,
    value: undefined,
  });
  try {
    const fallback = await hashMermaidCodeSha256(sample);
    assert.equal(fallback, expected);
    assert.match(fallback, /^[0-9a-f]{64}$/);
  } finally {
    if (origCryptoDesc) {
      Object.defineProperty(globalThis, "crypto", origCryptoDesc);
    } else {
      Reflect.deleteProperty(globalThis, "crypto");
    }
  }
});
