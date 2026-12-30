// Minimal Node ESM loader hook that transpiles .ts/.tsx/.mts/.cts test and
// source files via the workspace TypeScript compiler so Node 20.19+ LTS (which
// lacks --experimental-strip-types) can execute the SDK unit test suites.
import fs from "node:fs";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const TS_EXT_RE = /\.(?:ts|tsx|mts|cts)$/;

/**
 * @param {string} url
 * @param {{ conditions?: string[]; format?: string | null; importAttributes?: Record<string, string> }} context
 * @param {(url: string, context?: unknown) => Promise<{ format?: string | null; shortCircuit?: boolean; source?: string | ArrayBufferView }>} nextLoad
 */
export async function load(url, context, nextLoad) {
  if (!url.startsWith("file:")) {
    return nextLoad(url, context);
  }
  const parsed = new URL(url);
  if (
    !TS_EXT_RE.test(parsed.pathname) ||
    parsed.pathname.endsWith(".d.ts") ||
    parsed.pathname.includes("/node_modules/")
  ) {
    return nextLoad(url, context);
  }

  const filePath = fileURLToPath(url);
  const raw = fs.readFileSync(filePath, "utf8");
  const isCommonJs = parsed.pathname.endsWith(".cts");
  const isTsx = parsed.pathname.endsWith(".tsx");

  const transpiled = ts.transpileModule(raw, {
    fileName: filePath,
    compilerOptions: {
      module: isCommonJs ? ts.ModuleKind.CommonJS : ts.ModuleKind.ESNext,
      target: ts.ScriptTarget.ES2022,
      moduleResolution: ts.ModuleResolutionKind.Bundler,
      jsx: isTsx ? ts.JsxEmit.ReactJSX : undefined,
      inlineSourceMap: true,
      inlineSources: false,
      verbatimModuleSyntax: false,
      esModuleInterop: true,
    },
  });

  return {
    format: isCommonJs ? "commonjs" : "module",
    shortCircuit: true,
    source: transpiled.outputText,
  };
}
