// Package openapi parses OpenAPI 3.0/3.1 JSON and YAML specifications, resolves
// local `#/components/...` $ref targets safely (with cycle detection and no remote
// fetching), implements transfer.Resolver.ResolveAPI for apiRef blocks, and
// generates validated KDoc V1 API documentation skeletons.
package openapi

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"sort"
	"strings"
	"unicode/utf8"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer"
	"gopkg.in/yaml.v3"
)

const (
	// DefaultMaxInputBytes caps OpenAPI specification payload size (16 MiB).
	DefaultMaxInputBytes = 16 << 20
	maxRefDepth          = 32
)

var (
	// ErrInvalidSpec indicates malformed, unsupported, or unsafe OpenAPI input.
	ErrInvalidSpec = errors.New("transfer/openapi: invalid OpenAPI specification")

	httpMethodOrder = []string{"get", "post", "put", "patch", "delete", "head", "options", "trace"}
)

// ParseOptions configures OpenAPI parsing bounds.
type ParseOptions struct {
	MaxInputBytes int
}

// Parameter describes one OpenAPI operation parameter.
type Parameter struct {
	Name        string
	In          string
	Required    bool
	SchemaType  string
	Description string
}

// Response describes one OpenAPI operation response status.
type Response struct {
	Status      string
	Description string
}

// Operation represents one resolved HTTP operation from an OpenAPI document.
type Operation struct {
	OperationID string
	Method      string
	Path        string
	Summary     string
	Description string
	Deprecated  bool
	Tags        []string
	Parameters  []Parameter
	Responses   []Response
}

// Spec holds a parsed OpenAPI 3.0/3.1 specification.
type Spec struct {
	ID          string
	Version     string // info.version
	OpenAPI     string // 3.0.x / 3.1.x
	Title       string
	Description string
	ServerURL   string
	Operations  []Operation
	byOpID      map[string]Operation
}

// Parse decodes and validates an OpenAPI 3.0/3.1 JSON or YAML specification.
// Only local JSON Pointer refs (`#/components/...`) are resolved; remote refs fail closed.
func Parse(raw []byte, opts ParseOptions) (*Spec, error) {
	maxBytes := opts.MaxInputBytes
	if maxBytes <= 0 {
		maxBytes = DefaultMaxInputBytes
	}
	if len(raw) > maxBytes {
		return nil, fmt.Errorf("%w: input exceeds %d bytes", ErrInvalidSpec, maxBytes)
	}
	if !utf8.Valid(raw) {
		return nil, fmt.Errorf("%w: input is not valid UTF-8", ErrInvalidSpec)
	}
	trimmed := bytes.TrimSpace(bytes.TrimPrefix(raw, []byte{0xEF, 0xBB, 0xBF}))
	if len(trimmed) == 0 {
		return nil, fmt.Errorf("%w: empty specification", ErrInvalidSpec)
	}

	var doc map[string]any
	if trimmed[0] == '{' {
		if err := json.Unmarshal(trimmed, &doc); err != nil {
			return nil, fmt.Errorf("%w: invalid JSON: %v", ErrInvalidSpec, err)
		}
	} else {
		var decoded any
		if err := yaml.Unmarshal(trimmed, &decoded); err != nil {
			return nil, fmt.Errorf("%w: invalid YAML: %v", ErrInvalidSpec, err)
		}
		norm, ok := normalizeYAMLValue(decoded).(map[string]any)
		if !ok {
			return nil, fmt.Errorf("%w: root must be an object", ErrInvalidSpec)
		}
		doc = norm
	}

	oaVer := strings.TrimSpace(strField(doc, "openapi"))
	if !strings.HasPrefix(oaVer, "3.") {
		return nil, fmt.Errorf("%w: unsupported or missing openapi version %q (expected 3.x)", ErrInvalidSpec, oaVer)
	}

	info, _ := doc["info"].(map[string]any)
	title := strings.TrimSpace(strField(info, "title"))
	if title == "" {
		title = "API Specification"
	}
	spec := &Spec{
		OpenAPI:     oaVer,
		Title:       title,
		Version:     strings.TrimSpace(strField(info, "version")),
		Description: strings.TrimSpace(strField(info, "description")),
		byOpID:      make(map[string]Operation),
	}

	if servers, ok := doc["servers"].([]any); ok && len(servers) > 0 {
		if first, ok := servers[0].(map[string]any); ok {
			spec.ServerURL = strings.TrimSpace(strField(first, "url"))
		}
	}

	pathsObj, _ := doc["paths"].(map[string]any)
	pathKeys := make([]string, 0, len(pathsObj))
	for p := range pathsObj {
		pathKeys = append(pathKeys, p)
	}
	sort.Strings(pathKeys)

	for _, p := range pathKeys {
		rawItem, err := resolveLocalRef(doc, pathsObj[p], map[string]bool{}, 0)
		if err != nil {
			return nil, err
		}
		pathItem, ok := rawItem.(map[string]any)
		if !ok {
			continue
		}
		sharedParams, err := extractParameters(doc, pathItem["parameters"])
		if err != nil {
			return nil, err
		}
		for _, method := range httpMethodOrder {
			rawOp, exists := pathItem[method]
			if !exists {
				continue
			}
			resolvedOp, err := resolveLocalRef(doc, rawOp, map[string]bool{}, 0)
			if err != nil {
				return nil, err
			}
			opMap, ok := resolvedOp.(map[string]any)
			if !ok {
				continue
			}
			opParams, err := extractParameters(doc, opMap["parameters"])
			if err != nil {
				return nil, err
			}
			mergedParams := mergeParameters(sharedParams, opParams)
			responses, err := extractResponses(doc, opMap["responses"])
			if err != nil {
				return nil, err
			}
			opID := strings.TrimSpace(strField(opMap, "operationId"))
			op := Operation{
				OperationID: opID,
				Method:      strings.ToUpper(method),
				Path:        p,
				Summary:     strings.TrimSpace(strField(opMap, "summary")),
				Description: strings.TrimSpace(strField(opMap, "description")),
				Deprecated:  boolField(opMap, "deprecated"),
				Tags:        stringSliceField(opMap["tags"]),
				Parameters:  mergedParams,
				Responses:   responses,
			}
			spec.Operations = append(spec.Operations, op)
			if opID != "" {
				spec.byOpID[opID] = op
			}
		}
	}

	return spec, nil
}

// OperationByID returns the matching operation by operationId.
func (s *Spec) OperationByID(operationID string) (Operation, bool) {
	if s == nil {
		return Operation{}, false
	}
	op, ok := s.byOpID[operationID]
	return op, ok
}

// Registry maps apiDefinitionId values to parsed OpenAPI specs and implements
// API resolution compatible with transfer.Resolver.
type Registry struct {
	specs map[string]*Spec
}

// NewRegistry creates an empty OpenAPI spec registry.
func NewRegistry() *Registry {
	return &Registry{specs: make(map[string]*Spec)}
}

// Register stores spec under apiDefinitionID.
func (r *Registry) Register(apiDefinitionID string, spec *Spec) {
	if r == nil || spec == nil || strings.TrimSpace(apiDefinitionID) == "" {
		return
	}
	spec.ID = apiDefinitionID
	r.specs[apiDefinitionID] = spec
}

// RegisterBytes parses raw OpenAPI JSON/YAML bytes and registers the result.
func (r *Registry) RegisterBytes(apiDefinitionID string, raw []byte) (*Spec, error) {
	spec, err := Parse(raw, ParseOptions{})
	if err != nil {
		return nil, err
	}
	r.Register(apiDefinitionID, spec)
	return spec, nil
}

// ResolveAPI looks up apiDefinitionID and optional operationID metadata.
func (r *Registry) ResolveAPI(_ context.Context, apiDefinitionID, operationID string) (*transfer.APIRefInfo, bool) {
	if r == nil {
		return nil, false
	}
	spec, ok := r.specs[apiDefinitionID]
	if !ok || spec == nil {
		return nil, false
	}
	if strings.TrimSpace(operationID) == "" {
		return &transfer.APIRefInfo{
			APIDefinitionID: apiDefinitionID,
			Title:           spec.Title,
			Description:     spec.Description,
			ServerURL:       spec.ServerURL,
		}, true
	}
	op, found := spec.OperationByID(operationID)
	if !found {
		return nil, false
	}
	return &transfer.APIRefInfo{
		APIDefinitionID: apiDefinitionID,
		Title:           spec.Title,
		OperationID:     op.OperationID,
		Method:          op.Method,
		Path:            op.Path,
		Summary:         op.Summary,
		Description:     op.Description,
		Deprecated:      op.Deprecated,
		Tags:            append([]string(nil), op.Tags...),
		ServerURL:       spec.ServerURL,
	}, true
}

// AsResolver overlays this Registry's API lookup onto base (which may be nil).
func (r *Registry) AsResolver(base transfer.Resolver) transfer.Resolver {
	return combinedResolver{base: base, registry: r}
}

type combinedResolver struct {
	base     transfer.Resolver
	registry *Registry
}

func (c combinedResolver) ResolveSnippet(ctx context.Context, snippetID string, revision int64) (*transfer.SnippetContent, error) {
	if c.base == nil {
		return nil, errors.New("snippet resolver unavailable")
	}
	return c.base.ResolveSnippet(ctx, snippetID, revision)
}

func (c combinedResolver) ResolveDocumentRef(ctx context.Context, documentID, blockID string) (*transfer.DocumentRefContent, error) {
	if c.base == nil {
		return nil, errors.New("documentRef resolver unavailable")
	}
	return c.base.ResolveDocumentRef(ctx, documentID, blockID)
}

func (c combinedResolver) ResolveAsset(ctx context.Context, assetID string) (*transfer.ExportAsset, error) {
	if c.base == nil {
		return nil, errors.New("asset resolver unavailable")
	}
	return c.base.ResolveAsset(ctx, assetID)
}

func (c combinedResolver) ResolveUser(ctx context.Context, userID string) (string, bool) {
	if c.base == nil {
		return "", false
	}
	return c.base.ResolveUser(ctx, userID)
}

func (c combinedResolver) ResolveAPI(ctx context.Context, apiDefinitionID, operationID string) (*transfer.APIRefInfo, bool) {
	if info, ok := c.registry.ResolveAPI(ctx, apiDefinitionID, operationID); ok {
		return info, true
	}
	if c.base != nil {
		return c.base.ResolveAPI(ctx, apiDefinitionID, operationID)
	}
	return nil, false
}

// GenerateOptions controls KDoc V1 generation from a parsed OpenAPI spec.
type GenerateOptions struct {
	APIDefinitionID string
}

// GenerateKDoc renders a validated KDoc V1 document with an overview table,
// apiRef blocks, and parameter/response tables for every operation.
func GenerateKDoc(spec *Spec, opts GenerateOptions) (kdoc.Document, error) {
	if spec == nil {
		return nil, fmt.Errorf("%w: nil spec", ErrInvalidSpec)
	}
	apiDefID := strings.TrimSpace(opts.APIDefinitionID)
	if apiDefID != "" {
		if !transfer.IsValidKDocID(apiDefID) {
			return nil, fmt.Errorf("%w: invalid apiDefinitionId %q", ErrInvalidSpec, opts.APIDefinitionID)
		}
	} else {
		apiDefID = spec.ID
		if !transfer.IsValidKDocID(apiDefID) {
			apiDefID = "api-spec"
		}
	}

	ids := transfer.NewBlockIDAllocator()
	var content []any

	titleText := spec.Title
	if spec.Version != "" {
		titleText += " (v" + spec.Version + ")"
	}
	content = append(content, map[string]any{
		"type":    "heading",
		"id":      ids.NextBlockID(),
		"attrs":   map[string]any{"level": float64(1)},
		"content": []any{map[string]any{"type": "text", "text": titleText}},
	})
	if spec.Description != "" {
		content = append(content, textParagraph(ids, spec.Description))
	}
	if spec.ServerURL != "" {
		content = append(content, map[string]any{
			"type": "paragraph",
			"id":   ids.NextBlockID(),
			"content": []any{
				map[string]any{"type": "text", "text": "Base URL: "},
				map[string]any{"type": "text", "text": spec.ServerURL, "marks": []any{map[string]any{"type": "code"}}},
			},
		})
	}

	if len(spec.Operations) > 0 {
		// Overview table with explicit cell alignments.
		overviewRows := []any{
			tableRow(ids, []tableCellSpec{
				{header: true, align: "center", text: "Method"},
				{header: true, align: "left", text: "Path"},
				{header: true, align: "left", text: "Operation"},
				{header: true, align: "left", text: "Summary"},
			}),
		}
		for _, op := range spec.Operations {
			opLabel := op.OperationID
			if opLabel == "" {
				opLabel = "-"
			}
			summary := op.Summary
			if op.Deprecated {
				if summary != "" {
					summary = "[DEPRECATED] " + summary
				} else {
					summary = "[DEPRECATED]"
				}
			}
			overviewRows = append(overviewRows, tableRow(ids, []tableCellSpec{
				{align: "center", text: op.Method},
				{align: "left", text: op.Path, code: true},
				{align: "left", text: opLabel},
				{align: "left", text: summary},
			}))
		}
		content = append(content, map[string]any{
			"type":    "table",
			"id":      ids.NextBlockID(),
			"content": overviewRows,
		})
	}

	for _, op := range spec.Operations {
		heading := op.Method + " " + op.Path
		content = append(content, map[string]any{
			"type":    "heading",
			"id":      ids.NextBlockID(),
			"attrs":   map[string]any{"level": float64(2)},
			"content": []any{map[string]any{"type": "text", "text": heading}},
		})
		apiAttrs := map[string]any{"apiDefinitionId": apiDefID}
		if op.OperationID != "" {
			apiAttrs["operationId"] = op.OperationID
		}
		content = append(content, map[string]any{
			"type":  "apiRef",
			"id":    ids.NextBlockID(),
			"attrs": apiAttrs,
		})
		if op.Description != "" {
			content = append(content, textParagraph(ids, op.Description))
		}
		if len(op.Parameters) > 0 {
			pRows := []any{
				tableRow(ids, []tableCellSpec{
					{header: true, align: "left", text: "Name"},
					{header: true, align: "center", text: "In"},
					{header: true, align: "center", text: "Required"},
					{header: true, align: "left", text: "Type"},
					{header: true, align: "left", text: "Description"},
				}),
			}
			for _, p := range op.Parameters {
				req := "No"
				if p.Required {
					req = "Yes"
				}
				pRows = append(pRows, tableRow(ids, []tableCellSpec{
					{align: "left", text: p.Name, code: true},
					{align: "center", text: p.In},
					{align: "center", text: req},
					{align: "left", text: p.SchemaType},
					{align: "left", text: p.Description},
				}))
			}
			content = append(content, map[string]any{
				"type":    "table",
				"id":      ids.NextBlockID(),
				"content": pRows,
			})
		}
		if len(op.Responses) > 0 {
			rRows := []any{
				tableRow(ids, []tableCellSpec{
					{header: true, align: "center", text: "Status"},
					{header: true, align: "left", text: "Description"},
				}),
			}
			for _, r := range op.Responses {
				rRows = append(rRows, tableRow(ids, []tableCellSpec{
					{align: "center", text: r.Status, code: true},
					{align: "left", text: r.Description},
				}))
			}
			content = append(content, map[string]any{
				"type":    "table",
				"id":      ids.NextBlockID(),
				"content": rRows,
			})
		}
	}

	body := kdoc.Document{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": content,
	}
	transfer.NormalizeKDocArrays(body)
	if err := transfer.ValidateKDocBody(body); err != nil {
		return nil, fmt.Errorf("%w: generated invalid KDoc: %v", ErrInvalidSpec, err)
	}
	return body, nil
}

type tableCellSpec struct {
	header bool
	align  string
	text   string
	code   bool
}

func tableRow(ids *transfer.BlockIDAllocator, specs []tableCellSpec) map[string]any {
	cells := make([]any, 0, len(specs))
	for _, s := range specs {
		cellType := "tableCell"
		if s.header {
			cellType = "tableHeader"
		}
		inlines := []any{}
		if s.text != "" {
			item := map[string]any{"type": "text", "text": s.text}
			if s.code {
				item["marks"] = []any{map[string]any{"type": "code"}}
			}
			inlines = append(inlines, item)
		}
		cell := map[string]any{
			"type": cellType,
			"id":   ids.NextBlockID(),
			"content": []any{
				map[string]any{
					"type":    "paragraph",
					"id":      ids.NextBlockID(),
					"content": inlines,
				},
			},
		}
		if s.align != "" {
			cell["attrs"] = map[string]any{"align": s.align}
		}
		cells = append(cells, cell)
	}
	return map[string]any{
		"type":    "tableRow",
		"id":      ids.NextBlockID(),
		"content": cells,
	}
}

func textParagraph(ids *transfer.BlockIDAllocator, text string) map[string]any {
	inlines := []any{}
	if text != "" {
		inlines = append(inlines, map[string]any{"type": "text", "text": text})
	}
	return map[string]any{
		"type":    "paragraph",
		"id":      ids.NextBlockID(),
		"content": inlines,
	}
}

func resolveLocalRef(root map[string]any, val any, seen map[string]bool, depth int) (any, error) {
	if depth > maxRefDepth {
		return nil, fmt.Errorf("%w: $ref nesting exceeded max depth %d", ErrInvalidSpec, maxRefDepth)
	}
	m, ok := val.(map[string]any)
	if !ok {
		return val, nil
	}
	rawRef, hasRef := m["$ref"].(string)
	if !hasRef || strings.TrimSpace(rawRef) == "" {
		return val, nil
	}
	ref := strings.TrimSpace(rawRef)
	if !strings.HasPrefix(ref, "#/") {
		return nil, fmt.Errorf("%w: external or non-local $ref %q is forbidden", ErrInvalidSpec, ref)
	}
	if seen[ref] {
		return nil, fmt.Errorf("%w: cyclic $ref %q", ErrInvalidSpec, ref)
	}
	seen[ref] = true
	defer delete(seen, ref)

	var cur any = root
	for _, token := range strings.Split(strings.TrimPrefix(ref, "#/"), "/") {
		unescaped := strings.ReplaceAll(strings.ReplaceAll(token, "~1", "/"), "~0", "~")
		obj, ok := cur.(map[string]any)
		if !ok {
			return nil, fmt.Errorf("%w: unresolvable $ref %q", ErrInvalidSpec, ref)
		}
		next, exists := obj[unescaped]
		if !exists {
			return nil, fmt.Errorf("%w: unresolvable $ref %q", ErrInvalidSpec, ref)
		}
		cur = next
	}
	return resolveLocalRef(root, cur, seen, depth+1)
}

func extractParameters(root map[string]any, raw any) ([]Parameter, error) {
	list, ok := raw.([]any)
	if !ok || len(list) == 0 {
		return nil, nil
	}
	var out []Parameter
	for _, item := range list {
		resolved, err := resolveLocalRef(root, item, map[string]bool{}, 0)
		if err != nil {
			return nil, err
		}
		m, ok := resolved.(map[string]any)
		if !ok {
			continue
		}
		name := strings.TrimSpace(strField(m, "name"))
		in := strings.TrimSpace(strField(m, "in"))
		if name == "" {
			continue
		}
		schemaType := ""
		if sch, err := resolveLocalRef(root, m["schema"], map[string]bool{}, 0); err == nil {
			if sm, ok := sch.(map[string]any); ok {
				schemaType = strField(sm, "type")
			}
		}
		out = append(out, Parameter{
			Name:        name,
			In:          in,
			Required:    boolField(m, "required"),
			SchemaType:  schemaType,
			Description: strings.TrimSpace(strField(m, "description")),
		})
	}
	return out, nil
}

func mergeParameters(shared, specific []Parameter) []Parameter {
	if len(shared) == 0 {
		return specific
	}
	if len(specific) == 0 {
		return shared
	}
	byKey := make(map[string]int, len(shared)+len(specific))
	out := append([]Parameter(nil), shared...)
	for i, p := range out {
		byKey[p.In+":"+p.Name] = i
	}
	for _, p := range specific {
		k := p.In + ":" + p.Name
		if idx, exists := byKey[k]; exists {
			out[idx] = p
		} else {
			byKey[k] = len(out)
			out = append(out, p)
		}
	}
	return out
}

func extractResponses(root map[string]any, raw any) ([]Response, error) {
	obj, ok := raw.(map[string]any)
	if !ok || len(obj) == 0 {
		return nil, nil
	}
	codes := make([]string, 0, len(obj))
	for c := range obj {
		codes = append(codes, c)
	}
	sort.Strings(codes)
	out := make([]Response, 0, len(codes))
	for _, code := range codes {
		resolved, err := resolveLocalRef(root, obj[code], map[string]bool{}, 0)
		if err != nil {
			return nil, err
		}
		desc := ""
		if rm, ok := resolved.(map[string]any); ok {
			desc = strings.TrimSpace(strField(rm, "description"))
		}
		out = append(out, Response{Status: code, Description: desc})
	}
	return out, nil
}

func normalizeYAMLValue(v any) any {
	switch typed := v.(type) {
	case map[string]any:
		out := make(map[string]any, len(typed))
		for k, val := range typed {
			out[k] = normalizeYAMLValue(val)
		}
		return out
	case map[any]any:
		out := make(map[string]any, len(typed))
		for k, val := range typed {
			out[fmt.Sprint(k)] = normalizeYAMLValue(val)
		}
		return out
	case []any:
		out := make([]any, len(typed))
		for i, val := range typed {
			out[i] = normalizeYAMLValue(val)
		}
		return out
	default:
		return v
	}
}

func strField(m map[string]any, key string) string {
	if m == nil {
		return ""
	}
	s, _ := m[key].(string)
	return s
}

func boolField(m map[string]any, key string) bool {
	if m == nil {
		return false
	}
	b, _ := m[key].(bool)
	return b
}

func stringSliceField(raw any) []string {
	list, ok := raw.([]any)
	if !ok || len(list) == 0 {
		return nil
	}
	out := make([]string, 0, len(list))
	for _, item := range list {
		if s, ok := item.(string); ok && strings.TrimSpace(s) != "" {
			out = append(out, strings.TrimSpace(s))
		}
	}
	return out
}
