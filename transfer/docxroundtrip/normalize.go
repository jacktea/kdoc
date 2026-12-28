package docxroundtrip

import (
	"encoding/json"
	"sort"
	"strings"

	"github.com/jacktea/kdoc/transfer"
)

// NormalizeOptions configures noise normalization for round-trip comparison.
type NormalizeOptions struct {
	ReadonlyMarkers []string
	ReqNestingLevel int
	AssetDimsByID   map[string][2]int
}

// RestoreImageAssetIDs walks blocks recursively and replaces any placeholderAssetID
// whose bytes match an entry in known (by SHA-256 or dimension + dHash <= 4) with
// the original assetId from ExportSnapshot.AssetFingerprints.
func RestoreImageAssetIDs(blocks []any, imageBytes map[string][]byte, known map[string]AssetFingerprint) int {
	if len(blocks) == 0 || len(imageBytes) == 0 || len(known) == 0 {
		return 0
	}
	cache := make(map[string]string)
	restored := 0
	var walk func(nodes []any)
	walk = func(nodes []any) {
		for _, raw := range nodes {
			m, ok := raw.(map[string]any)
			if !ok {
				continue
			}
			typ, _ := m["type"].(string)
			if typ == "image" || typ == "attachment" {
				if attrs, ok := m["attrs"].(map[string]any); ok {
					aid, _ := attrs["assetId"].(string)
					if aid != "" {
						if mapped, cached := cache[aid]; cached {
							if mapped != "" {
								attrs["assetId"] = mapped
								restored++
							}
						} else if data, ok := imageBytes[aid]; ok && len(data) > 0 {
							if origID, matched, _ := MatchAssetFingerprint(data, "", known); matched {
								cache[aid] = origID
								attrs["assetId"] = origID
								restored++
							} else {
								cache[aid] = ""
							}
						}
					}
				}
			}
			if children, ok := m["content"].([]any); ok {
				walk(children)
			}
		}
	}
	walk(blocks)
	return restored
}

// NormalizeSectionForCompare returns a deep-cloned, noise-normalized section node
// suitable for canonical comparison against ExportSnapshot.BaseDocument or CurrentDocument.
// Code blocks preserve internal indentation, newlines, and non-breaking spaces verbatim.
func NormalizeSectionForCompare(sec map[string]any, opts NormalizeOptions) map[string]any {
	if sec == nil {
		return nil
	}
	cloned := cloneMap(sec)
	rawChildren, _ := cloned["content"].([]any)
	normChildren := make([]any, 0, len(rawChildren))
	for _, raw := range rawChildren {
		blk, ok := raw.(map[string]any)
		if !ok {
			continue
		}
		normChildren = append(normChildren, normalizeBlockForCompare(blk, opts, true))
	}
	normChildren = collapseEmptyParagraphs(normChildren)
	if len(normChildren) == 0 {
		normChildren = []any{emptyParagraphNode("blk-norm-empty")}
	}
	cloned["content"] = normChildren
	return cloned
}

// StripReadonlyMarkers removes exported non-locking soft read-only hints from text.
func StripReadonlyMarkers(text string, markers []string) string {
	out := normalizeLineEndings(text)
	for _, m := range markers {
		trimmed := strings.TrimSpace(m)
		if trimmed != "" {
			out = strings.ReplaceAll(out, trimmed, "")
		}
	}
	return strings.TrimSpace(strings.ReplaceAll(out, "\u00A0", " "))
}

// CanonicalSectionContentSignature computes the canonical signature of a section's
// normalized child blocks (ignoring IDs, split text runs, and default-equivalent attrs)
// by reusing transfer.CanonicalBlockSignature directly.
func CanonicalSectionContentSignature(sec map[string]any, opts NormalizeOptions) string {
	if sec == nil {
		return ""
	}
	norm := NormalizeSectionForCompare(sec, opts)
	children, _ := norm["content"].([]any)
	sigs := make([]string, 0, len(children))
	for _, raw := range children {
		if m, ok := raw.(map[string]any); ok {
			sigs = append(sigs, transfer.CanonicalBlockSignature(m))
		}
	}
	raw, _ := json.Marshal(sigs)
	return string(raw)
}

func normalizeBlockForCompare(blk map[string]any, opts NormalizeOptions, isTopChild bool) map[string]any {
	typ, _ := blk["type"].(string)
	if typ == "codeBlock" {
		// Only normalize CRLF -> LF inside code blocks; preserve NBSP and indentation.
		out := cloneMap(blk)
		if ch, ok := out["content"].([]any); ok {
			for _, raw := range ch {
				if m, ok := raw.(map[string]any); ok && m["type"] == "text" {
					if t, ok := m["text"].(string); ok {
						m["text"] = normalizeLineEndings(t)
					}
				}
			}
		}
		return out
	}

	out := cloneMap(blk)
	if attrs, ok := out["attrs"].(map[string]any); ok {
		if isTopChild && opts.ReqNestingLevel > 0 && (typ == "paragraph" || typ == "heading") {
			if ind := intVal(attrs["indent"]); ind > 0 {
				next := ind - opts.ReqNestingLevel
				if next <= 0 {
					delete(attrs, "indent")
				} else {
					attrs["indent"] = float64(next)
				}
			}
		}
		if typ == "image" && len(opts.AssetDimsByID) > 0 {
			if aid, _ := attrs["assetId"].(string); aid != "" {
				if dims, ok := opts.AssetDimsByID[aid]; ok && dims[0] > 0 && dims[1] > 0 {
					w, h := intVal(attrs["width"]), intVal(attrs["height"])
					if w > 0 && h > 0 && absInt(w-dims[0]) <= 2 && absInt(h-dims[1]) <= 2 {
						delete(attrs, "width")
						delete(attrs, "height")
					}
				}
			}
		}
		if len(attrs) == 0 {
			delete(out, "attrs")
		}
	}

	if children, ok := out["content"].([]any); ok {
		switch typ {
		case "paragraph", "heading":
			out["content"] = normalizeInlineRuns(children, opts.ReadonlyMarkers)
		default:
			next := make([]any, 0, len(children))
			for _, raw := range children {
				if cm, ok := raw.(map[string]any); ok {
					next = append(next, normalizeBlockForCompare(cm, opts, false))
				}
			}
			out["content"] = next
		}
	}
	return out
}

func normalizeInlineRuns(runs []any, markers []string) []any {
	out := make([]any, 0, len(runs))
	for _, raw := range runs {
		m, ok := raw.(map[string]any)
		if !ok {
			continue
		}
		if m["type"] != "text" {
			out = append(out, m)
			continue
		}
		txt, _ := m["text"].(string)
		txt = normalizeLineEndings(txt)
		txt = strings.ReplaceAll(txt, "\u00A0", " ")
		for _, mk := range markers {
			if trimmed := strings.TrimSpace(mk); trimmed != "" {
				txt = strings.ReplaceAll(txt, trimmed, "")
			}
		}
		if txt == "" {
			continue
		}
		cloned := cloneMap(m)
		cloned["text"] = txt
		out = append(out, cloned)
	}

	// Trim leading whitespace on first text run and trailing whitespace on last text run.
	if len(out) > 0 {
		if first, ok := out[0].(map[string]any); ok && first["type"] == "text" {
			first["text"] = strings.TrimLeft(first["text"].(string), " \t\n")
		}
		if last, ok := out[len(out)-1].(map[string]any); ok && last["type"] == "text" {
			last["text"] = strings.TrimRight(last["text"].(string), " \t\n")
		}
	}
	filtered := make([]any, 0, len(out))
	for _, item := range out {
		if m, ok := item.(map[string]any); ok && m["type"] == "text" && m["text"] == "" {
			continue
		}
		filtered = append(filtered, item)
	}
	return filtered
}

func collapseEmptyParagraphs(blocks []any) []any {
	out := make([]any, 0, len(blocks))
	prevEmpty := false
	for _, raw := range blocks {
		m, ok := raw.(map[string]any)
		if !ok {
			continue
		}
		empty := isEmptyParagraphBlock(m)
		if empty && prevEmpty {
			continue
		}
		out = append(out, m)
		prevEmpty = empty
	}
	for len(out) > 1 {
		if m, ok := out[0].(map[string]any); ok && isEmptyParagraphBlock(m) {
			out = out[1:]
		} else {
			break
		}
	}
	for len(out) > 1 {
		if m, ok := out[len(out)-1].(map[string]any); ok && isEmptyParagraphBlock(m) {
			out = out[:len(out)-1]
		} else {
			break
		}
	}
	return out
}

func isEmptyParagraphBlock(blk map[string]any) bool {
	if blk["type"] != "paragraph" {
		return false
	}
	children, _ := blk["content"].([]any)
	for _, raw := range children {
		m, ok := raw.(map[string]any)
		if !ok {
			continue
		}
		if m["type"] != "text" {
			return false
		}
		if strings.TrimSpace(m["text"].(string)) != "" {
			return false
		}
	}
	return true
}

func normalizeLineEndings(s string) string {
	s = strings.ReplaceAll(s, "\r\n", "\n")
	return strings.ReplaceAll(s, "\r", "\n")
}

func emptyParagraphNode(id string) map[string]any {
	return map[string]any{
		"type":    "paragraph",
		"id":      id,
		"content": []any{},
	}
}

func cloneMap(src map[string]any) map[string]any {
	if src == nil {
		return nil
	}
	raw, err := json.Marshal(src)
	if err != nil {
		out := make(map[string]any, len(src))
		for k, v := range src {
			out[k] = v
		}
		return out
	}
	var out map[string]any
	if err := json.Unmarshal(raw, &out); err != nil {
		return src
	}
	return out
}

func intVal(v any) int {
	switch n := v.(type) {
	case int:
		return n
	case int64:
		return int(n)
	case float64:
		return int(n)
	default:
		return 0
	}
}

func absInt(v int) int {
	if v < 0 {
		return -v
	}
	return v
}

func sortedMapKeys[V any](m map[string]V) []string {
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	return keys
}

func blockPlainText(blk map[string]any) string {
	return strings.TrimSpace(transfer.BlockReadableText(blk))
}

func sectionPlainText(sec map[string]any) string {
	if sec == nil {
		return ""
	}
	children, _ := sec["content"].([]any)
	parts := make([]string, 0, len(children))
	for _, raw := range children {
		if m, ok := raw.(map[string]any); ok {
			if txt := blockPlainText(m); txt != "" {
				parts = append(parts, txt)
			}
		}
	}
	return strings.Join(parts, "\n")
}

func assetNaturalDims(fps map[string]AssetFingerprint) map[string][2]int {
	if len(fps) == 0 {
		return nil
	}
	out := make(map[string][2]int, len(fps))
	for id, fp := range fps {
		if fp.Width > 0 && fp.Height > 0 {
			out[id] = [2]int{fp.Width, fp.Height}
		}
	}
	return out
}

func normalizeCommentDedupeText(s string) string {
	return strings.Join(strings.Fields(normalizeLineEndings(strings.ReplaceAll(s, "\u00A0", " "))), " ")
}
