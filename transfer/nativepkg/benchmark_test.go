package nativepkg_test

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/jacktea/kdoc/transfer/nativepkg"
)

func strPtr(s string) *string { return &s }

func cloneNativeAny(v any) any {
	switch typed := v.(type) {
	case map[string]any:
		out := make(map[string]any, len(typed))
		for k, child := range typed {
			out[k] = cloneNativeAny(child)
		}
		return out
	case []any:
		out := make([]any, len(typed))
		for i, child := range typed {
			out[i] = cloneNativeAny(child)
		}
		return out
	default:
		return v
	}
}

func rewriteNativeIDs(v any, prefix string, seq *int) {
	switch typed := v.(type) {
	case map[string]any:
		if id, ok := typed["id"].(string); ok && id != "" {
			*seq++
			typed["id"] = fmt.Sprintf("%s_%d", prefix, *seq)
		}
		if content, ok := typed["content"].([]any); ok {
			for _, child := range content {
				rewriteNativeIDs(child, prefix, seq)
			}
		}
	case []any:
		for _, child := range typed {
			rewriteNativeIDs(child, prefix, seq)
		}
	}
}

func buildSpaceMultiDocInput(tb testing.TB) nativepkg.PackageInput {
	tb.Helper()
	rawRich, err := os.ReadFile(filepath.Join("..", "..", "schema", "kdoc", "fixtures", "rich-document.json"))
	if err != nil {
		tb.Fatalf("read rich-document.json: %v", err)
	}
	var baseRich map[string]any
	if err := json.Unmarshal(rawRich, &baseRich); err != nil {
		tb.Fatalf("unmarshal rich-document.json: %v", err)
	}

	const folderCount = 4
	const docsPerFolder = 5
	nodes := make([]nativepkg.SpaceNode, 0, folderCount*(docsPerFolder+1))
	docs := make([]nativepkg.DocumentBundle, 0, folderCount*docsPerFolder)

	docSeq := 0
	for f := 0; f < folderCount; f++ {
		folderID := fmt.Sprintf("fld_%02d", f+1)
		folderName := fmt.Sprintf("Section %d", f+1)
		folderSlug := fmt.Sprintf("section-%d", f+1)
		nodes = append(nodes, nativepkg.SpaceNode{
			OriginalID:       folderID,
			Kind:             nativepkg.NodeKindFolder,
			ParentOriginalID: nil,
			Position:         f + 1,
			Name:             strPtr(folderName),
			Slug:             strPtr(folderSlug),
		})
		for d := 0; d < docsPerFolder; d++ {
			docSeq++
			docID := fmt.Sprintf("doc_%02d", docSeq)
			slug := fmt.Sprintf("doc-%02d", docSeq)
			nodes = append(nodes, nativepkg.SpaceNode{
				OriginalID:       docID,
				Kind:             nativepkg.NodeKindDocument,
				ParentOriginalID: strPtr(folderID),
				Position:         d + 1,
				DocumentID:       strPtr(docID),
			})

			body := cloneNativeAny(baseRich).(map[string]any)
			idSeq := 0
			rewriteNativeIDs(body, fmt.Sprintf("d%d", docSeq), &idSeq)
			docs = append(docs, nativepkg.DocumentBundle{
				Document: nativepkg.DocumentMetadata{
					OriginalID: docID,
					Slug:       strPtr(slug),
				},
				Variants: []nativepkg.Variant{
					{
						Locale:      "en-US",
						Title:       fmt.Sprintf("Benchmark Document %02d", docSeq),
						Audience:    "Internal",
						SourceState: nativepkg.ContentModeWorkingCopy,
						Body:        body,
					},
				},
			})
		}
	}

	assets := make([]nativepkg.AssetEntry, 0, 5)
	blobs := make(map[string][]byte, 5)
	for i := 0; i < 5; i++ {
		payload := bytes.Repeat([]byte(fmt.Sprintf("binary-asset-chunk-%02d-payload-", i)), 128)
		sum := sha256.Sum256(payload)
		sha := hex.EncodeToString(sum[:])
		assets = append(assets, nativepkg.AssetEntry{
			OriginalID: fmt.Sprintf("ast_%02d", i+1),
			Name:       fmt.Sprintf("asset-%02d.bin", i+1),
			MediaType:  "application/octet-stream",
			ByteSize:   int64(len(payload)),
			SHA256:     sha,
			BlobPath:   "blobs/" + sha,
		})
		blobs[sha] = payload
	}

	return nativepkg.PackageInput{
		Config: nativepkg.WriterConfig{
			Kind:        nativepkg.KindSpace,
			Scope:       nativepkg.ScopeFull,
			ContentMode: nativepkg.ContentModeWorkingCopy,
			ExportedAt:  time.Date(2026, 12, 18, 12, 0, 0, 0, time.UTC),
		},
		Space: &nativepkg.SpaceSnapshot{
			Space: nativepkg.SpaceMetadata{
				OriginalID:      "spc_bench",
				Name:            "Benchmark Docs",
				Slug:            "benchmark-docs",
				Description:     "Multi-document benchmark space",
				DefaultAudience: "Internal",
				DefaultLocale:   strPtr("en-US"),
			},
			Nodes: nodes,
		},
		Documents: docs,
		Assets:    assets,
		Blobs:     blobs,
	}
}

func BenchmarkWritePackage(b *testing.B) {
	input := buildSpaceMultiDocInput(b)
	b.Run("SpaceMultiDoc", func(b *testing.B) {
		var sample bytes.Buffer
		if _, err := nativepkg.WritePackage(&sample, input); err != nil {
			b.Fatalf("WritePackage failed: %v", err)
		}
		b.SetBytes(int64(sample.Len()))
		b.ReportAllocs()
		b.ResetTimer()
		for i := 0; i < b.N; i++ {
			if _, err := nativepkg.WritePackage(io.Discard, input); err != nil {
				b.Fatalf("WritePackage failed: %v", err)
			}
		}
	})
}

func BenchmarkOpenArchiveBytes(b *testing.B) {
	input := buildSpaceMultiDocInput(b)
	var buf bytes.Buffer
	if _, err := nativepkg.WritePackage(&buf, input); err != nil {
		b.Fatalf("WritePackage failed: %v", err)
	}
	archiveBytes := buf.Bytes()

	b.Run("SpaceMultiDoc", func(b *testing.B) {
		arch, err := nativepkg.OpenArchiveBytes(archiveBytes, nil)
		if err != nil || arch == nil {
			b.Fatalf("OpenArchiveBytes failed: %v", err)
		}
		if len(arch.Documents) != 20 {
			b.Fatalf("expected 20 documents, got %d", len(arch.Documents))
		}
		b.SetBytes(int64(len(archiveBytes)))
		b.ReportAllocs()
		b.ResetTimer()
		for i := 0; i < b.N; i++ {
			if _, err := nativepkg.OpenArchiveBytes(archiveBytes, nil); err != nil {
				b.Fatalf("OpenArchiveBytes failed: %v", err)
			}
		}
	})
}
