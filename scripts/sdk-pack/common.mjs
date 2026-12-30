// Shared process/JSON/checksum helpers for scripts/pack-sdk.mjs.
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

export const SDK_PACKAGES = [
  "kdoc-markdown",
  "kdoc-tiptap",
  "kdoc-renderer",
  "kdoc-diff",
  "kdoc-editor",
  "kdoc-collab",
];

/**
 * Quote a single argument for Windows cmd.exe when launching .cmd shims.
 *
 * @param {string} arg
 */
function quoteWindowsArg(arg) {
  if (!/[\s"&|<>^()]/.test(arg)) return arg;
  return `"${arg.replace(/"/g, '\\"')}"`;
}

/**
 * Resolve pnpm/npm commands to Windows `.cmd` shims with safe cmd.exe quoting.
 *
 * @param {string} cmd
 * @param {string[]} args
 */
export function resolveCommand(cmd, args) {
  const isWinCmd =
    process.platform === "win32" && (cmd === "pnpm" || cmd === "npm");
  return {
    cmd: isWinCmd ? `${cmd}.cmd` : cmd,
    args: isWinCmd ? args.map(quoteWindowsArg) : args,
    shell: isWinCmd,
  };
}

/**
 * @param {string} cmd
 * @param {string[]} args
 * @param {string} cwd
 * @param {{ stdio?: "pipe" | "inherit" }} [options]
 */
export function runCommand(cmd, args, cwd, options = {}) {
  const resolved = resolveCommand(cmd, args);
  const stdio = options.stdio ?? "pipe";
  const res = spawnSync(resolved.cmd, resolved.args, {
    cwd,
    encoding: "utf8",
    stdio: stdio === "inherit" ? "inherit" : ["ignore", "pipe", "pipe"],
    ...(resolved.shell ? { shell: true } : {}),
  });
  if (res.status !== 0) {
    const detail =
      stdio === "inherit"
        ? ""
        : `:\n${[res.stdout, res.stderr].filter(Boolean).join("\n")}`;
    throw new Error(
      `Command failed (${cmd} ${args.join(" ")}) in ${cwd}${detail}`,
    );
  }
  return stdio === "inherit" ? "" : (res.stdout ?? "").trim();
}

/** @param {string} filePath */
export function readJson(filePath) {
  return JSON.parse(fs.readFileSync(filePath, "utf8"));
}

/** @param {string} filePath */
export function sha256File(filePath) {
  const hash = createHash("sha256");
  hash.update(fs.readFileSync(filePath));
  return hash.digest("hex");
}

/**
 * @param {string} src
 * @param {string} dest
 */
export function copyEntry(src, dest) {
  const stat = fs.statSync(src);
  if (stat.isDirectory()) {
    fs.cpSync(src, dest, { recursive: true });
  } else {
    fs.mkdirSync(path.dirname(dest), { recursive: true });
    fs.copyFileSync(src, dest);
  }
}

/**
 * @param {Record<string, any>} pkgJson
 * @param {string} pkgLabel
 */
export function assertNoWorkspaceSpecifiers(pkgJson, pkgLabel) {
  for (const field of [
    "dependencies",
    "peerDependencies",
    "optionalDependencies",
  ]) {
    const deps = pkgJson[field];
    if (!deps) continue;
    for (const [name, spec] of Object.entries(deps)) {
      if (typeof spec === "string" && spec.includes("workspace:")) {
        throw new Error(
          `${pkgLabel} still contains workspace specifier in ${field}.${name}: ${spec}`,
        );
      }
    }
  }
}
