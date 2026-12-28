package docx_test

import (
	"context"
	"fmt"
	"testing"

	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/docx"
)

func buildDocxBenchBundle(tb testing.TB, sections int) (*transfer.ExportBundle, map[string]string) {
	tb.Helper()
	pngBytes := makeTestPNG(320, 180)
	content := make([]any, 0, sections*6)
	blockBookmarks := make(map[string]string, sections*2)

	for s := 0; s < sections; s++ {
		hid := fmt.Sprintf("h_%d", s)
		pid := fmt.Sprintf("p_%d", s)
		blockBookmarks[hid] = fmt.Sprintf("_df_b_%04x", s*2)
		blockBookmarks[pid] = fmt.Sprintf("_df_b_%04x", s*2+1)

		level := float64(1)
		if s > 0 {
			level = float64((s % 3) + 1)
		}
		content = append(content,
			map[string]any{
				"type":    "heading",
				"id":      hid,
				"attrs":   map[string]any{"level": level},
				"content": []any{map[string]any{"type": "text", "text": fmt.Sprintf("Section %d: Subsystem Specification", s+1)}},
			},
			map[string]any{
				"type":  "paragraph",
				"id":    pid,
				"attrs": map[string]any{"align": "left"},
				"content": []any{
					map[string]any{"type": "text", "text": "Plain text with "},
					map[string]any{"type": "text", "text": "bold", "marks": []any{map[string]any{"type": "bold"}}},
					map[string]any{"type": "text", "text": ", "},
					map[string]any{"type": "text", "text": "italic", "marks": []any{map[string]any{"type": "italic"}}},
					map[string]any{"type": "text", "text": ", "},
					map[string]any{"type": "text", "text": "underline", "marks": []any{map[string]any{"type": "underline"}}},
					map[string]any{"type": "text", "text": ", "},
					map[string]any{"type": "text", "text": "highlighted", "marks": []any{map[string]any{"type": "highlight", "attrs": map[string]any{"color": "#FEF08A"}}}},
					map[string]any{"type": "text", "text": ", and "},
					map[string]any{"type": "text", "text": "reference link", "marks": []any{map[string]any{"type": "link", "attrs": map[string]any{"href": fmt.Sprintf("https://example.org/sec/%d", s)}}}},
					map[string]any{"type": "text", "text": "."},
				},
			},
			map[string]any{
				"type": "bulletList",
				"id":   fmt.Sprintf("ul_%d", s),
				"content": []any{
					map[string]any{
						"type": "listItem",
						"id":   fmt.Sprintf("li_%d_1", s),
						"content": []any{
							map[string]any{
								"type":    "paragraph",
								"id":      fmt.Sprintf("lip_%d_1", s),
								"content": []any{map[string]any{"type": "text", "text": fmt.Sprintf("Bullet requirement item A.%d", s)}},
							},
						},
					},
					map[string]any{
						"type": "listItem",
						"id":   fmt.Sprintf("li_%d_2", s),
						"content": []any{
							map[string]any{
								"type":    "paragraph",
								"id":      fmt.Sprintf("lip_%d_2", s),
								"content": []any{map[string]any{"type": "text", "text": fmt.Sprintf("Bullet requirement item B.%d", s)}},
							},
						},
					},
				},
			},
			map[string]any{
				"type": "table",
				"id":   fmt.Sprintf("tbl_%d", s),
				"content": []any{
					map[string]any{
						"type": "tableRow",
						"id":   fmt.Sprintf("tr_%d_0", s),
						"content": []any{
							map[string]any{"type": "tableHeader", "id": fmt.Sprintf("th_%d_0", s), "content": []any{map[string]any{"type": "paragraph", "id": fmt.Sprintf("thp_%d_0", s), "content": []any{map[string]any{"type": "text", "text": "Parameter"}}}}},
							map[string]any{"type": "tableHeader", "id": fmt.Sprintf("th_%d_1", s), "content": []any{map[string]any{"type": "paragraph", "id": fmt.Sprintf("thp_%d_1", s), "content": []any{map[string]any{"type": "text", "text": "Threshold"}}}}},
							map[string]any{"type": "tableHeader", "id": fmt.Sprintf("th_%d_2", s), "content": []any{map[string]any{"type": "paragraph", "id": fmt.Sprintf("thp_%d_2", s), "content": []any{map[string]any{"type": "text", "text": "Notes"}}}}},
						},
					},
					map[string]any{
						"type": "tableRow",
						"id":   fmt.Sprintf("tr_%d_1", s),
						"content": []any{
							map[string]any{"type": "tableCell", "id": fmt.Sprintf("td_%d_0", s), "content": []any{map[string]any{"type": "paragraph", "id": fmt.Sprintf("tdp_%d_0", s), "content": []any{map[string]any{"type": "text", "text": "Voltage"}}}}},
							map[string]any{"type": "tableCell", "id": fmt.Sprintf("td_%d_1", s), "content": []any{map[string]any{"type": "paragraph", "id": fmt.Sprintf("tdp_%d_1", s), "content": []any{map[string]any{"type": "text", "text": "12V ±2%"}}}}},
							map[string]any{"type": "tableCell", "id": fmt.Sprintf("td_%d_2", s), "content": []any{map[string]any{"type": "paragraph", "id": fmt.Sprintf("tdp_%d_2", s), "content": []any{map[string]any{"type": "text", "text": fmt.Sprintf("Verified in run %d", s)}}}}},
						},
					},
				},
			},
			map[string]any{
				"type":    "codeBlock",
				"id":      fmt.Sprintf("cb_%d", s),
				"attrs":   map[string]any{"language": "go"},
				"content": []any{map[string]any{"type": "text", "text": fmt.Sprintf("func check%d(v float64) bool { return v >= 11.76 && v <= 12.24 }", s)}},
			},
		)
		if s == 0 {
			content = append(content, map[string]any{
				"type":  "image",
				"id":    "img_bench_0",
				"attrs": map[string]any{"assetId": "asset-bench-png", "altText": "Architecture Diagram"},
			})
		}
	}

	body := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": content,
	}
	resolver := transfer.FuncResolver{
		Asset: func(_ context.Context, assetID string) (*transfer.ExportAsset, error) {
			return &transfer.ExportAsset{
				AssetID:   assetID,
				Filename:  "diagram.png",
				MediaType: "image/png",
				ByteSize:  int64(len(pngBytes)),
				Data:      pngBytes,
			}, nil
		},
	}
	bundle, err := transfer.BuildSingleDocumentBundle(context.Background(), &transfer.DocumentContent{
		DocumentID: "doc-bench",
		Locale:     "en-US",
		Title:      "DOCX Benchmark Specification",
		Body:       body,
	}, resolver)
	if err != nil {
		tb.Fatalf("BuildSingleDocumentBundle: %v", err)
	}
	return bundle, blockBookmarks
}

func BenchmarkParse(b *testing.B) {
	smallBundle, smallBookmarks := buildDocxBenchBundle(b, 2)
	smallExport, err := docx.ExportSingleDocument(smallBundle, docx.Options{
		RoundTrip: &docx.RoundTripRenderOptions{BlockBookmarks: smallBookmarks},
	})
	if err != nil {
		b.Fatalf("ExportSingleDocument(small): %v", err)
	}

	largeBundle, largeBookmarks := buildDocxBenchBundle(b, 30)
	largeExport, err := docx.ExportSingleDocument(largeBundle, docx.Options{
		RoundTrip: &docx.RoundTripRenderOptions{BlockBookmarks: largeBookmarks},
	})
	if err != nil {
		b.Fatalf("ExportSingleDocument(large): %v", err)
	}

	cases := []struct {
		name string
		data []byte
		opts docx.ParseOptions
	}{
		{
			name: "Small",
			data: smallExport.Data,
			opts: docx.ParseOptions{FileName: "small.docx", RoundTrip: &docx.RoundTripParseOptions{}},
		},
		{
			name: "Large",
			data: largeExport.Data,
			opts: docx.ParseOptions{FileName: "large.docx", RoundTrip: &docx.RoundTripParseOptions{}},
		},
	}

	for _, tc := range cases {
		b.Run(tc.name, func(b *testing.B) {
			parsed, err := docx.Parse(tc.data, tc.opts)
			if err != nil || parsed == nil {
				b.Fatalf("docx.Parse(%s) failed: %v", tc.name, err)
			}
			b.SetBytes(int64(len(tc.data)))
			b.ReportAllocs()
			b.ResetTimer()
			for i := 0; i < b.N; i++ {
				if _, err := docx.Parse(tc.data, tc.opts); err != nil {
					b.Fatalf("docx.Parse(%s) failed: %v", tc.name, err)
				}
			}
		})
	}
}

func BenchmarkExport(b *testing.B) {
	largeBundle, largeBookmarks := buildDocxBenchBundle(b, 30)
	opts := docx.Options{
		RoundTrip: &docx.RoundTripRenderOptions{BlockBookmarks: largeBookmarks},
	}

	b.Run("Large", func(b *testing.B) {
		res, err := docx.ExportSingleDocument(largeBundle, opts)
		if err != nil || res == nil {
			b.Fatalf("ExportSingleDocument failed: %v", err)
		}
		b.SetBytes(int64(len(res.Data)))
		b.ReportAllocs()
		b.ResetTimer()
		for i := 0; i < b.N; i++ {
			if _, err := docx.ExportSingleDocument(largeBundle, opts); err != nil {
				b.Fatalf("ExportSingleDocument failed: %v", err)
			}
		}
	})
}
