#!/usr/bin/env node
// Copies the canonical schema/kdoc/schema.json into packages/kdoc-tiptap/dist/schema.json
// so consumers can resolve "@jacktea/kdoc-tiptap/schema.json" offline without duplicating it in git.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repoRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
const src = path.join(repoRoot, "schema/kdoc/schema.json");
const dest = path.join(repoRoot, "packages/kdoc-tiptap/dist/schema.json");

fs.mkdirSync(path.dirname(dest), { recursive: true });
fs.copyFileSync(src, dest);
console.log(
  "copied schema/kdoc/schema.json -> packages/kdoc-tiptap/dist/schema.json",
);
