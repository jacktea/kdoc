#!/usr/bin/env node
// Cross-platform env wrapper for package.json scripts so KEY=VAL assignments
// work identically on bash, cmd.exe, and PowerShell without extra deps.
//
// Usage: node scripts/run-with-env.mjs KEY=VAL [KEY2=VAL2 ...] -- <cmd> [args...]
import { spawnSync } from "node:child_process";

const args = process.argv.slice(2);
const sepIdx = args.indexOf("--");
if (sepIdx === -1 || sepIdx === args.length - 1) {
  console.error(
    "Usage: node scripts/run-with-env.mjs KEY=VAL ... -- <cmd> [args...]",
  );
  process.exit(2);
}

/** @type {NodeJS.ProcessEnv} */
const env = { ...process.env };
for (const pair of args.slice(0, sepIdx)) {
  const eqIdx = pair.indexOf("=");
  if (eqIdx <= 0) {
    console.error(`Invalid env assignment: ${pair}`);
    process.exit(2);
  }
  env[pair.slice(0, eqIdx)] = pair.slice(eqIdx + 1);
}

const cmd = args[sepIdx + 1];
const cmdArgs = args.slice(sepIdx + 2);
const result = spawnSync(cmd, cmdArgs, {
  env,
  stdio: "inherit",
});

if (result.error) {
  console.error(result.error.message);
  process.exit(1);
}
if (result.signal) {
  process.kill(process.pid, result.signal);
}
process.exit(result.status ?? 1);
