package nativepkg_test

import (
	"archive/zip"
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"reflect"
	"testing"
	"time"

	"github.com/jacktea/kdoc/transfer/nativepkg"
)

func intPtr(v int) *int       { return &v }
func int64Ptr(v int64) *int64 { return &v }

func sha256Hex(data []byte) string {
	sum := sha256.Sum256(data)
	return hex.EncodeToString(sum[:])
}

func readZipEntryJSON(t *testing.T, archive []byte, name string) map[string]any {
	t.Helper()
	zr, err := zip.NewReader(bytes.NewReader(archive), int64(len(archive)))
	if err != nil {
		t.Fatalf("open zip: %v", err)
	}
	for _, f := range zr.File {
		if f.Name != name {
			continue
		}
		rc, err := f.Open()
		if err != nil {
			t.Fatalf("open zip entry %s: %v", name, err)
		}
		raw, err := io.ReadAll(rc)
		_ = rc.Close()
		if err != nil {
			t.Fatalf("read zip entry %s: %v", name, err)
		}
		var out map[string]any
		if err := json.Unmarshal(raw, &out); err != nil {
			t.Fatalf("unmarshal %s: %v", name, err)
		}
		return out
	}
	t.Fatalf("zip entry %s not found", name)
	return nil
}

func minimalKDocBody(idPrefix string) map[string]any {
	return map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type": "paragraph",
				"id":   idPrefix + "_p1",
				"content": []any{
					map[string]any{"type": "text", "text": "hello world"},
				},
			},
		},
	}
}

func TestSinglePassRoundTrip_AllStructFieldsAndOptionalPointers(t *testing.T) {
	assetData := []byte("asset-payload-bytes")
	assetSHA := sha256Hex(assetData)

	schemaData := []byte(`{"version":1,"elements":[]}`)
	schemaSHA := sha256Hex(schemaData)
	svgData := []byte(`<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"></svg>`)
	svgSHA := sha256Hex(svgData)
	pngData := []byte("\x89PNG\r\n\x1a\nfake-png")
	pngSHA := sha256Hex(pngData)

	fileData := []byte("%PDF-1.4\nhello")
	fileSHA := sha256Hex(fileData)

	kdocBody := map[string]any{
		"schema":  "kdoc",
		"version": 1,
		"type":    "document",
		"content": []any{
			map[string]any{
				"type":  "heading",
				"id":    "h_1",
				"attrs": map[string]any{"level": json.Number("2")},
				"content": []any{
					map[string]any{"type": "text", "text": "Title"},
				},
			},
			map[string]any{
				"type": "paragraph",
				"id":   "p_1",
				"content": []any{
					map[string]any{"type": "text", "text": "Body"},
				},
			},
		},
	}
	snippetBody := map[string]any{
		"schema":  "kdoc",
		"version": int64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type":  "heading",
				"id":    "sn_h1",
				"attrs": map[string]any{"level": uint32(3)},
				"content": []any{
					map[string]any{"type": "text", "text": "Snippet"},
				},
			},
		},
	}
	snippetBody2 := map[string]any{
		"schema":  "kdoc",
		"version": float32(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type": "paragraph",
				"id":   "sn_p2",
				"content": []any{
					map[string]any{"type": "text", "text": "Second"},
				},
			},
		},
	}

	input := nativepkg.PackageInput{
		Config: nativepkg.WriterConfig{
			Kind:                   nativepkg.KindSpace,
			Scope:                  nativepkg.ScopeSubtree,
			ContentMode:            nativepkg.ContentModeApproved,
			ExportedAt:             time.Date(2026, 12, 20, 8, 30, 0, 0, time.UTC),
			SkippedUnapprovedCount: 3,
			Source: nativepkg.ManifestSource{
				OrganizationID: strPtr("org_1"),
				ProjectID:      strPtr("prj_1"),
				SpaceID:        strPtr("spc_1"),
				RootNodeID:     strPtr("nod_root"),
				RootDocumentID: strPtr("doc_k1"),
			},
			TemplateMeta: &nativepkg.TemplateMeta{
				Name:         "Architecture RFC",
				Description:  "Standard RFC template",
				Category:     "engineering",
				TitlePattern: "RFC - {title}",
			},
		},
		Space: &nativepkg.SpaceSnapshot{
			Space: nativepkg.SpaceMetadata{
				OriginalID:        "spc_1",
				Name:              "Engineering",
				Slug:              "engineering",
				Description:       "All engineering docs",
				DefaultAudience:   "Internal",
				DefaultLocale:     strPtr("en-US"),
				CoverImageAssetID: strPtr("ast_1"),
				OwnerUserID:       strPtr("usr_owner"),
				OwnerTeamID:       strPtr("team_core"),
			},
			Nodes: []nativepkg.SpaceNode{
				{
					OriginalID:       "nod_root",
					Kind:             nativepkg.NodeKindFolder,
					ParentOriginalID: nil,
					Position:         1,
					Name:             strPtr("Specs"),
					Slug:             strPtr("specs"),
					Labels:           map[string]string{}, // empty non-nil MUST be omitted on wire
				},
				{
					OriginalID:       "doc_k1",
					Kind:             nativepkg.NodeKindDocument,
					DocumentKind:     nativepkg.DocumentKindKDoc,
					ParentOriginalID: strPtr("nod_root"),
					Position:         1,
					Labels:           map[string]string{"tier": "p0", "team": "core"},
					DocumentID:       strPtr("doc_k1"),
				},
				{
					OriginalID:       "doc_f1",
					Kind:             nativepkg.NodeKindDocument,
					DocumentKind:     nativepkg.DocumentKindFile,
					ParentOriginalID: strPtr("nod_root"),
					Position:         2,
					DocumentID:       strPtr("doc_f1"),
				},
				{
					OriginalID:       "doc_b1",
					Kind:             nativepkg.NodeKindDocument,
					DocumentKind:     nativepkg.DocumentKindBoard,
					ParentOriginalID: strPtr("nod_root"),
					Position:         3,
					DocumentID:       strPtr("doc_b1"),
				},
			},
		},
		Documents: []nativepkg.DocumentBundle{
			{
				Document: nativepkg.DocumentMetadata{
					OriginalID:     "doc_k1",
					DocumentKind:   nativepkg.DocumentKindKDoc,
					Description:    "Main design doc",
					Slug:           strPtr("main-design"),
					ReviewDate:     strPtr("2027-01-15"),
					ExpirationDate: strPtr("2027-12-31"),
					OwnerUserID:    strPtr("usr_alice"),
					CreatedAt:      strPtr("2026-01-01T00:00:00Z"),
					UpdatedAt:      strPtr("2026-12-01T12:34:56.789Z"),
				},
				Variants: []nativepkg.Variant{
					{
						Locale:           "en-US",
						Title:            "Main Design",
						Audience:         "Internal",
						SourceState:      nativepkg.ContentModeApproved,
						SourceRevisionNo: intPtr(7),
						Body:             kdocBody,
					},
					{
						Locale:           "zh-CN",
						Title:            "主设计",
						Audience:         "Public",
						SourceState:      nativepkg.ContentModeWorkingCopy,
						SourceRevisionNo: nil,
						Body:             minimalKDocBody("zh"),
					},
				},
			},
			{
				Document: nativepkg.DocumentMetadata{
					OriginalID:   "doc_f1",
					DocumentKind: nativepkg.DocumentKindFile,
				},
			},
			{
				Document: nativepkg.DocumentMetadata{
					OriginalID:   "doc_b1",
					DocumentKind: nativepkg.DocumentKindBoard,
				},
			},
		},
		Assets: []nativepkg.AssetEntry{
			{
				OriginalID:     "ast_1",
				Name:           "cover.bin",
				MediaType:      "application/octet-stream",
				ByteSize:       int64(len(assetData)),
				SHA256:         assetSHA,
				DefaultAltText: strPtr("Cover art"),
				FolderName:     strPtr("images"),
				BlobPath:       "blobs/" + assetSHA,
			},
		},
		Drawings: []nativepkg.DrawingEntry{
			{
				OriginalID:     "drw_1",
				Version:        2,
				Title:          "Architecture",
				WidthPx:        800,
				HeightPx:       600,
				ExtractedText:  strPtr("API Gateway"),
				SchemaSHA256:   schemaSHA,
				SchemaBytes:    int64(len(schemaData)),
				SchemaBlobPath: "blobs/" + schemaSHA,
				SVGSHA256:      svgSHA,
				SVGBytes:       int64(len(svgData)),
				SVGBlobPath:    "blobs/" + svgSHA,
				PNGSHA256:      strPtr(pngSHA),
				PNGBytes:       int64Ptr(int64(len(pngData))),
				PNGBlobPath:    strPtr("blobs/" + pngSHA),
			},
			{
				OriginalID:     "drw_2",
				Version:        1,
				Title:          "Minimal",
				WidthPx:        100,
				HeightPx:       100,
				SchemaSHA256:   schemaSHA,
				SchemaBytes:    int64(len(schemaData)),
				SchemaBlobPath: "blobs/" + schemaSHA,
				SVGSHA256:      svgSHA,
				SVGBytes:       int64(len(svgData)),
				SVGBlobPath:    "blobs/" + svgSHA,
			},
		},
		Snippets: []nativepkg.SnippetEntry{
			{
				OriginalID: "snp_1",
				Name:       "Legal Notice",
				Revision:   4,
				Variants: []nativepkg.SnippetVariant{
					{Locale: "en-US", Body: snippetBody},
					{Locale: "zh-CN", Body: snippetBody2},
				},
			},
		},
		Files: []nativepkg.FileDocumentEntry{
			{
				DocumentID:        "doc_f1",
				Title:             "Spec PDF",
				OriginalFilename:  "spec.pdf",
				Extension:         ".pdf",
				DeclaredMediaType: "application/pdf",
				MediaType:         "application/pdf",
				ByteSize:          int64(len(fileData)),
				SHA256:            fileSHA,
				Note:              strPtr("Signed copy"),
				BlobPath:          "blobs/" + fileSHA,
				SourceState:       nativepkg.ContentModeApproved,
				SourceVersion:     2,
			},
		},
		Boards: []nativepkg.BoardDocumentEntry{
			{
				DocumentID:     "doc_b1",
				Title:          "System Board",
				SourceState:    nativepkg.ContentModeApproved,
				SourceVersion:  intPtr(5),
				Note:           strPtr("Whiteboard snapshot"),
				WidthPx:        1200,
				HeightPx:       900,
				ExtractedText:  strPtr("Node A -> Node B"),
				SchemaSHA256:   schemaSHA,
				SchemaBytes:    int64(len(schemaData)),
				SchemaBlobPath: "blobs/" + schemaSHA,
				SVGSHA256:      svgSHA,
				SVGBytes:       int64(len(svgData)),
				SVGBlobPath:    "blobs/" + svgSHA,
				PNGSHA256:      strPtr(pngSHA),
				PNGBytes:       int64Ptr(int64(len(pngData))),
				PNGBlobPath:    strPtr("blobs/" + pngSHA),
			},
		},
		Blobs: map[string][]byte{
			assetSHA:  assetData,
			schemaSHA: schemaData,
			svgSHA:    svgData,
			pngSHA:    pngData,
			fileSHA:   fileData,
		},
	}

	var buf bytes.Buffer
	writtenManifest, err := nativepkg.WritePackage(&buf, input)
	if err != nil {
		t.Fatalf("WritePackage failed: %v", err)
	}
	archiveBytes := buf.Bytes()

	// Verify empty non-nil SpaceNode.Labels is omitted in serialized space.json.
	spaceJSON := readZipEntryJSON(t, archiveBytes, "space.json")
	rawNodes := spaceJSON["nodes"].([]any)
	rootNodeJSON := rawNodes[0].(map[string]any)
	if _, exists := rootNodeJSON["labels"]; exists {
		t.Fatalf("expected empty non-nil labels to be omitted in space.json, got %v", rootNodeJSON["labels"])
	}
	if val, exists := rootNodeJSON["parentOriginalId"]; !exists || val != nil {
		t.Fatalf("expected parentOriginalId=null in space.json, exists=%v val=%v", exists, val)
	}

	arch, err := nativepkg.OpenArchiveBytes(archiveBytes, nil)
	if err != nil {
		t.Fatalf("OpenArchiveBytes failed: %v", err)
	}

	if !reflect.DeepEqual(arch.Manifest, *writtenManifest) {
		t.Fatalf("manifest mismatch:\ngot:  %+v\nwant: %+v", arch.Manifest, *writtenManifest)
	}
	if arch.Manifest.FormatVersion != nativepkg.FormatVersionV2 {
		t.Fatalf("formatVersion = %d, want 2", arch.Manifest.FormatVersion)
	}
	if !reflect.DeepEqual(arch.Manifest.TemplateMeta, input.Config.TemplateMeta) {
		t.Fatalf("templateMeta mismatch: got %+v want %+v", arch.Manifest.TemplateMeta, input.Config.TemplateMeta)
	}
	if !reflect.DeepEqual(arch.Space.Space, input.Space.Space) {
		t.Fatalf("space metadata mismatch:\ngot:  %+v\nwant: %+v", arch.Space.Space, input.Space.Space)
	}
	// Empty non-nil Labels was omitted on write, so it decodes back as nil.
	wantNodes := append([]nativepkg.SpaceNode(nil), input.Space.Nodes...)
	wantNodes[0].Labels = nil
	if !reflect.DeepEqual(arch.Space.Nodes, wantNodes) {
		t.Fatalf("space nodes mismatch:\ngot:  %+v\nwant: %+v", arch.Space.Nodes, wantNodes)
	}
	docK1, ok := arch.DocumentByID("doc_k1")
	if !ok {
		t.Fatalf("doc_k1 missing")
	}
	if !reflect.DeepEqual(docK1.Document, input.Documents[0].Document) {
		t.Fatalf("doc_k1 metadata mismatch:\ngot:  %+v\nwant: %+v", docK1.Document, input.Documents[0].Document)
	}
	if docK1.Variants[0].SourceRevisionNo == nil || *docK1.Variants[0].SourceRevisionNo != 7 {
		t.Fatalf("variant en-US sourceRevisionNo = %v, want 7", docK1.Variants[0].SourceRevisionNo)
	}
	if docK1.Variants[1].SourceRevisionNo != nil {
		t.Fatalf("variant zh-CN sourceRevisionNo = %v, want nil", docK1.Variants[1].SourceRevisionNo)
	}
	heading := docK1.Variants[0].Body["content"].([]any)[0].(map[string]any)
	if lvl, ok := heading["attrs"].(map[string]any)["level"].(float64); !ok || lvl != 2 {
		t.Fatalf("expected json.Number heading level decoded as float64(2), got %#v", heading["attrs"].(map[string]any)["level"])
	}
	if !reflect.DeepEqual(arch.Assets, input.Assets) {
		t.Fatalf("assets mismatch:\ngot:  %+v\nwant: %+v", arch.Assets, input.Assets)
	}
	if !reflect.DeepEqual(arch.Drawings, input.Drawings) {
		t.Fatalf("drawings mismatch:\ngot:  %+v\nwant: %+v", arch.Drawings, input.Drawings)
	}
	if len(arch.Snippets) != 1 || len(arch.Snippets[0].Variants) != 2 || arch.Snippets[0].OriginalID != "snp_1" || arch.Snippets[0].Revision != 4 {
		t.Fatalf("snippets mismatch: %+v", arch.Snippets)
	}
	if !reflect.DeepEqual(arch.Files, input.Files) {
		t.Fatalf("files mismatch:\ngot:  %+v\nwant: %+v", arch.Files, input.Files)
	}
	if !reflect.DeepEqual(arch.Boards, input.Boards) {
		t.Fatalf("boards mismatch:\ngot:  %+v\nwant: %+v", arch.Boards, input.Boards)
	}

	// Verify blob bytes were streamed cleanly via shared copyBuf.
	var gotFile bytes.Buffer
	if _, err := arch.CopyBlob(&gotFile, fileSHA); err != nil {
		t.Fatalf("CopyBlob file: %v", err)
	}
	if !bytes.Equal(gotFile.Bytes(), fileData) {
		t.Fatalf("file blob mismatch")
	}
	gotAsset, err := arch.ReadBlobBytes(assetSHA)
	if err != nil {
		t.Fatalf("ReadBlobBytes asset: %v", err)
	}
	if !bytes.Equal(gotAsset, assetData) {
		t.Fatalf("asset blob mismatch")
	}
}

func TestSinglePassWriter_NilSnippetVariantsRejected(t *testing.T) {
	var buf bytes.Buffer
	sw, err := nativepkg.NewStreamWriter(&buf, nativepkg.WriterConfig{
		Kind:        nativepkg.KindDocument,
		Scope:       nativepkg.ScopeDocument,
		ContentMode: nativepkg.ContentModeWorkingCopy,
	})
	if err != nil {
		t.Fatal(err)
	}
	err = sw.WriteSnippets([]nativepkg.SnippetEntry{
		{
			OriginalID: "snp_nil",
			Name:       "Nil Variants",
			Revision:   1,
			Variants:   nil, // MUST project as JSON null and fail schema validation
		},
	})
	if !errors.Is(err, nativepkg.ErrValidationFailed) {
		t.Fatalf("WriteSnippets(nil variants): got %v, want ErrValidationFailed", err)
	}
}

func TestSinglePassWriter_FlushErrorPropagatedOnClose(t *testing.T) {
	failAt := 1
	writes := 0
	fw := &failingWriter{
		failFn: func(p []byte) error {
			writes++
			if writes >= failAt {
				return io.ErrShortWrite
			}
			return nil
		},
	}
	sw, err := nativepkg.NewStreamWriter(fw, nativepkg.WriterConfig{
		Kind:        nativepkg.KindDocument,
		Scope:       nativepkg.ScopeDocument,
		ContentMode: nativepkg.ContentModeWorkingCopy,
		ExportedAt:  time.Date(2026, 12, 20, 0, 0, 0, 0, time.UTC),
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := sw.WriteDocument(nativepkg.DocumentMetadata{OriginalID: "doc_1"}); err != nil {
		t.Fatalf("WriteDocument unexpectedly failed before buffer flush: %v", err)
	}
	if err := sw.WriteVariant("doc_1", nativepkg.Variant{
		Locale:      "en-US",
		Title:       "Small Doc",
		Audience:    "Internal",
		SourceState: nativepkg.ContentModeWorkingCopy,
		Body:        minimalKDocBody("d1"),
	}); err != nil {
		t.Fatalf("WriteVariant unexpectedly failed before buffer flush: %v", err)
	}
	if _, err := sw.Close(); !errors.Is(err, io.ErrShortWrite) {
		t.Fatalf("Close(): got %v, want io.ErrShortWrite", err)
	}
}

type failingWriter struct {
	failFn func(p []byte) error
}

func (f *failingWriter) Write(p []byte) (int, error) {
	if err := f.failFn(p); err != nil {
		return 0, err
	}
	return len(p), nil
}

type testZipEntry struct {
	Name string
	Data []byte
}

func buildMinimalSpaceArchive(t *testing.T) []byte {
	t.Helper()
	var buf bytes.Buffer
	_, err := nativepkg.WritePackage(&buf, nativepkg.PackageInput{
		Config: nativepkg.WriterConfig{
			Kind:        nativepkg.KindSpace,
			Scope:       nativepkg.ScopeFull,
			ContentMode: nativepkg.ContentModeWorkingCopy,
			ExportedAt:  time.Date(2026, 12, 20, 0, 0, 0, 0, time.UTC),
		},
		Space: &nativepkg.SpaceSnapshot{
			Space: nativepkg.SpaceMetadata{
				OriginalID:      "spc_min",
				Name:            "Min",
				Slug:            "min",
				Description:     "",
				DefaultAudience: "Internal",
				DefaultLocale:   nil,
			},
			Nodes: []nativepkg.SpaceNode{
				{
					OriginalID:       "doc_1",
					Kind:             nativepkg.NodeKindDocument,
					ParentOriginalID: nil,
					Position:         1,
					DocumentID:       strPtr("doc_1"),
				},
			},
		},
		Documents: []nativepkg.DocumentBundle{
			{
				Document: nativepkg.DocumentMetadata{OriginalID: "doc_1"},
				Variants: []nativepkg.Variant{
					{
						Locale:      "en-US",
						Title:       "One",
						Audience:    "Internal",
						SourceState: nativepkg.ContentModeWorkingCopy,
						Body:        minimalKDocBody("m"),
					},
				},
			},
		},
	})
	if err != nil {
		t.Fatalf("WritePackage minimal space: %v", err)
	}
	return buf.Bytes()
}

func rewriteZipEntries(t *testing.T, archive []byte, fn func([]testZipEntry) []testZipEntry) []byte {
	t.Helper()
	zr, err := zip.NewReader(bytes.NewReader(archive), int64(len(archive)))
	if err != nil {
		t.Fatalf("open zip: %v", err)
	}
	entries := make([]testZipEntry, 0, len(zr.File))
	for _, f := range zr.File {
		rc, err := f.Open()
		if err != nil {
			t.Fatalf("open %s: %v", f.Name, err)
		}
		data, err := io.ReadAll(rc)
		_ = rc.Close()
		if err != nil {
			t.Fatalf("read %s: %v", f.Name, err)
		}
		entries = append(entries, testZipEntry{Name: f.Name, Data: data})
	}
	entries = fn(entries)
	var out bytes.Buffer
	zw := zip.NewWriter(&out)
	for _, e := range entries {
		w, err := zw.Create(e.Name)
		if err != nil {
			t.Fatalf("create %s: %v", e.Name, err)
		}
		if _, err := w.Write(e.Data); err != nil {
			t.Fatalf("write %s: %v", e.Name, err)
		}
	}
	if err := zw.Close(); err != nil {
		t.Fatalf("close zip: %v", err)
	}
	return out.Bytes()
}

func TestSinglePassReader_ManifestPathIssueCodesAndMalformedTemplateMeta(t *testing.T) {
	baseZip := buildMinimalSpaceArchive(t)

	for _, tc := range []struct {
		name    string
		badPath string
	}{
		{name: "unsafe_path", badPath: "../evil.json"},
		{name: "reserved_path", badPath: "manifest.json"},
		{name: "duplicate_path", badPath: "space.json"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			tampered := rewriteZipEntries(t, baseZip, func(entries []testZipEntry) []testZipEntry {
				for i := range entries {
					if entries[i].Name == "manifest.json" {
						var m map[string]any
						_ = json.Unmarshal(entries[i].Data, &m)
						files := m["files"].([]any)
						files = append(files, map[string]any{
							"path":   tc.badPath,
							"sha256": sha256Hex([]byte("x")),
							"bytes":  float64(1),
						})
						m["files"] = files
						entries[i].Data, _ = json.Marshal(m)
					}
				}
				return entries
			})
			_, err := nativepkg.OpenArchiveBytes(tampered, nil)
			if !errors.Is(err, nativepkg.ErrInvalidStructure) {
				t.Fatalf("%s: got %v, want ErrInvalidStructure", tc.name, err)
			}
		})
	}

	t.Run("malformed_templateMeta_rejected", func(t *testing.T) {
		tampered := rewriteZipEntries(t, baseZip, func(entries []testZipEntry) []testZipEntry {
			for i := range entries {
				if entries[i].Name == "manifest.json" {
					var m map[string]any
					_ = json.Unmarshal(entries[i].Data, &m)
					m["templateMeta"] = "not-an-object"
					entries[i].Data, _ = json.Marshal(m)
				}
			}
			return entries
		})
		if _, err := nativepkg.OpenArchiveBytes(tampered, nil); !errors.Is(err, nativepkg.ErrInvalidStructure) {
			t.Fatalf("malformed templateMeta: got %v, want ErrInvalidStructure", err)
		}
	})

	t.Run("malformed_space_label_value_rejected", func(t *testing.T) {
		tampered := rewriteZipEntries(t, baseZip, func(entries []testZipEntry) []testZipEntry {
			var newSpace []byte
			for i := range entries {
				if entries[i].Name == "space.json" {
					var s map[string]any
					_ = json.Unmarshal(entries[i].Data, &s)
					nodes := s["nodes"].([]any)
					n := nodes[0].(map[string]any)
					n["labels"] = map[string]any{"bad": float64(42)}
					newSpace, _ = json.Marshal(s)
					entries[i].Data = newSpace
				}
			}
			for i := range entries {
				if entries[i].Name == "manifest.json" {
					var m map[string]any
					_ = json.Unmarshal(entries[i].Data, &m)
					files := m["files"].([]any)
					for j := range files {
						fe := files[j].(map[string]any)
						if fe["path"] == "space.json" {
							fe["sha256"] = sha256Hex(newSpace)
							fe["bytes"] = float64(len(newSpace))
						}
					}
					entries[i].Data, _ = json.Marshal(m)
				}
			}
			return entries
		})
		if _, err := nativepkg.OpenArchiveBytes(tampered, nil); !errors.Is(err, nativepkg.ErrInvalidStructure) {
			t.Fatalf("malformed space label value: got %v, want ErrInvalidStructure", err)
		}
	})
}

func TestSinglePassWriter_UnmarshalableVariantBodyRejected(t *testing.T) {
	var buf bytes.Buffer
	sw, err := nativepkg.NewStreamWriter(&buf, nativepkg.WriterConfig{
		Kind:        nativepkg.KindDocument,
		Scope:       nativepkg.ScopeDocument,
		ContentMode: nativepkg.ContentModeWorkingCopy,
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := sw.WriteDocument(nativepkg.DocumentMetadata{OriginalID: "doc_1"}); err != nil {
		t.Fatal(err)
	}
	err = sw.WriteVariant("doc_1", nativepkg.Variant{
		Locale:      "en-US",
		Title:       "Bad Body",
		Audience:    "Internal",
		SourceState: nativepkg.ContentModeWorkingCopy,
		Body: map[string]any{
			"schema":  "kdoc",
			"version": 1,
			"type":    "document",
			"content": []any{},
			"bad":     make(chan int),
		},
	})
	if !errors.Is(err, nativepkg.ErrValidationFailed) {
		t.Fatalf("unmarshalable body: got %v, want ErrValidationFailed", err)
	}
}
