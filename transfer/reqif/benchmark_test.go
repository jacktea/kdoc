package reqif_test

import (
	"fmt"
	"image/color"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/transfer/reqif"
)

func makeComplexSVG(primitives int) []byte {
	var sb strings.Builder
	sb.WriteString(`<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600" viewBox="0 0 800 600">`)
	sb.WriteString(`<rect x="0" y="0" width="800" height="600" fill="#0f172a"/>`)
	colors := []string{"#3b82f6", "#10b981", "#f59e0b", "#ef4444", "#8b5cf6", "#06b6d4"}
	for i := 0; i < primitives; i++ {
		c := colors[i%len(colors)]
		x := (i * 53) % 720
		y := (i * 37) % 520
		switch i % 4 {
		case 0:
			fmt.Fprintf(&sb, `<rect x="%d" y="%d" width="60" height="36" rx="6" fill="%s" fill-opacity="0.75" stroke="#f8fafc" stroke-width="1"/>`, x, y, c)
		case 1:
			fmt.Fprintf(&sb, `<circle cx="%d" cy="%d" r="22" fill="%s" fill-opacity="0.7" stroke="#e2e8f0" stroke-width="1.5"/>`, x+30, y+24, c)
		case 2:
			fmt.Fprintf(&sb, `<path d="M %d %d C %d %d %d %d %d %d" fill="none" stroke="%s" stroke-width="2.5"/>`, x, y, x+25, y+40, x+55, y-20, x+80, y+20, c)
		case 3:
			fmt.Fprintf(&sb, `<polygon points="%d,%d %d,%d %d,%d" fill="%s" fill-opacity="0.65"/>`, x, y+40, x+25, y, x+50, y+40, c)
		}
	}
	sb.WriteString(`</svg>`)
	return []byte(sb.String())
}

func makeRichBodyKDoc(idx int, suffix string) map[string]any {
	return map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type": "paragraph",
				"id":   fmt.Sprintf("p_%d_1", idx),
				"content": []any{
					map[string]any{"type": "text", "text": fmt.Sprintf("Requirement %d: System shall maintain ", idx)},
					map[string]any{"type": "text", "text": "12V DC ±2%", "marks": []any{map[string]any{"type": "bold"}}},
					map[string]any{"type": "text", "text": " output under full load" + suffix},
				},
			},
			map[string]any{
				"type": "bulletList",
				"id":   fmt.Sprintf("ul_%d", idx),
				"content": []any{
					map[string]any{
						"type": "listItem",
						"id":   fmt.Sprintf("li_%d_1", idx),
						"content": []any{
							map[string]any{
								"type":    "paragraph",
								"id":      fmt.Sprintf("lip_%d_1", idx),
								"content": []any{map[string]any{"type": "text", "text": fmt.Sprintf("Nominal current >= %d A", 5+(idx%10))}},
							},
						},
					},
					map[string]any{
						"type": "listItem",
						"id":   fmt.Sprintf("li_%d_2", idx),
						"content": []any{
							map[string]any{
								"type":    "paragraph",
								"id":      fmt.Sprintf("lip_%d_2", idx),
								"content": []any{map[string]any{"type": "text", "text": fmt.Sprintf("Thermal cutoff threshold %d C", 75+(idx%15))}},
							},
						},
					},
				},
			},
		},
	}
}

func buildMappedDocument(objCount int, mutateImported, mutateCurrent bool) *reqif.MappedDocument {
	objs := make([]reqif.MappedObject, 0, objCount)
	children := make([]reqif.MappedHierarchyNode, 0, objCount)
	rels := make([]reqif.MappedRelation, 0, objCount/2)

	for i := 0; i < objCount; i++ {
		id := fmt.Sprintf("obj-%04d", i)
		title := fmt.Sprintf("REQ-%04d Power Subsystem Spec", i)
		suffix := "."
		if mutateImported && i%4 == 0 {
			title = fmt.Sprintf("REQ-%04d Power Subsystem Spec (Updated)", i)
			suffix = " with extended transient protection."
		} else if mutateCurrent && i%7 == 0 {
			title = fmt.Sprintf("REQ-%04d Power Subsystem Spec (Server)", i)
			suffix = " with redundant bus monitoring."
		}
		objs = append(objs, reqif.MappedObject{
			ID:         id,
			RoleKind:   reqif.RoleRequirement,
			ForeignKey: fmt.Sprintf("SYS-%04d", i),
			Title:      title,
			BodyKDoc:   makeRichBodyKDoc(i, suffix),
		})
		children = append(children, reqif.MappedHierarchyNode{
			ID:       fmt.Sprintf("h-%04d", i),
			ObjectID: id,
		})
		if i > 0 && i%2 == 0 {
			rels = append(rels, reqif.MappedRelation{
				ID:       fmt.Sprintf("rel-%04d", i),
				TypeName: "satisfies",
				SourceID: id,
				TargetID: fmt.Sprintf("obj-%04d", i-1),
			})
		}
	}

	if mutateImported {
		for k := 0; k < 3; k++ {
			id := fmt.Sprintf("obj-new-%02d", k)
			objs = append(objs, reqif.MappedObject{
				ID:         id,
				RoleKind:   reqif.RoleRequirement,
				ForeignKey: fmt.Sprintf("SYS-NEW-%02d", k),
				Title:      fmt.Sprintf("New Offline Requirement %d", k),
				BodyKDoc:   makeRichBodyKDoc(objCount+k, " added offline."),
			})
			children = append(children, reqif.MappedHierarchyNode{
				ID:       fmt.Sprintf("h-new-%02d", k),
				ObjectID: id,
			})
		}
	}

	return &reqif.MappedDocument{
		Header: reqif.Header{
			Identifier: "hdr-bench-001",
			Title:      "ReqIF Benchmark Specification",
		},
		Objects: objs,
		Specifications: []reqif.MappedSpecification{
			{
				ID:       "spec-bench-001",
				LongName: "Main Specification",
				Children: children,
			},
		},
		Relations: rels,
	}
}

func BenchmarkComputeAssetFingerprint(b *testing.B) {
	pngData := makePNGBytes(800, 600, color.RGBA{R: 37, G: 99, B: 235, A: 255})
	svgData := makeComplexSVG(120)

	cases := []struct {
		name string
		data []byte
		mime string
	}{
		{name: "PNG_800x600", data: pngData, mime: "image/png"},
		{name: "SVG_Complex", data: svgData, mime: "image/svg+xml"},
	}

	for _, tc := range cases {
		b.Run(tc.name, func(b *testing.B) {
			fp := reqif.ComputeAssetFingerprint(tc.data, tc.mime)
			if fp.DHash == "" {
				b.Fatalf("expected non-empty dHash for %s (got %+v)", tc.name, fp)
			}
			b.SetBytes(int64(len(tc.data)))
			b.ReportAllocs()
			b.ResetTimer()
			for i := 0; i < b.N; i++ {
				res := reqif.ComputeAssetFingerprint(tc.data, tc.mime)
				if res.DHash == "" {
					b.Fatalf("empty dHash for %s", tc.name)
				}
			}
		})
	}
}

func BenchmarkDecodeXML(b *testing.B) {
	mapped := buildMappedDocument(120, false, false)
	doc, _, _, err := reqif.BuildDocument(*mapped, reqif.PolarionDoorsCompatProfile(), reqif.KDocToXHTMLOptions{})
	if err != nil {
		b.Fatalf("BuildDocument: %v", err)
	}
	xmlBytes, err := reqif.EncodeXML(doc, reqif.EncodeOptions{})
	if err != nil {
		b.Fatalf("EncodeXML: %v", err)
	}

	b.Run("Large", func(b *testing.B) {
		decoded, err := reqif.DecodeXML(xmlBytes, reqif.DecodeOptions{})
		if err != nil || decoded == nil {
			b.Fatalf("DecodeXML failed: %v", err)
		}
		b.SetBytes(int64(len(xmlBytes)))
		b.ReportAllocs()
		b.ResetTimer()
		for i := 0; i < b.N; i++ {
			if _, err := reqif.DecodeXML(xmlBytes, reqif.DecodeOptions{}); err != nil {
				b.Fatalf("DecodeXML failed: %v", err)
			}
		}
	})
}

func BenchmarkDiff(b *testing.B) {
	base := buildMappedDocument(40, false, false)
	imported := buildMappedDocument(40, true, false)
	current := buildMappedDocument(40, false, true)
	opts := reqif.DiffOptions{
		Base:            base,
		Imported:        imported,
		Current:         current,
		Profile:         reqif.PolarionDoorsCompatProfile(),
		ScopeID:         "spec-bench-001",
		CurrentRevision: 5,
	}

	b.Run("Medium", func(b *testing.B) {
		report, err := reqif.Diff(opts)
		if err != nil || report == nil {
			b.Fatalf("Diff failed: %v", err)
		}
		b.ReportAllocs()
		b.ResetTimer()
		for i := 0; i < b.N; i++ {
			if _, err := reqif.Diff(opts); err != nil {
				b.Fatalf("Diff failed: %v", err)
			}
		}
	})
}
