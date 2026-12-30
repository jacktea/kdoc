#!/usr/bin/env node
// Packs the 6 standalone @jacktea/kdoc-* frontend SDK packages into offline
// .tgz tarballs (replacing "workspace:*" with an exact semver), copies
// schema/kdoc/schema.json to kdoc-schema.json, and emits manifest.json.
//
// Usage:
//   pnpm pack:sdk
//   node scripts/pack-sdk.mjs --out-dir dist/sdk --version 0.0.1
//   node scripts/pack-sdk.mjs --skip-build
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { parseArgs } from "./sdk-pack/args.mjs";
import { SDK_PACKAGES, runCommand, sha256File } from "./sdk-pack/common.mjs";
import { packIndividualPackage } from "./sdk-pack/individual.mjs";

const repoRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);

/** @returns {string} */
function readGitCommit() {
  const res = spawnSync("git", ["rev-parse", "HEAD"], {
    cwd: repoRoot,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "ignore"],
  });
  return res.status === 0 ? res.stdout.trim() : "uncommitted";
}

function main() {
  const { outDir, version, skipBuild } = parseArgs(
    process.argv.slice(2),
    repoRoot,
  );

  if (!skipBuild) {
    for (const pkgDirName of SDK_PACKAGES) {
      console.log(`building packages/${pkgDirName}...`);
      runCommand(
        "pnpm",
        ["--dir", path.join(repoRoot, "packages", pkgDirName), "run", "build"],
        repoRoot,
      );
    }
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

  const packages = [];
  try {
    for (const pkgDirName of SDK_PACKAGES) {
      const packed = packIndividualPackage(
        repoRoot,
        pkgDirName,
        stagingRoot,
        outDir,
        version,
      );
      packages.push(packed);
      console.log(`packed ${packed.tarball} (${packed.bytes} bytes)`);
    }
  } finally {
    fs.rmSync(stagingRoot, { recursive: true, force: true });
  }

  const schemaSrc = path.join(repoRoot, "schema/kdoc/schema.json");
  const schemaDest = path.join(outDir, "kdoc-schema.json");
  fs.copyFileSync(schemaSrc, schemaDest);

  const manifest = {
    version,
    gitCommit: readGitCommit(),
    schemaSha256: sha256File(schemaSrc),
    packages,
  };
  fs.writeFileSync(
    path.join(outDir, "manifest.json"),
    JSON.stringify(manifest, null, 2) + "\n",
  );
  console.log(
    `wrote ${path.relative(repoRoot, path.join(outDir, "manifest.json"))} and kdoc-schema.json`,
  );
}

main();
