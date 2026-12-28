#!/usr/bin/env node
// Enforces SDK package boundaries across packages/kdoc-*/{package.json,src/**}:
//   - Zero @docfabric/ dependencies or imports
//   - Zero @radix-ui/ or tailwindcss dependencies/imports
//   - Zero references to retired EditorDialog
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repoRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);

const SDK_PACKAGES = [
  "kdoc-markdown",
  "kdoc-tiptap",
  "kdoc-renderer",
  "kdoc-diff",
  "kdoc-editor",
];

/** @param {string} dir @param {string[]} [out] */
function walkFiles(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      walkFiles(full, out);
    } else if (entry.isFile()) {
      out.push(full);
    }
  }
  return out;
}

/** @type {string[]} */
const violations = [];

for (const pkgDir of SDK_PACKAGES) {
  const pkgRoot = path.join(repoRoot, "packages", pkgDir);
  const pkgJsonPath = path.join(pkgRoot, "package.json");
  const pkgJson = JSON.parse(fs.readFileSync(pkgJsonPath, "utf8"));
  for (const field of [
    "dependencies",
    "peerDependencies",
    "devDependencies",
    "optionalDependencies",
  ]) {
    for (const dep of Object.keys(pkgJson[field] ?? {})) {
      if (
        dep.startsWith("@docfabric/") ||
        dep.startsWith("@radix-ui/") ||
        dep === "radix-ui" ||
        dep === "tailwindcss"
      ) {
        violations.push(
          `packages/${pkgDir}/package.json: forbidden ${field} entry "${dep}"`,
        );
      }
    }
  }

  for (const file of walkFiles(path.join(pkgRoot, "src"))) {
    if (!/\.(ts|tsx|js|mjs|css)$/.test(file)) continue;
    const rel = path.relative(repoRoot, file);
    const text = fs.readFileSync(file, "utf8");
    if (/@docfabric\//.test(text)) {
      violations.push(`${rel}: forbidden @docfabric/ reference`);
    }
    if (/@radix-ui\/|from\s+["']radix-ui["']/.test(text)) {
      violations.push(`${rel}: forbidden Radix UI import`);
    }
    if (/from\s+["']tailwindcss["']|@import\s+["']tailwindcss/.test(text)) {
      violations.push(`${rel}: forbidden Tailwind CSS import`);
    }
    if (
      rel === "packages/kdoc-editor/src/react/index.ts" &&
      /\bEditorDialog\b/.test(text)
    ) {
      violations.push(
        `${rel}: must not re-export retired EditorDialog component`,
      );
    }
  }
}

if (violations.length > 0) {
  console.error("SDK boundary violations detected:");
  for (const v of violations) console.error(`  - ${v}`);
  process.exit(1);
}

console.log(
  `SDK boundary check passed across ${SDK_PACKAGES.length} packages.`,
);
