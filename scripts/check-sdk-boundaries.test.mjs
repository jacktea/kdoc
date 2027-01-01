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

/**
 * Adds Rust, Python, and WASM companion manifests to a workspace fixture.
 * @param {string} dir
 * @param {{
 *   cargoVersion?: string;
 *   cargoLicense?: string;
 *   pyCargoVersion?: string;
 *   pyCargoLicense?: string;
 *   pyprojectVersion?: string;
 *   pyprojectLicense?: string;
 *   codecsVersion?: string;
 *   codecsLicense?: string;
 *   typstVersion?: string;
 *   typstLicense?: string;
 * }} [opts]
 */
function addCompanionManifests(dir, opts = {}) {
  fs.writeFileSync(
    path.join(dir, "Cargo.toml"),
    [
      "[workspace]",
      "members = []",
      "",
      "[workspace.package]",
      `version = "${opts.cargoVersion ?? "0.0.3"}"`,
      `license = "${opts.cargoLicense ?? "AGPL-3.0-only"}"`,
      "",
    ].join("\n"),
  );
  fs.mkdirSync(path.join(dir, "crates/kdoc-py"), { recursive: true });
  fs.writeFileSync(
    path.join(dir, "crates/kdoc-py/Cargo.toml"),
    [
      "[package]",
      'name = "kdoc-py"',
      `version = "${opts.pyCargoVersion ?? "0.0.3"}"`,
      `license = "${opts.pyCargoLicense ?? "AGPL-3.0-only"}"`,
      "",
    ].join("\n"),
  );
  fs.writeFileSync(
    path.join(dir, "crates/kdoc-py/pyproject.toml"),
    [
      "[project]",
      'name = "kdoc-rs"',
      `version = "${opts.pyprojectVersion ?? "0.0.3"}"`,
      `license = { text = "${opts.pyprojectLicense ?? "AGPL-3.0-only"}" }`,
      "",
    ].join("\n"),
  );
  for (const [sub, name, version, license] of [
    [
      "codecs",
      "@jacktea/kdoc-codecs-wasm",
      opts.codecsVersion ?? "0.0.3",
      opts.codecsLicense ?? "AGPL-3.0-only",
    ],
    [
      "typst",
      "@jacktea/kdoc-typst-wasm",
      opts.typstVersion ?? "0.0.3",
      opts.typstLicense ?? "AGPL-3.0-only",
    ],
  ]) {
    const pkgDir = path.join(dir, "crates/kdoc-wasm", sub);
    fs.mkdirSync(pkgDir, { recursive: true });
    fs.writeFileSync(
      path.join(pkgDir, "package.json"),
      JSON.stringify({ name, version, license }, null, 2),
    );
  }
}

test("accepts matching lockstep version and AGPL-3.0-only across Rust, Python, and WASM manifests", (t) => {
  const fixture = createWorkspaceFixture();
  addCompanionManifests(fixture);
  t.after(() => fs.rmSync(fixture, { recursive: true, force: true }));

  assert.deepEqual(checkSdkBoundaries(fixture), []);
});

test("rejects version and license drift in Rust, Python, and WASM companion manifests", (t) => {
  const fixture = createWorkspaceFixture();
  addCompanionManifests(fixture, {
    cargoVersion: "0.0.4",
    cargoLicense: "MIT",
    pyCargoVersion: "0.0.2",
    pyprojectLicense: "Apache-2.0",
    codecsVersion: "0.1.0",
    typstLicense: "ISC",
  });
  t.after(() => fs.rmSync(fixture, { recursive: true, force: true }));

  const violations = checkSdkBoundaries(fixture);
  assert(
    violations.some((v) => v.startsWith("Cargo.toml:") && v.includes("0.0.4")),
    `expected Cargo.toml version violation, got: ${JSON.stringify(violations)}`,
  );
  assert(
    violations.some(
      (v) => v.startsWith("Cargo.toml:") && v.includes("AGPL-3.0-only"),
    ),
    `expected Cargo.toml license violation, got: ${JSON.stringify(violations)}`,
  );
  assert(
    violations.some(
      (v) => v.startsWith("crates/kdoc-py/Cargo.toml:") && v.includes("0.0.2"),
    ),
    `expected kdoc-py Cargo.toml version violation, got: ${JSON.stringify(violations)}`,
  );
  assert(
    violations.some(
      (v) =>
        v.startsWith("crates/kdoc-py/pyproject.toml:") &&
        v.includes("AGPL-3.0-only"),
    ),
    `expected pyproject.toml license violation, got: ${JSON.stringify(violations)}`,
  );
  assert(
    violations.some(
      (v) =>
        v.startsWith("crates/kdoc-wasm/codecs/package.json:") &&
        v.includes("0.1.0"),
    ),
    `expected codecs WASM version violation, got: ${JSON.stringify(violations)}`,
  );
  assert(
    violations.some(
      (v) =>
        v.startsWith("crates/kdoc-wasm/typst/package.json:") &&
        v.includes("AGPL-3.0-only"),
    ),
    `expected typst WASM license violation, got: ${JSON.stringify(violations)}`,
  );
});
