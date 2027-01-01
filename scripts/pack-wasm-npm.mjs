#!/usr/bin/env node
// Packs the 2 standalone @jacktea/kdoc-*-wasm packages into npm tarballs.
// Copies only explicitly listed dist files so wasm-pack's generated .gitignore
// never strips the .wasm binary from the published tarball.
//
// Usage:
//   node scripts/pack-wasm-npm.mjs
//   node scripts/pack-wasm-npm.mjs --out-dir dist/wasm-npm --version 0.1.2 --skip-build
//   node scripts/pack-wasm-npm.mjs --bootstrap-placeholder --version 0.0.0-bootstrap.0
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { readJson, runCommand, sha256File } from "./sdk-pack/common.mjs";

const repoRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);

/**
 * @typedef {{
 *   key: "codecs" | "typst";
 *   crateDir: string;
 *   wasmDir: string;
 *   wasmBase: string;
 *   indexBase: string;
 *   workerBase: string;
 *   distFiles: string[];
 * }} WasmPackageDef
 */

/** @type {WasmPackageDef[]} */
const WASM_PACKAGES = [
  {
    key: "codecs",
    crateDir: "crates/kdoc-wasm/codecs",
    wasmDir: "kdoc-codecs-wasm",
    wasmBase: "kdoc_codecs_wasm",
    indexBase: "codecsIndex",
    workerBase: "codecs.worker",
    distFiles: [
      "js/codecsIndex.js",
      "js/codecsIndex.d.ts",
      "js/codecsClient.d.ts",
      "js/rasterizer.d.ts",
      "js/types.d.ts",
      "js/codecs.worker.js",
      "kdoc-codecs-wasm/kdoc_codecs_wasm.js",
      "kdoc-codecs-wasm/kdoc_codecs_wasm.d.ts",
      "kdoc-codecs-wasm/kdoc_codecs_wasm_bg.wasm",
      "kdoc-codecs-wasm/kdoc_codecs_wasm_bg.wasm.d.ts",
    ],
  },
  {
    key: "typst",
    crateDir: "crates/kdoc-wasm/typst",
    wasmDir: "kdoc-typst-wasm",
    wasmBase: "kdoc_typst_wasm",
    indexBase: "typstIndex",
    workerBase: "typst.worker",
    distFiles: [
      "js/typstIndex.js",
      "js/typstIndex.d.ts",
      "js/typstClient.d.ts",
      "js/fontLoader.d.ts",
      "js/types.d.ts",
      "js/typst.worker.js",
      "kdoc-typst-wasm/kdoc_typst_wasm.js",
      "kdoc-typst-wasm/kdoc_typst_wasm.d.ts",
      "kdoc-typst-wasm/kdoc_typst_wasm_bg.wasm",
      "kdoc-typst-wasm/kdoc_typst_wasm_bg.wasm.d.ts",
    ],
  },
];

/** @returns {string} */
function readGitCommit() {
  const res = spawnSync("git", ["rev-parse", "HEAD"], {
    cwd: repoRoot,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "ignore"],
  });
  return res.status === 0 ? res.stdout.trim() : "uncommitted";
}

/**
 * @param {string[]} argv
 */
function parseArgs(argv) {
  const rootPkg = readJson(path.join(repoRoot, "package.json"));
  let outDir = path.join(repoRoot, "dist/wasm-npm");
  let version = "";
  let skipBuild = false;
  let bootstrapPlaceholder = false;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--") continue;
    if (arg === "--out-dir" && argv[i + 1]) {
      outDir = path.resolve(argv[i + 1]);
      i += 1;
    } else if (arg === "--version" && argv[i + 1]) {
      version = argv[i + 1];
      i += 1;
    } else if (arg === "--skip-build") {
      skipBuild = true;
    } else if (arg === "--bootstrap-placeholder") {
      bootstrapPlaceholder = true;
    } else if (arg === "--help" || arg === "-h") {
      console.log(
        "Usage: node scripts/pack-wasm-npm.mjs [--out-dir <dir>] [--version <semver>] [--skip-build] [--bootstrap-placeholder]",
      );
      process.exit(0);
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }

  if (!version) {
    version = bootstrapPlaceholder
      ? "0.0.0-bootstrap.0"
      : String(rootPkg.version ?? "0.1.2");
  }
  if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(version)) {
    throw new Error(`Invalid semver version: ${version}`);
  }
  return { outDir, version, skipBuild, bootstrapPlaceholder };
}

/**
 * @param {string} filePath
 * @param {string | Uint8Array} content
 */
function writeStaged(filePath, content) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, content);
}

/**
 * Generates minimal stub files matching every declared export for initial
 * local npm package registration before configuring Trusted Publishers.
 *
 * @param {string} stageDir
 * @param {WasmPackageDef} def
 * @param {string} pkgName
 */
function writePlaceholderDist(stageDir, def, pkgName) {
  const msg = `${pkgName} bootstrap placeholder package; install a release version built by CI.`;
  const jsDir = path.join(stageDir, "dist/js");
  const wasmDir = path.join(stageDir, "dist", def.wasmDir);

  writeStaged(
    path.join(jsDir, `${def.indexBase}.js`),
    `throw new Error(${JSON.stringify(msg)});\n`,
  );
  writeStaged(path.join(jsDir, `${def.indexBase}.d.ts`), `export {};\n`);
  writeStaged(
    path.join(jsDir, `${def.workerBase}.js`),
    `self.onmessage = () => { throw new Error(${JSON.stringify(msg)}); };\n`,
  );
  writeStaged(
    path.join(wasmDir, `${def.wasmBase}.js`),
    `export default async function init() { throw new Error(${JSON.stringify(msg)}); }\n`,
  );
  writeStaged(
    path.join(wasmDir, `${def.wasmBase}.d.ts`),
    `export default function init(): Promise<never>;\n`,
  );
  writeStaged(
    path.join(wasmDir, `${def.wasmBase}_bg.wasm`),
    new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]),
  );
}

function main() {
  const { outDir, version, skipBuild, bootstrapPlaceholder } = parseArgs(
    process.argv.slice(2),
  );

  if (!skipBuild && !bootstrapPlaceholder) {
    console.log("[pack-wasm-npm] running scripts/build-kdoc-wasm.mjs...");
    runCommand(
      process.execPath,
      [path.join(repoRoot, "scripts/build-kdoc-wasm.mjs")],
      repoRoot,
      { stdio: "inherit" },
    );
  }

  fs.mkdirSync(outDir, { recursive: true });
  for (const name of fs.readdirSync(outDir)) {
    if (name.endsWith(".tgz") && name.startsWith("jacktea-kdoc-")) {
      fs.unlinkSync(path.join(outDir, name));
    }
  }

  const stagingRoot = path.join(outDir, ".staging");
  fs.rmSync(stagingRoot, { recursive: true, force: true });
  fs.mkdirSync(stagingRoot, { recursive: true });

  const distRoot = path.join(repoRoot, "crates/kdoc-wasm/dist");
  const licenseSrc = path.join(repoRoot, "LICENSE");
  const packages = [];

  try {
    for (const def of WASM_PACKAGES) {
      const pkgDir = path.join(repoRoot, def.crateDir);
      const srcPkg = readJson(path.join(pkgDir, "package.json"));
      const pkgName = String(srcPkg.name);
      const stageDir = path.join(stagingRoot, def.key);
      fs.mkdirSync(stageDir, { recursive: true });

      const nextPkg = { ...srcPkg, version };
      writeStaged(
        path.join(stageDir, "package.json"),
        JSON.stringify(nextPkg, null, 2) + "\n",
      );
      fs.copyFileSync(
        path.join(pkgDir, "README.md"),
        path.join(stageDir, "README.md"),
      );
      fs.copyFileSync(licenseSrc, path.join(stageDir, "LICENSE"));

      if (bootstrapPlaceholder) {
        writePlaceholderDist(stageDir, def, pkgName);
      } else {
        for (const rel of def.distFiles) {
          const srcPath = path.join(distRoot, rel);
          if (!fs.existsSync(srcPath)) {
            throw new Error(
              `Missing built WASM artifact "${path.relative(repoRoot, srcPath)}". Run pnpm run build:wasm first.`,
            );
          }
          const destPath = path.join(stageDir, "dist", rel);
          fs.mkdirSync(path.dirname(destPath), { recursive: true });
          fs.copyFileSync(srcPath, destPath);
        }
      }

      const tarballName = runCommand(
        "npm",
        ["pack", "--pack-destination", outDir],
        stageDir,
      )
        .split(/\r?\n/)
        .at(-1);
      if (!tarballName) {
        throw new Error(`npm pack returned no filename for ${pkgName}`);
      }
      const tarballPath = path.join(outDir, tarballName);
      const bytes = fs.statSync(tarballPath).size;
      if (!bootstrapPlaceholder && bytes < 100 * 1024) {
        throw new Error(
          `Tarball ${tarballName} is unexpectedly small (${bytes} bytes); check that .wasm binary was included.`,
        );
      }
      packages.push({
        name: pkgName,
        version,
        tarball: tarballName,
        bytes,
        sha256: sha256File(tarballPath),
      });
      console.log(`packed ${tarballName} (${bytes} bytes)`);
    }
  } finally {
    fs.rmSync(stagingRoot, { recursive: true, force: true });
  }

  const sizeReportSrc = path.join(distRoot, "size-report.json");
  if (!bootstrapPlaceholder && fs.existsSync(sizeReportSrc)) {
    fs.copyFileSync(sizeReportSrc, path.join(outDir, "wasm-size-report.json"));
  }

  const manifest = {
    version,
    gitCommit: readGitCommit(),
    placeholder: bootstrapPlaceholder,
    packages,
  };
  fs.writeFileSync(
    path.join(outDir, "wasm-manifest.json"),
    JSON.stringify(manifest, null, 2) + "\n",
  );
  console.log(
    `wrote ${path.relative(repoRoot, path.join(outDir, "wasm-manifest.json"))}`,
  );
}

main();
