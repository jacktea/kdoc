package kdocclone_test

import (
	"encoding/json"
	"reflect"
	"testing"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer/internal/kdocclone"
)

type customStruct struct {
	Name  string `json:"name"`
	Count int    `json:"count"`
}

func TestCloneMapIsolatesContainersAndNormalizesScalars(t *testing.T) {
	t.Parallel()

	if got := kdocclone.CloneMap(nil); got != nil {
		t.Fatalf("CloneMap(nil) = %#v, want nil", got)
	}

	nestedMap := map[string]any{"x": 1, "y": int64(2), "z": float32(3.5)}
	nestedSlice := []any{uint(4), json.Number("5.25"), map[string]any{"inner": "a"}}
	mapSlice := []map[string]any{{"k": int32(6)}, nil}
	strSlice := []string{"p", "q"}
	strMap := map[string]string{"lang": "zh"}
	blocks := []kdoc.Block{{"type": "paragraph", "id": "b1", "attrs": map[string]any{"indent": 2}}}
	var nilAnySlice []any
	var nilMapSlice []map[string]any
	var nilStrSlice []string
	var nilStrMap map[string]string
	var nilNestedMap map[string]any
	emptyAnySlice := []any{}
	emptyMap := map[string]any{}

	src := map[string]any{
		"nestedMap":    nestedMap,
		"nestedSlice":  nestedSlice,
		"mapSlice":     mapSlice,
		"strSlice":     strSlice,
		"strMap":       strMap,
		"blocks":       blocks,
		"nilAnySlice":  nilAnySlice,
		"nilMapSlice":  nilMapSlice,
		"nilStrSlice":  nilStrSlice,
		"nilStrMap":    nilStrMap,
		"nilNestedMap": nilNestedMap,
		"emptySlice":   emptyAnySlice,
		"emptyMap":     emptyMap,
		"i8":           int8(-8),
		"i16":          int16(-16),
		"u8":           uint8(8),
		"u16":          uint16(16),
		"u32":          uint32(32),
		"u64":          uint64(64),
		"f64":          float64(7.5),
		"flag":         true,
		"text":         "hello",
		"nil":          nil,
		"custom":       customStruct{Name: "alpha", Count: 9},
	}

	got := kdocclone.CloneMap(src)

	want := map[string]any{
		"nestedMap":    map[string]any{"x": float64(1), "y": float64(2), "z": float64(3.5)},
		"nestedSlice":  []any{float64(4), float64(5.25), map[string]any{"inner": "a"}},
		"mapSlice":     []any{map[string]any{"k": float64(6)}, nil},
		"strSlice":     []any{"p", "q"},
		"strMap":       map[string]any{"lang": "zh"},
		"blocks":       []any{map[string]any{"type": "paragraph", "id": "b1", "attrs": map[string]any{"indent": float64(2)}}},
		"nilAnySlice":  nil,
		"nilMapSlice":  nil,
		"nilStrSlice":  nil,
		"nilStrMap":    nil,
		"nilNestedMap": nil,
		"emptySlice":   []any{},
		"emptyMap":     map[string]any{},
		"i8":           float64(-8),
		"i16":          float64(-16),
		"u8":           float64(8),
		"u16":          float64(16),
		"u32":          float64(32),
		"u64":          float64(64),
		"f64":          float64(7.5),
		"flag":         true,
		"text":         "hello",
		"nil":          nil,
		"custom":       map[string]any{"name": "alpha", "count": float64(9)},
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("CloneMap mismatch:\ngot:  %#v\nwant: %#v", got, want)
	}

	// Verify non-nil empty slice stays non-nil (JSON [] vs null distinction).
	if es, ok := got["emptySlice"].([]any); !ok || es == nil {
		t.Fatalf("emptySlice should stay non-nil empty []any{}, got %#v", got["emptySlice"])
	}
	// Verify typed nil containers normalize to untyped nil (JSON null parity).
	for _, key := range []string{"nilAnySlice", "nilMapSlice", "nilStrSlice", "nilStrMap", "nilNestedMap"} {
		if got[key] != nil {
			t.Fatalf("%s should be untyped nil, got %T (%#v)", key, got[key], got[key])
		}
	}
	if elem := got["mapSlice"].([]any)[1]; elem != nil {
		t.Fatalf("nil element inside []map[string]any should be untyped nil, got %T (%#v)", elem, elem)
	}
	for _, tc := range []struct {
		name string
		val  any
	}{
		{"[]any(nil)", []any(nil)},
		{"[]map[string]any(nil)", []map[string]any(nil)},
		{"[]string(nil)", []string(nil)},
		{"map[string]string(nil)", map[string]string(nil)},
		{"map[string]any(nil)", map[string]any(nil)},
	} {
		if out := kdocclone.CloneValue(tc.val); out != nil {
			t.Fatalf("CloneValue(%s) = %T (%#v), want untyped nil", tc.name, out, out)
		}
	}

	// Mutate clone and verify source containers are completely disconnected.
	got["nestedMap"].(map[string]any)["x"] = float64(999)
	got["nestedSlice"].([]any)[2].(map[string]any)["inner"] = "changed"
	got["mapSlice"].([]any)[0].(map[string]any)["k"] = float64(999)
	got["strSlice"].([]any)[0] = "changed"
	got["strMap"].(map[string]any)["lang"] = "en"
	got["blocks"].([]any)[0].(map[string]any)["attrs"].(map[string]any)["indent"] = float64(99)

	if nestedMap["x"] != 1 {
		t.Fatalf("nestedMap mutated: %#v", nestedMap)
	}
	if nestedSlice[2].(map[string]any)["inner"] != "a" {
		t.Fatalf("nestedSlice mutated: %#v", nestedSlice)
	}
	if mapSlice[0]["k"] != int32(6) {
		t.Fatalf("mapSlice mutated: %#v", mapSlice)
	}
	if strSlice[0] != "p" {
		t.Fatalf("strSlice mutated: %#v", strSlice)
	}
	if strMap["lang"] != "zh" {
		t.Fatalf("strMap mutated: %#v", strMap)
	}
	if blocks[0]["attrs"].(map[string]any)["indent"] != 2 {
		t.Fatalf("blocks mutated: %#v", blocks)
	}
}

func TestCloneValueHandlesJSONNumberAndUnmarshalableFallback(t *testing.T) {
	t.Parallel()

	if got := kdocclone.CloneValue(json.Number("42")); got != float64(42) {
		t.Fatalf("CloneValue(json.Number(42)) = %#v, want float64(42)", got)
	}
	if got := kdocclone.CloneValue(json.Number("not-a-number")); got != json.Number("not-a-number") {
		t.Fatalf("CloneValue(invalid json.Number) = %#v, want original", got)
	}
	ch := make(chan int)
	if got := kdocclone.CloneValue(ch); got != ch {
		t.Fatalf("CloneValue(chan) should return original on JSON fallback error")
	}
}
