#!/usr/bin/env node
// Enforces SDK package boundaries across package.json and packages/kdoc-*/{package.json,src/**}:
//   - Lockstep version parity across root and all 6 SDK packages
//   - Consistent license ("AGPL-3.0-only") across root and all 6 SDK packages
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
  "kdoc-collab",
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

const EXPECTED_LICENSE = "AGPL-3.0-only";

const WASM_NPM_PACKAGES = [
  "crates/kdoc-wasm/codecs/package.json",
  "crates/kdoc-wasm/typst/package.json",
];

const TOML_LOCKSTEP_MANIFESTS = [
  { rel: "Cargo.toml", section: "workspace.package" },
  { rel: "crates/kdoc-py/Cargo.toml", section: "package" },
  { rel: "crates/kdoc-py/pyproject.toml", section: "project" },
];

/**
 * Extracts `version` and `license` string values from a single TOML table.
 * Handles inline `{ text = "..." }` license declarations used in pyproject.toml.
 *
 * @param {string} content
 * @param {string} sectionName
 * @returns {{ version: string | null; license: string | null }}
 */
function readTomlSectionMetadata(content, sectionName) {
  let inSection = false;
  /** @type {string | null} */
  let version = null;
  /** @type {string | null} */
  let license = null;

  for (const rawLine of content.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;
    const headerMatch = /^\[([^\]]+)\]$/.exec(line);
    if (headerMatch) {
      inSection = headerMatch[1].trim() === sectionName;
      continue;
    }
    if (!inSection) continue;
    const verMatch = /^version\s*=\s*(?:"([^"]*)"|'([^']*)')/.exec(line);
    if (verMatch) {
      const value = (verMatch[1] ?? verMatch[2] ?? "").trim();
      version = value !== "" ? value : null;
      continue;
    }
    const licInlineMatch =
      /^license\s*=\s*\{\s*text\s*=\s*(?:"([^"]*)"|'([^']*)')\s*\}/.exec(line);
    if (licInlineMatch) {
      license = licInlineMatch[1] ?? licInlineMatch[2] ?? "";
      continue;
    }
    const licStrMatch = /^license\s*=\s*(?:"([^"]*)"|'([^']*)')/.exec(line);
    if (licStrMatch) {
      license = licStrMatch[1] ?? licStrMatch[2] ?? "";
    }
  }

  return { version, license };
}

/**
 * Validates SDK package boundaries across root and packages/kdoc-*.
 * @param {string} rootDir
 * @returns {string[]}
 */
export function checkSdkBoundaries(rootDir) {
  /** @type {string[]} */
  const violations = [];

  const rootPkg = JSON.parse(
    fs.readFileSync(path.join(rootDir, "package.json"), "utf8"),
  );
  const rootVersion =
    typeof rootPkg.version === "string" && rootPkg.version.trim() !== ""
      ? rootPkg.version
      : null;
  if (!rootVersion) {
    violations.push("package.json: missing or invalid version");
  }
  if (rootPkg.license !== EXPECTED_LICENSE) {
    violations.push(
      `package.json: expected license "${EXPECTED_LICENSE}", got "${String(rootPkg.license ?? "")}"`,
    );
  }

  for (const pkgDir of SDK_PACKAGES) {
    const pkgRoot = path.join(rootDir, "packages", pkgDir);
    const pkgJsonPath = path.join(pkgRoot, "package.json");
    const pkgJson = JSON.parse(fs.readFileSync(pkgJsonPath, "utf8"));
    const pkgVersion =
      typeof pkgJson.version === "string" && pkgJson.version.trim() !== ""
        ? pkgJson.version
        : null;
    if (!pkgVersion) {
      violations.push(
        `packages/${pkgDir}/package.json: missing or invalid version`,
      );
    } else if (rootVersion && pkgVersion !== rootVersion) {
      violations.push(
        `packages/${pkgDir}/package.json: version "${pkgVersion}" does not match root lockstep version "${rootVersion}"`,
      );
    }
    if (pkgJson.license !== EXPECTED_LICENSE) {
      violations.push(
        `packages/${pkgDir}/package.json: expected license "${EXPECTED_LICENSE}", got "${String(pkgJson.license ?? "")}"`,
      );
    }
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
      const rel = path.relative(rootDir, file);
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

  if (fs.existsSync(path.join(rootDir, "Cargo.toml"))) {
    for (const entry of TOML_LOCKSTEP_MANIFESTS) {
      const fullPath = path.join(rootDir, entry.rel);
      if (!fs.existsSync(fullPath)) {
        violations.push(`${entry.rel}: missing companion manifest`);
        continue;
      }
      const { version, license } = readTomlSectionMetadata(
        fs.readFileSync(fullPath, "utf8"),
        entry.section,
      );
      if (!version) {
        violations.push(
          `${entry.rel}: missing or invalid version in [${entry.section}]`,
        );
      } else if (rootVersion && version !== rootVersion) {
        violations.push(
          `${entry.rel}: version "${version}" does not match root lockstep version "${rootVersion}"`,
        );
      }
      if (license !== EXPECTED_LICENSE) {
        violations.push(
          `${entry.rel}: expected license "${EXPECTED_LICENSE}" in [${entry.section}], got "${String(license ?? "")}"`,
        );
      }
    }

    for (const rel of WASM_NPM_PACKAGES) {
      const fullPath = path.join(rootDir, rel);
      if (!fs.existsSync(fullPath)) {
        violations.push(`${rel}: missing companion WASM package.json`);
        continue;
      }
      const pkgJson = JSON.parse(fs.readFileSync(fullPath, "utf8"));
      const pkgVersion =
        typeof pkgJson.version === "string" && pkgJson.version.trim() !== ""
          ? pkgJson.version
          : null;
      if (!pkgVersion) {
        violations.push(`${rel}: missing or invalid version`);
      } else if (rootVersion && pkgVersion !== rootVersion) {
        violations.push(
          `${rel}: version "${pkgVersion}" does not match root lockstep version "${rootVersion}"`,
        );
      }
      if (pkgJson.license !== EXPECTED_LICENSE) {
        violations.push(
          `${rel}: expected license "${EXPECTED_LICENSE}", got "${String(pkgJson.license ?? "")}"`,
        );
      }
    }
  }

  return violations;
}

const isEntrypoint =
  process.argv[1] !== undefined &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);

if (isEntrypoint) {
  const violations = checkSdkBoundaries(repoRoot);
  if (violations.length > 0) {
    console.error("SDK boundary violations detected:");
    for (const v of violations) console.error(`  - ${v}`);
    process.exit(1);
  }
  console.log(
    `SDK boundary check passed across ${SDK_PACKAGES.length} packages.`,
  );
}
