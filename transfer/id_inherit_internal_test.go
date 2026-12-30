package transfer

import (
	"encoding/json"
	"math"
	"math/rand"
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"sort"
	"testing"

	"github.com/jacktea/kdoc/transfer/internal/kdocclone"
)

func referenceLIS(pairs []inheritPair) int {
	if len(pairs) <= 1 {
		return len(pairs)
	}
	sorted := make([]inheritPair, len(pairs))
	copy(sorted, pairs)
	sort.Slice(sorted, func(a, b int) bool {
		if sorted[a].left != sorted[b].left {
			return sorted[a].left < sorted[b].left
		}
		return sorted[a].right > sorted[b].right
	})
	dp := make([]int, len(sorted))
	best := 0
	for i := range sorted {
		dp[i] = 1
		for j := 0; j < i; j++ {
			if sorted[j].left < sorted[i].left && sorted[j].right < sorted[i].right && dp[j]+1 > dp[i] {
				dp[i] = dp[j] + 1
			}
		}
		if dp[i] > best {
			best = dp[i]
		}
	}
	return best
}

func TestLongestIncreasingPairsFenwickMatchesReferenceAndScales(t *testing.T) {
	t.Parallel()

	fixed := [][]inheritPair{
		{},
		{{left: 0, right: 0}},
		{{left: 0, right: 0}, {left: 1, right: 1}, {left: 2, right: 2}},
		{{left: 0, right: 5}, {left: 1, right: 4}, {left: 2, right: 3}},
		// Equal left and equal right must not form invalid non-strict chains.
		{{left: 1, right: 1}, {left: 1, right: 2}, {left: 1, right: 3}, {left: 2, right: 3}},
	}
	for idx, tc := range fixed {
		got := longestIncreasingPairs(tc)
		for i := 1; i < len(got); i++ {
			if !(got[i-1].left < got[i].left && got[i-1].right < got[i].right) {
				t.Fatalf("case %d not strictly increasing at %d: %+v", idx, i, got)
			}
		}
		if want := referenceLIS(tc); len(got) != want {
			t.Fatalf("case %d length mismatch: got %d want %d (%+v)", idx, len(got), want, got)
		}
	}

	rng := rand.New(rand.NewSource(42))
	for trial := 0; trial < 50; trial++ {
		n := rng.Intn(40)
		pairs := make([]inheritPair, n)
		for i := 0; i < n; i++ {
			pairs[i] = inheritPair{left: rng.Intn(15), right: rng.Intn(15)}
		}
		got := longestIncreasingPairs(pairs)
		for i := 1; i < len(got); i++ {
			if !(got[i-1].left < got[i].left && got[i-1].right < got[i].right) {
				t.Fatalf("trial %d not strictly increasing: %+v", trial, got)
			}
		}
		if want := referenceLIS(pairs); len(got) != want {
			t.Fatalf("trial %d length mismatch: got %d want %d", trial, len(got), want)
		}
	}

	// Scale sanity check (N = 10,000 completes quickly under O(N log N)).
	large := make([]inheritPair, 10000)
	for i := range large {
		large[i] = inheritPair{left: i, right: rng.Intn(10000)}
	}
	gotLarge := longestIncreasingPairs(large)
	if len(gotLarge) == 0 {
		t.Fatal("expected non-empty LIS for large input")
	}
	for i := 1; i < len(gotLarge); i++ {
		if !(gotLarge[i-1].left < gotLarge[i].left && gotLarge[i-1].right < gotLarge[i].right) {
			t.Fatalf("large result not strictly increasing at %d", i)
		}
	}
}

type canonicalNormEntry struct {
	Name        string         `json:"name"`
	KDocValid   bool           `json:"kdocValid"`
	ExpectEqual bool           `json:"expectEqual"`
	LeftBlock   map[string]any `json:"leftBlock"`
	RightBlock  map[string]any `json:"rightBlock"`
}

type canonicalNormMatrix struct {
	Entries []canonicalNormEntry `json:"entries"`
}

func TestSharedCanonicalNormalizationFixture(t *testing.T) {
	_, file, _, ok := runtime.Caller(0)
	if !ok {
		t.Fatal("runtime.Caller failed")
	}
	root := filepath.Clean(filepath.Join(filepath.Dir(file), ".."))
	path := filepath.Join(root, "packages", "kdoc-tiptap", "fixtures", "canonical-normalization-cases.json")
	raw, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("read canonical-normalization-cases.json: %v", err)
	}
	var matrix canonicalNormMatrix
	if err := json.Unmarshal(raw, &matrix); err != nil {
		t.Fatalf("parse canonical-normalization-cases.json: %v", err)
	}
	if len(matrix.Entries) == 0 {
		t.Fatal("canonical normalization matrix is empty")
	}

	for _, entry := range matrix.Entries {
		t.Run(entry.Name, func(t *testing.T) {
			leftSig := canonicalInheritSignature(entry.LeftBlock)
			rightSig := canonicalInheritSignature(entry.RightBlock)
			if (leftSig == rightSig) != entry.ExpectEqual {
				t.Errorf("signature equality mismatch: got %v want %v\nleft:  %s\nright: %s", leftSig == rightSig, entry.ExpectEqual, leftSig, rightSig)
			}
			if entry.KDocValid && entry.ExpectEqual {
				leftID, _ := entry.LeftBlock["id"].(string)
				rightCopy := kdocclone.CloneMap(entry.RightBlock)
				rightCopy["id"] = "b_imp_reassigned"
				existing := map[string]any{
					"schema":  "kdoc",
					"version": float64(1),
					"type":    "document",
					"content": []any{entry.LeftBlock},
				}
				imported := map[string]any{
					"schema":  "kdoc",
					"version": float64(1),
					"type":    "document",
					"content": []any{rightCopy},
				}
				out := InheritBlockIDs(existing, imported)
				gotID := out["content"].([]any)[0].(map[string]any)["id"]
				if leftID != "" && gotID != leftID {
					t.Errorf("expected InheritBlockIDs to reuse %q, got %q", leftID, gotID)
				}
			}
		})
	}
}

func TestStreamingCanonicalSignatureByteExactParity(t *testing.T) {
	t.Parallel()

	refSig := func(node map[string]any) string {
		raw, err := json.Marshal(canonicalizeInheritNode(node))
		if err != nil {
			return ""
		}
		return string(raw)
	}

	cases := []struct {
		name string
		node map[string]any
		want string // optional independent golden literal
		// semanticParityOnly avoids byte-for-byte comparison against encoding/json
		// where Go <=1.25 escapes invalid UTF-8 as \ufffd while Go 1.26+ emits UTF-8 U+FFFD (\xef\xbf\xbd).
		semanticParityOnly bool
	}{
		{
			name: "nil-map",
			node: nil,
			want: `{}`,
		},
		{
			name: "html-escape-and-control-chars",
			node: map[string]any{
				"type": "paragraph",
				"id":   "drop-me",
				"content": []any{
					map[string]any{
						"type": "text",
						"text": "<tag attr=\"x\">&\\\b\f\n\r\t\x00\x1f\u2028\u2029中文😀",
					},
				},
			},
			want: `{"content":[{"text":"\u003ctag attr=\"x\"\u003e\u0026\\\b\f\n\r\t\u0000\u001f\u2028\u2029中文😀","type":"text"}],"type":"paragraph"}`,
		},
		{
			name: "invalid-utf8-replaced",
			node: map[string]any{
				"type": "paragraph",
				"content": []any{
					map[string]any{"type": "text", "text": "a\xffb"},
				},
			},
			want:               "{\"content\":[{\"text\":\"a\ufffdb\",\"type\":\"text\"}],\"type\":\"paragraph\"}",
			semanticParityOnly: true,
		},
		{
			name: "merged-runs-dedup-and-sorted-marks",
			node: map[string]any{
				"type":  "paragraph",
				"id":    "p_1",
				"attrs": map[string]any{"align": "left", "indent": float64(0), "opacity": float64(100)},
				"content": []any{
					map[string]any{"type": "text", "text": ""},
					map[string]any{
						"type": "text",
						"text": "Hel",
						"marks": []any{
							map[string]any{"type": "strong"},
							map[string]any{"type": "strong"},
							map[string]any{"type": "em"},
							map[string]any{"type": "textStyle", "attrs": map[string]any{}},
							map[string]any{"type": "highlight", "attrs": map[string]any{"color": "#fef08a", "opacity": 100}},
						},
					},
					map[string]any{
						"type": "text",
						"text": "lo",
						"marks": []any{
							map[string]any{"type": "highlight", "attrs": map[string]any{"color": "#FEF08A"}},
							map[string]any{"type": "italic"},
							map[string]any{"type": "bold"},
						},
					},
					map[string]any{"type": "text", "text": "!", "marks": []any{map[string]any{"type": "textStyle", "attrs": map[string]any{"opacity": 100}}}},
					map[string]any{"type": "text", "text": "?", "marks": []any{map[string]any{"type": "bold"}}},
					map[string]any{"type": "text", "text": " (extra)", "extraKey": "keep"},
					map[string]any{"type": "text", "text": " tail"},
					map[string]any{"type": "hardBreak"},
					map[string]any{"type": "text", "text": "after"},
				},
			},
		},
		{
			name: "inline-hosts-default-empty-content",
			node: map[string]any{
				"type":    "codeBlock",
				"id":      "cb1",
				"attrs":   map[string]any{"wrap": false, "collapsed": false, "title": "", "language": ""},
				"content": "not-a-slice",
			},
			want: `{"content":[],"type":"codeBlock"}`,
		},
		{
			name: "nested-attrs-keep-id-and-preserve-horizontalRule-and-uppercase-hex",
			node: map[string]any{
				"type": "tableCell",
				"attrs": map[string]any{
					"id":      "drop-top-attr-id",
					"colspan": float64(1),
					"rowspan": 1,
					"meta": map[string]any{
						"id":              "keep-nested-id",
						"type":            "horizontalRule",
						"backgroundColor": "#a1b2c3",
						"dropNil":         nil,
						"emptyMap":        map[string]any{},
					},
					"items": []any{
						nil,
						map[string]any{"borderColor": "#00ffaa", "nilInObj": nil},
						"raw",
					},
				},
				"content": []any{
					map[string]any{"type": "horizontalRule", "id": "hr1"},
				},
			},
		},
		{
			name: "heading-numbering-and-non-text-marks-and-invalid-shapes",
			node: map[string]any{
				"type":  "heading",
				"attrs": map[string]any{"level": float64(2), "numbering": true, "numberingStart": int64(3), "align": "left", "indent": 0},
				"marks": []any{map[string]any{"type": "custom", "id": "dropped"}},
				"content": []any{
					map[string]any{"type": "text", "text": "ok", "marks": "not-slice"},
					map[string]any{"type": "text", "text": "ok2", "attrs": "not-map"},
					map[string]any{"type": nil, "text": "nil-type"},
				},
			},
		},
		{
			name: "all-scalar-types-and-float-formats",
			node: map[string]any{
				"type": "paragraph",
				"attrs": map[string]any{
					"i":      int(-42),
					"i32":    int32(32),
					"i64":    int64(9007199254740991),
					"f32":    float32(1.5),
					"f64":    float64(3.141592653589793),
					"negZero": math.Copysign(0, -1),
					"tiny":   float64(1e-7),
					"huge":   float64(1e21),
					"boolT":  true,
					"boolF":  false,
					"jnum":   json.Number("123.45"),
					"align":  "center",
				},
			},
		},
		{
			name: "nan-error-returns-empty",
			node: map[string]any{
				"type":  "paragraph",
				"attrs": map[string]any{"bad": math.NaN()},
			},
			want: "",
		},
		{
			name: "missing-type-and-empty-nested-content",
			node: map[string]any{
				"id": "only-id",
			},
			want: `{}`,
		},
		{
			name: "heading-numbering-false-drops-start-and-drawing-align",
			node: map[string]any{
				"type":  "heading",
				"attrs": map[string]any{"level": 1, "numbering": false, "numberingStart": 9},
				"content": []any{
					map[string]any{"type": "drawingBlock", "attrs": map[string]any{"align": "center", "drawingId": "d1"}},
					map[string]any{"type": "image", "attrs": map[string]any{"align": "left", "assetId": "a1"}},
					map[string]any{"type": "documentInclude", "attrs": map[string]any{"headingOffset": 0, "documentId": "doc1"}},
					map[string]any{"type": "orderedList", "attrs": map[string]any{"start": 1}},
					map[string]any{"type": "mathBlock", "attrs": map[string]any{"align": "center", "latex": "x<y&z>0"}},
					map[string]any{"type": "mermaidBlock", "attrs": map[string]any{"align": "center", "code": "A-->B"}},
				},
			},
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got := canonicalInheritSignature(tc.node)
			want := refSig(tc.node)
			if tc.semanticParityOnly {
				var gotVal, wantVal any
				if err := json.Unmarshal([]byte(got), &gotVal); err != nil {
					t.Fatalf("got invalid JSON %q: %v", got, err)
				}
				if err := json.Unmarshal([]byte(want), &wantVal); err != nil {
					t.Fatalf("want invalid JSON %q: %v", want, err)
				}
				if !reflect.DeepEqual(gotVal, wantVal) {
					t.Fatalf("signature semantic mismatch vs json.Marshal:\ngot:  %s\nwant: %s", got, want)
				}
			} else if got != want {
				t.Fatalf("signature mismatch vs json.Marshal:\ngot:  %s\nwant: %s", got, want)
			}
			if tc.want != "" && got != tc.want {
				t.Fatalf("signature mismatch vs golden:\ngot:  %s\nwant: %s", got, tc.want)
			}
		})
	}

	// Verify all shared canonical normalization fixture blocks match byte-for-byte.
	_, file, _, ok := runtime.Caller(0)
	if !ok {
		t.Fatal("runtime.Caller failed")
	}
	root := filepath.Clean(filepath.Join(filepath.Dir(file), ".."))
	fixRaw, err := os.ReadFile(filepath.Join(root, "packages", "kdoc-tiptap", "fixtures", "canonical-normalization-cases.json"))
	if err != nil {
		t.Fatalf("read canonical-normalization-cases.json: %v", err)
	}
	var matrix canonicalNormMatrix
	if err := json.Unmarshal(fixRaw, &matrix); err != nil {
		t.Fatalf("parse canonical-normalization-cases.json: %v", err)
	}
	for _, e := range matrix.Entries {
		if got, want := canonicalInheritSignature(e.LeftBlock), refSig(e.LeftBlock); got != want {
			t.Fatalf("fixture %s left mismatch:\ngot:  %s\nwant: %s", e.Name, got, want)
		}
		if got, want := canonicalInheritSignature(e.RightBlock), refSig(e.RightBlock); got != want {
			t.Fatalf("fixture %s right mismatch:\ngot:  %s\nwant: %s", e.Name, got, want)
		}
	}

	// Verify rich-document.json blocks match byte-for-byte.
	richRaw, err := os.ReadFile(filepath.Join(root, "schema", "kdoc", "fixtures", "rich-document.json"))
	if err != nil {
		t.Fatalf("read rich-document.json: %v", err)
	}
	var rich map[string]any
	if err := json.Unmarshal(richRaw, &rich); err != nil {
		t.Fatalf("parse rich-document.json: %v", err)
	}
	for i, item := range rich["content"].([]any) {
		blk := item.(map[string]any)
		if got, want := canonicalInheritSignature(blk), refSig(blk); got != want {
			t.Fatalf("rich-document block %d mismatch:\ngot:  %s\nwant: %s", i, got, want)
		}
	}
}
