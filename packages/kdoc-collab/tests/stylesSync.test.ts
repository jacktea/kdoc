import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { KDOC_COLLAB_SHADOW_CSS } from "../src/shadowCss.ts";

test("KDOC_COLLAB_SHADOW_CSS stays strictly in sync with src/styles.css", () => {
  const stylesCss = readFileSync(
    new URL("../src/styles.css", import.meta.url),
    "utf8",
  );
  assert.equal(KDOC_COLLAB_SHADOW_CSS.trim(), stylesCss.trim());
});
