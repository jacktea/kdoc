package reqif_test

import (
	"bytes"
	"errors"
	"image"
	"image/color"
	"image/png"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/transfer/reqif"
)

func makePNGBytes(w, h int, c color.RGBA) []byte {
	img := image.NewRGBA(image.Rect(0, 0, w, h))
	for y := 0; y < h; y++ {
		for x := 0; x < w; x++ {
			img.Set(x, y, c)
		}
	}
	var buf bytes.Buffer
	_ = png.Encode(&buf, img)
	return buf.Bytes()
}

func TestKDocToXHTMLUsesObjectNeverImgAndRoundTrips(t *testing.T) {
	t.Parallel()

	pngBytes := makePNGBytes(64, 32, color.RGBA{R: 16, G: 185, B: 129, A: 255})
	kdoc := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type": "paragraph",
				"id":   "p1",
				"content": []any{
					map[string]any{"type": "text", "text": "Provide "},
					map[string]any{"type": "text", "text": "12V", "marks": []any{map[string]any{"type": "bold"}}},
					map[string]any{"type": "text", "text": " "},
					map[string]any{"type": "text", "text": "power", "marks": []any{map[string]any{"type": "italic"}}},
					map[string]any{"type": "hardBreak"},
					map[string]any{"type": "text", "text": "spec", "marks": []any{map[string]any{"type": "link", "attrs": map[string]any{"href": "https://example.com"}}}},
					map[string]any{"type": "text", "text": " red", "marks": []any{map[string]any{"type": "textStyle", "attrs": map[string]any{"color": "#DC2626", "fontSize": float64(14)}}}},
				},
			},
			map[string]any{
				"type": "bulletList", "id": "bl1",
				"content": []any{
					map[string]any{
						"type": "listItem", "id": "li1",
						"content": []any{
							map[string]any{"type": "paragraph", "id": "lip1", "content": []any{map[string]any{"type": "text", "text": "item one"}}},
						},
					},
				},
			},
			map[string]any{
				"type": "table", "id": "t1",
				"content": []any{
					map[string]any{
						"type": "tableRow", "id": "tr1",
						"content": []any{
							map[string]any{"type": "tableHeader", "id": "th1", "attrs": map[string]any{"colspan": float64(2)}, "content": []any{map[string]any{"type": "paragraph", "id": "thp1", "content": []any{map[string]any{"type": "text", "text": "Merged"}}}}},
						},
					},
					map[string]any{
						"type": "tableRow", "id": "tr2",
						"content": []any{
							map[string]any{"type": "tableCell", "id": "td1", "content": []any{map[string]any{"type": "paragraph", "id": "tdp1", "content": []any{map[string]any{"type": "text", "text": "A"}}}}},
							map[string]any{"type": "tableCell", "id": "td2", "content": []any{map[string]any{"type": "paragraph", "id": "tdp2", "content": []any{map[string]any{"type": "text", "text": "B"}}}}},
						},
					},
				},
			},
			map[string]any{
				"type": "codeBlock", "id": "cb1", "attrs": map[string]any{"language": "go"},
				"content": []any{map[string]any{"type": "text", "text": "fmt.Println(\"ok\")"}},
			},
			map[string]any{"type": "divider", "id": "div1"},
			map[string]any{
				"type": "image", "id": "img1",
				"attrs": map[string]any{"assetId": "orig-asset-1", "altText": "Architecture"},
			},
			map[string]any{
				"type": "attachment", "id": "att1",
				"attrs": map[string]any{"assetId": "orig-att-1"},
			},
		},
	}

	exp, err := reqif.KDocToXHTML(kdoc, reqif.KDocToXHTMLOptions{
		Assets: map[string]reqif.MediaResource{
			"orig-asset-1": {Filename: "arch.png", MediaType: "image/png", Data: pngBytes},
			"orig-att-1":   {Filename: "notes.txt", MediaType: "text/plain", Data: []byte("hello attachment")},
		},
	})
	if err != nil {
		t.Fatalf("KDocToXHTML: %v", err)
	}
	if strings.Contains(exp.XHTML, "<xhtml:img") || strings.Contains(exp.XHTML, "<img") {
		t.Fatalf("ReqIF XHTML must never emit <xhtml:img>: %s", exp.XHTML)
	}
	if !strings.Contains(exp.XHTML, `<xhtml:object data="files/arch.png" type="image/png"`) {
		t.Fatalf("expected <xhtml:object> for image: %s", exp.XHTML)
	}
	if !strings.Contains(exp.XHTML, `colspan="2"`) || !strings.Contains(exp.XHTML, `color: #dc2626`) {
		t.Fatalf("expected colspan and lowercase hex color in XHTML: %s", exp.XHTML)
	}

	// Import back with known fingerprints: original assetIds must be restored.
	imp, err := reqif.XHTMLToKDoc(exp.XHTML, reqif.XHTMLToKDocOptions{
		PackageFiles:      exp.MediaFiles,
		KnownFingerprints: exp.AssetFingerprints,
	})
	if err != nil {
		t.Fatalf("XHTMLToKDoc: %v", err)
	}
	if imp.RestoredCount != 2 {
		t.Fatalf("expected 2 restored assetIds, got %d (media=%+v)", imp.RestoredCount, imp.Media)
	}
	restoredIDs := map[string]bool{}
	for _, m := range imp.Media {
		restoredIDs[m.AssetID] = m.Restored
	}
	if !restoredIDs["orig-asset-1"] || !restoredIDs["orig-att-1"] {
		t.Fatalf("original assetIds not restored: %+v", restoredIDs)
	}
}

func TestXHTMLHeadingFlattenedAndDegradedBlocksAndSVGRaster(t *testing.T) {
	t.Parallel()

	// 1. Incoming XHTML with <h1>..<h6> must NOT create KDoc heading nodes.
	imp, err := reqif.XHTMLToKDoc(`<xhtml:div><xhtml:h2>Should Flatten</xhtml:h2><xhtml:p>Body</xhtml:p></xhtml:div>`, reqif.XHTMLToKDocOptions{})
	if err != nil {
		t.Fatalf("XHTMLToKDoc heading flatten: %v", err)
	}
	hasFlattenWarn := false
	for _, w := range imp.Warnings {
		if w.Code == reqif.WarningCodeXHTMLHeadingFlattened {
			hasFlattenWarn = true
		}
	}
	if !hasFlattenWarn {
		t.Fatalf("expected %q warning, got %+v", reqif.WarningCodeXHTMLHeadingFlattened, imp.Warnings)
	}
	blocks := imp.Body["content"].([]any)
	first := blocks[0].(map[string]any)
	if first["type"] != "paragraph" {
		t.Fatalf("expected flattened paragraph, got %+v", first)
	}
	firstText := first["content"].([]any)[0].(map[string]any)
	marks, _ := firstText["marks"].([]any)
	if len(marks) != 1 || marks[0].(map[string]any)["type"] != "bold" {
		t.Fatalf("expected bold mark on flattened heading, got %+v", firstText)
	}

	// 2. Path traversal inside <xhtml:object> must be rejected; external URL blocked with warning.
	if _, err := reqif.XHTMLToKDoc(`<xhtml:div><xhtml:object data="../secret.png" type="image/png"/></xhtml:div>`, reqif.XHTMLToKDocOptions{}); !errors.Is(err, reqif.ErrUnsafeMediaPath) {
		t.Fatalf("expected ErrUnsafeMediaPath for traversal in <xhtml:object>, got %v", err)
	}
	extImp, err := reqif.XHTMLToKDoc(`<xhtml:div><xhtml:object data="https://evil.example/x.png" type="image/png"><xhtml:span>ext</xhtml:span></xhtml:object></xhtml:div>`, reqif.XHTMLToKDocOptions{})
	if err != nil {
		t.Fatalf("external media should warn and degrade, got error: %v", err)
	}
	if len(extImp.Warnings) == 0 || extImp.Warnings[0].Code != reqif.WarningCodeExternalMediaBlocked {
		t.Fatalf("expected external_media_ref_blocked warning, got %+v", extImp.Warnings)
	}

	// 3. Extension block degradation + pure-Go SVG rasterization to PNG.
	svgData := []byte(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 40"><rect width="80" height="40" fill="#2563EB"/></svg>`)
	exp, err := reqif.KDocToXHTML(map[string]any{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			map[string]any{"type": "heading", "id": "h1", "attrs": map[string]any{"level": float64(1)}, "content": []any{map[string]any{"type": "text", "text": "No Headings"}}},
			map[string]any{"type": "callout", "id": "c1", "attrs": map[string]any{"kind": "warning"}, "content": []any{map[string]any{"type": "paragraph", "id": "cp1", "content": []any{map[string]any{"type": "text", "text": "Careful"}}}}},
			map[string]any{"type": "taskList", "id": "tl1", "content": []any{map[string]any{"type": "taskItem", "id": "ti1", "attrs": map[string]any{"checked": true}, "content": []any{map[string]any{"type": "paragraph", "id": "tp1", "content": []any{map[string]any{"type": "text", "text": "Done"}}}}}}},
			map[string]any{"type": "image", "id": "svg1", "attrs": map[string]any{"assetId": "a-svg", "altText": "Vector"}},
		},
	}, reqif.KDocToXHTMLOptions{
		Assets: map[string]reqif.MediaResource{
			"a-svg": {Filename: "vec.svg", MediaType: "image/svg+xml", Data: svgData},
		},
		RasterizeSVG: true,
	})
	if err != nil {
		t.Fatalf("KDocToXHTML SVG + degraded blocks: %v", err)
	}
	if !strings.Contains(exp.XHTML, `type="image/png"`) || !strings.Contains(exp.XHTML, `files/vec.png`) {
		t.Fatalf("expected SVG rasterized to files/vec.png: %s", exp.XHTML)
	}
	if !bytes.HasPrefix(exp.MediaFiles["files/vec.png"], []byte{0x89, 'P', 'N', 'G'}) {
		t.Fatalf("rasterized output is not valid PNG bytes")
	}
	if len(exp.DegradedBlockTypes) < 2 {
		t.Fatalf("expected degraded block types for callout & taskList, got %+v", exp.DegradedBlockTypes)
	}
	if !strings.Contains(exp.XHTML, `[x] Done`) {
		t.Fatalf("expected taskList degraded to [x] Done: %s", exp.XHTML)
	}
	if strings.Contains(exp.XHTML, "<xhtml:h1") {
		t.Fatalf("heading must be flattened in ReqIF.Text output: %s", exp.XHTML)
	}
}

func TestBuildDocumentDistinctObjectMediaNeverCollideAndTallSVGClamped(t *testing.T) {
	t.Parallel()

	png1 := []byte{0x89, 'P', 'N', 'G', '\r', '\n', 0x1a, '\n', 0x00, 0x00, 0x00, 0x0d, 'I', 'H', 'D', 'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0, 0x90, 0x77, 0x53, 0xde, 0, 0, 0, 0x0c, 'I', 'D', 'A', 'T', 0x08, 0xd7, 0x63, 0xf8, 0xff, 0xff, 0x3f, 0, 0x05, 0xfe, 0x02, 0xfe, 0xdc, 0xcc, 0x59, 0xe7, 0, 0, 0, 0, 'I', 'E', 'N', 'D', 0xae, 0x42, 0x60, 0x82}
	png2 := append([]byte(nil), png1...)
	png2 = append(png2, 0x01) // distinct bytes, same fallback filename stem

	tallSVG := []byte(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 500000"><rect width="80" height="500000" fill="#123456"/></svg>`)
	fp := reqif.ComputeAssetFingerprint(tallSVG, "image/svg+xml")
	if fp.DHash == "" {
		t.Fatalf("expected tall SVG fingerprint clamped safely, got %+v", fp)
	}

	mapped := reqif.MappedDocument{
		Objects: []reqif.MappedObject{
			{
				ID: "o1", RoleKind: reqif.RoleRequirement, TypeID: "rt", TypeName: "Req", Title: "One",
				BodyKDoc: map[string]any{
					"schema": "kdoc", "version": float64(1), "type": "document",
					"content": []any{map[string]any{"type": "image", "id": "i1", "attrs": map[string]any{"assetId": "a1"}}},
				},
			},
			{
				ID: "o2", RoleKind: reqif.RoleRequirement, TypeID: "rt", TypeName: "Req", Title: "Two",
				BodyKDoc: map[string]any{
					"schema": "kdoc", "version": float64(1), "type": "document",
					"content": []any{map[string]any{"type": "image", "id": "i2", "attrs": map[string]any{"assetId": "a2"}}},
				},
			},
		},
	}
	_, media, _, err := reqif.BuildDocument(mapped, reqif.OMGStandardProfile(), reqif.KDocToXHTMLOptions{
		Assets: map[string]reqif.MediaResource{
			"a1": {AssetID: "a1", Filename: "diagram.png", MediaType: "image/png", Data: png1},
			"a2": {AssetID: "a2", Filename: "diagram.png", MediaType: "image/png", Data: png2},
		},
	})
	if err != nil {
		t.Fatalf("BuildDocument: %v", err)
	}
	if len(media) != 2 {
		t.Fatalf("expected 2 distinct media files without overwriting, got %d (%v)", len(media), media)
	}
}
