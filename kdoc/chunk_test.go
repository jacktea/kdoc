package kdoc

import (
	"reflect"
	"strings"
	"testing"
)

func TestEstimateTokens(t *testing.T) {
	tests := []struct {
		name string
		text string
		want int
	}{
		{name: "empty", text: "", want: 0},
		{name: "whitespace_only", text: " \t\n\r\v\f\u00a0\u3000", want: 0},
		{name: "ascii_short", text: "hi", want: 1},
		{name: "ascii_exact_four", text: "abcd", want: 1},
		{name: "ascii_five", text: "abcde", want: 2},
		{name: "ascii_words", text: "hello world test", want: 2 + 2 + 1},
		{name: "cjk_chars", text: "结构感知分块", want: 6},
		{name: "cjk_fullwidth_and_hangul", text: "あア한Ａ豈", want: 5},
		{name: "mixed_cjk_ascii", text: "Go语言1.24版本API", want: 1 + 2 + 1 + 2 + 1},
		{name: "ideographic_space_flushes", text: "ab\u3000cd", want: 2},
		{name: "astral_emoji_code_point", text: "a😀b", want: 1}, // 3 runes -> (3+3)/4 = 1
		{name: "four_astral_emoji", text: "😀😀😀😀", want: 1},      // 4 runes -> (4+3)/4 = 1
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			if got := EstimateTokens(tc.text); got != tc.want {
				t.Fatalf("EstimateTokens(%q) = %d, want %d", tc.text, got, tc.want)
			}
		})
	}
}

func TestChunkDocumentEmptyAndNil(t *testing.T) {
	if got := ChunkDocument(nil, ChunkOptions{}); got == nil || len(got) != 0 {
		t.Fatalf("expected non-nil empty slice for nil doc, got %#v", got)
	}
	doc := Document{"schema": "kdoc", "version": float64(1), "type": "document", "content": []any{}}
	if got := ChunkDocument(doc, ChunkOptions{}); got == nil || len(got) != 0 {
		t.Fatalf("expected non-nil empty slice for empty doc, got %#v", got)
	}
}

func TestChunkDocumentHeadingsSectionsAndContainers(t *testing.T) {
	doc := Document{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type":    "heading",
				"id":      "h1",
				"attrs":   map[string]any{"level": float64(1)},
				"content": []any{map[string]any{"type": "text", "text": "Guide"}},
			},
			map[string]any{
				"type":    "heading",
				"id":      "h2",
				"attrs":   map[string]any{"level": float64(2)},
				"content": []any{map[string]any{"type": "text", "text": "Install"}},
			},
			map[string]any{
				"type":    "paragraph",
				"id":      "p1",
				"content": []any{map[string]any{"type": "text", "text": "Run install step."}},
			},
			map[string]any{
				"type":    "heading",
				"id":      "h3",
				"attrs":   map[string]any{"level": float64(2)},
				"content": []any{map[string]any{"type": "text", "text": "Containers"}},
			},
			map[string]any{
				"type": "tabs",
				"id":   "tabs1",
				"content": []any{
					map[string]any{
						"type":  "tab",
						"id":    "tab1",
						"attrs": map[string]any{"label": "Linux"},
						"content": []any{
							map[string]any{
								"type":    "paragraph",
								"id":      "tab_p1",
								"content": []any{map[string]any{"type": "text", "text": "apt install kdoc"}},
							},
						},
					},
				},
			},
			map[string]any{
				"type":  "details",
				"id":    "det1",
				"attrs": map[string]any{"summary": "Notes"},
				"content": []any{
					map[string]any{
						"type":  "callout",
						"id":    "co1",
						"attrs": map[string]any{"kind": "info"},
						"content": []any{
							map[string]any{
								"type":    "paragraph",
								"id":      "co_p1",
								"content": []any{map[string]any{"type": "text", "text": "Keep blocks atomic"}},
							},
						},
					},
				},
			},
			map[string]any{
				"type": "section",
				"id":   "sec1",
				"content": []any{
					map[string]any{
						"type":    "heading",
						"id":      "sec_h1",
						"attrs":   map[string]any{"level": float64(2)},
						"content": []any{map[string]any{"type": "text", "text": "Architecture"}},
					},
					map[string]any{
						"type":    "paragraph",
						"id":      "sec_p1",
						"content": []any{map[string]any{"type": "text", "text": "Section isolated text."}},
					},
					map[string]any{
						"type":  "drawingBlock",
						"id":    "drw1",
						"attrs": map[string]any{"drawingId": "d1", "version": float64(3), "title": "Topology"},
					},
				},
			},
			map[string]any{
				"type": "section",
				"id":   "sec2",
				"content": []any{
					map[string]any{
						"type":    "paragraph",
						"id":      "sec2_p1",
						"content": []any{map[string]any{"type": "text", "text": "Second section."}},
					},
				},
			},
		},
	}

	chunks := ChunkDocument(doc, ChunkOptions{
		DocumentID:   "doc-42",
		MaxTokens:    512,
		DrawingTexts: map[string]string{"d1:3": "API -> Worker"},
	})
	if len(chunks) != 4 {
		t.Fatalf("expected 4 chunks, got %d: %+v", len(chunks), chunks)
	}

	// Chunk 0: H1 + H2 merged with p1 (no orphan H1 chunk).
	c0 := chunks[0]
	if c0.ChunkIndex != 0 || c0.DocumentID != "doc-42" || c0.SectionID != "" {
		t.Fatalf("unexpected chunk0 meta: %+v", c0)
	}
	if !reflect.DeepEqual(c0.HeadingPath, []string{"Guide", "Install"}) {
		t.Fatalf("chunk0 heading_path = %v", c0.HeadingPath)
	}
	if c0.TopLevelBlockID != "h1" {
		t.Fatalf("chunk0 top_level_block_id = %q", c0.TopLevelBlockID)
	}
	if !reflect.DeepEqual(c0.BlockIDs, []string{"h1", "h2", "p1"}) {
		t.Fatalf("chunk0 block_ids = %v", c0.BlockIDs)
	}

	// Chunk 1: H2 "Containers" popped "Install", keeps tabs + details atomic.
	c1 := chunks[1]
	if !reflect.DeepEqual(c1.HeadingPath, []string{"Guide", "Containers"}) {
		t.Fatalf("chunk1 heading_path = %v", c1.HeadingPath)
	}
	if !reflect.DeepEqual(c1.TopLevelBlockIDs, []string{"h3", "tabs1", "det1"}) {
		t.Fatalf("chunk1 top_level_block_ids = %v", c1.TopLevelBlockIDs)
	}
	if !reflect.DeepEqual(c1.BlockIDs, []string{"h3", "tab1", "tab_p1", "det1", "co_p1"}) {
		t.Fatalf("chunk1 block_ids = %v", c1.BlockIDs)
	}
	if !strings.Contains(c1.Text, "Linux\napt install kdoc\n\nNotes\nKeep blocks atomic") {
		t.Fatalf("unexpected chunk1 text: %q", c1.Text)
	}

	// Chunk 2: sec1 isolated with top_level_block_id == "sec1" and drawing overlay.
	c2 := chunks[2]
	if c2.SectionID != "sec1" || c2.TopLevelBlockID != "sec1" {
		t.Fatalf("chunk2 section/top mismatch: %+v", c2)
	}
	if !reflect.DeepEqual(c2.HeadingPath, []string{"Architecture"}) {
		t.Fatalf("chunk2 heading_path = %v", c2.HeadingPath)
	}
	if !strings.Contains(c2.Text, "Topology\nAPI -> Worker") {
		t.Fatalf("chunk2 missing drawing overlay: %q", c2.Text)
	}

	// Chunk 3: sec2 does not inherit sec1 headingPath.
	c3 := chunks[3]
	if c3.SectionID != "sec2" || c3.TopLevelBlockID != "sec2" {
		t.Fatalf("chunk3 section/top mismatch: %+v", c3)
	}
	if c3.HeadingPath == nil || len(c3.HeadingPath) != 0 {
		t.Fatalf("expected empty non-nil heading_path for sec2, got %#v", c3.HeadingPath)
	}
}

func TestChunkDocumentOversizedAtomicBlocks(t *testing.T) {
	longCode := strings.Repeat("fmt.Println(\"hello world\")\n", 40)
	longCell := strings.Repeat("cellword ", 80)
	doc := Document{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type":    "paragraph",
				"id":      "p_intro",
				"content": []any{map[string]any{"type": "text", "text": "Intro"}},
			},
			map[string]any{
				"type":    "codeBlock",
				"id":      "cb_big",
				"attrs":   map[string]any{"language": "go"},
				"content": []any{map[string]any{"type": "text", "text": longCode}},
			},
			map[string]any{
				"type": "table",
				"id":   "tbl_big",
				"content": []any{
					map[string]any{
						"type": "tableRow",
						"id":   "tr1",
						"content": []any{
							map[string]any{
								"type": "tableCell",
								"id":   "tc1",
								"content": []any{
									map[string]any{
										"type":    "paragraph",
										"id":      "tc_p1",
										"content": []any{map[string]any{"type": "text", "text": longCell}},
									},
								},
							},
						},
					},
				},
			},
		},
	}

	chunks := ChunkDocument(doc, ChunkOptions{MaxTokens: 32})
	if len(chunks) != 3 {
		t.Fatalf("expected 3 chunks, got %d: %+v", len(chunks), chunks)
	}
	if chunks[0].Oversized {
		t.Fatalf("intro chunk should not be oversized: %+v", chunks[0])
	}
	if !chunks[1].Oversized || chunks[1].TopLevelBlockID != "cb_big" || chunks[1].Text != longCode {
		t.Fatalf("codeBlock was truncated or missing oversized flag: %+v", chunks[1])
	}
	if !chunks[2].Oversized || chunks[2].TopLevelBlockID != "tbl_big" || chunks[2].Text != longCell {
		t.Fatalf("table was truncated or missing oversized flag: %+v", chunks[2])
	}
}

func TestChunkDocumentOverlapMinTokensAndCustomCounter(t *testing.T) {
	doc := Document{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type":    "heading",
				"id":      "h1",
				"attrs":   map[string]any{"level": float64(1)},
				"content": []any{map[string]any{"type": "text", "text": "Topic"}},
			},
			map[string]any{
				"type":    "paragraph",
				"id":      "p1",
				"content": []any{map[string]any{"type": "text", "text": "alpha"}},
			},
			map[string]any{
				"type":    "paragraph",
				"id":      "p2",
				"content": []any{map[string]any{"type": "text", "text": "beta"}},
			},
			map[string]any{
				"type":    "paragraph",
				"id":      "p3",
				"content": []any{map[string]any{"type": "text", "text": "gamma"}},
			},
			map[string]any{
				"type":    "paragraph",
				"id":      "p4",
				"content": []any{map[string]any{"type": "text", "text": "z"}},
			},
		},
	}

	// Custom counter: every string length counts as token count.
	counter := func(s string) int { return len(s) }
	chunks := ChunkDocument(doc, ChunkOptions{
		MaxTokens:     15,
		OverlapBlocks: 1,
		TokenCounter:  counter,
	})
	// h1(5) + p1(5) + p2(4) = 14 <= 15 -> flush [h1, p1, p2]
	// overlap p2(4) + p3(5) + p4(1) = 10 <= 15 -> [p2, p3, p4]
	if len(chunks) != 2 {
		t.Fatalf("expected 2 chunks with overlap, got %d: %+v", len(chunks), chunks)
	}
	if !reflect.DeepEqual(chunks[0].BlockIDs, []string{"h1", "p1", "p2"}) {
		t.Fatalf("chunk0 blocks = %v", chunks[0].BlockIDs)
	}
	if !reflect.DeepEqual(chunks[1].BlockIDs, []string{"p2", "p3", "p4"}) {
		t.Fatalf("chunk1 blocks = %v (expected p2 overlap)", chunks[1].BlockIDs)
	}

	// Test minTokens respects maxTokens (must not merge if combined exceeds maxTokens)
	// and overlap does not attach to oversized units or exceed maxTokens.
	noMerge := ChunkDocument(doc, ChunkOptions{
		MaxTokens:     15,
		MinTokens:     12,
		OverlapBlocks: 1,
		TokenCounter: func(s string) int {
			switch s {
			case "Topic":
				return 3
			case "alpha":
				return 5
			case "beta":
				return 5
			case "gamma":
				return 4
			case "z":
				return 1
			default:
				return len(s)
			}
		},
	})
	// chunk0: h1(3)+p1(5)+p2(5)=13; p3(4) triggers flush -> overlap p2(5)+p3(4)+p4(1)=10 (<12)
	// merging deduped p3(4)+p4(1)=5 into chunk0(13) would be 18 > 15, so keep 2 chunks.
	if len(noMerge) != 2 {
		t.Fatalf("expected 2 chunks (merge blocked by maxTokens), got %d: %+v", len(noMerge), noMerge)
	}
	if !reflect.DeepEqual(noMerge[1].BlockIDs, []string{"p2", "p3", "p4"}) {
		t.Fatalf("chunk1 block_ids = %v", noMerge[1].BlockIDs)
	}

	// Overlap is dropped when carry + next unit exceeds maxTokens.
	noCarry := ChunkDocument(doc, ChunkOptions{
		MaxTokens:     14,
		OverlapBlocks: 1,
		TokenCounter: func(s string) int {
			switch s {
			case "Topic":
				return 2
			case "alpha":
				return 5
			case "beta":
				return 6
			case "gamma":
				return 10
			case "z":
				return 1
			default:
				return len(s)
			}
		},
	})
	if len(noCarry) != 2 || !reflect.DeepEqual(noCarry[1].BlockIDs, []string{"p3", "p4"}) {
		t.Fatalf("expected overlap dropped when carry+unit>maxTokens, got %+v", noCarry)
	}
}
