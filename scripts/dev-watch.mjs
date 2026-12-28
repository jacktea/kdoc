#!/usr/bin/env node
// Watches packages/kdoc-*/src for changes and incrementally rebuilds dist/
// artifacts (including CSS and Shadow DOM stylesheets) in dependency order.
// Host apps can point KDOC_LOCAL_DIR at this repo for zero-lockfile local dev.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { SDK_PACKAGES } from "./sdk-pack/common.mjs";

const repoRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);

/** @param {string} cmd @param {string[]} args */
function runStep(cmd, args) {
  const res = spawnSync(cmd, args, { cwd: repoRoot, stdio: "inherit" });
  if (res.status !== 0) {
    console.error(`[dev-watch] failed: ${cmd} ${args.join(" ")}`);
    return false;
  }
  return true;
}

/** @param {number} fromIndex @param {{ regenStyles?: boolean }} [options] */
function rebuildFrom(fromIndex, options = {}) {
  const start = Math.max(0, fromIndex);
  if (options.regenStyles) {
    console.log("[dev-watch] regenerating editor/diff CSS artifacts...");
    if (
      !runStep("node", ["scripts/generate-kdoc-editor-styles.mjs", "write"])
    ) {
      return;
    }
    if (
      !runStep("node", ["scripts/build-kdoc-styles.mjs", "sync-diff-shadow"])
    ) {
      return;
    }
  }
  for (let i = start; i < SDK_PACKAGES.length; i += 1) {
    const pkg = SDK_PACKAGES[i];
    console.log(`[dev-watch] building packages/${pkg}...`);
    if (
      !runStep("pnpm", [
        "--dir",
        path.join(repoRoot, "packages", pkg),
        "run",
        "build",
      ])
    ) {
      return;
    }
  }
  console.log("[dev-watch] dist/ is up to date");
}

console.log("[dev-watch] running initial build...");
rebuildFrom(0);

/** @type {NodeJS.Timeout | null} */
let timer = null;
let pendingIndex = SDK_PACKAGES.length;
let pendingStyles = false;
let rebuilding = false;

function scheduleRebuild(
  /** @type {number} */ idx,
  /** @type {boolean} */ isStyle,
) {
  pendingIndex = Math.min(pendingIndex, idx);
  if (isStyle) pendingStyles = true;
  if (timer) clearTimeout(timer);
  timer = setTimeout(() => {
    timer = null;
    if (rebuilding) {
      scheduleRebuild(pendingIndex, pendingStyles);
      return;
    }
    const idxToBuild = pendingIndex;
    const regen = pendingStyles;
    pendingIndex = SDK_PACKAGES.length;
    pendingStyles = false;
    rebuilding = true;
    try {
      rebuildFrom(idxToBuild, { regenStyles: regen });
    } finally {
      rebuilding = false;
    }
  }, 150);
}

for (const [idx, pkg] of SDK_PACKAGES.entries()) {
  const srcDir = path.join(repoRoot, "packages", pkg, "src");
  fs.watch(srcDir, { recursive: true }, (_eventType, filename) => {
    if (!filename) return;
    const rel = String(filename).replaceAll("\\", "/");
    // Ignore auto-generated outputs to prevent rebuild loops.
    if (rel === "core/styles.css" || rel === "web-component/shadowCss.ts") {
      return;
    }
    const isStyle =
      (pkg === "kdoc-renderer" && rel.endsWith(".css")) ||
      (pkg === "kdoc-diff" && rel.endsWith(".css")) ||
      (pkg === "kdoc-editor" &&
        (rel.startsWith("core/styles/") || rel === "core/theme.css"));
    scheduleRebuild(idx, isStyle);
  });
}

console.log("[dev-watch] watching packages/kdoc-*/src (Ctrl+C to stop)...");
