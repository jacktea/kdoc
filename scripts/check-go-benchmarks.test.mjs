import { test } from "node:test";
import assert from "node:assert/strict";
import {
  BENCH_PACKAGES,
  evaluateGoBenchmarks,
  formatGoBenchMarkdown,
  parseGoBenchOutput,
} from "./check-go-benchmarks.mjs";

const SAMPLE_OUTPUT = [
  "goos: darwin",
  "goarch: arm64",
  "pkg: github.com/jacktea/kdoc/kdoc",
  "BenchmarkValidate/Medium-12   1000   1000 ns/op   500 B/op   10 allocs/op",
  "BenchmarkValidate/Medium-12   1000   1200 ns/op   520 B/op   12 allocs/op",
  "BenchmarkValidate/Medium-12   1000   1100 ns/op   510 B/op   11 allocs/op",
  "BenchmarkNormalizeArrays/AlreadyNormalizedLarge-12   2000   100 ns/op   0 B/op   0 allocs/op",
  "PASS",
  "ok  \tgithub.com/jacktea/kdoc/kdoc\t1.234s",
  "pkg: github.com/jacktea/kdoc/transfer/docx",
  "BenchmarkParse/Simple-12   500   2000.5 ns/op   4096 B/op   30 allocs/op",
  "BenchmarkExport/Rich-12   100   12500 ns/op   63.86 MB/s   8192 B/op   42 allocs/op",
  "PASS",
  "ok  \tgithub.com/jacktea/kdoc/transfer/docx\t0.812s",
].join("\n");

test("BENCH_PACKAGES covers all 8 Go benchmark packages", () => {
  assert.deepEqual(BENCH_PACKAGES, [
    "./kdoc",
    "./transfer",
    "./transfer/docx",
    "./transfer/docxroundtrip",
    "./transfer/markdown",
    "./transfer/nativepkg",
    "./transfer/pkgschema",
    "./transfer/reqif",
  ]);
});

test("parseGoBenchOutput computes medians and normalizes package/GOMAXPROCS keys", () => {
  const parsed = parseGoBenchOutput(SAMPLE_OUTPUT);
  assert.deepEqual(parsed["./kdoc/BenchmarkValidate/Medium"], {
    nsPerOp: 1100,
    bytesPerOp: 510,
    allocsPerOp: 11,
  });
  assert.deepEqual(
    parsed["./kdoc/BenchmarkNormalizeArrays/AlreadyNormalizedLarge"],
    {
      nsPerOp: 100,
      bytesPerOp: 0,
      allocsPerOp: 0,
    },
  );
  assert.deepEqual(parsed["./transfer/docx/BenchmarkParse/Simple"], {
    nsPerOp: 2000.5,
    bytesPerOp: 4096,
    allocsPerOp: 30,
  });
  assert.deepEqual(parsed["./transfer/docx/BenchmarkExport/Rich"], {
    nsPerOp: 12500,
    bytesPerOp: 8192,
    allocsPerOp: 42,
  });
});

test("evaluateGoBenchmarks enforces hard gates on B/op and allocs/op and warns only on ns/op", () => {
  const baseline = {
    tolerances: {
      bytesPercent: 0.05,
      bytesMinDelta: 64,
      allocsPercent: 0.05,
      allocsMinDelta: 2,
      nsWarningPercent: 0.25,
    },
    benchmarks: {
      "./kdoc/BenchmarkValidate/Medium": {
        nsPerOp: 1000,
        bytesPerOp: 1000,
        allocsPerOp: 100,
      },
      "./kdoc/BenchmarkZero": {
        nsPerOp: 100,
        bytesPerOp: 0,
        allocsPerOp: 0,
      },
    },
  };

  // ns/op spikes +80%, B/op and allocs/op within tolerance -> passes with warning.
  const warnOnly = evaluateGoBenchmarks(
    {
      "./kdoc/BenchmarkValidate/Medium": {
        nsPerOp: 1800,
        bytesPerOp: 1040,
        allocsPerOp: 104,
      },
      "./kdoc/BenchmarkZero": {
        nsPerOp: 120,
        bytesPerOp: 0,
        allocsPerOp: 0,
      },
    },
    baseline,
  );
  assert.equal(warnOnly.passed, true);
  assert.equal(warnOnly.failures.length, 0);
  assert.equal(warnOnly.warnings.length, 1);
  assert.match(warnOnly.warnings[0], /BenchmarkValidate\/Medium/);
  assert.match(formatGoBenchMarkdown(warnOnly), /\| Benchmark \|/);

  // B/op exceeds +5% and min delta -> fails.
  const bytesFail = evaluateGoBenchmarks(
    {
      "./kdoc/BenchmarkValidate/Medium": {
        nsPerOp: 1000,
        bytesPerOp: 1100,
        allocsPerOp: 100,
      },
      "./kdoc/BenchmarkZero": {
        nsPerOp: 100,
        bytesPerOp: 0,
        allocsPerOp: 0,
      },
    },
    baseline,
  );
  assert.equal(bytesFail.passed, false);
  assert.equal(bytesFail.failures.length, 1);
  assert.match(bytesFail.failures[0], /B\/op/);

  // Zero-alloc baseline must stay zero.
  const zeroAllocFail = evaluateGoBenchmarks(
    {
      "./kdoc/BenchmarkValidate/Medium": {
        nsPerOp: 1000,
        bytesPerOp: 1000,
        allocsPerOp: 100,
      },
      "./kdoc/BenchmarkZero": {
        nsPerOp: 100,
        bytesPerOp: 16,
        allocsPerOp: 1,
      },
    },
    baseline,
  );
  assert.equal(zeroAllocFail.passed, false);
  assert.equal(zeroAllocFail.failures.length, 2);

  // Missing baseline benchmark fails.
  const missingFail = evaluateGoBenchmarks(
    {
      "./kdoc/BenchmarkValidate/Medium": {
        nsPerOp: 1000,
        bytesPerOp: 1000,
        allocsPerOp: 100,
      },
    },
    baseline,
  );
  assert.equal(missingFail.passed, false);
  assert.deepEqual(missingFail.missing, ["./kdoc/BenchmarkZero"]);
});
