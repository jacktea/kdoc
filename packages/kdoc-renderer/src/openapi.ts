// Pure-TS OpenAPI 3.0/3.1 JSON & YAML parser and apiRef resolver for the shared renderer.
// Reuses @jacktea/kdoc-markdown's parseYamlDocument so kdoc-renderer adds zero new dependencies.

import { parseYamlDocument } from "@jacktea/kdoc-markdown";
import type {
  KdocApiRefParameter,
  KdocApiRefResolution,
  KdocApiRefResponse,
} from "./context.ts";

const HTTP_METHODS = [
  "get",
  "post",
  "put",
  "patch",
  "delete",
  "head",
  "options",
  "trace",
] as const;

const MAX_REF_DEPTH = 32;
const MAX_INPUT_BYTES = 16 * 1024 * 1024;

export interface ParsedOpenApiOperation {
  operationId: string;
  method: string;
  path: string;
  summary?: string;
  description?: string;
  deprecated?: boolean;
  tags?: string[];
  parameters?: KdocApiRefParameter[];
  responses?: KdocApiRefResponse[];
}

export interface ParsedOpenApiSpec {
  openapi: string;
  title: string;
  version?: string;
  description?: string;
  operations: ParsedOpenApiOperation[];
  byOperationId: Record<string, ParsedOpenApiOperation>;
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function readString(
  obj: Record<string, unknown>,
  key: string,
): string | undefined {
  const val = obj[key];
  return typeof val === "string" && val.trim() ? val.trim() : undefined;
}

function resolveLocalRef(
  root: Record<string, unknown>,
  value: unknown,
  seen: Set<string>,
  depth: number,
): unknown {
  if (depth > MAX_REF_DEPTH) {
    throw new Error(`OpenAPI $ref nesting exceeded max depth ${MAX_REF_DEPTH}`);
  }
  if (!isPlainRecord(value) || typeof value.$ref !== "string") {
    return value;
  }
  const ref = value.$ref.trim();
  if (!ref.startsWith("#/")) {
    throw new Error(`External or non-local OpenAPI $ref is forbidden: ${ref}`);
  }
  if (seen.has(ref)) {
    throw new Error(`Cyclic OpenAPI $ref detected: ${ref}`);
  }
  seen.add(ref);
  try {
    let cur: unknown = root;
    for (const token of ref.slice(2).split("/")) {
      const key = token.replace(/~1/g, "/").replace(/~0/g, "~");
      if (!isPlainRecord(cur) || !Object.hasOwn(cur, key)) {
        throw new Error(`Unresolvable OpenAPI $ref: ${ref}`);
      }
      cur = cur[key];
    }
    return resolveLocalRef(root, cur, seen, depth + 1);
  } finally {
    seen.delete(ref);
  }
}

function extractParameters(
  root: Record<string, unknown>,
  raw: unknown,
): KdocApiRefParameter[] {
  if (!Array.isArray(raw)) return [];
  const out: KdocApiRefParameter[] = [];
  for (const item of raw) {
    const resolved = resolveLocalRef(root, item, new Set(), 0);
    if (!isPlainRecord(resolved)) continue;
    const name = readString(resolved, "name");
    const loc = readString(resolved, "in") ?? "";
    if (!name) continue;
    let schemaType: string | undefined;
    if (resolved.schema !== undefined) {
      const schema = resolveLocalRef(root, resolved.schema, new Set(), 0);
      if (isPlainRecord(schema)) {
        schemaType = readString(schema, "type");
      }
    }
    out.push({
      name,
      in: loc,
      ...(resolved.required === true ? { required: true } : {}),
      ...(schemaType ? { schemaType } : {}),
      ...(readString(resolved, "description")
        ? { description: readString(resolved, "description") }
        : {}),
    });
  }
  return out;
}

function mergeParameters(
  shared: KdocApiRefParameter[],
  specific: KdocApiRefParameter[],
): KdocApiRefParameter[] {
  if (shared.length === 0) return specific;
  if (specific.length === 0) return shared;
  const out = [...shared];
  const byKey = new Map(out.map((p, idx) => [`${p.in}:${p.name}`, idx]));
  for (const param of specific) {
    const key = `${param.in}:${param.name}`;
    const existing = byKey.get(key);
    if (existing !== undefined) out[existing] = param;
    else {
      byKey.set(key, out.length);
      out.push(param);
    }
  }
  return out;
}

function extractResponses(
  root: Record<string, unknown>,
  raw: unknown,
): KdocApiRefResponse[] {
  if (!isPlainRecord(raw)) return [];
  const out: KdocApiRefResponse[] = [];
  for (const status of Object.keys(raw).sort()) {
    const resolved = resolveLocalRef(root, raw[status], new Set(), 0);
    const description = isPlainRecord(resolved)
      ? readString(resolved, "description")
      : undefined;
    out.push({
      status,
      ...(description ? { description } : {}),
    });
  }
  return out;
}

/** Parse an OpenAPI 3.0/3.1 specification (JSON string, YAML string, or plain object). */
export function parseOpenApiSpec(
  input: string | Record<string, unknown>,
): ParsedOpenApiSpec {
  let root: unknown = input;
  if (typeof input === "string") {
    if (input.length > MAX_INPUT_BYTES) {
      throw new Error(
        `OpenAPI specification exceeds max size (${MAX_INPUT_BYTES} bytes)`,
      );
    }
    const trimmed = input.trim();
    if (!trimmed) throw new Error("OpenAPI specification input is empty");
    root = trimmed.startsWith("{")
      ? JSON.parse(trimmed)
      : parseYamlDocument(trimmed);
  }
  if (!isPlainRecord(root)) {
    throw new Error("OpenAPI specification root must be an object");
  }
  const openapi = readString(root, "openapi");
  if (!openapi || !openapi.startsWith("3.")) {
    throw new Error(
      `Unsupported or missing OpenAPI version: ${openapi ?? "(missing)"}`,
    );
  }
  const info = isPlainRecord(root.info) ? root.info : {};
  const title = readString(info, "title") ?? "API Specification";
  const version = readString(info, "version");
  const description = readString(info, "description");
  const pathsObj = isPlainRecord(root.paths) ? root.paths : {};

  const operations: ParsedOpenApiOperation[] = [];
  const byOperationId: Record<string, ParsedOpenApiOperation> = {};

  for (const pathKey of Object.keys(pathsObj).sort()) {
    const pathItem = resolveLocalRef(root, pathsObj[pathKey], new Set(), 0);
    if (!isPlainRecord(pathItem)) continue;
    const sharedParams = extractParameters(root, pathItem.parameters);

    for (const method of HTTP_METHODS) {
      if (!(method in pathItem)) continue;
      const opObj = resolveLocalRef(root, pathItem[method], new Set(), 0);
      if (!isPlainRecord(opObj)) continue;
      const operationId = readString(opObj, "operationId") ?? "";
      const summary = readString(opObj, "summary");
      const opDesc = readString(opObj, "description");
      const deprecated = opObj.deprecated === true;
      const tags = Array.isArray(opObj.tags)
        ? opObj.tags.filter(
            (t): t is string => typeof t === "string" && t.trim().length > 0,
          )
        : [];
      const parameters = mergeParameters(
        sharedParams,
        extractParameters(root, opObj.parameters),
      );
      const responses = extractResponses(root, opObj.responses);
      const parsed: ParsedOpenApiOperation = {
        operationId,
        method: method.toUpperCase(),
        path: pathKey,
        ...(summary ? { summary } : {}),
        ...(opDesc ? { description: opDesc } : {}),
        ...(deprecated ? { deprecated: true } : {}),
        ...(tags.length > 0 ? { tags } : {}),
        ...(parameters.length > 0 ? { parameters } : {}),
        ...(responses.length > 0 ? { responses } : {}),
      };
      operations.push(parsed);
      if (operationId) byOperationId[operationId] = parsed;
    }
  }

  return {
    openapi,
    title,
    ...(version ? { version } : {}),
    ...(description ? { description } : {}),
    operations,
    byOperationId,
  };
}

/**
 * Create a synchronous `resolveApiRef` lookup backed by one or more parsed OpenAPI specs.
 * Compatible with `KdocRenderContext.resolveApiRef` and `KdocPreviewHostLike.apiRefs.resolve`.
 */
export function createOpenApiRefResolver(
  specs: Record<string, ParsedOpenApiSpec | string | Record<string, unknown>>,
): (
  apiDefinitionId: string,
  operationId?: string,
) => KdocApiRefResolution | null {
  const parsedSpecs = new Map<string, ParsedOpenApiSpec>();
  for (const [id, spec] of Object.entries(specs)) {
    const parsed =
      typeof spec === "object" &&
      spec !== null &&
      "byOperationId" in spec &&
      "operations" in spec
        ? (spec as ParsedOpenApiSpec)
        : parseOpenApiSpec(spec as string | Record<string, unknown>);
    parsedSpecs.set(id, parsed);
  }
  return (apiDefinitionId, operationId) => {
    const spec = parsedSpecs.get(apiDefinitionId);
    if (!spec) return null;
    if (!operationId) {
      return {
        apiDefinitionId,
        operationId: "",
        apiName: spec.title,
        ...(spec.version ? { version: spec.version } : {}),
        ...(spec.description ? { description: spec.description } : {}),
      };
    }
    const op = spec.byOperationId[operationId];
    if (!op) return null;
    return {
      apiDefinitionId,
      operationId: op.operationId,
      apiName: spec.title,
      method: op.method,
      path: op.path,
      ...(op.summary ? { summary: op.summary } : {}),
      ...(op.description ? { description: op.description } : {}),
      ...(op.deprecated ? { deprecated: true } : {}),
      ...(op.tags ? { tags: op.tags } : {}),
      ...(spec.version ? { version: spec.version } : {}),
      ...(op.parameters ? { parameters: op.parameters } : {}),
      ...(op.responses ? { responses: op.responses } : {}),
    };
  };
}
