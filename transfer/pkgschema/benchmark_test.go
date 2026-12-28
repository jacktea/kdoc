package pkgschema_test

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"testing"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer/pkgschema"
)

func loadMatrixEntry(tb testing.TB, id string) pkgschema.MatrixEntry {
	tb.Helper()
	raw, err := os.ReadFile(filepath.Join("..", "..", "schema", "dfpkg", "fixtures", "cases.json"))
	if err != nil {
		tb.Fatalf("read dfpkg cases.json: %v", err)
	}
	var manifest pkgschema.MatrixManifest
	if err := json.Unmarshal(raw, &manifest); err != nil {
		tb.Fatalf("unmarshal dfpkg cases.json: %v", err)
	}
	for _, entry := range manifest.Entries {
		if entry.ID == id {
			return entry
		}
	}
	tb.Fatalf("dfpkg fixture entry %q not found", id)
	return pkgschema.MatrixEntry{}
}

func cloneJSONValue(v any) any {
	switch typed := v.(type) {
	case map[string]any:
		out := make(map[string]any, len(typed))
		for k, child := range typed {
			out[k] = cloneJSONValue(child)
		}
		return out
	case []any:
		out := make([]any, len(typed))
		for i, child := range typed {
			out[i] = cloneJSONValue(child)
		}
		return out
	default:
		return v
	}
}

func rewriteIDs(v any, prefix string, seq *int) {
	switch typed := v.(type) {
	case map[string]any:
		if id, ok := typed["id"].(string); ok && id != "" {
			*seq++
			typed["id"] = fmt.Sprintf("%s_%d", prefix, *seq)
		}
		if content, ok := typed["content"].([]any); ok {
			for _, child := range content {
				rewriteIDs(child, prefix, seq)
			}
		}
	case []any:
		for _, child := range typed {
			rewriteIDs(child, prefix, seq)
		}
	}
}

func buildLargeVariant(tb testing.TB, repeats int) any {
	tb.Helper()
	entry := loadMatrixEntry(tb, "variant-valid-working-copy")
	variant := cloneJSONValue(entry.Input).(map[string]any)

	rawRich, err := os.ReadFile(filepath.Join("..", "..", "schema", "kdoc", "fixtures", "rich-document.json"))
	if err != nil {
		tb.Fatalf("read rich-document.json: %v", err)
	}
	var rich map[string]any
	if err := json.Unmarshal(rawRich, &rich); err != nil {
		tb.Fatalf("unmarshal rich-document.json: %v", err)
	}
	baseContent := rich["content"].([]any)
	content := make([]any, 0, len(baseContent)*repeats)
	seq := 0
	for r := 0; r < repeats; r++ {
		prefix := fmt.Sprintf("v%d", r)
		for _, blk := range baseContent {
			cloned := cloneJSONValue(blk).(map[string]any)
			rewriteIDs(cloned, prefix, &seq)
			content = append(content, cloned)
		}
	}
	variant["body"] = map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": content,
	}
	return variant
}

func BenchmarkValidate(b *testing.B) {
	manifest := loadMatrixEntry(b, "manifest-space-full-valid").Input
	space := loadMatrixEntry(b, "space-valid-nested-labels").Input
	variantLarge := buildLargeVariant(b, 12)

	cases := []struct {
		name   string
		target string
		input  any
	}{
		{name: "Manifest", target: "manifest", input: manifest},
		{name: "Space", target: "space", input: space},
		{name: "VariantLarge", target: "variant", input: variantLarge},
	}

	for _, tc := range cases {
		b.Run(tc.name, func(b *testing.B) {
			verdict, issues, err := pkgschema.Validate(tc.target, tc.input)
			if err != nil || verdict != kdoc.VerdictValid {
				b.Fatalf("Validate(%s) failed: verdict=%q err=%v issues=%+v", tc.target, verdict, err, issues)
			}
			b.ReportAllocs()
			b.ResetTimer()
			for i := 0; i < b.N; i++ {
				v, _, err := pkgschema.Validate(tc.target, tc.input)
				if err != nil || v != kdoc.VerdictValid {
					b.Fatalf("Validate(%s) failed: verdict=%q err=%v", tc.target, v, err)
				}
			}
		})
	}
}
