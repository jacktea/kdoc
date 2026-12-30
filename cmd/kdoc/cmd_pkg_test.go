package main

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"

	"github.com/jacktea/kdoc/transfer/nativepkg"
)

func buildSampleDfpkgWithAsset(t *testing.T, path string) {
	t.Helper()
	blob := []byte("fake-png-bytes-for-cli-test")
	sum := sha256.Sum256(blob)
	shaHex := hex.EncodeToString(sum[:])

	var doc map[string]any
	if err := json.Unmarshal([]byte(sampleValidDoc), &doc); err != nil {
		t.Fatal(err)
	}
	docID := "doc-1"
	slug := "first-doc"
	defaultLoc := "en"

	var buf bytes.Buffer
	_, err := nativepkg.WritePackage(&buf, nativepkg.PackageInput{
		Config: nativepkg.WriterConfig{
			Kind:        nativepkg.KindSpace,
			Scope:       nativepkg.ScopeFull,
			ContentMode: nativepkg.ContentModeWorkingCopy,
			ExportedAt:  time.Date(2026, 12, 30, 0, 0, 0, 0, time.UTC),
			Locales:     []string{"en"},
		},
		Space: &nativepkg.SpaceSnapshot{
			Space: nativepkg.SpaceMetadata{
				OriginalID:      "space-1",
				Name:            "Asset Space",
				Slug:            "asset-space",
				Description:     "With blob",
				DefaultAudience: "Internal",
				DefaultLocale:   &defaultLoc,
			},
			Nodes: []nativepkg.SpaceNode{
				{
					OriginalID:       docID,
					Kind:             nativepkg.NodeKindDocument,
					DocumentKind:     nativepkg.DocumentKindKDoc,
					ParentOriginalID: nil,
					Position:         1,
					DocumentID:       &docID,
				},
			},
		},
		Documents: []nativepkg.DocumentBundle{
			{
				Document: nativepkg.DocumentMetadata{
					OriginalID:   docID,
					DocumentKind: nativepkg.DocumentKindKDoc,
					Slug:         &slug,
				},
				Variants: []nativepkg.Variant{
					{
						Locale:      "en",
						Title:       "First Doc",
						Audience:    "Internal",
						SourceState: nativepkg.ContentModeWorkingCopy,
						Body:        doc,
					},
				},
			},
		},
		Assets: []nativepkg.AssetEntry{
			{
				OriginalID: "asset-1",
				Name:       "logo.png",
				MediaType:  "image/png",
				ByteSize:   int64(len(blob)),
				SHA256:     shaHex,
				BlobPath:   "blobs/" + shaHex,
			},
		},
		Blobs: map[string][]byte{
			shaHex: blob,
		},
	})
	if err != nil {
		t.Fatalf("WritePackage with asset: %v", err)
	}
	if err := os.WriteFile(path, buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
}

func TestPkgCommand(t *testing.T) {
	dir := t.TempDir()
	origPkg := filepath.Join(dir, "orig.dfpkg")
	buildSampleDfpkgWithAsset(t, origPkg)

	t.Run("verify unpack pack verify round-trip", func(t *testing.T) {
		code, out, errOut := execCLI(t, []string{"pkg", "verify", origPkg, "--json"}, "")
		if code != exitOK {
			t.Fatalf("verify failed %d: out=%s err=%s", code, out, errOut)
		}
		var ver struct {
			OK       bool `json:"ok"`
			Manifest struct {
				Format string `json:"format"`
			} `json:"manifest"`
		}
		if err := json.Unmarshal([]byte(out), &ver); err != nil {
			t.Fatalf("bad json: %v (%q)", err, out)
		}
		if !ver.OK || ver.Manifest.Format != nativepkg.FormatName {
			t.Fatalf("unexpected verify result: %+v", ver)
		}

		unpackedDir := filepath.Join(dir, "unpacked")
		code, out, errOut = execCLI(t, []string{"pkg", "unpack", origPkg, "-o", unpackedDir, "--json"}, "")
		if code != exitOK {
			t.Fatalf("unpack failed %d: out=%s err=%s", code, out, errOut)
		}
		if _, err := os.Stat(filepath.Join(unpackedDir, "manifest.json")); err != nil {
			t.Fatalf("missing manifest.json in unpacked dir: %v", err)
		}
		if _, err := os.Stat(filepath.Join(unpackedDir, "documents", "doc-1", "variants", "en.json")); err != nil {
			t.Fatalf("missing variant in unpacked dir: %v", err)
		}

		repackedPkg := filepath.Join(dir, "repacked.dfpkg")
		code, out, errOut = execCLI(t, []string{"pkg", "pack", unpackedDir, "-o", repackedPkg, "--json"}, "")
		if code != exitOK {
			t.Fatalf("pack failed %d: out=%s err=%s", code, out, errOut)
		}
		code, out, errOut = execCLI(t, []string{"pkg", "verify", repackedPkg, "--json"}, "")
		if code != exitOK {
			t.Fatalf("verify repacked failed %d: out=%s err=%s", code, out, errOut)
		}
		if !strings.Contains(out, `"blobCount": 1`) {
			t.Fatalf("expected blobCount 1 in repacked manifest, got %q", out)
		}
	})

	t.Run("rejects corrupt package and invalid pack layout", func(t *testing.T) {
		corrupt := filepath.Join(dir, "corrupt.dfpkg")
		if err := os.WriteFile(corrupt, []byte("PKcorrupt"), 0o644); err != nil {
			t.Fatal(err)
		}
		if code, _, _ := execCLI(t, []string{"pkg", "verify", corrupt}, ""); code != exitValidation {
			t.Fatalf("expected exit 3 for corrupt pkg, got %d", code)
		}

		// Invalid blob hash name must be rejected with exit 3.
		badDir := filepath.Join(dir, "bad-pack")
		if err := os.MkdirAll(filepath.Join(badDir, "blobs"), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(badDir, "manifest.json"), []byte(`{"format":"docfabric.package","formatVersion":1,"kind":"document","scope":"document","contentMode":"working_copy","locales":["en"]}`), 0o644); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(badDir, "blobs", "NOT_A_SHA256"), []byte("x"), 0o644); err != nil {
			t.Fatal(err)
		}
		outBad := filepath.Join(dir, "should-fail.dfpkg")
		if code, out, _ := execCLI(t, []string{"pkg", "pack", badDir, "-o", outBad, "--json"}, ""); code != exitValidation {
			t.Fatalf("expected exit 3 for invalid blob name, got %d (out=%q)", code, out)
		}
		if _, err := os.Stat(outBad); !os.IsNotExist(err) {
			t.Fatalf("must not leave output file on failed pack")
		}

		// Invalid doc ID & locale in pack dir must be rejected with exit 3.
		badDocDir := filepath.Join(dir, "bad-doc-pack")
		if err := os.MkdirAll(filepath.Join(badDocDir, "documents", "bad id!"), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(badDocDir, "manifest.json"), []byte(`{"format":"docfabric.package","formatVersion":1,"kind":"document","scope":"document","contentMode":"working_copy","locales":["en"]}`), 0o644); err != nil {
			t.Fatal(err)
		}
		if code, _, _ := execCLI(t, []string{"pkg", "pack", badDocDir, "-o", outBad}, ""); code != exitValidation {
			t.Fatalf("expected exit 3 for invalid doc ID, got %d", code)
		}
	})

	t.Run("rejects symlink traversal in pack dir", func(t *testing.T) {
		// Symlink inside pack dir must be rejected with exit 3.
		symDir := filepath.Join(dir, "sym-pack")
		if err := os.MkdirAll(filepath.Join(symDir, "blobs"), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(symDir, "manifest.json"), []byte(`{"format":"docfabric.package","formatVersion":1,"kind":"document","scope":"document","contentMode":"working_copy","locales":["en"]}`), 0o644); err != nil {
			t.Fatal(err)
		}
		outside := filepath.Join(dir, "secret.txt")
		if err := os.WriteFile(outside, []byte("secret"), 0o644); err != nil {
			t.Fatal(err)
		}
		fakeSHA := strings.Repeat("a", 64)
		if err := os.Symlink(outside, filepath.Join(symDir, "blobs", fakeSHA)); err != nil {
			if runtime.GOOS == "windows" {
				t.Skipf("symlink creation unavailable on Windows: %v", err)
			}
			t.Fatal(err)
		}
		outBad := filepath.Join(dir, "should-fail-symlink.dfpkg")
		if code, _, _ := execCLI(t, []string{"pkg", "pack", symDir, "-o", outBad}, ""); code != exitValidation {
			t.Fatalf("expected exit 3 for symlink traversal in pack dir, got %d", code)
		}
	})

	t.Run("safeJoinDir rejects traversal", func(t *testing.T) {
		root := filepath.Join(dir, "root")
		for _, bad := range []string{"", "../escape", "a/../../escape", "/etc/passwd", `a\b`, "C:/win", "./foo", "a/./b"} {
			if _, err := safeJoinDir(root, bad); err == nil {
				t.Fatalf("expected safeJoinDir to reject %q", bad)
			}
		}
	})

	t.Run("usage and runtime errors", func(t *testing.T) {
		if code, _, _ := execCLI(t, []string{"pkg"}, ""); code != exitUsage {
			t.Fatalf("expected exit 2, got %d", code)
		}
		if code, _, _ := execCLI(t, []string{"pkg", "nope"}, ""); code != exitUsage {
			t.Fatalf("expected exit 2, got %d", code)
		}
		if code, _, _ := execCLI(t, []string{"pkg", "unpack", origPkg}, ""); code != exitUsage {
			t.Fatalf("missing -o on unpack: expected exit 2, got %d", code)
		}
		if code, _, _ := execCLI(t, []string{"pkg", "pack", dir}, ""); code != exitUsage {
			t.Fatalf("missing -o on pack: expected exit 2, got %d", code)
		}
		if code, _, _ := execCLI(t, []string{"pkg", "verify", filepath.Join(dir, "missing.dfpkg")}, ""); code != exitRuntime {
			t.Fatalf("missing file on verify: expected exit 1, got %d", code)
		}
	})
}
