import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { checkSdkBoundaries } from "./check-sdk-boundaries.mjs";

const SDK_PACKAGES = [
  "kdoc-markdown",
  "kdoc-tiptap",
  "kdoc-renderer",
  "kdoc-diff",
  "kdoc-editor",
  "kdoc-collab",
];

/**
 * Creates a minimal synthetic workspace fixture with root and all 6 SDK packages.
 * @param {{ rootVersion?: unknown; rootLicense?: unknown; overrides?: Record<string, Record<string, unknown>> }} [opts]
 */
function createWorkspaceFixture(opts = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "kdoc-sdk-gov-"));
  const rootPkg = {
    name: "@jacktea/kdoc-workspace",
    private: true,
    version: "rootVersion" in opts ? opts.rootVersion : "0.0.3",
    license: "rootLicense" in opts ? opts.rootLicense : "AGPL-3.0-only",
  };
  fs.writeFileSync(
    path.join(dir, "package.json"),
    JSON.stringify(rootPkg, null, 2),
  );
  for (const pkg of SDK_PACKAGES) {
    const pkgDir = path.join(dir, "packages", pkg);
    fs.mkdirSync(pkgDir, { recursive: true });
    const pkgJson = {
      name: `@jacktea/${pkg}`,
      version: "0.0.3",
      license: "AGPL-3.0-only",
      ...(opts.overrides?.[pkg] ?? {}),
    };
    fs.writeFileSync(
      path.join(pkgDir, "package.json"),
      JSON.stringify(pkgJson, null, 2),
    );
  }
  return dir;
}

test("accepts matching lockstep version and AGPL-3.0-only license across root and all SDK packages", (t) => {
  const fixture = createWorkspaceFixture();
  t.after(() => fs.rmSync(fixture, { recursive: true, force: true }));

  assert.deepEqual(checkSdkBoundaries(fixture), []);
});

test("rejects license drift or missing license in root or SDK packages", (t) => {
  const fixture = createWorkspaceFixture({
    rootLicense: "MIT",
    overrides: {
      "kdoc-markdown": { license: "Apache-2.0" },
      "kdoc-tiptap": { license: undefined },
    },
  });
  t.after(() => fs.rmSync(fixture, { recursive: true, force: true }));

  const violations = checkSdkBoundaries(fixture);
  assert(
    violations.some(
      (v) => v.startsWith("package.json:") && v.includes("AGPL-3.0-only"),
    ),
    `expected root license violation, got: ${JSON.stringify(violations)}`,
  );
  assert(
    violations.some(
      (v) =>
        v.startsWith("packages/kdoc-markdown/package.json:") &&
        v.includes("AGPL-3.0-only"),
    ),
    `expected kdoc-markdown license violation, got: ${JSON.stringify(violations)}`,
  );
  assert(
    violations.some(
      (v) =>
        v.startsWith("packages/kdoc-tiptap/package.json:") &&
        v.includes("AGPL-3.0-only"),
    ),
    `expected kdoc-tiptap missing license violation, got: ${JSON.stringify(violations)}`,
  );
});

test("rejects lockstep version drift across root and SDK packages", (t) => {
  const fixture = createWorkspaceFixture({
    rootVersion: "0.0.3",
    overrides: {
      "kdoc-renderer": { version: "0.0.4" },
      "kdoc-editor": { version: undefined },
    },
  });
  t.after(() => fs.rmSync(fixture, { recursive: true, force: true }));

  const violations = checkSdkBoundaries(fixture);
  assert(
    violations.some(
      (v) =>
        v.startsWith("packages/kdoc-renderer/package.json:") &&
        v.includes("0.0.4") &&
        v.includes("0.0.3"),
    ),
    `expected kdoc-renderer version drift violation, got: ${JSON.stringify(violations)}`,
  );
  assert(
    violations.some(
      (v) =>
        v.startsWith("packages/kdoc-editor/package.json:") &&
        v.includes("version"),
    ),
    `expected kdoc-editor missing version violation, got: ${JSON.stringify(violations)}`,
  );
});

test("rejects missing or blank root version", (t) => {
  const fixture = createWorkspaceFixture({ rootVersion: "   " });
  t.after(() => fs.rmSync(fixture, { recursive: true, force: true }));

  const violations = checkSdkBoundaries(fixture);
  assert(
    violations.some(
      (v) => v.startsWith("package.json:") && v.includes("version"),
    ),
    `expected root version violation, got: ${JSON.stringify(violations)}`,
  );
});
