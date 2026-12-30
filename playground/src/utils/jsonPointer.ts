import type { AdapterIssue } from "@jacktea/kdoc-tiptap";

export type ValidationLayer = "structural" | "integrity" | "authoring";

const AUTHORING_CODES: ReadonlySet<string> = new Set([
  "nested_table",
  "nested_tabs",
  "nested_columns",
  "columns_in_table",
  "max_nesting_depth",
]);

export function classifyIssueLayer(
  issue: Pick<AdapterIssue, "code" | "message">,
): ValidationLayer {
  if (
    AUTHORING_CODES.has(issue.code) ||
    /documentRef must carry a non-empty blockId/i.test(issue.message)
  ) {
    return "authoring";
  }
  if (
    issue.code === "duplicate_id" ||
    /document\s*link|occurrenceId|occurrence/i.test(issue.message)
  ) {
    return "integrity";
  }
  return "structural";
}

export function unescapeJsonPointerToken(token: string): string {
  return token.replace(/~1/g, "/").replace(/~0/g, "~");
}

export function findJsonPointerLine(jsonText: string, pointer: string): number {
  if (!pointer || pointer === "/") return 1;
  const targetTokens = pointer
    .replace(/^\//, "")
    .split("/")
    .map(unescapeJsonPointerToken);

  const lineStarts: number[] = [0];
  for (let i = 0; i < jsonText.length; i += 1) {
    if (jsonText[i] === "\n") lineStarts.push(i + 1);
  }
  const offsetToLine = (offset: number): number => {
    let low = 0;
    let high = lineStarts.length - 1;
    while (low <= high) {
      const mid = (low + high) >> 1;
      if (lineStarts[mid] <= offset) low = mid + 1;
      else high = mid - 1;
    }
    return Math.max(1, high + 1);
  };

  let pos = 0;
  const len = jsonText.length;
  const skipWs = () => {
    while (pos < len) {
      const ch = jsonText[pos];
      if (ch === " " || ch === "\t" || ch === "\r" || ch === "\n") pos += 1;
      else break;
    }
  };
  const parseString = (): { value: string; start: number } | null => {
    skipWs();
    if (jsonText[pos] !== '"') return null;
    const start = pos;
    pos += 1;
    let raw = "";
    while (pos < len) {
      const ch = jsonText[pos];
      if (ch === "\\") {
        if (pos + 1 >= len) return null;
        raw += ch + jsonText[pos + 1];
        pos += 2;
        continue;
      }
      if (ch === '"') {
        pos += 1;
        try {
          return { value: JSON.parse(`"${raw}"`) as string, start };
        } catch {
          return null;
        }
      }
      raw += ch;
      pos += 1;
    }
    return null;
  };
  const skipPrimitive = (): boolean => {
    skipWs();
    const start = pos;
    while (pos < len) {
      const ch = jsonText[pos];
      if (
        ch === "," ||
        ch === "}" ||
        ch === "]" ||
        ch === " " ||
        ch === "\t" ||
        ch === "\r" ||
        ch === "\n"
      ) {
        break;
      }
      pos += 1;
    }
    return pos > start;
  };

  let bestLine = 1;
  let matchedDepth = 0;
  const visit = (depth: number, matchesPrefix: boolean): boolean => {
    skipWs();
    if (pos >= len) return false;
    const containerStart = pos;
    const ch = jsonText[pos];
    if (matchesPrefix && depth > matchedDepth) {
      matchedDepth = depth;
      bestLine = offsetToLine(containerStart);
    }
    if (ch === "{") {
      pos += 1;
      skipWs();
      if (jsonText[pos] === "}") {
        pos += 1;
        return true;
      }
      while (pos < len) {
        const keyToken = parseString();
        if (!keyToken) return false;
        skipWs();
        if (jsonText[pos] !== ":") return false;
        pos += 1;
        const isKeyMatch =
          matchesPrefix &&
          depth < targetTokens.length &&
          keyToken.value === targetTokens[depth];
        if (isKeyMatch) {
          if (depth + 1 > matchedDepth) {
            matchedDepth = depth + 1;
            bestLine = offsetToLine(keyToken.start);
          }
          if (depth + 1 === targetTokens.length) {
            bestLine = offsetToLine(keyToken.start);
            return true;
          }
        }
        if (!visit(depth + 1, isKeyMatch)) return false;
        if (isKeyMatch && matchedDepth >= targetTokens.length) return true;
        skipWs();
        if (jsonText[pos] === ",") {
          pos += 1;
          continue;
        }
        if (jsonText[pos] === "}") {
          pos += 1;
          return true;
        }
        return false;
      }
      return false;
    }
    if (ch === "[") {
      pos += 1;
      skipWs();
      if (jsonText[pos] === "]") {
        pos += 1;
        return true;
      }
      let index = 0;
      while (pos < len) {
        skipWs();
        const itemStart = pos;
        const isIdxMatch =
          matchesPrefix &&
          depth < targetTokens.length &&
          String(index) === targetTokens[depth];
        if (isIdxMatch && depth + 1 > matchedDepth) {
          matchedDepth = depth + 1;
          bestLine = offsetToLine(itemStart);
        }
        if (isIdxMatch && depth + 1 === targetTokens.length) {
          bestLine = offsetToLine(itemStart);
          return true;
        }
        if (!visit(depth + 1, isIdxMatch)) return false;
        if (isIdxMatch && matchedDepth >= targetTokens.length) return true;
        index += 1;
        skipWs();
        if (jsonText[pos] === ",") {
          pos += 1;
          continue;
        }
        if (jsonText[pos] === "]") {
          pos += 1;
          return true;
        }
        return false;
      }
      return false;
    }
    if (ch === '"') {
      return parseString() !== null;
    }
    return skipPrimitive();
  };

  visit(0, true);
  return bestLine;
}
