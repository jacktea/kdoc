// Helper for downstream Vite 8 hosts to link a local kdoc checkout via
// KDOC_LOCAL_DIR=/path/to/kdoc without touching package.json or lockfiles.
import fs from "node:fs";
import path from "node:path";

const SDK_PACKAGES = [
  "kdoc-markdown",
  "kdoc-tiptap",
  "kdoc-renderer",
  "kdoc-diff",
  "kdoc-editor",
];

const DEDUPE_PACKAGES = [
  "react",
  "react-dom",
  "@tiptap/core",
  "@tiptap/pm",
  "@tiptap/react",
  "prosemirror-state",
  "prosemirror-view",
  "prosemirror-model",
  "prosemirror-transform",
  "prosemirror-commands",
  "prosemirror-history",
  "prosemirror-keymap",
  "prosemirror-tables",
];

/**
 * Builds Vite resolve/optimizeDeps/server settings pointing directly at the
 * compiled dist/ outputs of a local kdoc repository checkout.
 * @param {string} localDir
 */
export function createLocalKdocViteConfig(localDir) {
  const root = path.resolve(localDir);
  /** @type {Array<{ find: string; replacement: string }>} */
  const aliases = [];
  /** @type {string[]} */
  const exclude = [];

  for (const dirName of SDK_PACKAGES) {
    const pkgRoot = path.join(root, "packages", dirName);
    const pkgJsonPath = path.join(pkgRoot, "package.json");
    if (!fs.existsSync(pkgJsonPath)) {
      throw new Error(`Invalid KDOC_LOCAL_DIR: missing ${pkgJsonPath}`);
    }
    const pkgJson = JSON.parse(fs.readFileSync(pkgJsonPath, "utf8"));
    const pkgName = String(pkgJson.name);
    exclude.push(pkgName);

    const exportsField = pkgJson.exports ?? {};
    // Register longer subpaths before "." so prefix replacement never swallows them.
    const entries = Object.entries(exportsField).sort(
      ([a], [b]) => b.length - a.length,
    );
    for (const [subpath, target] of entries) {
      const specifier =
        subpath === "."
          ? pkgName
          : `${pkgName}/${subpath.replace(/^\.\//, "")}`;
      const resolvedRel =
        typeof target === "string"
          ? target
          : (target?.import ?? target?.default ?? target?.types);
      if (typeof resolvedRel !== "string") continue;
      aliases.push({
        find: specifier,
        replacement: path.resolve(pkgRoot, resolvedRel),
      });
    }
  }

  return {
    resolve: {
      alias: aliases,
      dedupe: DEDUPE_PACKAGES,
    },
    optimizeDeps: {
      exclude,
    },
    server: {
      fs: {
        allow: [root],
      },
    },
  };
}
