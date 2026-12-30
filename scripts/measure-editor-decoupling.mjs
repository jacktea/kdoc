#!/usr/bin/env node
// Reproducible bundle-size comparison for @jacktea/kdoc-editor decoupling (ADR-0002 / #18).
// Uses workspace Vite (Rolldown/esbuild bundler) in a temporary directory to compare
// raw + gzip (level 9) bytes across three integration modes:
//   1. React-externalized `@jacktea/kdoc-editor/vanilla` + `<kdoc-editor>` (host supplies React)
//   2. Self-contained `<kdoc-editor>` bundling React 19 + ReactDOM
//   3. Zero-React `@jacktea/kdoc-editor/core` (`mountKdocEditorCore`)
//
// Usage:
//   node scripts/measure-editor-decoupling.mjs
//   node scripts/measure-editor-decoupling.mjs --json
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";
import { build } from "vite";

const repoRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
const editorDist = path.join(repoRoot, "packages/kdoc-editor/dist");
const jsonMode = process.argv.includes("--json");

if (!fs.existsSync(path.join(editorDist, "core/index.js"))) {
  console.error(
    "Missing packages/kdoc-editor/dist/core/index.js. Run pnpm run build:packages first.",
  );
  process.exit(1);
}

/**
 * @param {string} outDir
 * @returns {{ rawBytes: number; gzipBytes: number; files: string[] }}
 */
function measureJsDir(outDir) {
  let rawBytes = 0;
  let gzipBytes = 0;
  /** @type {string[]} */
  const files = [];
  /** @param {string} dir */
  const walk = (dir) => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) walk(full);
      else if (entry.isFile() && /\.(?:js|mjs)$/.test(entry.name)) {
        const buf = fs.readFileSync(full);
        rawBytes += buf.length;
        gzipBytes += zlib.gzipSync(buf, { level: 9 }).length;
        files.push(path.relative(outDir, full));
      }
    }
  };
  walk(outDir);
  return { rawBytes, gzipBytes, files };
}

/**
 * @param {number} bytes
 */
function kb(bytes) {
  return `${(bytes / 1024).toFixed(2)} KB`;
}

const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), "kdoc-decoupling-"));

/**
 * @param {string} id
 * @param {string} label
 * @param {string} entrySource
 * @param {string[]} external
 */
async function measureScenario(id, label, entrySource, external) {
  const scenarioDir = path.join(tmpRoot, id);
  const outDir = path.join(scenarioDir, "dist");
  const entryPath = path.join(scenarioDir, "entry.mjs");
  fs.mkdirSync(scenarioDir, { recursive: true });
  fs.writeFileSync(entryPath, entrySource);

  await build({
    root: repoRoot,
    logLevel: "silent",
    define: {
      "process.env.NODE_ENV": JSON.stringify("production"),
    },
    build: {
      outDir,
      emptyOutDir: true,
      minify: true,
      lib: {
        entry: entryPath,
        formats: ["es"],
        fileName: () => "bundle.js",
      },
      rollupOptions: {
        external,
      },
    },
  });

  const stats = measureJsDir(outDir);
  return { id, label, external, ...stats };
}

const reactExternals = [
  "react",
  "react-dom",
  "react-dom/client",
  "react/jsx-runtime",
];

try {
  const vanillaEntry = `
    export { mountKdocEditor } from ${JSON.stringify(path.join(editorDist, "vanilla/index.js"))};
    export { defineKdocEditorElement, KdocEditorElement } from ${JSON.stringify(path.join(editorDist, "web-component/index.js"))};
  `;
  const wcSelfContainedEntry = `
    export { defineKdocEditorElement, KdocEditorElement } from ${JSON.stringify(path.join(editorDist, "web-component/index.js"))};
  `;
  const coreEntry = `
    export { mountKdocEditorCore } from ${JSON.stringify(path.join(editorDist, "core/index.js"))};
  `;

  const results = [
    await measureScenario(
      "vanilla-wc-react-ext",
      "`@jacktea/kdoc-editor/vanilla` + `<kdoc-editor>` (React externalized)",
      vanillaEntry,
      reactExternals,
    ),
    await measureScenario(
      "wc-self-contained-react19",
      "`<kdoc-editor>` self-contained (bundles React 19 + ReactDOM)",
      wcSelfContainedEntry,
      [],
    ),
    await measureScenario(
      "core-headless-zero-react",
      "`@jacktea/kdoc-editor/core` (`mountKdocEditorCore`, zero React)",
      coreEntry,
      [],
    ),
  ];

  const base = results[0];
  if (jsonMode) {
    console.log(JSON.stringify({ results }, null, 2));
  } else {
    console.log("### `@jacktea/kdoc-editor` Framework Decoupling Comparison\n");
    console.log(
      "| Integration Mode | Raw JS | Gzip (lvl 9) | Delta vs React-ext (gzip) |",
    );
    console.log("| --- | --- | --- | --- |");
    for (const r of results) {
      const deltaBytes = r.gzipBytes - base.gzipBytes;
      const pct =
        base.gzipBytes > 0
          ? `${deltaBytes >= 0 ? "+" : ""}${((deltaBytes / base.gzipBytes) * 100).toFixed(1)}%`
          : "0.0%";
      const deltaStr =
        r.id === base.id
          ? "baseline"
          : `${deltaBytes >= 0 ? "+" : ""}${kb(deltaBytes)} (${pct})`;
      console.log(
        `| ${r.label} | ${kb(r.rawBytes)} (${r.rawBytes} B) | ${kb(r.gzipBytes)} (${r.gzipBytes} B) | ${deltaStr} |`,
      );
    }
    console.log(
      "\nNote: React-externalized mode requires the host application to load React + ReactDOM separately.",
    );
  }
} finally {
  fs.rmSync(tmpRoot, { recursive: true, force: true });
}
