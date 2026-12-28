package docxroundtrip_test

import (
	"bytes"
	"fmt"
	"image"
	"image/color"
	"image/jpeg"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/transfer/docxroundtrip"
)

func cloneSectionAny(v any) any {
	switch typed := v.(type) {
	case map[string]any:
		out := make(map[string]any, len(typed))
		for k, child := range typed {
			out[k] = cloneSectionAny(child)
		}
		return out
	case []any:
		out := make([]any, len(typed))
		for i, child := range typed {
			out[i] = cloneSectionAny(child)
		}
		return out
	default:
		return v
	}
}

func rewriteSectionIDs(v any, prefix string, seq *int) {
	switch typed := v.(type) {
	case map[string]any:
		if id, ok := typed["id"].(string); ok && id != "" {
			*seq++
			typed["id"] = fmt.Sprintf("%s_%d", prefix, *seq)
		}
		if content, ok := typed["content"].([]any); ok {
			for _, child := range content {
				rewriteSectionIDs(child, prefix, seq)
			}
		}
	case []any:
		for _, child := range typed {
			rewriteSectionIDs(child, prefix, seq)
		}
	}
}

func buildLargeSection(tb testing.TB, repeats int) map[string]any {
	tb.Helper()
	req := buildStandardSampleRequest(docxroundtrip.ExportModeCollaboration)
	docContent := req.Document["content"].([]any)
	var baseSec map[string]any
	for _, raw := range docContent {
		if m, ok := raw.(map[string]any); ok && m["id"] == "sec-req-1" {
			baseSec = m
			break
		}
	}
	if baseSec == nil {
		tb.Fatalf("sec-req-1 not found in sample request")
	}
	baseChildren := baseSec["content"].([]any)
	children := make([]any, 0, len(baseChildren)*repeats)
	seq := 0
	for r := 0; r < repeats; r++ {
		prefix := fmt.Sprintf("norm%d", r)
		for _, child := range baseChildren {
			cloned := cloneSectionAny(child).(map[string]any)
			rewriteSectionIDs(cloned, prefix, &seq)
			children = append(children, cloned)
		}
	}
	return map[string]any{
		"type":    "section",
		"id":      "sec-large-bench",
		"content": children,
	}
}

func makeSampleJPEG(tb testing.TB, w, h int) []byte {
	tb.Helper()
	img := image.NewRGBA(image.Rect(0, 0, w, h))
	for y := 0; y < h; y++ {
		for x := 0; x < w; x++ {
			r := uint8((x*255/w + y*17/h) % 256)
			g := uint8((y*255/h + (x/16)*13) % 256)
			b := uint8(((x ^ y) + 64) % 256)
			img.SetRGBA(x, y, color.RGBA{R: r, G: g, B: b, A: 255})
		}
	}
	var buf bytes.Buffer
	if err := jpeg.Encode(&buf, img, &jpeg.Options{Quality: 85}); err != nil {
		tb.Fatalf("jpeg.Encode: %v", err)
	}
	return buf.Bytes()
}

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

func BenchmarkNormalizeSectionForCompare(b *testing.B) {
	sec := buildLargeSection(b, 20)
	opts := docxroundtrip.NormalizeOptions{
		ReadonlyMarkers: []string{"[只读]", "[READONLY]"},
		ReqNestingLevel: 1,
	}

	b.Run("Large", func(b *testing.B) {
		norm := docxroundtrip.NormalizeSectionForCompare(sec, opts)
		if norm == nil {
			b.Fatalf("NormalizeSectionForCompare returned nil")
		}
		b.ReportAllocs()
		b.ResetTimer()
		for i := 0; i < b.N; i++ {
			if out := docxroundtrip.NormalizeSectionForCompare(sec, opts); out == nil {
				b.Fatalf("NormalizeSectionForCompare returned nil")
			}
		}
	})
}

func BenchmarkComputeAssetFingerprint(b *testing.B) {
	pngData := makeSamplePNG(800, 600)
	jpegData := makeSampleJPEG(b, 800, 600)
	svgData := makeComplexSVG(120)

	cases := []struct {
		name string
		data []byte
		mime string
	}{
		{name: "PNG_800x600", data: pngData, mime: "image/png"},
		{name: "JPEG_800x600", data: jpegData, mime: "image/jpeg"},
		{name: "SVG_Complex", data: svgData, mime: "image/svg+xml"},
	}

	for _, tc := range cases {
		b.Run(tc.name, func(b *testing.B) {
			fp := docxroundtrip.ComputeAssetFingerprint(tc.data, tc.mime)
			if fp.DHash == "" {
				b.Fatalf("expected non-empty dHash for %s (got %+v)", tc.name, fp)
			}
			b.SetBytes(int64(len(tc.data)))
			b.ReportAllocs()
			b.ResetTimer()
			for i := 0; i < b.N; i++ {
				res := docxroundtrip.ComputeAssetFingerprint(tc.data, tc.mime)
				if res.DHash == "" {
					b.Fatalf("empty dHash for %s", tc.name)
				}
			}
		})
	}
}
