package main

import (
	"archive/zip"
	"bytes"
	"encoding/json"
	"fmt"
	"path/filepath"
	"strings"

	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/confluence"
	"github.com/jacktea/kdoc/transfer/docx"
	"github.com/jacktea/kdoc/transfer/markdown"
	"github.com/jacktea/kdoc/transfer/notion"
	"github.com/jacktea/kdoc/transfer/openapi"
	"github.com/jacktea/kdoc/transfer/reqif"
)

func runConvert(env ioEnv, args []string) int {
	jsonHint := hasJSONFlag(args)
	fs := newFlagSet("convert", env.stderr)
	from := fs.String("from", "auto", "input format: auto|markdown|docx|reqif|confluence|notion|openapi")
	filename := fs.String("filename", "", "virtual filename hint for title fallback and format detection")
	var output string
	fs.StringVar(&output, "output", "", "write KDoc V1 JSON document to file")
	fs.StringVar(&output, "o", "", "write KDoc V1 JSON document to file")
	jsonMode := fs.Bool("json", false, "output structured JSON envelope")
	pos, err := parseArgsInterspersed(fs, args)
	if err != nil {
		return handleFlagError(env, jsonHint, err)
	}
	if len(pos) > 1 {
		return emitError(env, *jsonMode, "USAGE_ERROR", fmt.Sprintf("expected at most 1 input file, got %d", len(pos)), "", exitUsage)
	}
	switch *from {
	case "auto", "markdown", "docx", "reqif", "confluence", "notion", "openapi":
	default:
		return emitError(env, *jsonMode, "USAGE_ERROR", fmt.Sprintf("invalid --from %q (expected auto|markdown|docx|reqif|confluence|notion|openapi)", *from), "", exitUsage)
	}

	inputPath := "-"
	if len(pos) == 1 {
		inputPath = pos[0]
	}
	raw, err := readInput(env, inputPath)
	if err != nil {
		return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}

	nameHint := *filename
	if nameHint == "" && inputPath != "-" {
		nameHint = filepath.Base(inputPath)
	}
	detected := *from
	if detected == "auto" {
		detected = detectInputFormat(nameHint, raw)
	}

	var (
		docBody        map[string]any
		suggestedTitle string
		explicitTitle  string
		warnings       = []transfer.ImportWarning{}
	)

	switch detected {
	case "markdown":
		parsed, err := markdown.Parse(raw, markdown.ParseOptions{FileName: nameHint})
		if err != nil {
			return emitError(env, *jsonMode, "CONVERT_ERROR", err.Error(), "", exitRuntime)
		}
		docBody = parsed.Body
		suggestedTitle = parsed.SuggestedTitle
		explicitTitle = parsed.ExplicitTitle
		if parsed.Warnings != nil {
			warnings = parsed.Warnings
		}
	case "docx":
		parsed, err := docx.Parse(raw, docx.ParseOptions{FileName: nameHint})
		if err != nil {
			return emitError(env, *jsonMode, "CONVERT_ERROR", err.Error(), "", exitRuntime)
		}
		docBody = parsed.Body
		suggestedTitle = parsed.SuggestedTitle
		if parsed.Warnings != nil {
			warnings = parsed.Warnings
		}
	case "reqif":
		pkg, err := reqif.ReadPackage(raw, reqif.ReadPackageOptions{})
		if err != nil {
			return emitError(env, *jsonMode, "CONVERT_ERROR", err.Error(), "", exitRuntime)
		}
		profile := profileForReqIF(pkg.Document)
		mapped, err := reqif.MapDocumentWithOptions(pkg.Document, profile, reqif.MapOptions{
			PackageFiles: pkg.Files,
		})
		if err != nil {
			return emitError(env, *jsonMode, "CONVERT_ERROR", err.Error(), "", exitRuntime)
		}
		docBody, suggestedTitle = mappedReqIFToKDoc(mapped, nameHint)
		for _, w := range mapped.Warnings {
			warnings = append(warnings, transfer.ImportWarning{
				Code:    transfer.ImportWarningCode(w.Code),
				Message: w.Message,
				Path:    w.Path,
			})
		}
	case "confluence":
		parsed, err := confluence.Parse(raw, confluence.ParseOptions{FileName: nameHint})
		if err != nil {
			return emitError(env, *jsonMode, "CONVERT_ERROR", err.Error(), "", exitRuntime)
		}
		docBody = parsed.Body
		suggestedTitle = parsed.SuggestedTitle
		explicitTitle = parsed.ExplicitTitle
		if parsed.Warnings != nil {
			warnings = parsed.Warnings
		}
	case "notion":
		if len(raw) >= 4 && raw[0] == 'P' && raw[1] == 'K' {
			arch, err := notion.ParseArchive(raw, notion.ArchiveParseOptions{})
			if err != nil {
				return emitError(env, *jsonMode, "CONVERT_ERROR", err.Error(), "", exitRuntime)
			}
			if arch.State == transfer.ImportArchiveStateBlocked {
				msg := "notion archive blocked"
				if len(arch.BlockingErrors) > 0 {
					msg = arch.BlockingErrors[0].Message
				}
				return emitError(env, *jsonMode, "CONVERT_ERROR", msg, "", exitRuntime)
			}
			first := arch.OrderedDocs[0]
			docBody = first.Parsed.Body
			suggestedTitle = first.Title
			explicitTitle = first.Parsed.ExplicitTitle
			if arch.Warnings != nil {
				warnings = arch.Warnings
			}
			if len(arch.OrderedDocs) > 1 {
				fmt.Fprintf(env.stderr, "warning: Notion archive contains %d pages; CLI convert emitted only the first page (%q)\n", len(arch.OrderedDocs), first.EntryPath)
			}
		} else {
			parsed, err := notion.ParseMarkdown(raw, notion.ParseOptions{FileName: nameHint})
			if err != nil {
				return emitError(env, *jsonMode, "CONVERT_ERROR", err.Error(), "", exitRuntime)
			}
			docBody = parsed.Body
			suggestedTitle = parsed.SuggestedTitle
			explicitTitle = parsed.ExplicitTitle
			if parsed.Warnings != nil {
				warnings = parsed.Warnings
			}
		}
	case "openapi":
		spec, err := openapi.Parse(raw, openapi.ParseOptions{})
		if err != nil {
			return emitError(env, *jsonMode, "CONVERT_ERROR", err.Error(), "", exitRuntime)
		}
		var genOpts openapi.GenerateOptions
		if nameHint != "" {
			base := filepath.Base(nameHint)
			stem := strings.TrimSuffix(base, filepath.Ext(base))
			if transfer.IsValidKDocID(stem) {
				genOpts.APIDefinitionID = stem
			}
		}
		docBody, err = openapi.GenerateKDoc(spec, genOpts)
		if err != nil {
			return emitError(env, *jsonMode, "CONVERT_ERROR", err.Error(), "", exitRuntime)
		}
		suggestedTitle = spec.Title
		explicitTitle = spec.Title
	}

	var docBuf bytes.Buffer
	enc := json.NewEncoder(&docBuf)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", "  ")
	if err := enc.Encode(docBody); err != nil {
		return emitError(env, *jsonMode, "ENCODE_ERROR", err.Error(), "", exitRuntime)
	}

	if output != "" {
		if err := writeFileAtomic(output, docBuf.Bytes(), 0o644); err != nil {
			return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
		}
		if *jsonMode {
			if err := writeJSON(env.stdout, map[string]any{
				"ok":              true,
				"format":          detected,
				"suggested_title": suggestedTitle,
				"explicit_title":  explicitTitle,
				"output":          output,
				"warnings":        warnings,
			}); err != nil {
				fmt.Fprintf(env.stderr, "kdoc convert: %v\n", err)
				return exitRuntime
			}
		}
		return exitOK
	}

	if *jsonMode {
		if err := writeJSON(env.stdout, map[string]any{
			"ok":              true,
			"format":          detected,
			"suggested_title": suggestedTitle,
			"explicit_title":  explicitTitle,
			"document":        docBody,
			"warnings":        warnings,
		}); err != nil {
			fmt.Fprintf(env.stderr, "kdoc convert: %v\n", err)
			return exitRuntime
		}
		return exitOK
	}

	if _, err := env.stdout.Write(docBuf.Bytes()); err != nil {
		fmt.Fprintf(env.stderr, "kdoc convert: %v\n", err)
		return exitRuntime
	}
	return exitOK
}

func detectInputFormat(filename string, raw []byte) string {
	switch strings.ToLower(filepath.Ext(filename)) {
	case ".md", ".markdown":
		return "markdown"
	case ".docx":
		return "docx"
	case ".reqif", ".reqifz":
		return "reqif"
	case ".xhtml":
		return "confluence"
	}
	if len(raw) >= 4 && raw[0] == 'P' && raw[1] == 'K' {
		if zr, err := zip.NewReader(bytes.NewReader(raw), int64(len(raw))); err == nil {
			for _, f := range zr.File {
				if strings.HasSuffix(strings.ToLower(f.Name), ".reqif") {
					return "reqif"
				}
			}
		}
		return "docx"
	}
	trimmed := bytes.TrimPrefix(raw, []byte{0xEF, 0xBB, 0xBF})
	trimmed = bytes.TrimSpace(trimmed)
	if len(trimmed) > 0 && trimmed[0] == '<' {
		sample := trimmed
		if len(sample) > 1024 {
			sample = sample[:1024]
		}
		upper := strings.ToUpper(string(sample))
		if strings.Contains(upper, "REQ-IF") || strings.Contains(upper, "REQIF") {
			return "reqif"
		}
		if strings.Contains(upper, "<AC:") || strings.Contains(upper, "<RI:") {
			return "confluence"
		}
	}
	if len(trimmed) > 0 {
		sample := trimmed
		if len(sample) > 512 {
			sample = sample[:512]
		}
		if trimmed[0] == '{' {
			var probe map[string]any
			if err := json.Unmarshal(trimmed, &probe); err == nil {
				if ver, ok := probe["openapi"].(string); ok && strings.HasPrefix(strings.TrimSpace(ver), "3.") {
					return "openapi"
				}
			}
		} else {
			for _, line := range strings.Split(string(sample), "\n") {
				t := strings.TrimSpace(line)
				if strings.HasPrefix(t, "openapi:") {
					val := strings.Trim(strings.TrimSpace(strings.TrimPrefix(t, "openapi:")), `"'`)
					if strings.HasPrefix(val, "3.") {
						return "openapi"
					}
					break
				}
				if t != "" && !strings.HasPrefix(t, "#") && !strings.HasPrefix(t, "---") {
					break
				}
			}
		}
	}
	return "markdown"
}

func profileForReqIF(doc *reqif.Document) reqif.MappingProfile {
	if doc != nil && reqif.DetectPreset(doc) == reqif.PresetPolarionDoorsCompat {
		return reqif.PolarionDoorsCompatProfile()
	}
	return reqif.OMGStandardProfile()
}

func mappedReqIFToKDoc(mapped *reqif.MappedDocument, nameHint string) (map[string]any, string) {
	title := strings.TrimSpace(mapped.Header.Title)
	if title == "" {
		base := filepath.Base(nameHint)
		title = strings.TrimSuffix(base, filepath.Ext(base))
	}

	byID := make(map[string]reqif.MappedObject, len(mapped.Objects))
	for _, obj := range mapped.Objects {
		byID[obj.ID] = obj
	}

	usedIDs := make(map[string]bool)
	seq := 0
	nextID := func(candidate string) string {
		clean := sanitizeBlockID(candidate)
		if clean != "" && !usedIDs[clean] {
			usedIDs[clean] = true
			return clean
		}
		for {
			seq++
			id := fmt.Sprintf("reqif-%d", seq)
			if !usedIDs[id] {
				usedIDs[id] = true
				return id
			}
		}
	}

	var dedupeIDs func(v any)
	dedupeIDs = func(v any) {
		m, ok := v.(map[string]any)
		if !ok {
			return
		}
		if id, hasID := m["id"].(string); hasID {
			m["id"] = nextID(id)
		}
		if children, ok := m["content"].([]any); ok {
			for _, child := range children {
				dedupeIDs(child)
			}
		}
	}

	content := make([]any, 0)
	appendObject := func(obj reqif.MappedObject, depth int) {
		if depth < 1 {
			depth = 1
		}
		if depth > 6 {
			depth = 6
		}
		if obj.Title != "" {
			content = append(content, map[string]any{
				"type":    "heading",
				"id":      nextID("h-" + obj.ID),
				"attrs":   map[string]any{"level": float64(depth)},
				"content": []any{map[string]any{"type": "text", "text": obj.Title}},
			})
		}
		if obj.BodyKDoc != nil {
			if rawBlocks, ok := obj.BodyKDoc["content"].([]any); ok {
				for _, blk := range rawBlocks {
					cloned := cloneAny(blk)
					dedupeIDs(cloned)
					content = append(content, cloned)
				}
			}
		}
	}

	var walk func(nodes []reqif.MappedHierarchyNode, depth int)
	walk = func(nodes []reqif.MappedHierarchyNode, depth int) {
		for _, n := range nodes {
			if obj, ok := byID[n.ObjectID]; ok {
				appendObject(obj, depth)
			}
			if len(n.Children) > 0 {
				walk(n.Children, depth+1)
			}
		}
	}

	if len(mapped.Specifications) > 0 {
		for _, spec := range mapped.Specifications {
			if spec.LongName != "" {
				content = append(content, map[string]any{
					"type":    "heading",
					"id":      nextID("spec-" + spec.ID),
					"attrs":   map[string]any{"level": float64(1)},
					"content": []any{map[string]any{"type": "text", "text": spec.LongName}},
				})
			}
			walk(spec.Children, 2)
		}
	} else {
		for _, obj := range mapped.Objects {
			appendObject(obj, 2)
		}
	}

	if len(content) == 0 {
		content = append(content, map[string]any{
			"type":    "paragraph",
			"id":      nextID("empty"),
			"content": []any{},
		})
	}

	return map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": content,
	}, title
}

func sanitizeBlockID(s string) string {
	if s == "" {
		return ""
	}
	var b strings.Builder
	for _, r := range s {
		if (r >= 'a' && r <= 'z') || (r >= 'A' && r <= 'Z') || (r >= '0' && r <= '9') || r == '-' || r == '_' {
			b.WriteRune(r)
		} else {
			b.WriteByte('-')
		}
	}
	out := strings.Trim(b.String(), "-_")
	if out == "" {
		return ""
	}
	if len(out) > 120 {
		out = out[:120]
	}
	return out
}

func cloneAny(v any) any {
	raw, err := json.Marshal(v)
	if err != nil {
		return v
	}
	var out any
	if err := json.Unmarshal(raw, &out); err != nil {
		return v
	}
	return out
}
