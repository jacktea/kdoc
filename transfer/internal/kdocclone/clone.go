// Package kdocclone provides recursive deep cloning for decoded KDoc JSON maps
// and values without routing common JSON trees through encoding/json.
package kdocclone

import "encoding/json"

// CloneMap returns a deep clone of src with all nested containers disconnected
// and integer, float32, and valid json.Number scalars normalized to float64.
// A nil input returns nil.
func CloneMap(src map[string]any) map[string]any {
	if src == nil {
		return nil
	}
	out := make(map[string]any, len(src))
	for k, v := range src {
		out[k] = CloneValue(v)
	}
	return out
}

// CloneValue recursively deep-clones val, normalizing numeric scalars to float64
// and converting typed JSON-like slices and maps to []any / map[string]any to
// preserve JSON round-trip semantics. Unexpected custom Go types fall back to
// encoding/json marshal/unmarshal.
func CloneValue(val any) any {
	switch v := val.(type) {
	case nil, string, bool, float64:
		return v
	case float32:
		return float64(v)
	case int:
		return float64(v)
	case int8:
		return float64(v)
	case int16:
		return float64(v)
	case int32:
		return float64(v)
	case int64:
		return float64(v)
	case uint:
		return float64(v)
	case uint8:
		return float64(v)
	case uint16:
		return float64(v)
	case uint32:
		return float64(v)
	case uint64:
		return float64(v)
	case uintptr:
		return float64(v)
	case json.Number:
		if f, err := v.Float64(); err == nil {
			return f
		}
		return cloneJSONFallback(v)
	case map[string]any:
		if v == nil {
			return nil
		}
		return CloneMap(v)
	case []any:
		if v == nil {
			return nil
		}
		out := make([]any, len(v))
		for i, item := range v {
			out[i] = CloneValue(item)
		}
		return out
	case []map[string]any:
		if v == nil {
			return nil
		}
		out := make([]any, len(v))
		for i, item := range v {
			if item == nil {
				out[i] = nil
				continue
			}
			out[i] = CloneMap(item)
		}
		return out
	case []string:
		if v == nil {
			return nil
		}
		out := make([]any, len(v))
		for i, item := range v {
			out[i] = item
		}
		return out
	case map[string]string:
		if v == nil {
			return nil
		}
		out := make(map[string]any, len(v))
		for k, item := range v {
			out[k] = item
		}
		return out
	default:
		return cloneJSONFallback(v)
	}
}

func cloneJSONFallback(val any) any {
	raw, err := json.Marshal(val)
	if err != nil {
		return val
	}
	var out any
	if err := json.Unmarshal(raw, &out); err != nil {
		return val
	}
	return out
}
