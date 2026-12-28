package transfer_test

import (
	"testing"

	"github.com/jacktea/kdoc/transfer"
)

func TestInheritBlockIDsPreservesExistingAndAvoidsCollisions(t *testing.T) {
	t.Parallel()

	existing := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type":    "heading",
				"id":      "b_imp_1",
				"attrs":   map[string]any{"level": float64(1)},
				"content": []any{map[string]any{"type": "text", "text": "System Overview"}},
			},
			map[string]any{
				"type":    "paragraph",
				"id":      "b_orig_p1",
				"content": []any{map[string]any{"type": "text", "text": "系统在接收到 Webhook 事件后，应在 3 秒内返回 200 状态码并记录日志。"}},
			},
			map[string]any{
				"type": "bulletList",
				"id":   "b_orig_list",
				"content": []any{
					map[string]any{
						"type": "listItem",
						"id":   "b_orig_li1",
						"content": []any{
							map[string]any{"type": "paragraph", "id": "b_orig_lip1", "content": []any{map[string]any{"type": "text", "text": "Item Alpha"}}},
						},
					},
				},
			},
			map[string]any{
				"type":  "image",
				"id":    "b_orig_img",
				"attrs": map[string]any{"assetId": "a_same_asset", "align": "center"},
			},
		},
	}

	// Imported doc inserts a brand new block at top with raw id "b_imp_1" (collides
	// with existing heading's inherited id "b_imp_1"), slightly edits paragraph,
	// splits identical text runs in the list item, and re-numbers everything.
	imported := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type":    "paragraph",
				"id":      "b_imp_1",
				"content": []any{map[string]any{"type": "text", "text": "Brand new intro paragraph"}},
			},
			map[string]any{
				"type":    "heading",
				"id":      "b_imp_2",
				"attrs":   map[string]any{"level": float64(1), "align": "left"},
				"content": []any{map[string]any{"type": "text", "text": "System Overview"}},
			},
			map[string]any{
				"type":    "paragraph",
				"id":      "b_imp_3",
				"content": []any{map[string]any{"type": "text", "text": "系统接收到 Webhook 事件通知后，必须在 3 秒内响应 200 状态码并记录日志。"}},
			},
			map[string]any{
				"type": "bulletList",
				"id":   "b_imp_4",
				"content": []any{
					map[string]any{
						"type": "listItem",
						"id":   "b_imp_5",
						"content": []any{
							map[string]any{
								"type": "paragraph",
								"id":   "b_imp_6",
								"content": []any{
									map[string]any{"type": "text", "text": "Item "},
									map[string]any{"type": "text", "text": "Alpha"},
								},
							},
						},
					},
				},
			},
			map[string]any{
				"type":  "image",
				"id":    "b_imp_7",
				"attrs": map[string]any{"assetId": "a_same_asset", "align": "center"},
			},
		},
	}

	out := transfer.InheritBlockIDs(existing, imported)
	if err := transfer.ValidateKDocBody(out); err != nil {
		t.Fatalf("InheritBlockIDs output failed KDoc validation: %v", err)
	}

	blocks := out["content"].([]any)
	newIntro := blocks[0].(map[string]any)
	if newIntro["id"] == "b_imp_1" {
		t.Fatalf("newly inserted block must not collide with inherited b_imp_1: %+v", newIntro)
	}
	if blocks[1].(map[string]any)["id"] != "b_imp_1" {
		t.Fatalf("heading should inherit b_imp_1, got %v", blocks[1].(map[string]any)["id"])
	}
	if blocks[2].(map[string]any)["id"] != "b_orig_p1" {
		t.Fatalf("slightly edited paragraph should inherit b_orig_p1, got %v", blocks[2].(map[string]any)["id"])
	}
	list := blocks[3].(map[string]any)
	if list["id"] != "b_orig_list" {
		t.Fatalf("bulletList should inherit b_orig_list, got %v", list["id"])
	}
	li := list["content"].([]any)[0].(map[string]any)
	if li["id"] != "b_orig_li1" {
		t.Fatalf("listItem should inherit b_orig_li1, got %v", li["id"])
	}
	lip := li["content"].([]any)[0].(map[string]any)
	if lip["id"] != "b_orig_lip1" {
		t.Fatalf("listItem paragraph should inherit b_orig_lip1, got %v", lip["id"])
	}
	if blocks[4].(map[string]any)["id"] != "b_orig_img" {
		t.Fatalf("image should inherit b_orig_img, got %v", blocks[4].(map[string]any)["id"])
	}
	// Original imported map must remain untouched.
	origHeading := imported["content"].([]any)[1].(map[string]any)
	if origHeading["id"] != "b_imp_2" {
		t.Fatalf("input imported map was mutated: %v", origHeading["id"])
	}
}

func TestInheritBlockIDsRecursesIntoSection(t *testing.T) {
	t.Parallel()

	existing := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type": "section",
				"id":   "sec-orig-1",
				"content": []any{
					map[string]any{
						"type":    "paragraph",
						"id":      "sec-p-1",
						"content": []any{map[string]any{"type": "text", "text": "系统必须在断电后 10 秒内保存所有当前会话状态。"}},
					},
				},
			},
			map[string]any{
				"type": "section",
				"id":   "sec-orig-2",
				"content": []any{
					map[string]any{
						"type":    "heading",
						"id":      "sec-h-2",
						"attrs":   map[string]any{"level": float64(2)},
						"content": []any{map[string]any{"type": "text", "text": "安全要求"}},
					},
				},
			},
		},
	}

	imported := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type": "section",
				"id":   "sec-imp-2",
				"content": []any{
					map[string]any{
						"type":    "heading",
						"id":      "sec-imp-h2",
						"attrs":   map[string]any{"level": float64(2)},
						"content": []any{map[string]any{"type": "text", "text": "安全要求"}},
					},
				},
			},
			map[string]any{
				"type": "section",
				"id":   "sec-imp-1",
				"content": []any{
					map[string]any{
						"type":    "paragraph",
						"id":      "sec-imp-p1",
						"content": []any{map[string]any{"type": "text", "text": "系统必须在断电后 5 秒内保存所有当前会话状态。"}},
					},
				},
			},
		},
	}

	out := transfer.InheritBlockIDs(existing, imported)
	if err := transfer.ValidateKDocBody(out); err != nil {
		t.Fatalf("InheritBlockIDs section output invalid: %v", err)
	}
	secs := out["content"].([]any)
	secFirst := secs[0].(map[string]any)
	if secFirst["id"] != "sec-orig-2" {
		t.Fatalf("moved section should inherit sec-orig-2, got %v", secFirst["id"])
	}
	if secFirst["content"].([]any)[0].(map[string]any)["id"] != "sec-h-2" {
		t.Fatalf("child heading inside moved section should inherit sec-h-2")
	}
	secSecond := secs[1].(map[string]any)
	if secSecond["id"] != "sec-orig-1" {
		t.Fatalf("slightly edited section should inherit sec-orig-1, got %v", secSecond["id"])
	}
	if secSecond["content"].([]any)[0].(map[string]any)["id"] != "sec-p-1" {
		t.Fatalf("slightly edited child paragraph should inherit sec-p-1")
	}
}

func TestExportedPrimitivesAndInheritOptions(t *testing.T) {
	t.Parallel()

	pA := map[string]any{
		"type":    "paragraph",
		"id":      "old-1",
		"attrs":   map[string]any{"align": "left"},
		"content": []any{map[string]any{"type": "text", "text": "Hello", "marks": []any{map[string]any{"type": "strong"}}}},
	}
	pB := map[string]any{
		"type":    "paragraph",
		"id":      "new-9",
		"content": []any{map[string]any{"type": "text", "text": "Hello", "marks": []any{map[string]any{"type": "bold"}}}},
	}
	if transfer.CanonicalBlockSignature(pA) != transfer.CanonicalBlockSignature(pB) {
		t.Fatalf("expected canonical signatures to match")
	}
	if got := transfer.BlockReadableText(pA); got != "Hello" {
		t.Fatalf("BlockReadableText = %q, want Hello", got)
	}
	if sim := transfer.BigramDiceSimilarity("供电电压要求", "供电电压约束"); sim <= 0.4 || sim >= 1.0 {
		t.Fatalf("unexpected BigramDiceSimilarity: %f", sim)
	}
	if sim := transfer.BigramDiceSimilarity("A", "A"); sim != 1.0 {
		t.Fatalf("single-char identical similarity = %f, want 1.0", sim)
	}
	if sim := transfer.BigramDiceSimilarity("", ""); sim != 1.0 {
		t.Fatalf("empty identical similarity = %f, want 1.0", sim)
	}
	lis := transfer.LongestIncreasingIndexPairs([]transfer.IndexPair{
		{Left: 0, Right: 2}, {Left: 1, Right: 0}, {Left: 2, Right: 1}, {Left: 3, Right: 3},
	})
	if len(lis) != 3 {
		t.Fatalf("expected LIS length 3, got %+v", lis)
	}

	existing := map[string]any{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			map[string]any{"type": "paragraph", "id": "orig_p1", "content": []any{map[string]any{"type": "text", "text": "Original alpha text"}}},
			map[string]any{"type": "paragraph", "id": "orig_p2", "content": []any{map[string]any{"type": "text", "text": "Original beta text"}}},
		},
	}
	imported := map[string]any{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			map[string]any{"type": "paragraph", "id": "imp_1", "content": []any{map[string]any{"type": "text", "text": "Completely rewritten first line"}}},
			map[string]any{"type": "paragraph", "id": "imp_2", "content": []any{map[string]any{"type": "text", "text": "Completely rewritten second line"}}},
			map[string]any{"type": "paragraph", "id": "ext_used_1", "content": []any{map[string]any{"type": "text", "text": "Brand new third line"}}},
		},
	}
	// Pin right[1] -> orig_p1, positional fallback should pair right[0] -> orig_p2? No, right[0] is before right[1] (left=0), so right[0] has no left before 0.
	// Use pinned right[0] -> orig_p2? Instead verify positional fallback with unpinned, and pinned anchor separately.
	posOut := transfer.InheritBlockIDsWithOptions(existing, imported, transfer.InheritBlockIDOptions{
		ExternalUsedIDs:    map[string]bool{"ext_used_1": true},
		PositionalFallback: true,
	})
	posContent := posOut["content"].([]any)
	if posContent[0].(map[string]any)["id"] != "orig_p1" || posContent[1].(map[string]any)["id"] != "orig_p2" {
		t.Fatalf("expected positional fallback to keep orig_p1/orig_p2, got %v / %v", posContent[0].(map[string]any)["id"], posContent[1].(map[string]any)["id"])
	}
	if thirdID := posContent[2].(map[string]any)["id"]; thirdID == "orig_p1" || thirdID == "orig_p2" || thirdID == "ext_used_1" {
		t.Fatalf("expected fresh non-colliding ID for third block, got %v", thirdID)
	}

	pinnedOut := transfer.InheritBlockIDsWithOptions(existing, map[string]any{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			map[string]any{"type": "paragraph", "id": "imp_x", "content": []any{map[string]any{"type": "text", "text": "Total rewrite of p2"}}},
		},
	}, transfer.InheritBlockIDOptions{
		PinnedRightToLeftID: map[int]string{0: "orig_p2"},
	})
	if got := pinnedOut["content"].([]any)[0].(map[string]any)["id"]; got != "orig_p2" {
		t.Fatalf("expected pinned anchor orig_p2, got %v", got)
	}
}

func TestBigramDiceSimilarityExactParity(t *testing.T) {
	t.Parallel()

	refDice := func(a, b string) float64 {
		na := ""
		nb := ""
		// Independent reference matching spec: collapse Unicode whitespace to single space.
		collapse := func(s string) string {
			var out []rune
			inSpace := false
			for _, r := range s {
				if r == ' ' || r == '\t' || r == '\n' || r == '\r' || r == '\u00A0' || r == '\u3000' {
					if len(out) > 0 {
						inSpace = true
					}
					continue
				}
				if inSpace {
					out = append(out, ' ')
					inSpace = false
				}
				out = append(out, r)
			}
			return string(out)
		}
		na = collapse(a)
		nb = collapse(b)
		if na == "" && nb == "" {
			return 1.0
		}
		if na == "" || nb == "" {
			return 0.0
		}
		if na == nb {
			return 1.0
		}
		ra := []rune(na)
		rb := []rune(nb)
		if len(ra) < 2 || len(rb) < 2 {
			return 0.0
		}
		ga := map[string]int{}
		for i := 0; i < len(ra)-1; i++ {
			ga[string(ra[i:i+2])]++
		}
		gb := map[string]int{}
		for i := 0; i < len(rb)-1; i++ {
			gb[string(rb[i:i+2])]++
		}
		inter := 0
		for k, va := range ga {
			vb := gb[k]
			if va < vb {
				inter += va
			} else {
				inter += vb
			}
		}
		return float64(2*inter) / float64((len(ra)-1)+(len(rb)-1))
	}

	cases := []struct {
		name string
		a, b string
		want float64
	}{
		{"both-empty", "", "", 1.0},
		{"whitespace-only-equal", " \t\n\u3000 ", "\u00A0\r\n", 1.0},
		{"one-empty", "abc", "", 0.0},
		{"one-rune-equal", "😀", "😀", 1.0},
		{"one-rune-diff", "a", "b", 0.0},
		{"one-rune-vs-two", "a", "ab", 0.0},
		{"ascii-worked-example", "night", "nacht", 0.25}, // bigrams: ni,ig,gh,ht vs na,ac,ch,ht -> 2*1/(4+4)=0.25
		{"ascii-whitespace-collapsed", "  foo \t\n bar ", "foo   bar", 1.0},
		{"repeated-bigrams", "aaaa", "aa", 0.5}, // aa:3 vs aa:1 -> 2*1/(3+1)=0.5
		{"cjk", "供电电压要求\t测试", "供电电压约束 测试", refDice("供电电压要求\t测试", "供电电压约束 测试")},
		{"emoji-supplementary-plane", "😀🚀\u3000🔥𠀀!", "😀🚀 🔥𠀀?", refDice("😀🚀\u3000🔥𠀀!", "😀🚀 🔥𠀀?")},
		{"emoji-distinct-high-bits", "😀a", "😃a", 0.0},
		{"mixed-unicode-normalization", " \n 系统  12V\u00A0DC 😀  ", "系统 12V DC 😀", 1.0},
		{"mixed-long-diff", "αβγδ😀中文\t123", "αβγδ😃中文 123", refDice("αβγδ😀中文\t123", "αβγδ😃中文 123")},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got := transfer.BigramDiceSimilarity(tc.a, tc.b)
			if got != tc.want {
				t.Fatalf("BigramDiceSimilarity(%q, %q) = %.17g, want %.17g", tc.a, tc.b, got, tc.want)
			}
			gotRev := transfer.BigramDiceSimilarity(tc.b, tc.a)
			if gotRev != tc.want {
				t.Fatalf("BigramDiceSimilarity(%q, %q) = %.17g, want %.17g", tc.b, tc.a, gotRev, tc.want)
			}
		})
	}
}
