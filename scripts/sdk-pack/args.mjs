// CLI argument parsing for scripts/pack-sdk.mjs.
import path from "node:path";
import { readJson } from "./common.mjs";

/**
 * @param {string[]} argv
 * @param {string} repoRoot
 */
export function parseArgs(argv, repoRoot) {
  const rootPkg = readJson(path.join(repoRoot, "package.json"));
  let outDir = path.join(repoRoot, "dist/sdk");
  let version = String(rootPkg.version ?? "0.0.1");
  let skipBuild = false;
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
    } else if (arg === "--help" || arg === "-h") {
      console.log(
        "Usage: node scripts/pack-sdk.mjs [--out-dir <dir>] [--version <semver>] [--skip-build]",
      );
      process.exit(0);
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }
  if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(version)) {
    throw new Error(`Invalid semver version: ${version}`);
  }
  return { outDir, version, skipBuild };
}
