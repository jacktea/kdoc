#!/usr/bin/env node
// Publishes the 2 standalone @jacktea/kdoc-*-wasm tarballs produced by
// scripts/pack-wasm-npm.mjs to https://registry.npmjs.org with idempotent
// skip-if-already-published protection.
//
// Usage:
//   pnpm publish:wasm -- --version 0.1.2
//   pnpm publish:wasm:dry-run
//   node scripts/publish-wasm-npm.mjs --bootstrap-placeholder
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { readJson } from "./sdk-pack/common.mjs";

const REGISTRY = process.env.NPM_REGISTRY || "https://registry.npmjs.org";
const EXPECTED_PACKAGES = [
  "@jacktea/kdoc-codecs-wasm",
  "@jacktea/kdoc-typst-wasm",
];
const repoRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);

/**
 * @param {string[]} argv
 */
function parseArgs(argv) {
  const rootPkg = readJson(path.join(repoRoot, "package.json"));
  let outDir = path.join(repoRoot, "dist/wasm-npm");
  let version = "";
  /** @type {string | null} */
  let tag = null;
  let skipBuild = false;
  let provenance = false;
  let dryRun = false;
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
    } else if (arg === "--tag" && argv[i + 1]) {
      tag = argv[i + 1];
      i += 1;
    } else if (arg === "--skip-build") {
      skipBuild = true;
    } else if (arg === "--provenance") {
      provenance = true;
    } else if (arg === "--dry-run") {
      dryRun = true;
    } else if (arg === "--bootstrap-placeholder") {
      bootstrapPlaceholder = true;
    } else if (arg === "--help" || arg === "-h") {
      console.log(
        "Usage: node scripts/publish-wasm-npm.mjs [--version <semver>] [--out-dir <dir>] [--tag <dist-tag>] [--skip-build] [--provenance] [--dry-run] [--bootstrap-placeholder]",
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
  const distTag =
    tag ?? (bootstrapPlaceholder ? "bootstrap" : deriveDistTag(version));
  if (!/^[A-Za-z0-9._-]+$/.test(distTag)) {
    throw new Error(`Invalid dist-tag: ${distTag}`);
  }
  return {
    outDir,
    version,
    distTag,
    skipBuild,
    provenance,
    dryRun,
    bootstrapPlaceholder,
  };
}

/** @param {string} version */
function deriveDistTag(version) {
  const dashIndex = version.indexOf("-");
  if (dashIndex === -1) return "latest";
  const prerelease = version.slice(dashIndex + 1);
  const firstAlpha = prerelease
    .split(".")
    .find((part) => /^[A-Za-z]+$/.test(part));
  return firstAlpha ? firstAlpha.toLowerCase() : "next";
}

/**
 * @param {string} name
 * @param {string} version
 */
function isAlreadyPublished(name, version) {
  const res = spawnSync(
    "npm",
    ["view", `${name}@${version}`, "version", `--registry=${REGISTRY}`],
    {
      cwd: repoRoot,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    },
  );
  return res.status === 0 && res.stdout.trim() === version;
}

function main() {
  const {
    outDir,
    version,
    distTag,
    skipBuild,
    provenance,
    dryRun,
    bootstrapPlaceholder,
  } = parseArgs(process.argv.slice(2));

  const packArgs = [
    path.join(repoRoot, "scripts/pack-wasm-npm.mjs"),
    "--out-dir",
    outDir,
    "--version",
    version,
  ];
  if (skipBuild) packArgs.push("--skip-build");
  if (bootstrapPlaceholder) packArgs.push("--bootstrap-placeholder");

  console.log(
    `[publish-wasm-npm] packing version=${version} tag=${distTag} dryRun=${dryRun} provenance=${provenance} placeholder=${bootstrapPlaceholder}`,
  );
  const packRes = spawnSync(process.execPath, packArgs, {
    cwd: repoRoot,
    stdio: "inherit",
  });
  if (packRes.status !== 0) {
    process.exit(packRes.status ?? 1);
  }

  const manifestPath = path.join(outDir, "wasm-manifest.json");
  const manifest = readJson(manifestPath);
  /** @type {Array<{ name: string; version: string; tarball: string }>} */
  const packedPackages = manifest.packages ?? [];
  const byName = new Map(packedPackages.map((pkg) => [pkg.name, pkg]));

  for (const pkgName of EXPECTED_PACKAGES) {
    const entry = byName.get(pkgName);
    if (!entry) {
      throw new Error(
        `wasm-manifest.json is missing expected package ${pkgName}`,
      );
    }
    const tarballPath = path.join(outDir, entry.tarball);
    if (!fs.existsSync(tarballPath)) {
      throw new Error(`Missing packed tarball: ${tarballPath}`);
    }

    if (!dryRun && isAlreadyPublished(pkgName, version)) {
      console.log(
        `[publish-wasm-npm] skip ${pkgName}@${version} (already published)`,
      );
      continue;
    }

    const publishArgs = [
      "publish",
      tarballPath,
      "--access",
      "public",
      "--tag",
      distTag,
      `--registry=${REGISTRY}`,
    ];
    if (provenance && !dryRun) publishArgs.push("--provenance");
    if (dryRun) publishArgs.push("--dry-run");

    console.log(
      `[publish-wasm-npm] ${dryRun ? "dry-run " : ""}publishing ${pkgName}@${version} (tag=${distTag})...`,
    );
    const pubRes = spawnSync("npm", publishArgs, {
      cwd: repoRoot,
      stdio: "inherit",
      env: { ...process.env },
    });
    if (pubRes.status !== 0) {
      process.exit(pubRes.status ?? 1);
    }
  }

  console.log(
    `[publish-wasm-npm] DONE: ${EXPECTED_PACKAGES.length} packages processed for version=${version} (tag=${distTag}, dryRun=${dryRun}).`,
  );
}

main();
