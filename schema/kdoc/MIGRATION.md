# KDoc Migration Boundary

Current KDoc version is **1**, matching `schema.json#/properties/version/const`.
This interface operates on decoded JSON values: it does not read or write
storage, create WorkingCopies, revisions, or publications, and does not accept
editor state. TS uses the repository's checkJs/noEmit convention; Go accepts
values decoded with `encoding/json.Unmarshal` into `any` (numbers are
`float64`). Parsing invalid JSON is the caller's responsibility. Arbitrary JS
objects, Go structs, cyclic values, and application metadata are outside this
input contract.

## Interfaces

- TS: `CURRENT_VERSION`, `createKDocMigrator`, `runMigrationMatrix`, and
  `checkMigrationContract` in
  [scripts/kdoc-migration.mjs](../../scripts/kdoc-migration.mjs).
  `createKDocMigrator()` returns `{ currentVersion, migrate(input) }`. The
  default loads the formal schema; an explicit schema argument is available for
  tests.
- Go: `CurrentVersion`, `NewMigrator`, and `Migrate` in
  [kdoc/migration.go](../../kdoc/migration.go). `NewMigrator(schema)` returns
  `(*Migrator, error)`; `Migrate(input)` returns `MigrationResult`.
- Both implementations fail closed if the schema version disagrees with the
  current-version constant.

Both return `{ status, document, issues }`; every issue has
`{ path, code, message }`. `document` is `null` on every failure and an
independent JSON tree on success. Callers must branch on `status` before using
the output. Migration never mutates its input.

## Ordered dispatch

The first applicable row wins. Later checks do not run after a failure.

| Input condition                                                                   | Status                | Issue path / code / message                                                           |
| --------------------------------------------------------------------------------- | --------------------- | ------------------------------------------------------------------------------------- |
| Root is not a JSON object                                                         | `invalid`             | `""` / `invalid_kdoc` / `expected KDoc document object`                               |
| Root `schema` is missing or not `kdoc`                                            | `invalid`             | `/schema` / `invalid_kdoc` / `expected KDoc schema 'kdoc'`                            |
| `version` is missing, not numeric, not an integer, or outside 1..9007199254740991 | `invalid`             | `/version` / `invalid_version` / `version must be a positive safe integer`            |
| Positive safe integer version other than 1                                        | `unsupported_version` | `/version` / `unsupported_version` / `unsupported KDoc version; current version is 1` |
| V1 fails the existing structural or semantic validator                            | `invalid`             | Exact validator issues, including its layer ordering                                  |
| V1 passes both validator layers                                                   | `current`             | `issues=[]`, complete JSON value preserved                                            |

Version strings are not coerced, absent versions are not assumed, and future
version bodies are not interpreted using V1. A future body may contain unknown
data; it receives no partial output, and the original input remains intact. An
unknown node or property under V1 is rejected rather than dropped. Tiptap JSON
has no KDoc envelope and fails; this interface does not implement an editor
adapter.

Current-version processing preserves stable IDs, content order, text/Marks,
reference IDs, exact Snippet revisions, and the distinction between absent,
empty, and nonempty `altText`. It adds no defaults and filters no nodes. Output
containers do not alias input containers; callers can edit output without
changing the source. Re-entry on valid current output is semantically
idempotent. Preservation means JSON value equality, not original whitespace or
object key order.

## V1 additive extensions

KDoc V1 has been extended additively without a version bump. The current
format includes:

- `paragraph`/`heading` optional `align`, `indent`, and heading `numbering` /
  `numberingStart` attributes;
- the closed `textStyle` mark (`color` 6-digit hex, `fontSize` integer 10..72);
- optional presentation-only `image` attributes: `width`/`height` (integer px
  1..2000) and `align` (`left`/`center`/`right`);
- optional `tableCell`/`tableHeader` display attributes: `colspan`/`rowspan`
  (1..1000), `colwidth` (non-empty resolved px array, one entry per spanned
  column, no null entries), `backgroundColor` (6-digit hex),
  `backgroundOpacity` (1..100), and four-side border attributes (`borderStyle`,
  `borderWidth`, `borderColor`, `borderOpacity`);
- optional `table.attrs` with the same four outer-border fields;
- optional `highlight` attrs (`color` 6-digit hex, `opacity` 1..100); a
  highlight without `attrs` keeps its consumer-controlled default style;
- the closed `documentLink` mark (`occurrenceId`, `documentId`, optional
  `blockId`), with occurrence consistency checked after structural validation;
- closed `sub` and `sup` marks (no `attrs`);
- optional `tableCell`/`tableHeader` `align` (`left`/`center`/`right`);
- optional `codeBlock` `showLineNumbers` (boolean) and `highlightLines`
  (1..200 integers in `1..100000`, without `uniqueItems`);
- additional closed `embed` providers: `figma`, `bilibili`, and `codesandbox`
  (see [ADR-0003](../../docs/adr/0003-kdoc-schema-evolution.md)).

These additions are still **version 1**: the envelope, all pre-existing nodes/
attrs/marks, and every dispatch rule above are unchanged. There is no source
schema or transformation step, so `migrate(v1 → current)` copies the document
as-is.

- Documents authored before the extensions remain valid and value-equal through
  migration and re-entry.
- The extensions add no defaults: missing `align`/`indent` is not rewritten to
  `left`/`0`, missing image dimensions/alignment is not rewritten, a table cell
  without attrs is never augmented with span/width/color/border values, and a
  table without border attrs is not given a default border record.
- New attributes and marks are preserved as ordinary JSON value equality; they
  are not normalized, merged, or reordered by migration. Image/table display
  attributes do not change asset resolution or document structure. Border and
  opacity attributes are presentation-only.
- Consumers that understand only the pre-extension subset may reject new data
  explicitly; they must not strip it silently. Incompatible changes still
  require a new version, an explicit source schema, transformation steps, and
  shared compatibility fixtures.

Current-schema errors retain JSON Pointer escaping (`~0`, `~1`) and the same
deterministic total order as the validator: numeric tokens first by
arbitrary-precision integer value; equal numbers by original token UTF-8 bytes;
remaining tokens by UTF-8 bytes; shorter prefix first. There is no
migration-specific alternative sorting.

## Verification and future versions

[24 shared cases](migration/cases.json) pin dispatch, exact status/messages/
paths, current output equality, and input purity on both ends. They cover rich
current content, V1.x additive extensions, invalid envelopes/versions, future
bodies, and current unknown/duplicate structures. Both TS and Go also run
migration over all 170 shared validator fixtures, preserving valid current JSON
and exact validator issues for invalid current fixtures. A future-version
fixture deliberately receives `unsupported_version` instead of a V1 const
error.

```bash
pnpm test:contracts   # TS/Go migration matrix agreement and fixture discovery
pnpm test:go          # Includes Go migration matrix and purity tests
pnpm test:ts          # Includes TS migration and configuration-drift tests
```

There is no historical conversion registered yet and no invented V2 schema. A
future version change must deliver an explicit source schema, supported source
version dispatch, transformation and shared compatibility fixtures. It must
validate before/after each supported step, preserve IDs and all understood
semantics, reject unrepresentable data explicitly, and return no partial
document on failure. Incrementing the constant alone must never enable a
conversion.

This boundary proves JSON contract behavior, not entity existence, approval,
permissions, cross-save ID stability, editor adapter round trips, production
data migration, or publication validity.
