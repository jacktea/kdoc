export type PlaygroundTab =
  | "editor"
  | "json"
  | "diff"
  | "collab"
  | "permissions"
  | "custom-blocks"
  | "convert"
  | "docs";

export const PLAYGROUND_TABS: readonly PlaygroundTab[] = [
  "editor",
  "json",
  "diff",
  "collab",
  "permissions",
  "custom-blocks",
  "convert",
  "docs",
];

const TAB_SET: ReadonlySet<string> = new Set(PLAYGROUND_TABS);

export function parseHashRoute(hash: string): PlaygroundTab {
  const cleaned = hash.replace(/^#\/?/, "").split("?")[0]?.trim().toLowerCase();
  if (cleaned && TAB_SET.has(cleaned)) {
    return cleaned as PlaygroundTab;
  }
  return "editor";
}

export function parseDocsSectionFromHash(hash: string): string | null {
  const queryIndex = hash.indexOf("?");
  if (queryIndex < 0) return null;
  const params = new URLSearchParams(hash.slice(queryIndex + 1));
  const section = params.get("section")?.trim();
  return section ? section : null;
}

export function formatHashRoute(
  tab: PlaygroundTab,
  section?: string | null,
): string {
  if (tab === "docs" && section) {
    return `#docs?section=${encodeURIComponent(section)}`;
  }
  return `#${tab}`;
}
