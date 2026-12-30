package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os/exec"
	"path/filepath"
	"strings"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/docx"
	"github.com/jacktea/kdoc/transfer/epub"
	"github.com/jacktea/kdoc/transfer/markdown"
	"github.com/jacktea/kdoc/transfer/reqif"
	"github.com/jacktea/kdoc/transfer/typst"
)

var mcpProtectedShellTypes = map[string]bool{
	"tableRow":    true,
	"tableCell":   true,
	"tableHeader": true,
	"tab":         true,
	"step":        true,
	"column":      true,
	"listItem":    true,
	"taskItem":    true,
}

func mcpToolDefinitions() []mcpToolDef {
	docSourceProps := map[string]any{
		"path": map[string]any{"type": "string", "description": "Path to a KDoc JSON file inside the sandbox root."},
		"doc":  map[string]any{"type": "object", "description": "Inline KDoc V1 document JSON object."},
	}
	return []mcpToolDef{
		{
			Name:        "kdoc_get_outline",
			Description: "Return headings, top-level block directory with text previews, and document stats (links/assets/drawings).",
			InputSchema: map[string]any{
				"type":       "object",
				"properties": docSourceProps,
			},
		},
		{
			Name:        "kdoc_read_blocks",
			Description: "Recursively locate blocks by block ID and return content plus top_level_block_id, enclosing_replaceable_block_id, and missing_block_ids.",
			InputSchema: map[string]any{
				"type": "object",
				"properties": map[string]any{
					"path":      docSourceProps["path"],
					"doc":       docSourceProps["doc"],
					"block_ids": map[string]any{"type": "array", "items": map[string]any{"type": "string"}},
					"format":    map[string]any{"type": "string", "enum": []string{"kdoc", "markdown", "both"}, "default": "kdoc"},
				},
				"required": []string{"block_ids"},
			},
		},
		{
			Name:        "kdoc_patch",
			Description: "Apply atomic block patch operations with block permission enforcement and self-healing PatchError diagnostics.",
			InputSchema: map[string]any{
				"type": "object",
				"properties": map[string]any{
					"path":        docSourceProps["path"],
					"doc":         docSourceProps["doc"],
					"ops":         map[string]any{"type": "array", "items": map[string]any{"type": "object"}},
					"write":       map[string]any{"type": "boolean", "default": false},
					"permissions": map[string]any{"type": "object", "description": "Optional additional kdoc.BlockPermissionConfig (can only tighten server --policy)."},
				},
				"required": []string{"ops"},
			},
		},
		{
			Name:        "kdoc_diff",
			Description: "Compare two KDoc documents semantically by block ID.",
			InputSchema: map[string]any{
				"type": "object",
				"properties": map[string]any{
					"left_path":  map[string]any{"type": "string"},
					"left_doc":   map[string]any{"type": "object"},
					"right_path": map[string]any{"type": "string"},
					"right_doc":  map[string]any{"type": "object"},
				},
			},
		},
		{
			Name:        "kdoc_validate",
			Description: "Validate a KDoc document against the authoring, integrity, or structure layer.",
			InputSchema: map[string]any{
				"type": "object",
				"properties": map[string]any{
					"path":  docSourceProps["path"],
					"doc":   docSourceProps["doc"],
					"layer": map[string]any{"type": "string", "enum": []string{"authoring", "integrity", "structure", "all"}, "default": "authoring"},
				},
			},
		},
		{
			Name:        "kdoc_migrate",
			Description: "Run version dispatch migration on a KDoc document and optionally save to output_path.",
			InputSchema: map[string]any{
				"type": "object",
				"properties": map[string]any{
					"path":        docSourceProps["path"],
					"doc":         docSourceProps["doc"],
					"output_path": map[string]any{"type": "string"},
				},
			},
		},
		{
			Name:        "kdoc_convert",
			Description: "Convert Markdown, DOCX, or ReqIF into a KDoc V1 document.",
			InputSchema: map[string]any{
				"type": "object",
				"properties": map[string]any{
					"path":        map[string]any{"type": "string"},
					"content":     map[string]any{"type": "string"},
					"from":        map[string]any{"type": "string", "enum": []string{"auto", "markdown", "docx", "reqif"}, "default": "auto"},
					"filename":    map[string]any{"type": "string"},
					"output_path": map[string]any{"type": "string"},
				},
			},
		},
		{
			Name:        "kdoc_export",
			Description: "Export a KDoc document to markdown, docx, typst, pdf, epub, or reqif.",
			InputSchema: map[string]any{
				"type": "object",
				"properties": map[string]any{
					"path":        docSourceProps["path"],
					"doc":         docSourceProps["doc"],
					"to":          map[string]any{"type": "string", "enum": []string{"markdown", "docx", "typst", "pdf", "epub", "reqif"}},
					"title":       map[string]any{"type": "string"},
					"output_path": map[string]any{"type": "string"},
				},
				"required": []string{"to"},
			},
		},
		{
			Name:        "kdoc_chunk",
			Description: "Split a KDoc document into structure-aware RAG chunks with block provenance.",
			InputSchema: map[string]any{
				"type": "object",
				"properties": map[string]any{
					"path":           docSourceProps["path"],
					"doc":            docSourceProps["doc"],
					"document_id":    map[string]any{"type": "string"},
					"max_tokens":     map[string]any{"type": "integer"},
					"min_tokens":     map[string]any{"type": "integer"},
					"overlap_blocks": map[string]any{"type": "integer"},
				},
			},
		},
	}
}

func (s *mcpServer) dispatchTool(name string, argsRaw json.RawMessage) (mcpToolResult, *rpcErrorObj) {
	switch name {
	case "kdoc_get_outline":
		return s.toolGetOutline(argsRaw), nil
	case "kdoc_read_blocks":
		return s.toolReadBlocks(argsRaw), nil
	case "kdoc_patch":
		return s.toolPatch(argsRaw), nil
	case "kdoc_diff":
		return s.toolDiff(argsRaw), nil
	case "kdoc_validate":
		return s.toolValidate(argsRaw), nil
	case "kdoc_migrate":
		return s.toolMigrate(argsRaw), nil
	case "kdoc_convert":
		return s.toolConvert(argsRaw), nil
	case "kdoc_export":
		return s.toolExport(argsRaw), nil
	case "kdoc_chunk":
		return s.toolChunk(argsRaw), nil
	default:
		return mcpToolResult{}, &rpcErrorObj{
			Code:    rpcErrInvalidParams,
			Message: fmt.Sprintf("unknown tool: %s", name),
		}
	}
}

func (s *mcpServer) loadDocFromArgs(path string, inline json.RawMessage) (kdoc.Document, string, *mcpToolResult) {
	hasPath := strings.TrimSpace(path) != ""
	hasInline := len(bytes.TrimSpace(inline)) > 0 && !bytes.Equal(bytes.TrimSpace(inline), []byte("null"))
	if hasPath == hasInline {
		res := toolError("invalid_arguments", "provide exactly one of path or doc")
		return nil, "", &res
	}
	if hasPath {
		raw, resolved, err := s.readSandboxFile(path)
		if err != nil {
			res := mapPathOrIOError(err)
			return nil, "", &res
		}
		var parsed any
		if err := decodeStrictJSON(raw, &parsed); err != nil {
			res := toolError("invalid_json", err.Error())
			return nil, "", &res
		}
		doc, ok := parsed.(map[string]any)
		if !ok {
			res := toolError("invalid_document", "expected a KDoc JSON object")
			return nil, "", &res
		}
		return kdoc.Document(doc), resolved, nil
	}
	var parsed any
	if err := decodeStrictJSON(inline, &parsed); err != nil {
		res := toolError("invalid_json", err.Error())
		return nil, "", &res
	}
	doc, ok := parsed.(map[string]any)
	if !ok {
		res := toolError("invalid_document", "expected doc to be a KDoc JSON object")
		return nil, "", &res
	}
	return kdoc.Document(doc), "", nil
}

func (s *mcpServer) toolGetOutline(argsRaw json.RawMessage) mcpToolResult {
	var args struct {
		Path string          `json:"path"`
		Doc  json.RawMessage `json:"doc"`
	}
	if err := json.Unmarshal(argsRaw, &args); err != nil {
		return toolError("invalid_arguments", err.Error())
	}
	doc, _, errRes := s.loadDocFromArgs(args.Path, args.Doc)
	if errRes != nil {
		return *errRes
	}
	idx := kdoc.ExtractIndex(doc)
	textByTop := make(map[string][]string)
	for _, b := range idx.Blocks {
		if b.TopLevelBlockID != "" && b.Text != "" {
			textByTop[b.TopLevelBlockID] = append(textByTop[b.TopLevelBlockID], b.Text)
		}
	}
	rawTop, _ := doc["content"].([]any)
	blocks := make([]map[string]any, 0, len(rawTop))
	for _, item := range rawTop {
		m, ok := item.(map[string]any)
		if !ok {
			continue
		}
		id, _ := m["id"].(string)
		bType, _ := m["type"].(string)
		children, _ := m["content"].([]any)
		preview := truncateRunes(strings.Join(textByTop[id], " "), 80)
		blocks = append(blocks, map[string]any{
			"block_id":     id,
			"type":         bType,
			"text_preview": preview,
			"child_count":  len(children),
		})
	}
	headings := idx.Headings
	if headings == nil {
		headings = []kdoc.HeadingItem{}
	}
	return toolJSONResult(map[string]any{
		"ok":       true,
		"headings": headings,
		"blocks":   blocks,
		"stats": map[string]any{
			"total_blocks":     countAllBlocks(doc),
			"top_level_blocks": len(blocks),
			"headings":         len(headings),
			"links":            len(idx.DocLinks),
			"assets":           len(idx.AssetIDs),
			"drawings":         len(idx.DrawingRefs),
		},
	}, false)
}

func countAllBlocks(doc kdoc.Document) int {
	total := 0
	var walk func(nodes []any)
	walk = func(nodes []any) {
		for _, raw := range nodes {
			m, ok := raw.(map[string]any)
			if !ok {
				continue
			}
			if id, _ := m["id"].(string); id != "" {
				total++
			}
			if children, ok := m["content"].([]any); ok {
				walk(children)
			}
		}
	}
	if root, ok := doc["content"].([]any); ok {
		walk(root)
	}
	return total
}

func truncateRunes(s string, maxRunes int) string {
	s = strings.Join(strings.Fields(s), " ")
	runes := []rune(s)
	if len(runes) <= maxRunes {
		return s
	}
	return string(runes[:maxRunes]) + "..."
}

type locatedReadBlock struct {
	node                        map[string]any
	topLevelBlockID             string
	enclosingReplaceableBlockID string
}

func indexBlocksForRead(doc kdoc.Document) map[string]locatedReadBlock {
	out := make(map[string]locatedReadBlock)
	var walk func(nodes []any, topID string, ancestors []map[string]any)
	walk = func(nodes []any, topID string, ancestors []map[string]any) {
		for _, raw := range nodes {
			m, ok := raw.(map[string]any)
			if !ok {
				continue
			}
			id, _ := m["id"].(string)
			bType, _ := m["type"].(string)
			curTop := topID
			if curTop == "" {
				curTop = id
			}
			if id != "" {
				encID := id
				if mcpProtectedShellTypes[bType] {
					encID = ""
					for i := len(ancestors) - 1; i >= 0; i-- {
						at, _ := ancestors[i]["type"].(string)
						if at == "" || at == "document" || mcpProtectedShellTypes[at] {
							continue
						}
						encID, _ = ancestors[i]["id"].(string)
						break
					}
				}
				out[id] = locatedReadBlock{
					node:                        m,
					topLevelBlockID:             curTop,
					enclosingReplaceableBlockID: encID,
				}
			}
			if children, ok := m["content"].([]any); ok {
				walk(children, curTop, append(ancestors, m))
			}
		}
	}
	if root, ok := doc["content"].([]any); ok {
		walk(root, "", nil)
	}
	return out
}

func (s *mcpServer) toolReadBlocks(argsRaw json.RawMessage) mcpToolResult {
	var args struct {
		Path     string          `json:"path"`
		Doc      json.RawMessage `json:"doc"`
		BlockIDs []string        `json:"block_ids"`
		Format   string          `json:"format"`
	}
	if err := json.Unmarshal(argsRaw, &args); err != nil {
		return toolError("invalid_arguments", err.Error())
	}
	format := args.Format
	if format == "" {
		format = "kdoc"
	}
	switch format {
	case "kdoc", "markdown", "both":
	default:
		return toolError("invalid_arguments", fmt.Sprintf("invalid format %q (expected kdoc|markdown|both)", format))
	}
	doc, _, errRes := s.loadDocFromArgs(args.Path, args.Doc)
	if errRes != nil {
		return *errRes
	}
	indexed := indexBlocksForRead(doc)
	found := make([]map[string]any, 0, len(args.BlockIDs))
	missing := make([]string, 0)
	for _, id := range args.BlockIDs {
		entry, ok := indexed[id]
		if !ok {
			missing = append(missing, id)
			continue
		}
		item := map[string]any{
			"block_id":                       id,
			"top_level_block_id":             entry.topLevelBlockID,
			"enclosing_replaceable_block_id": entry.enclosingReplaceableBlockID,
		}
		if format == "kdoc" || format == "both" {
			item["block"] = entry.node
		}
		if format == "markdown" || format == "both" {
			md, err := markdown.RenderKDoc(doc, markdown.Options{BlockIDFilter: []string{id}})
			if err != nil {
				item["markdown"] = ""
				item["markdown_error"] = err.Error()
			} else {
				item["markdown"] = strings.TrimRight(md, "\n")
			}
		}
		found = append(found, item)
	}
	return toolJSONResult(map[string]any{
		"ok":                true,
		"blocks":            found,
		"missing_block_ids": missing,
	}, false)
}

func patchErrorSuggestion(pe *kdoc.PatchError) string {
	switch pe.Code {
	case kdoc.PatchErrProtectedNode:
		if pe.EnclosingBlockID != "" {
			return fmt.Sprintf("Retry targeting enclosing_block_id '%s' (%s) instead of protected node '%s'.", pe.EnclosingBlockID, pe.EnclosingBlockType, pe.TargetBlockID)
		}
		return "Replace the enclosing container block instead of a protected structural node."
	case kdoc.PatchErrEmptyContainer:
		if pe.EnclosingBlockID != "" {
			return fmt.Sprintf("Containers cannot be emptied; replace enclosing_block_id '%s' (%s) instead.", pe.EnclosingBlockID, pe.EnclosingBlockType)
		}
		return "Replace the container block or insert another block before deleting this one."
	case kdoc.PatchErrTargetNotFound:
		return "Call kdoc_get_outline or kdoc_read_blocks to inspect valid block IDs before retrying."
	case kdoc.PatchErrMoveCycle:
		return "Choose an after_block_id that is not inside the target block's subtree."
	case kdoc.PatchErrNestingViolation:
		return "Flatten the nested container structure to satisfy KDoc V1 nesting rules."
	case kdoc.PatchErrValidationFailed:
		return "Fix the replacement blocks or markdown to satisfy the reported KDoc V1 schema issues."
	default:
		return "Adjust the patch operation payload and retry."
	}
}

func (s *mcpServer) toolPatch(argsRaw json.RawMessage) mcpToolResult {
	var args struct {
		Path        string              `json:"path"`
		Doc         json.RawMessage     `json:"doc"`
		Ops         []kdoc.BlockPatchOp `json:"ops"`
		Write       bool                `json:"write"`
		Permissions json.RawMessage     `json:"permissions"`
	}
	if err := json.Unmarshal(argsRaw, &args); err != nil {
		return toolError("invalid_arguments", err.Error())
	}
	if args.Write {
		if s.readOnly {
			return toolError("read_only_mode", errReadOnlyMode.Error())
		}
		if strings.TrimSpace(args.Path) == "" {
			return toolError("invalid_arguments", "write=true requires path")
		}
	}
	beforeDoc, _, errRes := s.loadDocFromArgs(args.Path, args.Doc)
	if errRes != nil {
		return *errRes
	}

	var callerPolicy *kdoc.BlockPermissionConfig
	if len(bytes.TrimSpace(args.Permissions)) > 0 && !bytes.Equal(bytes.TrimSpace(args.Permissions), []byte("null")) {
		var cfg kdoc.BlockPermissionConfig
		if err := decodeStrictJSON(args.Permissions, &cfg); err != nil {
			return toolError("invalid_arguments", fmt.Sprintf("invalid permissions: %v", err))
		}
		callerPolicy = &cfg
	}

	res, err := kdoc.ApplyBlockOps(beforeDoc, args.Ops, markdown.ParseBlocks)
	if err != nil {
		var pe *kdoc.PatchError
		if errors.As(err, &pe) {
			issues := pe.Issues
			if issues == nil {
				issues = []kdoc.Issue{}
			}
			return toolJSONResult(map[string]any{
				"ok":                   false,
				"code":                 string(pe.Code),
				"op_index":             pe.OpIndex,
				"op":                   pe.Op,
				"target_block_id":      pe.TargetBlockID,
				"enclosing_block_id":   pe.EnclosingBlockID,
				"enclosing_block_type": pe.EnclosingBlockType,
				"path":                 pe.Path,
				"message":              pe.Message,
				"issues":               issues,
				"suggestion":           patchErrorSuggestion(pe),
			}, true)
		}
		return toolError("patch_failed", err.Error())
	}

	// Enforce server policy first; caller permissions can only tighten further.
	if s.hasPolicy {
		permRes := kdoc.ValidateBlockPermissionChanges(beforeDoc, res.Doc, s.policy)
		if !permRes.OK {
			violations := permRes.Violations
			if violations == nil {
				violations = []kdoc.PermissionViolation{}
			}
			return toolJSONResult(map[string]any{
				"ok":         false,
				"code":       "permission_denied",
				"source":     "server_policy",
				"message":    "patch rejected by server permission policy",
				"violations": violations,
			}, true)
		}
	}
	if callerPolicy != nil {
		permRes := kdoc.ValidateBlockPermissionChanges(beforeDoc, res.Doc, *callerPolicy)
		if !permRes.OK {
			violations := permRes.Violations
			if violations == nil {
				violations = []kdoc.PermissionViolation{}
			}
			return toolJSONResult(map[string]any{
				"ok":         false,
				"code":       "permission_denied",
				"source":     "request_permissions",
				"message":    "patch rejected by request permissions",
				"violations": violations,
			}, true)
		}
	}

	affected := res.AffectedBlockIDs
	if affected == nil {
		affected = []string{}
	}
	warnings := res.Warnings
	if warnings == nil {
		warnings = []string{}
	}

	payload := map[string]any{
		"ok":                 true,
		"wrote":              false,
		"affected_block_ids": affected,
		"warnings":           warnings,
		"doc":                res.Doc,
	}
	if args.Write {
		var docBuf bytes.Buffer
		enc := json.NewEncoder(&docBuf)
		enc.SetEscapeHTML(false)
		enc.SetIndent("", "  ")
		if err := enc.Encode(res.Doc); err != nil {
			return toolError("encode_error", err.Error())
		}
		if _, err := s.writeSandboxFile(args.Path, docBuf.Bytes()); err != nil {
			return mapPathOrIOError(err)
		}
		payload["wrote"] = true
		payload["path"] = args.Path
	}
	return toolJSONResult(payload, false)
}

func (s *mcpServer) toolDiff(argsRaw json.RawMessage) mcpToolResult {
	var args struct {
		LeftPath  string          `json:"left_path"`
		LeftDoc   json.RawMessage `json:"left_doc"`
		RightPath string          `json:"right_path"`
		RightDoc  json.RawMessage `json:"right_doc"`
	}
	if err := json.Unmarshal(argsRaw, &args); err != nil {
		return toolError("invalid_arguments", err.Error())
	}
	leftDoc, _, errRes := s.loadDocFromArgs(args.LeftPath, args.LeftDoc)
	if errRes != nil {
		return *errRes
	}
	rightDoc, _, errRes := s.loadDocFromArgs(args.RightPath, args.RightDoc)
	if errRes != nil {
		return *errRes
	}
	summary, entries := diffKDocBlocks(leftDoc, rightDoc)
	return toolJSONResult(map[string]any{
		"ok":      true,
		"summary": summary,
		"entries": entries,
	}, false)
}

func (s *mcpServer) toolValidate(argsRaw json.RawMessage) mcpToolResult {
	var args struct {
		Path  string          `json:"path"`
		Doc   json.RawMessage `json:"doc"`
		Layer string          `json:"layer"`
	}
	if err := json.Unmarshal(argsRaw, &args); err != nil {
		return toolError("invalid_arguments", err.Error())
	}
	layer := args.Layer
	if layer == "" {
		layer = "authoring"
	}
	var normalizedLayer string
	switch layer {
	case "authoring", "all", "formal":
		normalizedLayer = "authoring"
	case "integrity":
		normalizedLayer = "integrity"
	case "structure":
		normalizedLayer = "structure"
	default:
		return toolError("invalid_arguments", fmt.Sprintf("invalid layer %q (expected authoring|integrity|structure|all)", layer))
	}
	doc, _, errRes := s.loadDocFromArgs(args.Path, args.Doc)
	if errRes != nil {
		return *errRes
	}
	v := kdoc.NewFormal()
	var (
		verdict string
		issues  []kdoc.Issue
	)
	switch normalizedLayer {
	case "authoring":
		verdict, issues = v.Validate(doc)
	case "integrity":
		verdict, issues = v.ValidateIntegrity(doc)
	case "structure":
		issues = v.ValidateStructure(doc)
		if len(issues) == 0 {
			verdict = kdoc.VerdictValid
		} else {
			verdict = kdoc.VerdictInvalid
		}
	}
	if issues == nil {
		issues = []kdoc.Issue{}
	}
	return toolJSONResult(map[string]any{
		"ok":     verdict == kdoc.VerdictValid,
		"layer":  normalizedLayer,
		"issues": issues,
	}, false)
}

func (s *mcpServer) toolMigrate(argsRaw json.RawMessage) mcpToolResult {
	var args struct {
		Path       string          `json:"path"`
		Doc        json.RawMessage `json:"doc"`
		OutputPath string          `json:"output_path"`
	}
	if err := json.Unmarshal(argsRaw, &args); err != nil {
		return toolError("invalid_arguments", err.Error())
	}
	if args.OutputPath != "" && s.readOnly {
		return toolError("read_only_mode", errReadOnlyMode.Error())
	}
	var input any
	if strings.TrimSpace(args.Path) != "" {
		raw, _, err := s.readSandboxFile(args.Path)
		if err != nil {
			return mapPathOrIOError(err)
		}
		if err := decodeStrictJSON(raw, &input); err != nil {
			return toolError("invalid_json", err.Error())
		}
	} else if len(bytes.TrimSpace(args.Doc)) > 0 && !bytes.Equal(bytes.TrimSpace(args.Doc), []byte("null")) {
		if err := decodeStrictJSON(args.Doc, &input); err != nil {
			return toolError("invalid_json", err.Error())
		}
	} else {
		return toolError("invalid_arguments", "provide exactly one of path or doc")
	}

	migrator, err := kdoc.NewMigrator(kdoc.FormalSchemaResource())
	if err != nil {
		return toolError("migrator_init_error", err.Error())
	}
	result := migrator.Migrate(input)
	issues := result.Issues
	if issues == nil {
		issues = []kdoc.Issue{}
	}
	if result.Status != "current" {
		return toolJSONResult(map[string]any{
			"ok":     false,
			"status": result.Status,
			"issues": issues,
		}, true)
	}
	payload := map[string]any{
		"ok":       true,
		"status":   result.Status,
		"document": result.Document,
		"issues":   issues,
	}
	if args.OutputPath != "" {
		var docBuf bytes.Buffer
		enc := json.NewEncoder(&docBuf)
		enc.SetEscapeHTML(false)
		enc.SetIndent("", "  ")
		if err := enc.Encode(result.Document); err != nil {
			return toolError("encode_error", err.Error())
		}
		if _, err := s.writeSandboxFile(args.OutputPath, docBuf.Bytes()); err != nil {
			return mapPathOrIOError(err)
		}
		payload["output_path"] = args.OutputPath
	}
	return toolJSONResult(payload, false)
}

func (s *mcpServer) toolConvert(argsRaw json.RawMessage) mcpToolResult {
	var args struct {
		Path       string  `json:"path"`
		Content    *string `json:"content"`
		From       string  `json:"from"`
		Filename   string  `json:"filename"`
		OutputPath string  `json:"output_path"`
	}
	if err := json.Unmarshal(argsRaw, &args); err != nil {
		return toolError("invalid_arguments", err.Error())
	}
	if args.OutputPath != "" && s.readOnly {
		return toolError("read_only_mode", errReadOnlyMode.Error())
	}
	from := args.From
	if from == "" {
		from = "auto"
	}
	switch from {
	case "auto", "markdown", "docx", "reqif":
	default:
		return toolError("invalid_arguments", fmt.Sprintf("invalid from %q (expected auto|markdown|docx|reqif)", from))
	}

	hasPath := strings.TrimSpace(args.Path) != ""
	hasContent := args.Content != nil
	if hasPath == hasContent {
		return toolError("invalid_arguments", "provide exactly one of path or content")
	}

	var raw []byte
	nameHint := args.Filename
	if hasPath {
		var err error
		raw, _, err = s.readSandboxFile(args.Path)
		if err != nil {
			return mapPathOrIOError(err)
		}
		if nameHint == "" {
			nameHint = filepath.Base(args.Path)
		}
	} else {
		raw = []byte(*args.Content)
		if int64(len(raw)) > s.maxBytes {
			return toolError("file_too_large", fmt.Sprintf("content exceeds max_bytes limit (%d bytes)", s.maxBytes))
		}
	}

	detected := from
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
			return toolError("convert_error", err.Error())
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
			return toolError("convert_error", err.Error())
		}
		docBody = parsed.Body
		suggestedTitle = parsed.SuggestedTitle
		if parsed.Warnings != nil {
			warnings = parsed.Warnings
		}
	case "reqif":
		pkg, err := reqif.ReadPackage(raw, reqif.ReadPackageOptions{})
		if err != nil {
			return toolError("convert_error", err.Error())
		}
		profile := profileForReqIF(pkg.Document)
		mapped, err := reqif.MapDocumentWithOptions(pkg.Document, profile, reqif.MapOptions{PackageFiles: pkg.Files})
		if err != nil {
			return toolError("convert_error", err.Error())
		}
		docBody, suggestedTitle = mappedReqIFToKDoc(mapped, nameHint)
		for _, w := range mapped.Warnings {
			warnings = append(warnings, transfer.ImportWarning{
				Code:    transfer.ImportWarningCode(w.Code),
				Message: w.Message,
				Path:    w.Path,
			})
		}
	}

	payload := map[string]any{
		"ok":              true,
		"format":          detected,
		"suggested_title": suggestedTitle,
		"explicit_title":  explicitTitle,
		"document":        docBody,
		"warnings":        warnings,
	}
	if args.OutputPath != "" {
		var docBuf bytes.Buffer
		enc := json.NewEncoder(&docBuf)
		enc.SetEscapeHTML(false)
		enc.SetIndent("", "  ")
		if err := enc.Encode(docBody); err != nil {
			return toolError("encode_error", err.Error())
		}
		if _, err := s.writeSandboxFile(args.OutputPath, docBuf.Bytes()); err != nil {
			return mapPathOrIOError(err)
		}
		payload["output_path"] = args.OutputPath
	}
	return toolJSONResult(payload, false)
}

func (s *mcpServer) toolExport(argsRaw json.RawMessage) mcpToolResult {
	var args struct {
		Path       string          `json:"path"`
		Doc        json.RawMessage `json:"doc"`
		To         string          `json:"to"`
		Title      string          `json:"title"`
		OutputPath string          `json:"output_path"`
	}
	if err := json.Unmarshal(argsRaw, &args); err != nil {
		return toolError("invalid_arguments", err.Error())
	}
	switch args.To {
	case "markdown", "docx", "typst", "pdf", "epub", "reqif":
	default:
		return toolError("invalid_arguments", fmt.Sprintf("invalid to %q (expected markdown|docx|typst|pdf|epub|reqif)", args.To))
	}
	if args.OutputPath != "" && s.readOnly {
		return toolError("read_only_mode", errReadOnlyMode.Error())
	}
	if args.OutputPath == "" {
		switch args.To {
		case "docx", "pdf", "epub":
			return toolError("invalid_arguments", fmt.Sprintf("output_path is required for binary export format %q", args.To))
		}
	}
	doc, _, errRes := s.loadDocFromArgs(args.Path, args.Doc)
	if errRes != nil {
		return *errRes
	}

	docTitle := strings.TrimSpace(args.Title)
	if docTitle == "" {
		idx := kdoc.ExtractIndex(doc)
		if len(idx.Headings) > 0 && strings.TrimSpace(idx.Headings[0].Text) != "" {
			docTitle = strings.TrimSpace(idx.Headings[0].Text)
		} else if args.Path != "" {
			base := filepath.Base(args.Path)
			docTitle = strings.TrimSuffix(base, filepath.Ext(base))
		}
		if docTitle == "" {
			docTitle = "Document"
		}
	}

	ctx := context.Background()
	bundle, err := transfer.BuildSingleDocumentBundle(ctx, &transfer.DocumentContent{
		DocumentID: "doc-1",
		Locale:     "en",
		Title:      docTitle,
		Slug:       "document",
		Body:       doc,
	}, nil)
	if err != nil {
		return toolError("export_error", err.Error())
	}

	var (
		data      []byte
		mediaType string
		isBinary  bool
		warnings  = append([]transfer.ExportWarning{}, bundle.Warnings...)
	)

	switch args.To {
	case "markdown":
		res, err := markdown.ExportSingleDocument(bundle, markdown.Options{})
		if err != nil {
			return toolError("export_error", err.Error())
		}
		data = res.Data
		mediaType = res.MediaType
		isBinary = res.IsZip
	case "docx":
		res, err := docx.ExportSingleDocument(bundle, docx.Options{})
		if err != nil {
			return toolError("export_error", err.Error())
		}
		data = res.Data
		mediaType = res.MediaType
		isBinary = true
	case "typst":
		pkg, err := typst.Generate(bundle, typst.Options{SingleDocument: true})
		if err != nil {
			return toolError("export_error", err.Error())
		}
		data = []byte(pkg.CombinedTypst())
		mediaType = "text/x-typst"
		warnings = append(warnings, pkg.Warnings...)
	case "pdf":
		bin, lookErr := exec.LookPath("typst")
		if lookErr != nil {
			return toolError(typst.ErrorCodeRendererUnavailable, "typst CLI not found in PATH")
		}
		compiler := typst.NewCompiler(typst.CompilerConfig{BinPath: bin})
		res, err := typst.ExportPDF(ctx, bundle, typst.Options{SingleDocument: true}, nil, compiler)
		if err != nil {
			if errors.Is(err, typst.ErrRendererUnavailable) {
				return toolError(typst.ErrorCodeRendererUnavailable, err.Error())
			}
			return toolError("export_error", err.Error())
		}
		data = res.PDF
		mediaType = "application/pdf"
		isBinary = true
		warnings = append(warnings, res.Warnings...)
	case "epub":
		res, err := epub.ExportSpaceWithResolver(ctx, bundle, epub.Options{BookTitle: docTitle}, nil)
		if err != nil {
			return toolError("export_error", err.Error())
		}
		data = res.Data
		mediaType = res.MediaType
		isBinary = true
	case "reqif":
		mapped := buildReqIFFromDocs(docTitle, []exportSourceDoc{{id: "doc-1", title: docTitle, body: doc}})
		built, media, buildWarnings, err := reqif.BuildDocument(mapped, reqif.OMGStandardProfile(), reqif.KDocToXHTMLOptions{})
		if err != nil {
			return toolError("export_error", err.Error())
		}
		for _, w := range buildWarnings {
			warnings = append(warnings, transfer.ExportWarning{
				Code:    transfer.ExportWarningCode(w.Code),
				Message: w.Message,
			})
		}
		if strings.EqualFold(filepath.Ext(args.OutputPath), ".reqifz") {
			data, err = reqif.WriteReqIFZ(&reqif.Package{
				ReqIFName: "document.reqif",
				Document:  built,
				Files:     media,
			}, reqif.EncodeOptions{})
			mediaType = "application/zip"
			isBinary = true
		} else {
			data, err = reqif.WriteReqIF(built, reqif.EncodeOptions{})
			mediaType = "application/xml"
		}
		if err != nil {
			return toolError("export_error", err.Error())
		}
	}

	if warnings == nil {
		warnings = []transfer.ExportWarning{}
	}
	payload := map[string]any{
		"ok":         true,
		"format":     args.To,
		"bytes":      len(data),
		"media_type": mediaType,
		"warnings":   warnings,
	}
	if args.OutputPath != "" {
		if _, err := s.writeSandboxFile(args.OutputPath, data); err != nil {
			return mapPathOrIOError(err)
		}
		payload["output_path"] = args.OutputPath
		return toolJSONResult(payload, false)
	}
	if isBinary {
		return toolError("invalid_arguments", fmt.Sprintf("output_path is required for binary export format %q", args.To))
	}
	payload["content"] = string(data)
	return toolJSONResult(payload, false)
}

func (s *mcpServer) toolChunk(argsRaw json.RawMessage) mcpToolResult {
	var args struct {
		Path          string          `json:"path"`
		Doc           json.RawMessage `json:"doc"`
		DocumentID    string          `json:"document_id"`
		MaxTokens     int             `json:"max_tokens"`
		MinTokens     int             `json:"min_tokens"`
		OverlapBlocks int             `json:"overlap_blocks"`
	}
	if err := json.Unmarshal(argsRaw, &args); err != nil {
		return toolError("invalid_arguments", err.Error())
	}
	if args.MinTokens < 0 || args.OverlapBlocks < 0 {
		return toolError("invalid_arguments", "min_tokens and overlap_blocks must be non-negative")
	}
	doc, _, errRes := s.loadDocFromArgs(args.Path, args.Doc)
	if errRes != nil {
		return *errRes
	}
	chunks := kdoc.ChunkDocument(doc, kdoc.ChunkOptions{
		DocumentID:    args.DocumentID,
		MaxTokens:     args.MaxTokens,
		MinTokens:     args.MinTokens,
		OverlapBlocks: args.OverlapBlocks,
	})
	if chunks == nil {
		chunks = []kdoc.DocumentChunk{}
	}
	payload := map[string]any{
		"ok":     true,
		"count":  len(chunks),
		"chunks": chunks,
	}
	if args.DocumentID != "" {
		payload["document_id"] = args.DocumentID
	}
	return toolJSONResult(payload, false)
}
