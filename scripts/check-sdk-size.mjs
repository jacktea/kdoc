#!/usr/bin/env node
// Frontend SDK bundle size budget gate across the 5 @jacktea/kdoc-* packages.
// Computes gzip bytes (level 9) for built JS, CSS, and total JS+CSS under each
// package's dist/ directory and fails CI when any budget is exceeded.
//
// Usage:
//   node scripts/check-sdk-size.mjs            # check against budgets
//   node scripts/check-sdk-size.mjs --record   # record budgets with headroom
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath, pathToFileURL } from "node:url";

const repoRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);

export const DEFAULT_BUDGET_PATH = path.join(
  repoRoot,
  "scripts/budgets/sdk-size.json",
);

export const SDK_PACKAGES = [
  "kdoc-markdown",
  "kdoc-tiptap",
  "kdoc-renderer",
  "kdoc-diff",
  "kdoc-editor",
];

const DEFAULT_HEADROOM_FACTOR = 1.2;

/**
 * @typedef {{
 *   jsRawBytes: number;
 *   jsGzipBytes: number;
 *   cssRawBytes: number;
 *   cssGzipBytes: number;
 *   totalGzipBytes: number;
 *   assetRawBytes: number;
 *   assetGzipBytes: number;
 *   fileCount: number;
 * }} PackageSizeMetrics
 *
 * @typedef {{
 *   jsGzipBytes: number;
 *   cssGzipBytes: number;
 *   totalGzipBytes: number;
 * }} PackageSizeBudget
 *
 * @typedef {{
 *   _comment?: string;
 *   packages: Record<string, PackageSizeBudget>;
 * }} SdkSizeBudgetConfig
 */

/**
 * @param {string} dir
 * @param {string[]} [out]
 */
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

/**
 * Measure built JS, CSS, and non-JS/CSS runtime asset bytes for one package dist/.
 * Excludes TypeScript declaration files (.d.ts) and source maps (.map).
 *
 * @param {string} distDir
 * @returns {PackageSizeMetrics}
 */
export function measurePackageDist(distDir) {
  if (!fs.existsSync(distDir)) {
    throw new Error(
      `Missing dist directory: ${distDir}. Run pnpm run build:packages first.`,
    );
  }
  let jsRawBytes = 0;
  let jsGzipBytes = 0;
  let cssRawBytes = 0;
  let cssGzipBytes = 0;
  let assetRawBytes = 0;
  let assetGzipBytes = 0;
  let fileCount = 0;

  for (const file of walkFiles(distDir)) {
    if (
      file.endsWith(".d.ts") ||
      file.endsWith(".d.mts") ||
      file.endsWith(".map")
    ) {
      continue;
    }
    const buf = fs.readFileSync(file);
    const gz = zlib.gzipSync(buf, { level: 9 }).length;
    fileCount += 1;

    if (/\.(?:js|mjs|cjs)$/.test(file)) {
      jsRawBytes += buf.length;
      jsGzipBytes += gz;
    } else if (file.endsWith(".css")) {
      cssRawBytes += buf.length;
      cssGzipBytes += gz;
    } else {
      assetRawBytes += buf.length;
      assetGzipBytes += gz;
    }
  }

  return {
    jsRawBytes,
    jsGzipBytes,
    cssRawBytes,
    cssGzipBytes,
    totalGzipBytes: jsGzipBytes + cssGzipBytes,
    assetRawBytes,
    assetGzipBytes,
    fileCount,
  };
}

/**
 * @param {number} measuredBytes
 * @param {number} factor
 */
function budgetWithHeadroom(measuredBytes, factor) {
  if (measuredBytes === 0) return 0;
  const scaled = Math.ceil(measuredBytes * factor);
  return Math.ceil(scaled / 128) * 128;
}

/**
 * @param {number} bytes
 */
function formatKb(bytes) {
  return `${(bytes / 1024).toFixed(2)} KB`;
}

/**
 * Evaluate measured package dist sizes against configured gzip budgets.
 *
 * @param {Record<string, PackageSizeMetrics>} currentByPkg
 * @param {SdkSizeBudgetConfig} budgetConfig
 */
export function evaluateSdkSizes(currentByPkg, budgetConfig) {
  /** @type {Array<{ pkg: string; status: "PASS" | "FAIL"; measured: PackageSizeMetrics; budget: PackageSizeBudget }>} */
  const rows = [];
  /** @type {string[]} */
  const failures = [];

  for (const pkg of Object.keys(budgetConfig.packages)) {
    const budget = budgetConfig.packages[pkg];
    const measured = currentByPkg[pkg];
    if (!measured) {
      failures.push(`${pkg}: missing size measurement`);
      continue;
    }
    let failed = false;
    if (measured.jsGzipBytes > budget.jsGzipBytes) {
      failed = true;
      failures.push(
        `${pkg}: JS gzip ${measured.jsGzipBytes} B exceeds budget ${budget.jsGzipBytes} B`,
      );
    }
    if (measured.cssGzipBytes > budget.cssGzipBytes) {
      failed = true;
      failures.push(
        `${pkg}: CSS gzip ${measured.cssGzipBytes} B exceeds budget ${budget.cssGzipBytes} B`,
      );
    }
    if (measured.totalGzipBytes > budget.totalGzipBytes) {
      failed = true;
      failures.push(
        `${pkg}: Total gzip ${measured.totalGzipBytes} B exceeds budget ${budget.totalGzipBytes} B`,
      );
    }
    rows.push({
      pkg,
      status: failed ? "FAIL" : "PASS",
      measured,
      budget,
    });
  }

  return {
    passed: failures.length === 0,
    rows,
    failures,
  };
}

/**
 * Format evaluation result as a Markdown summary table.
 *
 * @param {ReturnType<typeof evaluateSdkSizes>} evaluation
 * @returns {string}
 */
export function formatSdkSizeMarkdown(evaluation) {
  const lines = [
    "### SDK Bundle Size Gate (gzip level 9)",
    "",
    "| Package | Status | JS gzip / budget | CSS gzip / budget | Total JS+CSS gzip / budget | Assets gzip (info) |",
    "| --- | --- | --- | --- | --- | --- |",
  ];
  for (const row of evaluation.rows) {
    lines.push(
      `| \`@jacktea/${row.pkg}\` | ${row.status} | ${formatKb(row.measured.jsGzipBytes)} / ${formatKb(row.budget.jsGzipBytes)} | ${formatKb(row.measured.cssGzipBytes)} / ${formatKb(row.budget.cssGzipBytes)} | ${formatKb(row.measured.totalGzipBytes)} / ${formatKb(row.budget.totalGzipBytes)} | ${formatKb(row.measured.assetGzipBytes)} |`,
    );
  }
  return lines.join("\n") + "\n";
}

function main() {
  const argv = process.argv.slice(2);
  const record = argv.includes("--record");
  const budgetIdx = argv.indexOf("--budget");
  const budgetPath =
    budgetIdx !== -1 ? path.resolve(argv[budgetIdx + 1]) : DEFAULT_BUDGET_PATH;

  /** @type {Record<string, PackageSizeMetrics>} */
  const currentByPkg = {};
  for (const pkg of SDK_PACKAGES) {
    currentByPkg[pkg] = measurePackageDist(
      path.join(repoRoot, "packages", pkg, "dist"),
    );
  }

  if (record) {
    /** @type {Record<string, PackageSizeBudget>} */
    const packages = {};
    for (const pkg of SDK_PACKAGES) {
      const m = currentByPkg[pkg];
      packages[pkg] = {
        jsGzipBytes: budgetWithHeadroom(m.jsGzipBytes, DEFAULT_HEADROOM_FACTOR),
        cssGzipBytes: budgetWithHeadroom(
          m.cssGzipBytes,
          DEFAULT_HEADROOM_FACTOR,
        ),
        totalGzipBytes: budgetWithHeadroom(
          m.totalGzipBytes,
          DEFAULT_HEADROOM_FACTOR,
        ),
      };
    }
    /** @type {SdkSizeBudgetConfig} */
    const nextConfig = {
      _comment:
        "Gzip level-9 budgets (+20% headroom rounded up to 128 B) for packages/*/dist excluding .d.ts and .map. Note: M1.3 will recalibrate kdoc-markdown and kdoc-tiptap budgets after merging.",
      packages,
    };
    fs.mkdirSync(path.dirname(budgetPath), { recursive: true });
    fs.writeFileSync(budgetPath, JSON.stringify(nextConfig, null, 2) + "\n");
    console.log(
      `Recorded SDK size budgets to ${path.relative(repoRoot, budgetPath)}.`,
    );
    console.log(
      formatSdkSizeMarkdown(evaluateSdkSizes(currentByPkg, nextConfig)),
    );
    return;
  }

  if (!fs.existsSync(budgetPath)) {
    console.error(
      `Missing SDK size budget file: ${path.relative(repoRoot, budgetPath)}. Run with --record first.`,
    );
    process.exit(1);
  }

  /** @type {SdkSizeBudgetConfig} */
  const budgetConfig = JSON.parse(fs.readFileSync(budgetPath, "utf8"));
  const evaluation = evaluateSdkSizes(currentByPkg, budgetConfig);
  const markdown = formatSdkSizeMarkdown(evaluation);
  console.log(markdown);

  if (process.env.GITHUB_STEP_SUMMARY) {
    fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, `\n${markdown}\n`);
  }

  if (!evaluation.passed) {
    console.error("SDK bundle size gate FAILED:");
    for (const fail of evaluation.failures) {
      console.error(`  - ${fail}`);
    }
    process.exit(1);
  }
  console.log(
    `SDK bundle size gate PASSED (${evaluation.rows.length} packages).`,
  );
}

if (
  process.argv[1] &&
  pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url
) {
  main();
}
