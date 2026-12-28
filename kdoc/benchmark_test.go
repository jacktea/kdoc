package kdoc_test

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"testing"

	"github.com/jacktea/kdoc/kdoc"
)

func mustLoadJSONMap(tb testing.TB, relPath string) kdoc.Document {
	tb.Helper()
	raw, err := os.ReadFile(filepath.Join(relPath))
	if err != nil {
		tb.Fatalf("read %s: %v", relPath, err)
	}
	var doc kdoc.Document
	if err := json.Unmarshal(raw, &doc); err != nil {
		tb.Fatalf("unmarshal %s: %v", relPath, err)
	}
	return doc
}

func cloneAny(v any) any {
	switch typed := v.(type) {
	case map[string]any:
		out := make(map[string]any, len(typed))
		for k, child := range typed {
			out[k] = cloneAny(child)
		}
		return out
	case []any:
		out := make([]any, len(typed))
		for i, child := range typed {
			out[i] = cloneAny(child)
		}
		return out
	default:
		return v
	}
}

func rewriteBlockIDs(v any, prefix string, seq *int) {
	switch typed := v.(type) {
	case map[string]any:
		if id, ok := typed["id"].(string); ok && id != "" {
			*seq++
			typed["id"] = fmt.Sprintf("%s_%d", prefix, *seq)
		}
		if content, ok := typed["content"].([]any); ok {
			for _, child := range content {
				rewriteBlockIDs(child, prefix, seq)
			}
		}
	case []any:
		for _, child := range typed {
			rewriteBlockIDs(child, prefix, seq)
		}
	}
}

func buildScaledRichDoc(tb testing.TB, repeats int) (kdoc.Document, []string) {
	tb.Helper()
	base := mustLoadJSONMap(tb, filepath.Join("..", "schema", "kdoc", "fixtures", "rich-document.json"))
	baseContent, ok := base["content"].([]any)
	if !ok {
		tb.Fatalf("rich-document.json missing content array")
	}
	content := make([]any, 0, len(baseContent)*repeats)
	topIDs := make([]string, 0, len(baseContent)*repeats)
	seq := 0
	for r := 0; r < repeats; r++ {
		prefix := fmt.Sprintf("r%d", r)
		for _, blk := range baseContent {
			cloned := cloneAny(blk).(map[string]any)
			rewriteBlockIDs(cloned, prefix, &seq)
			if id, ok := cloned["id"].(string); ok && id != "" {
				topIDs = append(topIDs, id)
			}
			content = append(content, cloned)
		}
	}
	return kdoc.Document{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": content,
	}, topIDs
}

func injectNilSlicesAndInts(v any) any {
	switch typed := v.(type) {
	case map[string]any:
		out := make(map[string]any, len(typed))
		for k, child := range typed {
			if k == "content" {
				if list, ok := child.([]any); ok && len(list) == 0 {
					var nilSlice []any
					out[k] = nilSlice
					continue
				}
			}
			if k == "level" || k == "start" {
				if f, ok := child.(float64); ok {
					out[k] = int(f)
					continue
				}
			}
			out[k] = injectNilSlicesAndInts(child)
		}
		if t, _ := out["type"].(string); t == "paragraph" {
			if _, hasContent := out["content"]; !hasContent {
				var nilBlocks []kdoc.Block
				out["content"] = nilBlocks
			}
		}
		return out
	case []any:
		out := make([]any, len(typed))
		for i, child := range typed {
			out[i] = injectNilSlicesAndInts(child)
		}
		return out
	default:
		return v
	}
}

func cloneWithTypedSlices(v any) any {
	switch typed := v.(type) {
	case map[string]any:
		out := make(map[string]any, len(typed))
		for k, child := range typed {
			out[k] = cloneWithTypedSlices(child)
		}
		return out
	case []any:
		if typed == nil {
			var nilSlice []any
			return nilSlice
		}
		out := make([]any, len(typed))
		for i, child := range typed {
			out[i] = cloneWithTypedSlices(child)
		}
		return out
	case []kdoc.Block:
		if typed == nil {
			var nilBlocks []kdoc.Block
			return nilBlocks
		}
		out := make([]kdoc.Block, len(typed))
		for i, child := range typed {
			out[i] = cloneWithTypedSlices(child).(kdoc.Block)
		}
		return out
	default:
		return v
	}
}

func BenchmarkValidate(b *testing.B) {
	validator := kdoc.NewFormal()
	validSmall := mustLoadJSONMap(b, filepath.Join("..", "schema", "kdoc", "fixtures", "minimal-document.json"))
	validMedium, _ := buildScaledRichDoc(b, 4)
	validLarge, _ := buildScaledRichDoc(b, 16)
	invalidDoc := mustLoadJSONMap(b, filepath.Join("..", "schema", "kdoc", "fixtures", "invalid-document.json"))
	invalidLarge := cloneAny(validLarge).(kdoc.Document)
	invContent := append([]any{}, invalidLarge["content"].([]any)...)
	for _, blk := range invalidDoc["content"].([]any) {
		invContent = append(invContent, cloneAny(blk))
	}
	invalidLarge["content"] = invContent

	cases := []struct {
		name        string
		doc         kdoc.Document
		wantVerdict string
	}{
		{name: "ValidSmall", doc: validSmall, wantVerdict: kdoc.VerdictValid},
		{name: "ValidMedium", doc: validMedium, wantVerdict: kdoc.VerdictValid},
		{name: "ValidLarge", doc: validLarge, wantVerdict: kdoc.VerdictValid},
		{name: "InvalidLarge", doc: invalidLarge, wantVerdict: kdoc.VerdictInvalid},
	}

	for _, tc := range cases {
		b.Run(tc.name, func(b *testing.B) {
			if verdict, issues := validator.Validate(tc.doc); verdict != tc.wantVerdict {
				b.Fatalf("unexpected verdict %q (want %q), issues=%+v", verdict, tc.wantVerdict, issues)
			}
			b.ReportAllocs()
			b.ResetTimer()
			for i := 0; i < b.N; i++ {
				v, _ := validator.Validate(tc.doc)
				if v != tc.wantVerdict {
					b.Fatalf("unexpected verdict %q", v)
				}
			}
		})
	}
}

func BenchmarkValidateIntegrity(b *testing.B) {
	validator := kdoc.NewFormal()
	validLarge, _ := buildScaledRichDoc(b, 16)
	b.Run("Large", func(b *testing.B) {
		if verdict, issues := validator.ValidateIntegrity(validLarge); verdict != kdoc.VerdictValid {
			b.Fatalf("unexpected verdict %q, issues=%+v", verdict, issues)
		}
		b.ReportAllocs()
		b.ResetTimer()
		for i := 0; i < b.N; i++ {
			v, _ := validator.ValidateIntegrity(validLarge)
			if v != kdoc.VerdictValid {
				b.Fatalf("unexpected verdict %q", v)
			}
		}
	})
}

func BenchmarkMigrate(b *testing.B) {
	migrator, err := kdoc.NewMigrator(kdoc.FormalSchemaResource())
	if err != nil {
		b.Fatalf("NewMigrator: %v", err)
	}
	validMedium, _ := buildScaledRichDoc(b, 4)
	b.Run("Medium", func(b *testing.B) {
		if res := migrator.Migrate(validMedium); res.Status != "current" {
			b.Fatalf("unexpected migration status %q, issues=%+v", res.Status, res.Issues)
		}
		b.ReportAllocs()
		b.ResetTimer()
		for i := 0; i < b.N; i++ {
			res := migrator.Migrate(validMedium)
			if res.Status != "current" {
				b.Fatalf("unexpected migration status %q", res.Status)
			}
		}
	})
}

func BenchmarkApplyBlockOps(b *testing.B) {
	validMedium, topIDs := buildScaledRichDoc(b, 4)
	if len(topIDs) < 6 {
		b.Fatalf("need at least 6 top-level blocks, got %d", len(topIDs))
	}
	ops := []kdoc.BlockPatchOp{
		{
			Op:            kdoc.PatchOpInsertAfter,
			TargetBlockID: topIDs[1],
			Blocks: []kdoc.Block{
				{
					"type": "paragraph",
					"content": []any{
						map[string]any{"type": "text", "text": "Inserted benchmark paragraph."},
					},
				},
			},
		},
		{
			Op:            kdoc.PatchOpReplace,
			TargetBlockID: topIDs[2],
			Blocks: []kdoc.Block{
				{
					"type": "paragraph",
					"content": []any{
						map[string]any{"type": "text", "text": "Replaced benchmark paragraph."},
					},
				},
			},
		},
		{
			Op:            kdoc.PatchOpMove,
			TargetBlockID: topIDs[4],
			AfterBlockID:  topIDs[0],
		},
		{
			Op:            kdoc.PatchOpDelete,
			TargetBlockID: topIDs[len(topIDs)-1],
		},
	}

	b.Run("Medium", func(b *testing.B) {
		res, err := kdoc.ApplyBlockOps(validMedium, ops, nil)
		if err != nil || res == nil {
			b.Fatalf("ApplyBlockOps failed: %v", err)
		}
		b.ReportAllocs()
		b.ResetTimer()
		for i := 0; i < b.N; i++ {
			r, err := kdoc.ApplyBlockOps(validMedium, ops, nil)
			if err != nil || r == nil {
				b.Fatalf("ApplyBlockOps failed: %v", err)
			}
		}
	})
}

func BenchmarkNormalizeArrays(b *testing.B) {
	validLarge, _ := buildScaledRichDoc(b, 16)

	b.Run("AlreadyNormalizedLarge", func(b *testing.B) {
		b.ReportAllocs()
		b.ResetTimer()
		for i := 0; i < b.N; i++ {
			kdoc.NormalizeArrays(validLarge)
		}
	})

	// Build a large document with nil slices and int values so every iteration
	// exercises the real mutation/normalization path.
	dirtyTemplate := injectNilSlicesAndInts(validLarge).(kdoc.Document)
	content := append([]any{}, dirtyTemplate["content"].([]any)...)
	for i := 0; i < 16; i++ {
		var nilSlice []any
		var nilBlocks []kdoc.Block
		content = append(content, map[string]any{
			"type":    "paragraph",
			"id":      fmt.Sprintf("dirty_nil_%d", i),
			"content": nilSlice,
		})
		content = append(content, map[string]any{
			"type":    "heading",
			"id":      fmt.Sprintf("dirty_h_%d", i),
			"attrs":   map[string]any{"level": 2},
			"content": nilBlocks,
		})
	}
	dirtyTemplate["content"] = content

	// Sanity check once that normalization converts nil slices to non-nil []any.
	checkDoc := cloneWithTypedSlices(dirtyTemplate).(kdoc.Document)
	kdoc.NormalizeArrays(checkDoc)
	checkContent := checkDoc["content"].([]any)
	lastPara := checkContent[len(checkContent)-2].(map[string]any)
	if got, ok := lastPara["content"].([]any); !ok || got == nil {
		b.Fatalf("expected nil slice normalized to non-nil []any, got %#v", lastPara["content"])
	}

	b.Run("WithNilSlicesAndIntsLarge", func(b *testing.B) {
		b.ReportAllocs()
		b.ResetTimer()
		for i := 0; i < b.N; i++ {
			b.StopTimer()
			doc := cloneWithTypedSlices(dirtyTemplate).(kdoc.Document)
			b.StartTimer()
			kdoc.NormalizeArrays(doc)
		}
	})
}
