import type { KdocHistoryController, KdocHistoryStrategy } from "./types.ts";

function resolveExternalHistoryController(
  strategy: KdocHistoryStrategy | undefined,
): KdocHistoryController | null {
  return strategy &&
    typeof strategy === "object" &&
    strategy.mode === "external"
    ? strategy.controller
    : null;
}

export function runHistoryCommand(
  strategy: KdocHistoryStrategy | undefined,
  action: "undo" | "redo",
  fallback: () => boolean,
  options?: { forShortcut?: boolean },
): boolean {
  if (strategy === "disabled") return false;
  if (
    strategy &&
    typeof strategy === "object" &&
    strategy.mode === "external"
  ) {
    if (options?.forShortcut && strategy.bindShortcuts === false) return false;
    return strategy.controller[action]() !== false;
  }
  return fallback();
}

export function queryHistoryCapability(
  strategy: KdocHistoryStrategy | undefined,
  capability: "canUndo" | "canRedo" | "clearHistory",
  fallback: () => boolean,
): boolean {
  if (strategy === "disabled") return false;
  const external = resolveExternalHistoryController(strategy);
  if (external) {
    return external[capability]?.() ?? false;
  }
  return fallback();
}
