# kdoc

Standalone multi-language repository for the KDoc document contract, pure-Go validation & format transfer codecs (`github.com/jacktea/kdoc`), and the five `@jacktea/kdoc-*` TypeScript SDK packages.

Extracted cleanly from `DocFabric@01fd3051f8db3b460ec5763489410e650e278960`.

## Repository Layout

| Path                     | Description                                                                                                     |
| ------------------------ | --------------------------------------------------------------------------------------------------------------- |
| `schema/kdoc/`           | Canonical KDoc V1 JSON Schema, examples, fixtures, and migration matrix                                         |
| `schema/dfpkg/`          | `.dfpkg` V1/V2 JSON Schemas and shared parity fixture matrix                                                    |
| `kdoc/`                  | Pure-Go KDoc validator, migrator, extractor, block patcher, permissions, and nesting rules (`CGO_ENABLED=0`)    |
| `transfer/`              | Pure-Go format codecs (`markdown`, `docx`, `docxroundtrip`, `epub`, `typst`, `reqif`, `nativepkg`, `pkgschema`) |
| `cmd/`                   | Cross-language parity CLI runners (`kdocvalidate`, `kdocmigrate`, `pkgvalidate`)                                |
| `packages/kdoc-markdown` | `@jacktea/kdoc-markdown` — Shared Markdown primitives and container syntax                                      |
| `packages/kdoc-tiptap`   | `@jacktea/kdoc-tiptap` — KDoc ↔ Tiptap adapter, permissions, compose, and `./schema.json`                       |
| `packages/kdoc-renderer` | `@jacktea/kdoc-renderer` — HTML/Markdown renderer, resource adapters, and KaTeX assets                          |
| `packages/kdoc-diff`     | `@jacktea/kdoc-diff` — Semantic multi-view document diff & merge (React, Vanilla, Web Component)                |
| `packages/kdoc-editor`   | `@jacktea/kdoc-editor` — Block/Classic rich-text editor & Custom Block SDK (React, Vanilla, Web Component)      |
| `playground/`            | Standalone React + Vite interactive verification app                                                            |
| `scripts/`               | Go/TS codegen, style compilers, contract parity tests, packer, watch mode, and smoke test                       |

> **Compatibility note**: Existing JSON Schema `$id`/`$ref` URIs and wire-level legacy formats (`docfabric://asset/`, `<!-- docfabric:drawing|heading ... -->`, `docfabric.package` / `.dfpkg`) are intentionally preserved for backward compatibility with existing documents and archives.

## Common Commands

```bash
pnpm install              # Install workspace dependencies
pnpm codegen              # Regenerate Go/TS schemas, KaTeX assets, and CSS/Shadow DOM artifacts
pnpm dev:watch            # Build and watch packages/kdoc-*/src -> dist/ for local host dev
pnpm dev:playground       # Run standalone playground on :5190
pnpm pack:sdk             # Pack the 5 @jacktea/kdoc-* tarballs + manifest.json + kdoc-schema.json
pnpm publish:sdk:dry-run  # Dry-run npmjs publish for all 5 packages in dependency order
pnpm smoke:pack           # Verify packed tarballs in an isolated temp React 19 + Vite 8 consumer
pnpm verify               # Build + lint + Go vet/test + TS tests + Go↔TS parity + smoke:pack
```

## Publishing to npmjs via GitHub Actions

Workflow: `.github/workflows/publish-npm.yml` (runs `pnpm verify` first, then publishes all 5 packages in strict dependency order with `--provenance` and idempotent skip-if-already-published checks).

1. Create a Granular Access Token on npmjs (`Read and write` permission for `@jacktea` packages; enable `Bypass 2FA` if 2FA is active for publishing).
2. Add it in GitHub repository **Settings → Secrets and variables → Actions → New repository secret** with the name **`NPM_TOKEN`**.
3. Trigger a release:
   - **Tag release**: push a `v*.*.*` tag (e.g. `v0.0.1`). The workflow strips the leading `v`, publishes `@jacktea/kdoc-*@<version>` (auto-deriving `--tag latest` for stable releases or `--tag beta`/`alpha`/etc. for prereleases), and attaches the offline `.tgz` bundle, `manifest.json`, and `kdoc-schema.json` to a GitHub Release.
   - **Manual dry run**: open **Actions → Publish npm → Run workflow** and check `dry_run`.

## Integrating from Downstream Projects

### Go

```bash
go get github.com/jacktea/kdoc@v0.0.1
```

For simultaneous local Go development, use a gitignored `go.work` pointing to this checkout instead of modifying `go.mod`:

```go
go 1.27.0

use (
    .
    ../kdoc
)
```

### TypeScript / Frontend (3-stage lifecycle)

1. **Local live dev (zero `package.json` / lockfile churn)**
   - Run `pnpm dev:watch` inside this repo.
   - In the host's `vite.config.ts`, conditionally merge `createLocalKdocViteConfig(process.env.KDOC_LOCAL_DIR)` from `scripts/vite-local-kdoc.mjs` when `KDOC_LOCAL_DIR` is set. It maps all 5 packages and subpaths to `dist/`, enforces `resolve.dedupe` for React/Tiptap/ProseMirror, excludes the 5 packages from `optimizeDeps`, and adds this repo to `server.fs.allow`.
2. **Transition releases (versioned offline `.tgz`)**
   - Run `pnpm pack:sdk -- --version <semver> --out-dir dist/sdk` (always bump version; never overwrite an existing versioned tarball).
   - Sync the 5 `jacktea-kdoc-*-<version>.tgz` archives into the host's `vendor/kdoc/` and pin them in both `package.json` and `pnpm-workspace.yaml` `overrides`.
3. **Future public npm**
   - Remove `vendor/kdoc/` and the `overrides` entries, switch `package.json` versions to normal SemVer ranges, and keep all application imports unchanged.
