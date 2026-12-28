package transfer_test

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/transfer"
)

func cloneInheritAny(v any) any {
	switch typed := v.(type) {
	case map[string]any:
		out := make(map[string]any, len(typed))
		for k, child := range typed {
			out[k] = cloneInheritAny(child)
		}
		return out
	case []any:
		out := make([]any, len(typed))
		for i, child := range typed {
			out[i] = cloneInheritAny(child)
		}
		return out
	default:
		return v
	}
}

func rewriteInheritIDs(v any, prefix string, seq *int) {
	switch typed := v.(type) {
	case map[string]any:
		if id, ok := typed["id"].(string); ok && id != "" {
			*seq++
			typed["id"] = fmt.Sprintf("%s_%d", prefix, *seq)
		}
		if content, ok := typed["content"].([]any); ok {
			for _, child := range content {
				rewriteInheritIDs(child, prefix, seq)
			}
		}
	case []any:
		for _, child := range typed {
			rewriteInheritIDs(child, prefix, seq)
		}
	}
}

func stripIDsAndMutate(v any, idx int) {
	m, ok := v.(map[string]any)
	if !ok {
		return
	}
	delete(m, "id")
	if content, ok := m["content"].([]any); ok {
		for _, child := range content {
			cm, ok := child.(map[string]any)
			if !ok {
				continue
			}
			if txt, ok := cm["text"].(string); ok && idx%5 == 0 {
				cm["text"] = txt + " (revised)"
			}
			stripIDsAndMutate(cm, idx+1)
		}
	}
}

func buildInheritFixturePair(tb testing.TB, repeats int) (map[string]any, map[string]any) {
	tb.Helper()
	raw, err := os.ReadFile(filepath.Join("..", "schema", "kdoc", "fixtures", "rich-document.json"))
	if err != nil {
		tb.Fatalf("read rich-document.json: %v", err)
	}
	var rich map[string]any
	if err := json.Unmarshal(raw, &rich); err != nil {
		tb.Fatalf("unmarshal rich-document.json: %v", err)
	}
	baseContent := rich["content"].([]any)
	existingContent := make([]any, 0, len(baseContent)*repeats)
	seq := 0
	for r := 0; r < repeats; r++ {
		prefix := fmt.Sprintf("ex%d", r)
		for _, blk := range baseContent {
			cloned := cloneInheritAny(blk).(map[string]any)
			rewriteInheritIDs(cloned, prefix, &seq)
			existingContent = append(existingContent, cloned)
		}
	}
	importedContent := make([]any, 0, len(existingContent)+repeats)
	for i, blk := range existingContent {
		if i%17 == 5 {
			// Simulate a deleted block.
			continue
		}
		cloned := cloneInheritAny(blk).(map[string]any)
		stripIDsAndMutate(cloned, i)
		importedContent = append(importedContent, cloned)
		if i%19 == 0 {
			importedContent = append(importedContent, map[string]any{
				"type": "paragraph",
				"content": []any{
					map[string]any{"type": "text", "text": fmt.Sprintf("Newly inserted requirement note #%d for alignment.", i)},
				},
			})
		}
	}
	existing := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": existingContent,
	}
	imported := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": importedContent,
	}
	return existing, imported
}

func buildComplexDrawingSVG(groups int) []byte {
	var sb strings.Builder
	sb.WriteString(`<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600" viewBox="0 0 800 600">`)
	sb.WriteString(`<defs><linearGradient id="bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#0f172a"/><stop offset="100%" stop-color="#1e293b"/></linearGradient></defs>`)
	sb.WriteString(`<rect width="800" height="600" fill="url(#bg)"/>`)
	for i := 0; i < groups; i++ {
		x := (i * 37) % 760
		y := (i * 29) % 560
		fmt.Fprintf(&sb, `<g id="node-%d">`, i)
		fmt.Fprintf(&sb, `<rect x="%d" y="%d" width="32" height="24" rx="4" fill="#3b82f6" stroke="#e2e8f0" stroke-width="1"/>`, x, y)
		fmt.Fprintf(&sb, `<circle cx="%d" cy="%d" r="6" fill="#10b981"/>`, x+16, y+12)
		fmt.Fprintf(&sb, `<path d="M %d %d L %d %d Q %d %d %d %d" fill="none" stroke="#93c5fd" stroke-width="1.5"/>`, x, y+24, x+16, y+36, x+24, y+40, x+32, y+24)
		fmt.Fprintf(&sb, `<text x="%d" y="%d" font-size="8" fill="#f8fafc">N%d</text>`, x+4, y+10, i)
		sb.WriteString(`</g>`)
	}
	sb.WriteString(`</svg>`)
	return []byte(sb.String())
}

func BenchmarkInheritBlockIDs(b *testing.B) {
	medExisting, medImported := buildInheritFixturePair(b, 4)
	largeExisting, largeImported := buildInheritFixturePair(b, 12)

	cases := []struct {
		name     string
		existing map[string]any
		imported map[string]any
	}{
		{name: "Medium", existing: medExisting, imported: medImported},
		{name: "Large", existing: largeExisting, imported: largeImported},
	}

	for _, tc := range cases {
		b.Run(tc.name, func(b *testing.B) {
			if out := transfer.InheritBlockIDs(tc.existing, tc.imported); out == nil {
				b.Fatalf("InheritBlockIDs returned nil")
			}
			b.ReportAllocs()
			b.ResetTimer()
			for i := 0; i < b.N; i++ {
				if out := transfer.InheritBlockIDs(tc.existing, tc.imported); out == nil {
					b.Fatalf("InheritBlockIDs returned nil")
				}
			}
		})
	}
}

func BenchmarkBigramDiceSimilarity(b *testing.B) {
	unitA := "系统应在全工况下提供稳定的 12V DC 供电输出，额定电流 >= 5A，过压保护响应 <= 10ms。System performance baseline measures latency and allocations across pure Go pipelines. "
	unitB := "系统应在全工况下提供可靠的 12V DC 供电输出，额定电流 >= 5A，过流保护响应 <= 12ms。System performance baseline measures throughput and heap allocations across pure Go pipelines. "
	textA := strings.Repeat(unitA, 16)
	textB := strings.Repeat(unitB, 16)

	b.Run("LongText", func(b *testing.B) {
		score := transfer.BigramDiceSimilarity(textA, textB)
		if score <= 0 || score >= 1 {
			b.Fatalf("unexpected similarity score %v", score)
		}
		b.ReportAllocs()
		b.ResetTimer()
		for i := 0; i < b.N; i++ {
			_ = transfer.BigramDiceSimilarity(textA, textB)
		}
	})
}

func BenchmarkCanonicalBlockSignature(b *testing.B) {
	richBlock := map[string]any{
		"type":  "paragraph",
		"id":    "blk_rich_sig",
		"attrs": map[string]any{"align": "left", "indent": float64(0)},
		"content": []any{
			map[string]any{"type": "text", "text": "Part one ", "marks": []any{map[string]any{"type": "bold"}}},
			map[string]any{"type": "text", "text": "merged bold ", "marks": []any{map[string]any{"type": "bold"}}},
			map[string]any{"type": "text", "text": "and link ", "marks": []any{map[string]any{"type": "link", "attrs": map[string]any{"href": "https://example.org/spec"}}}},
			map[string]any{"type": "text", "text": "with 中文 Unicode 😀 ", "marks": []any{map[string]any{"type": "highlight", "attrs": map[string]any{"color": "#FEF08A"}}}},
			map[string]any{"type": "text", "text": "fmt.Println()", "marks": []any{map[string]any{"type": "code"}}},
			map[string]any{"type": "hardBreak"},
			map[string]any{"type": "mention", "attrs": map[string]any{"userId": "user-42"}},
			map[string]any{"type": "text", "text": " trailing plain text content with extra details for canonical encoding."},
		},
	}

	b.Run("RichBlock", func(b *testing.B) {
		sig := transfer.CanonicalBlockSignature(richBlock)
		if sig == "" {
			b.Fatalf("empty signature")
		}
		b.ReportAllocs()
		b.ResetTimer()
		for i := 0; i < b.N; i++ {
			_ = transfer.CanonicalBlockSignature(richBlock)
		}
	})
}

func BenchmarkValidateDrawingSVG(b *testing.B) {
	smallSVG := buildComplexDrawingSVG(2)
	largeSVG := buildComplexDrawingSVG(250)

	cases := []struct {
		name string
		data []byte
	}{
		{name: "Small", data: smallSVG},
		{name: "Large", data: largeSVG},
	}

	for _, tc := range cases {
		b.Run(tc.name, func(b *testing.B) {
			if err := transfer.ValidateDrawingSVG(tc.data); err != nil {
				b.Fatalf("ValidateDrawingSVG(%s) failed: %v", tc.name, err)
			}
			b.SetBytes(int64(len(tc.data)))
			b.ReportAllocs()
			b.ResetTimer()
			for i := 0; i < b.N; i++ {
				if err := transfer.ValidateDrawingSVG(tc.data); err != nil {
					b.Fatalf("ValidateDrawingSVG(%s) failed: %v", tc.name, err)
				}
			}
		})
	}
}
