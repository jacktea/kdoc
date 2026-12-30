#!/usr/bin/env node
// Isolated consumer smoke test: packs the 6 @jacktea/kdoc-* tarballs, installs
// the 5 core packages into a fresh tmpdir React 19 + Vite 8 + TypeScript project
// (asserting zero Yjs leakage), and smoke-tests the optional @jacktea/kdoc-collab
// tarball separately.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { runCommand } from "./sdk-pack/common.mjs";

const repoRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);

/**
 * @param {string} cmd
 * @param {string[]} args
 * @param {string} cwd
 */
function run(cmd, args, cwd) {
  runCommand(cmd, args, cwd, { stdio: "inherit" });
}

const workRoot = fs.mkdtempSync(path.join(os.tmpdir(), "kdoc-smoke-pack-"));
const packDir = path.join(workRoot, "sdk");
const appDir = path.join(workRoot, "consumer");
const vendorDir = path.join(appDir, "vendor/kdoc");

try {
  // Pack using prebuilt dist/ artifacts (caller runs build first).
  run(
    "node",
    ["scripts/pack-sdk.mjs", "--out-dir", packDir, "--skip-build"],
    repoRoot,
  );
  const manifest = JSON.parse(
    fs.readFileSync(path.join(packDir, "manifest.json"), "utf8"),
  );
  const version = String(manifest.version);
  if (!Array.isArray(manifest.packages) || manifest.packages.length !== 6) {
    throw new Error(
      `Expected 6 packed packages, got ${manifest.packages?.length}`,
    );
  }

  fs.mkdirSync(path.join(appDir, "src"), { recursive: true });
  fs.mkdirSync(vendorDir, { recursive: true });
  for (const pkg of manifest.packages) {
    fs.copyFileSync(
      path.join(packDir, pkg.tarball),
      path.join(vendorDir, pkg.tarball),
    );
  }
  fs.copyFileSync(
    path.join(packDir, "manifest.json"),
    path.join(vendorDir, "manifest.json"),
  );

  const pkgSpec = (/** @type {string} */ short) =>
    `file:./vendor/kdoc/jacktea-kdoc-${short}-${version}.tgz`;

  fs.writeFileSync(
    path.join(appDir, ".npmrc"),
    "save-exact=true\npackage-manager-strict-version=false\nmanage-package-manager-versions=false\n",
  );
  fs.writeFileSync(
    path.join(appDir, "pnpm-workspace.yaml"),
    [
      "packages:",
      '  - "."',
      "allowBuilds:",
      "  esbuild: true",
      "overrides:",
      `  "@jacktea/kdoc-markdown": "${pkgSpec("markdown")}"`,
      `  "@jacktea/kdoc-tiptap": "${pkgSpec("tiptap")}"`,
      `  "@jacktea/kdoc-renderer": "${pkgSpec("renderer")}"`,
      `  "@jacktea/kdoc-diff": "${pkgSpec("diff")}"`,
      `  "@jacktea/kdoc-editor": "${pkgSpec("editor")}"`,
      "",
    ].join("\n"),
  );
  fs.writeFileSync(
    path.join(appDir, "package.json"),
    JSON.stringify(
      {
        name: "kdoc-smoke-consumer",
        private: true,
        type: "module",
        scripts: {
          typecheck: "tsc --noEmit",
          build: "tsc --noEmit && vite build",
        },
        dependencies: {
          "@jacktea/kdoc-markdown": pkgSpec("markdown"),
          "@jacktea/kdoc-tiptap": pkgSpec("tiptap"),
          "@jacktea/kdoc-renderer": pkgSpec("renderer"),
          "@jacktea/kdoc-diff": pkgSpec("diff"),
          "@jacktea/kdoc-editor": pkgSpec("editor"),
          react: "19.3.1",
          "react-dom": "19.3.1",
        },
        devDependencies: {
          "@types/react": "19.3.0",
          "@types/react-dom": "19.3.0",
          "@vitejs/plugin-react": "6.3.0",
          typescript: "5.9.3",
          vite: "8.3.8",
        },
      },
      null,
      2,
    ) + "\n",
  );
  fs.writeFileSync(
    path.join(appDir, "tsconfig.json"),
    JSON.stringify(
      {
        compilerOptions: {
          target: "ES2022",
          lib: ["ES2022", "DOM", "DOM.Iterable"],
          module: "ESNext",
          moduleResolution: "bundler",
          jsx: "react-jsx",
          strict: true,
          skipLibCheck: true,
          noEmit: true,
          resolveJsonModule: true,
        },
        include: ["src"],
      },
      null,
      2,
    ) + "\n",
  );
  fs.writeFileSync(
    path.join(appDir, "vite.config.ts"),
    [
      'import { defineConfig } from "vite";',
      'import react from "@vitejs/plugin-react";',
      "export default defineConfig({ plugins: [react()] });",
      "",
    ].join("\n"),
  );
  fs.writeFileSync(
    path.join(appDir, "index.html"),
    '<!doctype html><html><body><div id="root"></div><script type="module" src="/src/main.tsx"></script></body></html>\n',
  );
  fs.writeFileSync(
    path.join(appDir, "src/main.tsx"),
    [
      'import { createRoot } from "react-dom/client";',
      'import "@jacktea/kdoc-renderer/styles.css";',
      'import "@jacktea/kdoc-diff/styles.css";',
      'import "@jacktea/kdoc-editor/styles.css";',
      'import "@jacktea/kdoc-editor/theme.css";',
      'import { KdocEditor } from "@jacktea/kdoc-editor";',
      'import { KdocDiffView } from "@jacktea/kdoc-diff";',
      'import { renderKdocHtml } from "@jacktea/kdoc-renderer";',
      'import { kdocToTiptap, type KDocDocument } from "@jacktea/kdoc-tiptap";',
      'import kdocSchema from "@jacktea/kdoc-tiptap/schema.json";',
      'import { escapeBracketText } from "@jacktea/kdoc-markdown/primitives";',
      "",
      "const doc: KDocDocument = {",
      '  schema: "kdoc",',
      "  version: 1,",
      '  type: "document",',
      '  content: [{ type: "paragraph", id: "p1", content: [{ type: "text", text: escapeBracketText("hello") }] }],',
      "};",
      "const html = renderKdocHtml(doc.content);",
      "const tiptap = kdocToTiptap(doc);",
      "void html;",
      "void tiptap;",
      "void kdocSchema;",
      "",
      'const root = document.getElementById("root");',
      "if (root) {",
      "  createRoot(root).render(",
      "    <div>",
      "      <KdocEditor defaultValue={doc} />",
      '      <KdocDiffView left={{ label: "A", format: "kdoc", content: doc }} right={{ label: "B", format: "kdoc", content: doc }} />',
      "    </div>,",
      "  );",
      "}",
      "",
    ].join("\n"),
  );

  run("pnpm", ["install", "--prefer-offline"], appDir);
  run("pnpm", ["run", "build"], appDir);

  const distAssetsDir = path.join(appDir, "dist/assets");
  const assets = fs.existsSync(distAssetsDir)
    ? fs.readdirSync(distAssetsDir)
    : [];
  const woff2Count = assets.filter((f) => f.endsWith(".woff2")).length;
  if (woff2Count === 0) {
    throw new Error(
      `Expected KaTeX .woff2 font assets in consumer dist/assets, found: ${assets.join(", ")}`,
    );
  }
  if (
    fs.existsSync(path.join(appDir, "node_modules/mermaid")) ||
    fs.existsSync(
      path.join(
        appDir,
        "node_modules/@jacktea/kdoc-renderer/node_modules/mermaid",
      ),
    )
  ) {
    throw new Error(
      "Expected optional peer dependency `mermaid` not to be installed in consumer node_modules.",
    );
  }
  const forbiddenCollabDeps = ["yjs", "y-prosemirror", "y-protocols"];
  const pnpmStoreDir = path.join(appDir, "node_modules/.pnpm");
  const pnpmEntries = fs.existsSync(pnpmStoreDir)
    ? fs.readdirSync(pnpmStoreDir)
    : [];
  for (const dep of forbiddenCollabDeps) {
    if (
      fs.existsSync(path.join(appDir, "node_modules", dep)) ||
      fs.existsSync(
        path.join(
          appDir,
          "node_modules/@jacktea/kdoc-editor/node_modules",
          dep,
        ),
      ) ||
      pnpmEntries.some((entry) => entry.startsWith(`${dep}@`))
    ) {
      throw new Error(
        `Core non-collab consumer node_modules unexpectedly contains "${dep}".`,
      );
    }
  }
  const bundledFiles = assets.filter(
    (f) => f.endsWith(".js") || f.endsWith(".css"),
  );
  for (const name of bundledFiles) {
    const fullPath = path.join(distAssetsDir, name);
    const stat = fs.statSync(fullPath);
    // Guard against accidentally pulling optional peer dependency `mermaid` (~2MB+).
    if (name.endsWith(".js") && /mermaid/i.test(name) && stat.size > 300_000) {
      throw new Error(
        `Unexpected large mermaid bundle chunk in dist/assets/${name} (${stat.size} bytes); mermaid must stay optional.`,
      );
    }
    const text = fs.readFileSync(fullPath, "utf8");
    if (text.includes("@docfabric/")) {
      throw new Error(
        `Found residual @docfabric/ reference in dist/assets/${name}`,
      );
    }
    if (/"workspace:(?:\*|[\^~]?\d|\^|~|=)/.test(text)) {
      throw new Error(
        `Found residual workspace: protocol specifier in dist/assets/${name}`,
      );
    }
    if (
      /\by-prosemirror\b|\by-protocols\b|\bySyncPluginKey\b|\bY\.XmlFragment\b/.test(
        text,
      )
    ) {
      throw new Error(
        `Found unexpected Yjs/collab runtime reference in non-collab consumer dist/assets/${name}`,
      );
    }
  }
  const jsAssetFiles = assets.filter((f) => f.endsWith(".js"));
  for (const name of jsAssetFiles) {
    const text = fs.readFileSync(path.join(distAssetsDir, name), "utf8");
    if (
      text.includes("mermaidAPI") &&
      (text.includes("pieDiagram") || text.includes("ganttDiagram"))
    ) {
      throw new Error(
        `Detected bundled official mermaid runtime inside dist/assets/${name}; mermaid must stay optional.`,
      );
    }
  }
  for (const short of ["markdown", "tiptap", "renderer", "diff", "editor"]) {
    const installedPkg = JSON.parse(
      fs.readFileSync(
        path.join(appDir, `node_modules/@jacktea/kdoc-${short}/package.json`),
        "utf8",
      ),
    );
    const depsBlob = JSON.stringify({
      dependencies: installedPkg.dependencies ?? {},
      peerDependencies: installedPkg.peerDependencies ?? {},
      optionalDependencies: installedPkg.optionalDependencies ?? {},
    });
    if (depsBlob.includes("workspace:")) {
      throw new Error(
        `Found residual workspace: dependency in @jacktea/kdoc-${short}/package.json`,
      );
    }
  }

  // Verify Node ESM import of schema.json, pure packages, synchronous core
  // Mermaid rendering without `mermaid`, and graceful extended-diagram fallback.
  run(
    "node",
    [
      "--input-type=module",
      "-e",
      [
        'import fs from "node:fs";',
        'import { createRequire } from "node:module";',
        "const req = createRequire(import.meta.url);",
        'const schema = JSON.parse(fs.readFileSync(req.resolve("@jacktea/kdoc-tiptap/schema.json"), "utf8"));',
        'if (schema.title !== "KDoc V1") throw new Error("unexpected schema.json");',
        'await import("@jacktea/kdoc-markdown");',
        'await import("@jacktea/kdoc-tiptap");',
        'const renderer = await import("@jacktea/kdoc-renderer");',
        'const coreRes = renderer.renderMermaidToHtml("flowchart LR\\n  A --> B");',
        'if (!coreRes.ok || !coreRes.svg.includes("<svg")) throw new Error("core flowchart failed without mermaid");',
        'Object.defineProperty(globalThis, "document", { configurable: true, value: {} });',
        'const extRes = await renderer.renderMermaidInBrowser(\'pie title Pets\\n  "Dogs" : 40\\n  "Cats" : 60\');',
        'if (extRes.ok !== false || !extRes.error?.includes("registerMermaidLoader")) throw new Error("expected graceful degradation for extended mermaid diagram");',
        'await import("@jacktea/kdoc-diff/core");',
      ].join(""),
    ],
    appDir,
  );

  // Separate smoke test for optional @jacktea/kdoc-collab tarball
  const collabAppDir = path.join(workRoot, "collab-consumer");
  const collabVendorDir = path.join(collabAppDir, "vendor/kdoc");
  fs.mkdirSync(collabVendorDir, { recursive: true });
  for (const pkg of manifest.packages) {
    fs.copyFileSync(
      path.join(packDir, pkg.tarball),
      path.join(collabVendorDir, pkg.tarball),
    );
  }
  fs.writeFileSync(
    path.join(collabAppDir, ".npmrc"),
    "save-exact=true\npackage-manager-strict-version=false\nmanage-package-manager-versions=false\n",
  );
  fs.writeFileSync(
    path.join(collabAppDir, "pnpm-workspace.yaml"),
    [
      "packages:",
      '  - "."',
      "overrides:",
      `  "@jacktea/kdoc-markdown": "${pkgSpec("markdown")}"`,
      `  "@jacktea/kdoc-tiptap": "${pkgSpec("tiptap")}"`,
      `  "@jacktea/kdoc-renderer": "${pkgSpec("renderer")}"`,
      `  "@jacktea/kdoc-diff": "${pkgSpec("diff")}"`,
      `  "@jacktea/kdoc-editor": "${pkgSpec("editor")}"`,
      `  "@jacktea/kdoc-collab": "${pkgSpec("collab")}"`,
      "",
    ].join("\n"),
  );
  fs.writeFileSync(
    path.join(collabAppDir, "package.json"),
    JSON.stringify(
      {
        name: "kdoc-collab-smoke-consumer",
        private: true,
        type: "module",
        dependencies: {
          "@jacktea/kdoc-collab": pkgSpec("collab"),
          "@jacktea/kdoc-editor": pkgSpec("editor"),
          "@jacktea/kdoc-tiptap": pkgSpec("tiptap"),
          "@tiptap/core": "3.34.0",
          "@tiptap/pm": "3.34.0",
          yjs: "13.6.33",
          "y-protocols": "1.0.7",
        },
      },
      null,
      2,
    ) + "\n",
  );
  run("pnpm", ["install", "--prefer-offline"], collabAppDir);
  const installedCollabPkg = JSON.parse(
    fs.readFileSync(
      path.join(collabAppDir, "node_modules/@jacktea/kdoc-collab/package.json"),
      "utf8",
    ),
  );
  const collabDepsBlob = JSON.stringify({
    dependencies: installedCollabPkg.dependencies ?? {},
    peerDependencies: installedCollabPkg.peerDependencies ?? {},
    optionalDependencies: installedCollabPkg.optionalDependencies ?? {},
  });
  if (collabDepsBlob.includes("workspace:")) {
    throw new Error(
      "Found residual workspace: dependency in @jacktea/kdoc-collab/package.json",
    );
  }
  run(
    "node",
    [
      "--input-type=module",
      "-e",
      'import * as collab from "@jacktea/kdoc-collab"; if (typeof collab.createKdocCollab !== "function") throw new Error("missing createKdocCollab"); if (!collab.KDOC_COLLAB_SHADOW_CSS.includes("kdoc-collab-cursor")) throw new Error("missing shadow CSS");',
    ],
    collabAppDir,
  );

  console.log(
    `smoke:pack PASSED (version=${version}, 6 tarballs, core consumer has zero yjs/y-prosemirror/y-protocols, collab consumer ESM import clean, ${woff2Count} KaTeX .woff2 assets, zero @docfabric/ or workspace: leakage).`,
  );
} finally {
  fs.rmSync(workRoot, { recursive: true, force: true });
}
