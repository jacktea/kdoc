package transfer

import (
	"encoding/json"
	"math/rand"
	"os"
	"path/filepath"
	"runtime"
	"sort"
	"testing"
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
				rightCopy := cloneGenericMap(entry.RightBlock)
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
