#!/usr/bin/env node
// Go benchmark regression gate covering all 8 external benchmark packages.
// Enforces hard gates on deterministic allocation metrics (B/op, allocs/op)
// and emits soft warnings + Markdown summary tables for latency (ns/op).
//
// Usage:
//   node scripts/check-go-benchmarks.mjs                  # run & check gate
//   node scripts/check-go-benchmarks.mjs --record         # capture baseline JSON
//   node scripts/check-go-benchmarks.mjs --report-only    # run & print table
//   node scripts/check-go-benchmarks.mjs --input out.txt  # parse saved output
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const repoRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);

export const DEFAULT_BUDGET_PATH = path.join(
  repoRoot,
  "scripts/budgets/go-benchmarks.json",
);

export const BENCH_PACKAGES = [
  "./kdoc",
  "./transfer",
  "./transfer/docx",
  "./transfer/docxroundtrip",
  "./transfer/markdown",
  "./transfer/nativepkg",
  "./transfer/pkgschema",
  "./transfer/reqif",
];

const DEFAULT_BENCHTIME = "200ms";
const DEFAULT_COUNT = 3;
const MODULE_PREFIX = "github.com/jacktea/kdoc";

/**
 * @typedef {{ nsPerOp: number; bytesPerOp: number; allocsPerOp: number }} BenchMetrics
 * @typedef {{
 *   bytesPercent: number;
 *   bytesMinDelta: number;
 *   allocsPercent: number;
 *   allocsMinDelta: number;
 *   nsWarningPercent: number;
 * }} BenchTolerances
 * @typedef {{
 *   _comment?: string;
 *   benchtime?: string;
 *   count?: number;
 *   tolerances: BenchTolerances;
 *   benchmarks: Record<string, BenchMetrics>;
 * }} GoBenchBudget
 */

/** @type {BenchTolerances} */
export const DEFAULT_TOLERANCES = {
  bytesPercent: 0.05,
  bytesMinDelta: 64,
  allocsPercent: 0.05,
  allocsMinDelta: 2,
  nsWarningPercent: 0.25,
};

/**
 * @param {number[]} values
 * @returns {number}
 */
function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  if (sorted.length % 2 === 1) {
    return sorted[mid];
  }
  return (sorted[mid - 1] + sorted[mid]) / 2;
}

/**
 * Parse `go test -run=^$ -bench=. -benchmem` stdout into median metrics per
 * `<relative-pkg>/<BenchmarkName>` key (with trailing `-<GOMAXPROCS>` stripped).
 *
 * @param {string} rawText
 * @returns {Record<string, BenchMetrics>}
 */
export function parseGoBenchOutput(rawText) {
  /** @type {Map<string, { ns: number[]; bytes: number[]; allocs: number[] }>} */
  const buckets = new Map();
  let currentPkg = ".";

  for (const line of rawText.split(/\r?\n/)) {
    const pkgMatch = /^pkg:\s+(\S+)/.exec(line);
    if (pkgMatch) {
      const fullPkg = pkgMatch[1];
      if (fullPkg === MODULE_PREFIX) {
        currentPkg = ".";
      } else if (fullPkg.startsWith(`${MODULE_PREFIX}/`)) {
        currentPkg = `./${fullPkg.slice(MODULE_PREFIX.length + 1)}`;
      } else {
        currentPkg = fullPkg;
      }
      continue;
    }

    const benchMatch =
      /^(Benchmark\S+?)(?:-\d+)?\s+\d+\s+([0-9.]+)\s+ns\/op(?:\s+.*?|\s+)([0-9.]+)\s+B\/op\s+([0-9.]+)\s+allocs\/op\b/.exec(
        line,
      );
    if (!benchMatch) continue;

    const key = `${currentPkg}/${benchMatch[1]}`;
    let bucket = buckets.get(key);
    if (!bucket) {
      bucket = { ns: [], bytes: [], allocs: [] };
      buckets.set(key, bucket);
    }
    bucket.ns.push(Number(benchMatch[2]));
    bucket.bytes.push(Number(benchMatch[3]));
    bucket.allocs.push(Number(benchMatch[4]));
  }

  /** @type {Record<string, BenchMetrics>} */
  const result = {};
  for (const key of Array.from(buckets.keys()).sort((a, b) =>
    a.localeCompare(b),
  )) {
    const bucket = buckets.get(key);
    if (!bucket) continue;
    result[key] = {
      nsPerOp: Math.round(median(bucket.ns) * 100) / 100,
      bytesPerOp: Math.round(median(bucket.bytes) * 100) / 100,
      allocsPerOp: Math.round(median(bucket.allocs) * 100) / 100,
    };
  }
  return result;
}

/**
 * Compute allowed upper bound for a deterministic allocation metric.
 * Zero-allocation baselines stay strictly at 0 to protect zero-alloc fast paths.
 *
 * @param {number} baseline
 * @param {number} percent
 * @param {number} minDelta
 */
function deterministicLimit(baseline, percent, minDelta) {
  if (baseline === 0) return 0;
  return Math.max(baseline * (1 + percent), baseline + minDelta);
}

/**
 * @param {number} current
 * @param {number} baseline
 */
function formatDeltaPct(current, baseline) {
  if (baseline === 0) {
    return current === 0 ? "0%" : "+∞";
  }
  const pct = ((current - baseline) / baseline) * 100;
  const sign = pct >= 0 ? "+" : "";
  return `${sign}${pct.toFixed(1)}%`;
}

/**
 * Compare current benchmark medians against a baseline budget config.
 *
 * @param {Record<string, BenchMetrics>} current
 * @param {GoBenchBudget} baseline
 */
export function evaluateGoBenchmarks(current, baseline) {
  const tolerances = { ...DEFAULT_TOLERANCES, ...baseline.tolerances };
  const baselineKeys = Object.keys(baseline.benchmarks).sort((a, b) =>
    a.localeCompare(b),
  );
  const currentKeys = Object.keys(current).sort((a, b) => a.localeCompare(b));

  /** @type {Array<{ key: string; status: "PASS" | "WARN" | "FAIL" | "MISSING"; baseline: BenchMetrics; current?: BenchMetrics; bytesDelta: string; allocsDelta: string; nsDelta: string }>} */
  const rows = [];
  /** @type {string[]} */
  const failures = [];
  /** @type {string[]} */
  const warnings = [];
  /** @type {string[]} */
  const missing = [];
  /** @type {string[]} */
  const added = currentKeys.filter((k) => !(k in baseline.benchmarks));

  for (const key of baselineKeys) {
    const base = baseline.benchmarks[key];
    const cur = current[key];
    if (!cur) {
      missing.push(key);
      failures.push(`Missing benchmark in current run: ${key}`);
      rows.push({
        key,
        status: "MISSING",
        baseline: base,
        bytesDelta: "-",
        allocsDelta: "-",
        nsDelta: "-",
      });
      continue;
    }

    const bytesLimit = deterministicLimit(
      base.bytesPerOp,
      tolerances.bytesPercent,
      tolerances.bytesMinDelta,
    );
    const allocsLimit = deterministicLimit(
      base.allocsPerOp,
      tolerances.allocsPercent,
      tolerances.allocsMinDelta,
    );
    const nsLimit =
      base.nsPerOp === 0
        ? 0
        : Math.max(
            base.nsPerOp * (1 + tolerances.nsWarningPercent),
            base.nsPerOp + 50,
          );

    let failed = false;
    let warned = false;

    if (cur.bytesPerOp > bytesLimit) {
      failed = true;
      failures.push(
        `${key}: B/op regressed ${base.bytesPerOp} -> ${cur.bytesPerOp} (limit ${bytesLimit.toFixed(1)})`,
      );
    }
    if (cur.allocsPerOp > allocsLimit) {
      failed = true;
      failures.push(
        `${key}: allocs/op regressed ${base.allocsPerOp} -> ${cur.allocsPerOp} (limit ${allocsLimit.toFixed(1)})`,
      );
    }
    if (cur.nsPerOp > nsLimit) {
      warned = true;
      warnings.push(
        `${key}: ns/op slower ${base.nsPerOp} -> ${cur.nsPerOp} (${formatDeltaPct(cur.nsPerOp, base.nsPerOp)}, warning threshold +${Math.round(tolerances.nsWarningPercent * 100)}%)`,
      );
    }

    rows.push({
      key,
      status: failed ? "FAIL" : warned ? "WARN" : "PASS",
      baseline: base,
      current: cur,
      bytesDelta: formatDeltaPct(cur.bytesPerOp, base.bytesPerOp),
      allocsDelta: formatDeltaPct(cur.allocsPerOp, base.allocsPerOp),
      nsDelta: formatDeltaPct(cur.nsPerOp, base.nsPerOp),
    });
  }

  return {
    passed: failures.length === 0,
    rows,
    failures,
    warnings,
    missing,
    added,
  };
}

/**
 * Format evaluation result as a Markdown table suitable for stdout and
 * `$GITHUB_STEP_SUMMARY`.
 *
 * @param {ReturnType<typeof evaluateGoBenchmarks>} evaluation
 * @returns {string}
 */
export function formatGoBenchMarkdown(evaluation) {
  const lines = [
    "### Go Benchmark Gate",
    "",
    "| Benchmark | Status | B/op (base → cur, Δ) | allocs/op (base → cur, Δ) | ns/op (base → cur, Δ) |",
    "| --- | --- | --- | --- | --- |",
  ];
  for (const row of evaluation.rows) {
    if (!row.current) {
      lines.push(
        `| \`${row.key}\` | MISSING | ${row.baseline.bytesPerOp} → - | ${row.baseline.allocsPerOp} → - | ${row.baseline.nsPerOp} → - |`,
      );
      continue;
    }
    lines.push(
      `| \`${row.key}\` | ${row.status} | ${row.baseline.bytesPerOp} → ${row.current.bytesPerOp} (${row.bytesDelta}) | ${row.baseline.allocsPerOp} → ${row.current.allocsPerOp} (${row.allocsDelta}) | ${row.baseline.nsPerOp} → ${row.current.nsPerOp} (${row.nsDelta}) |`,
    );
  }
  if (evaluation.added.length > 0) {
    lines.push(
      "",
      `New untracked benchmarks (${evaluation.added.length}): ${evaluation.added.map((k) => `\`${k}\``).join(", ")}`,
    );
  }
  return lines.join("\n") + "\n";
}

/**
 * @param {string} benchtime
 * @param {number} count
 * @returns {string}
 */
function runGoBenchmarks(benchtime, count) {
  const args = [
    "test",
    "-run=^$",
    "-bench=.",
    "-benchmem",
    `-benchtime=${benchtime}`,
    `-count=${count}`,
    ...BENCH_PACKAGES,
  ];
  const res = spawnSync("go", args, {
    cwd: repoRoot,
    env: { ...process.env, GOTOOLCHAIN: "local", CGO_ENABLED: "0" },
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  if (res.status !== 0) {
    const detail = [res.stdout, res.stderr].filter(Boolean).join("\n");
    throw new Error(`go test -bench failed:\n${detail}`);
  }
  return res.stdout;
}

/** @param {string} text */
function appendStepSummary(text) {
  const summaryPath = process.env.GITHUB_STEP_SUMMARY;
  if (summaryPath) {
    fs.appendFileSync(summaryPath, `\n${text}\n`);
  }
}

function main() {
  const argv = process.argv.slice(2);
  const record = argv.includes("--record");
  const reportOnly = argv.includes("--report-only");
  const inputIdx = argv.indexOf("--input");
  const inputPath = inputIdx !== -1 ? argv[inputIdx + 1] : null;
  const budgetIdx = argv.indexOf("--budget");
  const budgetPath =
    budgetIdx !== -1 ? path.resolve(argv[budgetIdx + 1]) : DEFAULT_BUDGET_PATH;

  /** @type {GoBenchBudget | null} */
  const existingBudget = fs.existsSync(budgetPath)
    ? JSON.parse(fs.readFileSync(budgetPath, "utf8"))
    : null;
  const benchtime = existingBudget?.benchtime ?? DEFAULT_BENCHTIME;
  const count = existingBudget?.count ?? DEFAULT_COUNT;

  const rawOutput = inputPath
    ? fs.readFileSync(path.resolve(inputPath), "utf8")
    : runGoBenchmarks(benchtime, count);
  const current = parseGoBenchOutput(rawOutput);
  const measuredCount = Object.keys(current).length;
  if (measuredCount === 0) {
    console.error("No Go benchmarks were parsed from output.");
    process.exit(1);
  }

  if (record) {
    /** @type {GoBenchBudget} */
    const nextBudget = {
      _comment: `Baseline captured with -benchtime=${benchtime} -count=${count} (median values). Hard gate on B/op and allocs/op; zero-alloc baselines must stay 0; ns/op emits warnings only.`,
      benchtime,
      count,
      tolerances: existingBudget?.tolerances ?? DEFAULT_TOLERANCES,
      benchmarks: current,
    };
    fs.mkdirSync(path.dirname(budgetPath), { recursive: true });
    fs.writeFileSync(budgetPath, JSON.stringify(nextBudget, null, 2) + "\n");
    console.log(
      `Recorded ${measuredCount} Go benchmarks to ${path.relative(repoRoot, budgetPath)}.`,
    );
    return;
  }

  if (reportOnly) {
    const lines = [
      `### Go Benchmarks (${measuredCount} benchmarks, -benchtime=${benchtime} -count=${count})`,
      "",
      "| Benchmark | B/op | allocs/op | ns/op |",
      "| --- | --- | --- | --- |",
      ...Object.entries(current).map(
        ([key, m]) =>
          `| \`${key}\` | ${m.bytesPerOp} | ${m.allocsPerOp} | ${m.nsPerOp} |`,
      ),
    ];
    const md = lines.join("\n") + "\n";
    console.log(md);
    appendStepSummary(md);
    return;
  }

  if (!existingBudget) {
    console.error(
      `Missing baseline budget file: ${path.relative(repoRoot, budgetPath)}. Run with --record first.`,
    );
    process.exit(1);
  }

  const evaluation = evaluateGoBenchmarks(current, existingBudget);
  const markdown = formatGoBenchMarkdown(evaluation);
  console.log(markdown);
  appendStepSummary(markdown);

  for (const warn of evaluation.warnings) {
    if (process.env.GITHUB_ACTIONS === "true") {
      console.log(`::warning title=Go benchmark latency regression::${warn}`);
    } else {
      console.warn(`WARN: ${warn}`);
    }
  }

  if (!evaluation.passed) {
    console.error("Go benchmark gate FAILED:");
    for (const fail of evaluation.failures) {
      console.error(`  - ${fail}`);
    }
    process.exit(1);
  }
  console.log(
    `Go benchmark gate PASSED (${evaluation.rows.length} benchmarks, ${evaluation.warnings.length} ns/op warning(s)).`,
  );
}

if (
  process.argv[1] &&
  pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url
) {
  main();
}
