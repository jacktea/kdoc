#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import zlib from "node:zlib";

const repoRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
const distRoot = path.join(repoRoot, "crates/kdoc-wasm/dist");
const jsOutDir = path.join(distRoot, "js");

/** @param {string} cmd */
function hasCommand(cmd) {
  try {
    execFileSync("which", [cmd], { stdio: "ignore" });
    return true;
  } catch {
    return false;
  }
}

/** @param {string} filePath */
function measureFile(filePath) {
  const buf = fs.readFileSync(filePath);
  const gz = zlib.gzipSync(buf, { level: 9 });
  const br = zlib.brotliCompressSync(buf, {
    params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 11 },
  });
  return {
    file: path.relative(distRoot, filePath),
    rawBytes: buf.byteLength,
    gzipBytes: gz.byteLength,
    brotliBytes: br.byteLength,
  };
}

/** @param {number} bytes */
function formatMb(bytes) {
  return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
}

/**
 * @param {string} crateDir
 * @param {string} outDir
 */
function runWasmPack(crateDir, outDir) {
  const args = [
    "build",
    crateDir,
    "--target",
    "web",
    "--profile",
    "wasm-release",
    "--out-dir",
    outDir,
  ];
  if (!hasCommand("wasm-opt")) {
    args.push("--no-opt");
  }
  console.log(`> wasm-pack ${args.join(" ")}`);
  execFileSync("wasm-pack", args, { cwd: repoRoot, stdio: "inherit" });
}

async function loadRolldown() {
  const pnpmDir = path.join(repoRoot, "node_modules/.pnpm");
  if (fs.existsSync(pnpmDir)) {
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
  }
  throw new Error("Could not locate rolldown in node_modules/.pnpm");
}

async function main() {
  fs.mkdirSync(jsOutDir, { recursive: true });

  // Audit dependency hygiene before building.
  const codecsTree = execFileSync("cargo", ["tree", "-p", "kdoc-codecs-wasm"], {
    cwd: repoRoot,
    encoding: "utf8",
  });
  const forbiddenHits = codecsTree
    .split("\n")
    .filter((line) => /\b(resvg|usvg|image|typst)\s+v/.test(line));
  if (forbiddenHits.length > 0) {
    throw new Error(
      `Forbidden heavy dependency in kdoc-codecs-wasm:\n${forbiddenHits.join("\n")}`,
    );
  }
  console.log(
    "Dependency audit passed: zero resvg/usvg/image/typst in kdoc-codecs-wasm.",
  );

  runWasmPack(
    "crates/kdoc-wasm/codecs",
    path.join(distRoot, "kdoc-codecs-wasm"),
  );
  runWasmPack("crates/kdoc-wasm/typst", path.join(distRoot, "kdoc-typst-wasm"));

  // Bundle TypeScript Worker wrappers while keeping ../kdoc-*-wasm/*.js external
  // so Vite/browser loads the exact split WASM modules lazily.
  const { rolldown } = await loadRolldown();
  const entries = [
    "codecsIndex.ts",
    "codecsClient.ts",
    "codecs.worker.ts",
    "typstIndex.ts",
    "typstClient.ts",
    "typst.worker.ts",
    "fontLoader.ts",
    "rasterizer.ts",
  ];
  for (const entry of entries) {
    const src = path.join(repoRoot, "crates/kdoc-wasm/ts", entry);
    const out = path.join(jsOutDir, entry.replace(/\.ts$/, ".js"));
    const bundle = await rolldown({
      input: src,
      external: /** @param {string} id */ (id) =>
        id.startsWith("../kdoc-codecs-wasm/") ||
        id.startsWith("../kdoc-typst-wasm/"),
    });
    await bundle.write({
      file: out,
      format: "esm",
    });
    await bundle.close();
  }

  const tscEntry = path.join(repoRoot, "node_modules/typescript/bin/tsc");
  execFileSync(
    process.execPath,
    [tscEntry, "-p", path.join(repoRoot, "crates/kdoc-wasm/ts/tsconfig.json")],
    { cwd: repoRoot, stdio: "inherit" },
  );

  const codecsWasm = measureFile(
    path.join(distRoot, "kdoc-codecs-wasm/kdoc_codecs_wasm_bg.wasm"),
  );
  const codecsJs = measureFile(
    path.join(distRoot, "kdoc-codecs-wasm/kdoc_codecs_wasm.js"),
  );
  const typstWasm = measureFile(
    path.join(distRoot, "kdoc-typst-wasm/kdoc_typst_wasm_bg.wasm"),
  );
  const typstJs = measureFile(
    path.join(distRoot, "kdoc-typst-wasm/kdoc_typst_wasm.js"),
  );

  const report = {
    generatedAt: new Date().toISOString(),
    wasmOptAvailable: hasCommand("wasm-opt"),
    codecsDependencyAudit: "clean (zero resvg/usvg/image/typst)",
    bundles: {
      "kdoc-codecs-wasm": { wasm: codecsWasm, glueJs: codecsJs },
      "kdoc-typst-wasm": { wasm: typstWasm, glueJs: typstJs },
    },
  };
  const reportPath = path.join(distRoot, "size-report.json");
  fs.writeFileSync(reportPath, `${JSON.stringify(report, null, 2)}\n`);

  console.log("\n=== WASM Bundle Size Report ===");
  console.log(
    `kdoc-codecs-wasm: raw=${formatMb(codecsWasm.rawBytes)}  gzip=${formatMb(codecsWasm.gzipBytes)}  brotli=${formatMb(codecsWasm.brotliBytes)}`,
  );
  console.log(
    `kdoc-typst-wasm:  raw=${formatMb(typstWasm.rawBytes)}  gzip=${formatMb(typstWasm.gzipBytes)}  brotli=${formatMb(typstWasm.brotliBytes)}`,
  );
  console.log(`Saved report to ${path.relative(repoRoot, reportPath)}`);
}

main();
