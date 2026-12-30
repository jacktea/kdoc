#!/usr/bin/env node
// Runs Node's built-in test runner on TypeScript test files across Node 20/22/24
// and Windows/macOS/Linux. Prefers native --experimental-strip-types when
// available; falls back to scripts/ts-strip-loader.mjs on Node 20.x or when
// KDOC_FORCE_TS_LOADER=1 is set.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const scriptsDir = path.dirname(fileURLToPath(import.meta.url));
const loaderUrl = pathToFileURL(
  path.join(scriptsDir, "ts-strip-loader.mjs"),
).href;

/**
 * Expand simple single-segment wildcard patterns like `tests/*.test.ts` so
 * Node 20 and Windows cmd.exe resolve identical sorted test file lists.
 *
 * @param {string} pattern
 * @returns {string[]}
 */
function expandPattern(pattern) {
  if (!pattern.includes("*") && !pattern.includes("?")) {
    return [pattern];
  }
  const normalized = pattern.replace(/\\/g, "/");
  const slashIdx = normalized.lastIndexOf("/");
  const dirPart = slashIdx === -1 ? "." : normalized.slice(0, slashIdx) || ".";
  const basePattern =
    slashIdx === -1 ? normalized : normalized.slice(slashIdx + 1);
  if (dirPart.includes("*") || dirPart.includes("?")) {
    return [pattern];
  }
  const dirAbs = path.resolve(process.cwd(), dirPart);
  if (!fs.existsSync(dirAbs)) {
    return [];
  }
  const reStr = basePattern
    .replace(/[.+^${}()|[\]\\]/g, "\\$&")
    .replace(/\*/g, ".*")
    .replace(/\?/g, ".");
  const matcher = new RegExp(`^${reStr}$`);
  return fs
    .readdirSync(dirAbs, { withFileTypes: true })
    .filter((entry) => entry.isFile() && matcher.test(entry.name))
    .map((entry) => path.join(dirPart, entry.name))
    .sort((a, b) => a.localeCompare(b));
}

const rawArgs = process.argv.slice(2);
if (rawArgs.length === 0) {
  console.error(
    "Usage: node scripts/run-ts-tests.mjs <test-file-or-glob> [...]",
  );
  process.exit(2);
}

const testFiles = rawArgs.flatMap(expandPattern);
if (testFiles.length === 0) {
  console.error(`No test files matched: ${rawArgs.join(" ")}`);
  process.exit(1);
}

const forceLoader = process.env.KDOC_FORCE_TS_LOADER === "1";
const supportsStripTypes =
  !forceLoader &&
  process.allowedNodeEnvironmentFlags.has("--experimental-strip-types");

/** @type {string[]} */
const nodeArgs = [];
if (supportsStripTypes) {
  nodeArgs.push("--experimental-strip-types");
} else {
  const registerCode = [
    `import { register } from "node:module";`,
    `if (typeof globalThis.navigator === "undefined") {`,
    `  Object.defineProperty(globalThis, "navigator", {`,
    `    configurable: true,`,
    `    writable: true,`,
    `    enumerable: true,`,
    `    value: { userAgent: "Node.js/" + process.versions.node, platform: "" },`,
    `  });`,
    `}`,
    `register(${JSON.stringify(loaderUrl)});`,
  ].join(" ");
  nodeArgs.push(
    "--import",
    `data:text/javascript,${encodeURIComponent(registerCode)}`,
  );
}
nodeArgs.push("--test", ...testFiles);

const res = spawnSync(process.execPath, nodeArgs, {
  stdio: "inherit",
  cwd: process.cwd(),
});

if (res.error) {
  console.error(res.error.message);
  process.exit(1);
}
if (res.signal) {
  process.kill(process.pid, res.signal);
}
process.exit(res.status ?? 1);
