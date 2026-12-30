import YAML from "yaml";

/** Parse a YAML (or JSON) document string into plain JS values using the shared `yaml` dependency. */
export function parseYamlDocument(input: string): unknown {
  return YAML.parse(input, { maxAliasCount: 100 });
}
