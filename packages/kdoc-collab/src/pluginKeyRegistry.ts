import { PluginKey } from "@tiptap/pm/state";

const PLUGIN_KEY_REGISTRY_SYMBOL = Symbol.for(
  "@jacktea/kdoc-collab/pluginKeyRegistry",
);

function getRegistry(): Map<string, PluginKey<unknown>> {
  const g = globalThis as Record<symbol, unknown>;
  let map = g[PLUGIN_KEY_REGISTRY_SYMBOL] as
    Map<string, PluginKey<unknown>> | undefined;
  if (!map) {
    map = new Map<string, PluginKey<unknown>>();
    g[PLUGIN_KEY_REGISTRY_SYMBOL] = map;
  }
  return map;
}

/**
 * 返回跨 HMR / 双重模块求值共享的 ProseMirror `PluginKey` 单例。
 */
export function getSharedPluginKey<T = unknown>(name: string): PluginKey<T> {
  const registry = getRegistry();
  const existing = registry.get(name);
  if (existing) return existing as PluginKey<T>;
  const created = new PluginKey<T>(name);
  registry.set(name, created as unknown as PluginKey<unknown>);
  return created;
}
