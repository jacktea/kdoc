// Package kdoc is the Go side of the P0-T005 shared KDoc validator.
//
// It interprets the closed JSON Schema keyword subset used by
// packages/kdoc-schema/schema.json (the same file Ajv compiles on the TS
// side) and applies the same document-local duplicate-block-ID supplement.
// Unknown schema keywords fail closed, so schema evolution cannot silently
// bypass the Go end. Message templates, issue paths and ordering must stay
// identical to scripts/kdoc-validator.mjs; the shared fixture matrix in
// packages/kdoc-schema/fixtures/cases.json pins that contract.
package kdoc

import (
	"encoding/json"
	"fmt"
	"math"
	"os"
	"path/filepath"
	"reflect"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"sync"
	"unicode/utf8"
)

// Document and Block keep the canonical decoded JSON object carrier used across
// validators, migrators, extractors, patchers, and transfer pipelines.
type Document = map[string]any
type Block = map[string]any

// Verdict values used by the shared fixture matrix.
const (
	VerdictValid   = "valid"
	VerdictInvalid = "invalid"
)

// Issue is one validation finding. Path is a JSON Pointer ("" is the root).
type Issue struct {
	Path    string `json:"path"`
	Code    string `json:"code"`
	Message string `json:"message"`
}

// Validator validates KDoc documents against one compiled schema tree.
type Validator struct {
	schema     any
	references map[string]any
	compiled   *compiledNode
}

var (
	formalValidatorOnce sync.Once
	formalValidatorInst *Validator
	smallIntTokens      [128]string
)

func init() {
	for i := range smallIntTokens {
		smallIntTokens[i] = strconv.Itoa(i)
	}
}

func indexToken(i int) string {
	if i >= 0 && i < len(smallIntTokens) {
		return smallIntTokens[i]
	}
	return strconv.Itoa(i)
}

func isFormalSchemaCall(schema any, references map[string]any) bool {
	if formalSchemas == nil || references == nil {
		return false
	}
	schemaMap, ok := schema.(map[string]any)
	if !ok || schemaMap == nil {
		return false
	}
	formalRoot, ok := formalSchemas[FormalSchemaID].(map[string]any)
	if !ok || formalRoot == nil {
		return false
	}
	return reflect.ValueOf(schemaMap).Pointer() == reflect.ValueOf(formalRoot).Pointer() &&
		reflect.ValueOf(references).Pointer() == reflect.ValueOf(formalSchemas).Pointer()
}

func cachedFormalValidator() *Validator {
	formalValidatorOnce.Do(func() {
		formalValidatorInst = newValidator(formalSchemas[FormalSchemaID], formalSchemas)
	})
	return formalValidatorInst
}

func newValidator(schema any, references map[string]any) *Validator {
	compiler := &schemaCompiler{
		references: references,
		cache:      make(map[schemaCacheKey]*compiledNode),
		rawMap:     make(map[*compiledNode]map[string]any),
		rawRef:     make(map[*compiledNode]refSeenKey),
	}
	compiled := compiler.compile(schema, schema)
	compiler.finalizeOneOfs()
	return &Validator{
		schema:     schema,
		references: references,
		compiled:   compiled,
	}
}

// New binds a validator to a parsed schema.json document.
func New(schema any) *Validator { return newValidator(schema, nil) }

// NewWithReferences binds known JSON Schema resources without network resolution.
func NewWithReferences(schema any, references map[string]any) *Validator {
	if isFormalSchemaCall(schema, references) {
		return cachedFormalValidator()
	}
	return newValidator(schema, references)
}

// ValidateStructure validates a closed envelope without KDoc-specific checks.
func (v *Validator) ValidateStructure(value any) []Issue {
	return sortIssues(v.validateRoot(value))
}

// ValidateIntegrity is the stored-content layer: structural shape, duplicate
// block identities and document link occurrence consistency. Write-only
// semantics that postdate stored history (for example the documentRef blockId
// requirement and P2-T127 container nesting rules) are deliberately excluded.
func (v *Validator) ValidateIntegrity(document any) (verdict string, issues []Issue) {
	structural := v.validateRoot(document)
	if len(structural) > 0 {
		return VerdictInvalid, sortIssues(structural)
	}
	_, linkIssues := InspectDocumentLinks(document)
	semantic := append(duplicateBlockIssues(document), linkIssues...)
	if len(semantic) > 0 {
		return VerdictInvalid, sortIssues(semantic)
	}
	return VerdictValid, []Issue{}
}

// Validate runs the structural layer and, only when it passes, the
// document-local semantic layer. Structure issues are reported alone; semantic
// supplements never run on a structurally invalid document.
func (v *Validator) Validate(document any) (verdict string, issues []Issue) {
	structural := v.validateRoot(document)
	if len(structural) > 0 {
		return VerdictInvalid, sortIssues(structural)
	}
	_, linkIssues := InspectDocumentLinks(document)
	semantic := append(duplicateBlockIssues(document), linkIssues...)
	semantic = append(semantic, documentRefIssues(document)...)
	semantic = append(semantic, nestingIssues(document)...)
	if len(semantic) > 0 {
		return VerdictInvalid, sortIssues(semantic)
	}
	// Empty, not nil, so JSON consumers see [] instead of null.
	return VerdictValid, []Issue{}
}

func (v *Validator) validateRoot(value any) []Issue {
	if v.compiled == nil {
		return []Issue{{Path: "", Code: "schema", Message: "unsupported schema kind"}}
	}
	var segBuf [16]string
	path := pathStack{segs: segBuf[:0]}
	var issues []Issue
	v.compiled.validateNode(value, &path, &issues, nil)
	return issues
}

type pathStack struct {
	segs []string
}

func (p *pathStack) push(seg string) { p.segs = append(p.segs, seg) }
func (p *pathStack) pop()            { p.segs = p.segs[:len(p.segs)-1] }

func (p *pathStack) String() string {
	if len(p.segs) == 0 {
		return ""
	}
	n := len(p.segs)
	for _, seg := range p.segs {
		n += len(seg)
	}
	var b strings.Builder
	b.Grow(n)
	for _, seg := range p.segs {
		b.WriteByte('/')
		b.WriteString(seg)
	}
	return b.String()
}

type nodeKind uint8

const (
	nodeKindObject nodeKind = iota
	nodeKindRef
	nodeKindOneOf
	nodeKindTrue
	nodeKindFalse
	nodeKindUnsupported
)

type compiledRequired struct {
	name string
	msg  string
}

type compiledProp struct {
	name         string
	escapedToken string
	node         *compiledNode
}

type discConstEntry struct {
	value any
	node  *compiledNode
}

type compiledNode struct {
	kind nodeKind

	unsupportedKeyword string
	refPanic           string

	refTarget *compiledNode

	isPureOneOf   bool
	rawBranches   []*compiledNode
	flatBranches  []*compiledNode
	discKey       string
	discStringMap map[string]*compiledNode
	discFallback  []discConstEntry

	wantedType string

	hasConst     bool
	constVal     any
	constIsStr   bool
	constStr     string
	constIsFloat bool
	constFloat   float64
	constIsBool  bool
	constBool    bool
	constIsNil   bool

	hasEnum       bool
	enumVals      []any
	enumStringSet map[string]struct{}

	hasMinLength bool
	minLengthInt int
	minLengthMsg string

	hasMaxLength bool
	maxLengthInt int
	maxLengthMsg string

	hasPattern bool
	patternRe  *regexp.Regexp
	patternErr string
	patternMsg string

	hasMinimum bool
	minimum    float64
	minimumMsg string

	hasMaximum bool
	maximum    float64
	maximumMsg string

	required      []compiledRequired
	props         []compiledProp
	propSet       map[string]struct{}
	disallowExtra bool

	hasMinItems bool
	minItemsInt int
	minItemsMsg string

	hasMaxItems bool
	maxItemsInt int
	maxItemsMsg string

	uniqueItems bool
	items       *compiledNode
}

type schemaCacheKey struct {
	rootPtr   uintptr
	schemaPtr uintptr
}

type refSeenKey struct {
	rootPtr uintptr
	ref     string
}

type schemaCompiler struct {
	references map[string]any
	cache      map[schemaCacheKey]*compiledNode
	rawMap     map[*compiledNode]map[string]any
	rawRef     map[*compiledNode]refSeenKey
	oneOfNodes []*compiledNode
}

var (
	trueSchemaNode        = &compiledNode{kind: nodeKindTrue}
	falseSchemaNode       = &compiledNode{kind: nodeKindFalse}
	unsupportedSchemaNode = &compiledNode{kind: nodeKindUnsupported}
	emptyObjectSchemaNode = &compiledNode{kind: nodeKindObject}
)

func anyMapPtr(v any) uintptr {
	m, ok := v.(map[string]any)
	if !ok || m == nil {
		return 0
	}
	return reflect.ValueOf(m).Pointer()
}

// Keyword subset: $ref, oneOf, type, const, enum, pattern, minimum, maximum,
// minLength, maxLength, minItems, maxItems, uniqueItems, required, properties,
// items and additionalProperties:false. Anything else fails closed.
var supportedKeywords = map[string]bool{
	"$schema": true, "$id": true, "$defs": true, "$ref": true, "title": true,
	"description": true, "oneOf": true, "type": true, "const": true,
	"enum": true, "pattern": true, "minimum": true, "maximum": true,
	"minLength": true, "maxLength": true, "minItems": true, "maxItems": true, "uniqueItems": true, "required": true, "properties": true,
	"items": true, "additionalProperties": true,
}

func (c *schemaCompiler) compile(ownerRoot any, schema any) *compiledNode {
	switch typed := schema.(type) {
	case bool:
		if typed {
			return trueSchemaNode
		}
		return falseSchemaNode
	case map[string]any:
		if typed == nil {
			return emptyObjectSchemaNode
		}
		key := schemaCacheKey{
			rootPtr:   anyMapPtr(ownerRoot),
			schemaPtr: reflect.ValueOf(typed).Pointer(),
		}
		if cached, ok := c.cache[key]; ok {
			return cached
		}
		node := &compiledNode{kind: nodeKindObject}
		c.cache[key] = node
		c.rawMap[node] = typed

		var badKeywords []string
		for keyword := range typed {
			if !supportedKeywords[keyword] {
				badKeywords = append(badKeywords, keyword)
			}
		}
		if len(badKeywords) > 0 {
			sort.Strings(badKeywords)
			node.unsupportedKeyword = badKeywords[0]
			return node
		}

		if ref, ok := typed["$ref"].(string); ok {
			node.kind = nodeKindRef
			c.rawRef[node] = refSeenKey{rootPtr: key.rootPtr, ref: ref}
			targetRoot, targetSchema, panicMsg := c.resolveRaw(ownerRoot, ref)
			if panicMsg != "" {
				node.refPanic = panicMsg
				return node
			}
			node.refTarget = c.compile(targetRoot, targetSchema)
			return node
		}

		if branches, ok := typed["oneOf"].([]any); ok {
			node.kind = nodeKindOneOf
			node.isPureOneOf = len(typed) == 1
			node.rawBranches = make([]*compiledNode, len(branches))
			for i, branch := range branches {
				node.rawBranches[i] = c.compile(ownerRoot, branch)
			}
			c.oneOfNodes = append(c.oneOfNodes, node)
			return node
		}

		if wanted, ok := typed["type"].(string); ok {
			node.wantedType = wanted
		}
		if constant, ok := typed["const"]; ok {
			node.hasConst = true
			node.constVal = constant
			switch ct := constant.(type) {
			case string:
				node.constIsStr = true
				node.constStr = ct
			case float64:
				node.constIsFloat = true
				node.constFloat = ct
			case bool:
				node.constIsBool = true
				node.constBool = ct
			case nil:
				node.constIsNil = true
			}
		}
		if allowed, ok := typed["enum"].([]any); ok {
			node.hasEnum = true
			node.enumVals = allowed
			if len(allowed) > 0 {
				allStr := true
				for _, item := range allowed {
					if _, isStr := item.(string); !isStr {
						allStr = false
						break
					}
				}
				if allStr {
					set := make(map[string]struct{}, len(allowed))
					for _, item := range allowed {
						set[item.(string)] = struct{}{}
					}
					node.enumStringSet = set
				}
			}
		}
		if minLength, ok := typed["minLength"].(float64); ok {
			node.hasMinLength = true
			node.minLengthInt = int(minLength)
			node.minLengthMsg = fmt.Sprintf("must have at least %s characters", formatLimit(minLength))
		}
		if maxLength, ok := typed["maxLength"].(float64); ok {
			node.hasMaxLength = true
			node.maxLengthInt = int(maxLength)
			node.maxLengthMsg = fmt.Sprintf("must have at most %s characters", formatLimit(maxLength))
		}
		if pattern, ok := typed["pattern"].(string); ok {
			node.hasPattern = true
			re, err := regexp.Compile(pattern)
			if err != nil {
				node.patternErr = fmt.Sprintf("schema pattern failed to compile: %v", err)
			} else {
				node.patternRe = re
				node.patternMsg = fmt.Sprintf("must match pattern '%s'", pattern)
			}
		}
		if minimum, ok := typed["minimum"].(float64); ok {
			node.hasMinimum = true
			node.minimum = minimum
			node.minimumMsg = fmt.Sprintf("must be >= %s", formatLimit(minimum))
		}
		if maximum, ok := typed["maximum"].(float64); ok {
			node.hasMaximum = true
			node.maximum = maximum
			node.maximumMsg = fmt.Sprintf("must be <= %s", formatLimit(maximum))
		}
		if reqNames := schemaStringList(typed["required"]); len(reqNames) > 0 {
			node.required = make([]compiledRequired, len(reqNames))
			for i, name := range reqNames {
				node.required[i] = compiledRequired{
					name: name,
					msg:  fmt.Sprintf("must have required property '%s'", name),
				}
			}
		}
		if properties, ok := typed["properties"].(map[string]any); ok && len(properties) > 0 {
			names := make([]string, 0, len(properties))
			for name := range properties {
				names = append(names, name)
			}
			sort.Strings(names)
			node.props = make([]compiledProp, len(names))
			for i, name := range names {
				node.props[i] = compiledProp{
					name:         name,
					escapedToken: escapeToken(name),
					node:         c.compile(ownerRoot, properties[name]),
				}
			}
		}
		if typed["additionalProperties"] == false {
			node.disallowExtra = true
			if len(node.props) > 0 {
				node.propSet = make(map[string]struct{}, len(node.props))
				for i := range node.props {
					node.propSet[node.props[i].name] = struct{}{}
				}
			}
		}
		if minItems, ok := typed["minItems"].(float64); ok {
			node.hasMinItems = true
			node.minItemsInt = int(minItems)
			node.minItemsMsg = fmt.Sprintf("must have at least %s items", formatLimit(minItems))
		}
		if maxItems, ok := typed["maxItems"].(float64); ok {
			node.hasMaxItems = true
			node.maxItemsInt = int(maxItems)
			node.maxItemsMsg = fmt.Sprintf("must have at most %s items", formatLimit(maxItems))
		}
		if typed["uniqueItems"] == true {
			node.uniqueItems = true
		}
		if typed["items"] != nil {
			node.items = c.compile(ownerRoot, typed["items"])
		}
		return node
	default:
		return unsupportedSchemaNode
	}
}

func (c *schemaCompiler) resolveRaw(ownerRoot any, ref string) (targetRoot any, targetSchema any, panicMsg string) {
	resource, fragment, _ := strings.Cut(ref, "#")
	targetRoot = ownerRoot
	if resource != "" {
		root := c.references[resource]
		if root == nil {
			return nil, nil, fmt.Sprintf("kdoc: unsupported $ref %q", ref)
		}
		targetRoot = root
	}
	current := targetRoot
	if fragment == "" {
		return targetRoot, current, ""
	}
	if !strings.HasPrefix(fragment, "/") {
		return nil, nil, fmt.Sprintf("kdoc: unsupported $ref %q", ref)
	}
	for _, token := range strings.Split(strings.TrimPrefix(fragment, "/"), "/") {
		object, ok := current.(map[string]any)
		if !ok {
			return nil, nil, fmt.Sprintf("kdoc: unresolvable $ref %q", ref)
		}
		current = object[unescapeToken(token)]
	}
	if current == nil {
		return nil, nil, fmt.Sprintf("kdoc: unresolvable $ref %q", ref)
	}
	return targetRoot, current, ""
}

func (c *schemaCompiler) finalizeOneOfs() {
	for _, node := range c.oneOfNodes {
		flat := c.flattenOneOf(node.rawBranches, nil)
		node.flatBranches = flat
		c.buildDiscriminator(node, flat)
	}
	for _, node := range c.oneOfNodes {
		node.rawBranches = nil
	}
}

// flattenOneOf recursively expands pure `oneOf` wrapper branches (such as
// root content.items = oneOf[$defs/section, $defs/block]) while guarding
// against cyclic `$ref` chains. Mirrors scripts/kdoc-validator.mjs.
func (c *schemaCompiler) flattenOneOf(branches []*compiledNode, seen map[refSeenKey]bool) []*compiledNode {
	flat := make([]*compiledNode, 0, len(branches))
	for _, branch := range branches {
		resolved := branch
		nextSeen := seen
		if branch.kind == nodeKindRef && branch.refPanic == "" && branch.unsupportedKeyword == "" {
			key := c.rawRef[branch]
			if seen[key] {
				continue
			}
			nextSeen = make(map[refSeenKey]bool, len(seen)+1)
			for k, val := range seen {
				nextSeen[k] = val
			}
			nextSeen[key] = true
			resolved = branch.refTarget
		}
		if resolved.isPureOneOf && resolved.kind == nodeKindOneOf {
			flat = append(flat, c.flattenOneOf(resolved.rawBranches, nextSeen)...)
			continue
		}
		flat = append(flat, resolved)
	}
	return flat
}

// buildDiscriminator mirrors scripts/kdoc-validator.mjs: every branch must
// discriminate on the same unique const property ("type" or "provider").
// Raw schema maps are inspected so branches carrying unsupported keywords still
// route to their own node and fail closed with their exact keyword error.
func (c *schemaCompiler) buildDiscriminator(node *compiledNode, branches []*compiledNode) {
	if len(branches) == 0 {
		return
	}
	key := ""
	allStrings := true
	seenConsts := make([]any, 0, len(branches))
	entries := make([]discConstEntry, 0, len(branches))
	for _, branch := range branches {
		object := c.rawMap[branch]
		if object == nil {
			return
		}
		properties, ok := object["properties"].(map[string]any)
		if !ok {
			return
		}
		branchKey := ""
		if typeSchema, ok := properties["type"].(map[string]any); ok {
			if _, has := typeSchema["const"]; has {
				branchKey = "type"
			}
		}
		if branchKey == "" {
			if providerSchema, ok := properties["provider"].(map[string]any); ok {
				if _, has := providerSchema["const"]; has {
					branchKey = "provider"
				}
			}
		}
		if branchKey == "" || (key != "" && key != branchKey) {
			return
		}
		constant, _ := schemaPropertyConst(object, branchKey)
		for _, prev := range seenConsts {
			if reflect.DeepEqual(prev, constant) {
				return
			}
		}
		seenConsts = append(seenConsts, constant)
		if _, isStr := constant.(string); !isStr {
			allStrings = false
		}
		entries = append(entries, discConstEntry{value: constant, node: branch})
		key = branchKey
	}
	node.discKey = key
	if allStrings {
		m := make(map[string]*compiledNode, len(entries))
		for _, e := range entries {
			m[e.value.(string)] = e.node
		}
		node.discStringMap = m
		return
	}
	node.discFallback = entries
}

func emitIssue(issues *[]Issue, stopOnFirst *bool, path *pathStack, code, message string) bool {
	if stopOnFirst != nil {
		*stopOnFirst = true
		return true
	}
	*issues = append(*issues, Issue{Path: path.String(), Code: code, Message: message})
	return false
}

func (n *compiledNode) validateNode(value any, path *pathStack, issues *[]Issue, stopOnFirst *bool) {
	if n.unsupportedKeyword != "" {
		emitIssue(issues, stopOnFirst, path, "schema", "unsupported schema keyword '"+n.unsupportedKeyword+"'")
		return
	}
	switch n.kind {
	case nodeKindTrue:
		return
	case nodeKindFalse:
		emitIssue(issues, stopOnFirst, path, "schema", "boolean schema is false")
		return
	case nodeKindUnsupported:
		emitIssue(issues, stopOnFirst, path, "schema", "unsupported schema kind")
		return
	case nodeKindRef:
		if n.refPanic != "" {
			panic(n.refPanic)
		}
		n.refTarget.validateNode(value, path, issues, stopOnFirst)
		return
	case nodeKindOneOf:
		n.validateOneOf(value, path, issues, stopOnFirst)
		return
	}

	startLen := 0
	if issues != nil {
		startLen = len(*issues)
	}
	if n.wantedType != "" && !jsonTypeIs(value, n.wantedType) {
		if emitIssue(issues, stopOnFirst, path, "schema", "must be "+n.wantedType) {
			return
		}
	}
	if n.hasConst && !n.matchesConst(value) {
		if emitIssue(issues, stopOnFirst, path, "schema", "must be equal to constant") {
			return
		}
	}
	if n.hasEnum && !n.matchesEnum(value) {
		if emitIssue(issues, stopOnFirst, path, "schema", "must be one of the allowed values") {
			return
		}
	}
	if text, ok := value.(string); ok {
		if n.hasMinLength && exceedsMinLength(text, n.minLengthInt) {
			if emitIssue(issues, stopOnFirst, path, "schema", n.minLengthMsg) {
				return
			}
		}
		if n.hasMaxLength && len(text) > n.maxLengthInt && utf8.RuneCountInString(text) > n.maxLengthInt {
			if emitIssue(issues, stopOnFirst, path, "schema", n.maxLengthMsg) {
				return
			}
		}
		if n.hasPattern {
			if n.patternErr != "" {
				if stopOnFirst != nil {
					*stopOnFirst = true
					return
				}
				*issues = append((*issues)[:startLen], Issue{Path: path.String(), Code: "schema", Message: n.patternErr})
				return
			}
			if !n.patternRe.MatchString(text) {
				if emitIssue(issues, stopOnFirst, path, "schema", n.patternMsg) {
					return
				}
			}
		}
	}
	if number, ok := value.(float64); ok {
		if n.hasMinimum && number < n.minimum {
			if emitIssue(issues, stopOnFirst, path, "schema", n.minimumMsg) {
				return
			}
		}
		if n.hasMaximum && number > n.maximum {
			if emitIssue(issues, stopOnFirst, path, "schema", n.maximumMsg) {
				return
			}
		}
	}
	if object, ok := value.(map[string]any); ok {
		for i := range n.required {
			if _, present := object[n.required[i].name]; !present {
				if emitIssue(issues, stopOnFirst, path, "schema", n.required[i].msg) {
					return
				}
			}
		}
		presentCount := 0
		for i := range n.props {
			p := &n.props[i]
			if child, present := object[p.name]; present {
				presentCount++
				path.push(p.escapedToken)
				p.node.validateNode(child, path, issues, stopOnFirst)
				path.pop()
				if stopOnFirst != nil && *stopOnFirst {
					return
				}
			}
		}
		if n.disallowExtra && presentCount < len(object) {
			if stopOnFirst != nil {
				*stopOnFirst = true
				return
			}
			extra := make([]string, 0, len(object)-presentCount)
			for name := range object {
				if _, declared := n.propSet[name]; !declared {
					extra = append(extra, name)
				}
			}
			if len(extra) > 1 {
				sort.Strings(extra)
			}
			for _, name := range extra {
				path.push(escapeToken(name))
				*issues = append(*issues, Issue{Path: path.String(), Code: "schema", Message: "unexpected property"})
				path.pop()
			}
		}
	}
	if array, ok := value.([]any); ok {
		if n.hasMinItems && len(array) < n.minItemsInt {
			if emitIssue(issues, stopOnFirst, path, "schema", n.minItemsMsg) {
				return
			}
		}
		if n.hasMaxItems && len(array) > n.maxItemsInt {
			if emitIssue(issues, stopOnFirst, path, "schema", n.maxItemsMsg) {
				return
			}
		}
		if n.uniqueItems && hasDuplicateItems(array) {
			if emitIssue(issues, stopOnFirst, path, "schema", "must have unique items") {
				return
			}
		}
		if n.items != nil {
			for index, element := range array {
				path.push(indexToken(index))
				n.items.validateNode(element, path, issues, stopOnFirst)
				path.pop()
				if stopOnFirst != nil && *stopOnFirst {
					return
				}
			}
		}
	}
}

func (n *compiledNode) validateOneOf(value any, path *pathStack, issues *[]Issue, stopOnFirst *bool) {
	if n.discKey != "" {
		// Every branch discriminates on a unique const and objects are
		// closed, so at most one branch can ever match or pass; evaluating
		// the rest would be exponential and its errors are always discarded
		// by the noise-reduction rule below.
		var discriminator any
		if object, ok := value.(map[string]any); ok {
			discriminator = object[n.discKey]
		}
		if n.discStringMap != nil {
			if discStr, ok := discriminator.(string); ok {
				if branch := n.discStringMap[discStr]; branch != nil {
					branch.validateNode(value, path, issues, stopOnFirst)
					return
				}
				emitIssue(issues, stopOnFirst, path, "schema", "no allowed node schema matches "+n.discKey+" '"+discStr+"'")
				return
			}
			emitIssue(issues, stopOnFirst, path, "schema", "must match one allowed node schema")
			return
		}
		matched := -1
		ambiguous := false
		for i, entry := range n.discFallback {
			if reflect.DeepEqual(entry.value, discriminator) {
				if matched >= 0 {
					ambiguous = true
				}
				matched = i
			}
		}
		if matched < 0 {
			if text, ok := discriminator.(string); ok {
				emitIssue(issues, stopOnFirst, path, "schema", "no allowed node schema matches "+n.discKey+" '"+text+"'")
				return
			}
			emitIssue(issues, stopOnFirst, path, "schema", "must match one allowed node schema")
			return
		}
		if ambiguous {
			emitIssue(issues, stopOnFirst, path, "schema", "must match one allowed node schema")
			return
		}
		n.discFallback[matched].node.validateNode(value, path, issues, stopOnFirst)
		return
	}
	// Schema branches without a shared discriminator: evaluate with zero
	// issue allocations using short-circuiting probe mode.
	passed := 0
	for _, branch := range n.flatBranches {
		failed := false
		branch.validateNode(value, path, nil, &failed)
		if !failed {
			passed++
			if passed > 1 {
				break
			}
		}
	}
	if passed == 1 {
		return
	}
	if passed > 1 {
		emitIssue(issues, stopOnFirst, path, "schema", "must match exactly one allowed schema")
		return
	}
	emitIssue(issues, stopOnFirst, path, "schema", "must match one allowed node schema")
}

func (n *compiledNode) matchesConst(value any) bool {
	if n.constIsStr {
		s, ok := value.(string)
		return ok && s == n.constStr
	}
	if n.constIsFloat {
		f, ok := value.(float64)
		return ok && f == n.constFloat
	}
	if n.constIsBool {
		b, ok := value.(bool)
		return ok && b == n.constBool
	}
	if n.constIsNil {
		return value == nil
	}
	return reflect.DeepEqual(value, n.constVal)
}

func (n *compiledNode) matchesEnum(value any) bool {
	if n.enumStringSet != nil {
		s, ok := value.(string)
		if !ok {
			return false
		}
		_, found := n.enumStringSet[s]
		return found
	}
	return containsValue(n.enumVals, value)
}

func exceedsMinLength(text string, minLength int) bool {
	if minLength <= 0 {
		return false
	}
	if minLength == 1 {
		return len(text) == 0
	}
	if len(text) < minLength {
		return true
	}
	if minLength <= len(text)/3 {
		return false
	}
	return utf16Length(text) < minLength
}

func hasDuplicateItems(array []any) bool {
	if len(array) <= 1 {
		return false
	}
	allStrings := true
	for _, item := range array {
		if _, ok := item.(string); !ok {
			allStrings = false
			break
		}
	}
	if allStrings {
		if len(array) <= 16 {
			for i := 0; i < len(array); i++ {
				si := array[i].(string)
				for j := i + 1; j < len(array); j++ {
					if si == array[j].(string) {
						return true
					}
				}
			}
			return false
		}
		seen := make(map[string]struct{}, len(array))
		for _, item := range array {
			s := item.(string)
			if _, dup := seen[s]; dup {
				return true
			}
			seen[s] = struct{}{}
		}
		return false
	}
	seen := make(map[string]struct{}, len(array))
	for _, item := range array {
		key, _ := json.Marshal(item)
		if _, dup := seen[string(key)]; dup {
			return true
		}
		seen[string(key)] = struct{}{}
	}
	return false
}

func schemaPropertyConst(schema any, name string) (any, bool) {
	object, ok := schema.(map[string]any)
	if !ok {
		return nil, false
	}
	properties, ok := object["properties"].(map[string]any)
	if !ok {
		return nil, false
	}
	property, ok := properties[name].(map[string]any)
	if !ok {
		return nil, false
	}
	constant, has := property["const"]
	return constant, has
}

// duplicateBlockIssues reports every repeat occurrence of a block ID with its
// exact path, mirroring duplicateBlockIds + the TS walk.
func duplicateBlockIssues(document any) []Issue {
	seen := map[string]bool{}
	var issues []Issue
	var walk func(node any, path string)
	walk = func(node any, path string) {
		object, ok := node.(map[string]any)
		if !ok {
			return
		}
		if id, ok := object["id"].(string); ok {
			if seen[id] {
				issues = append(issues, Issue{Path: path, Code: "duplicate_block_id",
					Message: fmt.Sprintf("duplicate block id '%s'", id)})
			} else {
				seen[id] = true
			}
		}
		content, ok := object["content"].([]any)
		if !ok {
			return
		}
		for index, child := range content {
			walk(child, path+"/content/"+strconv.Itoa(index))
		}
	}
	walk(document, "")
	return issues
}

func schemaStringList(value any) []string {
	array, ok := value.([]any)
	if !ok {
		return nil
	}
	names := make([]string, 0, len(array))
	for _, element := range array {
		if name, ok := element.(string); ok {
			names = append(names, name)
		}
	}
	return names
}

func containsValue(values []any, target any) bool {
	for _, value := range values {
		if reflect.DeepEqual(value, target) {
			return true
		}
	}
	return false
}

func jsonTypeIs(value any, wanted string) bool {
	switch wanted {
	case "object":
		_, ok := value.(map[string]any)
		return ok
	case "array":
		_, ok := value.([]any)
		return ok
	case "string":
		_, ok := value.(string)
		return ok
	case "boolean":
		_, ok := value.(bool)
		return ok
	case "number":
		_, ok := value.(float64)
		return ok
	case "integer":
		number, ok := value.(float64)
		return ok && number == math.Trunc(number)
	case "null":
		return value == nil
	default:
		return false
	}
}

// utf16Length counts UTF-16 code units like JavaScript's String.length. V1
// only uses minLength: 1, where both engines agree.
func utf16Length(text string) int {
	count := 0
	for _, symbol := range text {
		if symbol > 0xFFFF {
			count += 2
		} else {
			count++
		}
	}
	return count
}

// formatLimit renders numbers like JavaScript's String(): plain digits for
// integral values below 1e21.
func formatLimit(value float64) string {
	if value == math.Trunc(value) && math.Abs(value) < 1e21 {
		return strconv.FormatFloat(value, 'f', 0, 64)
	}
	return strconv.FormatFloat(value, 'g', -1, 64)
}

func escapeToken(token string) string {
	return strings.ReplaceAll(strings.ReplaceAll(token, "~", "~0"), "/", "~1")
}

func unescapeToken(token string) string {
	return strings.ReplaceAll(strings.ReplaceAll(token, "~1", "/"), "~0", "~")
}

// comparePaths orders JSON Pointers: digit-only segments first, by integer
// value, then raw token bytes for ties; other segments by UTF-8 bytes; shorter
// prefix first. Compare digits as strings to avoid integer overflow.
// Must stay identical to comparePaths in scripts/kdoc-validator.mjs.
func comparePaths(a, b string) int {
	split := func(pointer string) []string {
		if pointer == "" {
			return nil
		}
		return strings.Split(pointer[1:], "/")
	}
	left, right := split(a), split(b)
	for index := 0; index < len(left) && index < len(right); index++ {
		x, y := left[index], right[index]
		xNumeric, yNumeric := isNumeric(x), isNumeric(y)
		if xNumeric != yNumeric {
			if xNumeric {
				return -1
			}
			return 1
		}
		order := 0
		if xNumeric && yNumeric {
			px := strings.TrimLeft(x, "0")
			py := strings.TrimLeft(y, "0")
			order = len(px) - len(py)
			if order == 0 {
				order = strings.Compare(px, py)
			}
		}
		if order == 0 {
			order = strings.Compare(x, y)
		}
		if order != 0 {
			return order
		}
	}
	return len(left) - len(right)
}

func isNumeric(token string) bool {
	if token == "" {
		return false
	}
	for _, symbol := range token {
		if symbol < '0' || symbol > '9' {
			return false
		}
	}
	return true
}

func sortIssues(issues []Issue) []Issue {
	if len(issues) <= 1 {
		return issues
	}
	sort.SliceStable(issues, func(i, j int) bool {
		if order := comparePaths(issues[i].Path, issues[j].Path); order != 0 {
			return order < 0
		}
		if issues[i].Code != issues[j].Code {
			return issues[i].Code < issues[j].Code
		}
		return issues[i].Message < issues[j].Message
	})
	return issues
}

// ManifestEntry pins one fixture file's expected verdict and exact issues.
type ManifestEntry struct {
	File   string  `json:"file"`
	Expect string  `json:"expect"`
	Issues []Issue `json:"issues"`
}

// Manifest is packages/kdoc-schema/fixtures/cases.json.
type Manifest struct {
	Description string          `json:"description"`
	Entries     []ManifestEntry `json:"entries"`
}

// EntryResult records one matrix outcome.
type EntryResult struct {
	File            string  `json:"file"`
	Verdict         string  `json:"verdict"`
	Issues          []Issue `json:"issues"`
	MatchesManifest bool    `json:"matchesManifest"`
}

// MatrixReport aggregates the shared fixture matrix run.
type MatrixReport struct {
	Results []EntryResult `json:"results"`
	OK      bool          `json:"ok"`
}

// collectFixtureFiles lists every *.json under root relative to root with
// slash separators, sorted. Mirrors collectFixtureFiles in the TS validator.
func collectFixtureFiles(root string) ([]string, error) {
	var found []string
	err := filepath.WalkDir(root, func(path string, entry os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if entry.IsDir() {
			return nil
		}
		if strings.HasSuffix(entry.Name(), ".json") {
			relative, err := filepath.Rel(root, path)
			if err != nil {
				return err
			}
			found = append(found, filepath.ToSlash(relative))
		}
		return nil
	})
	sort.Strings(found)
	return found, err
}

// RunMatrix executes the shared TS/Go fixture matrix: every entry must
// reproduce the verdict and exact issue list recorded in cases.json, and
// every committed fixture file must be referenced by the manifest. The
// schema path is passed explicitly so the manifest location stays free.
func RunMatrix(manifestPath, schemaPath string) (*MatrixReport, error) {
	manifestBytes, err := os.ReadFile(manifestPath)
	if err != nil {
		return nil, err
	}
	var manifest Manifest
	if err := json.Unmarshal(manifestBytes, &manifest); err != nil {
		return nil, fmt.Errorf("cases.json: %w", err)
	}
	root := filepath.Dir(manifestPath)
	schemaBytes, err := os.ReadFile(schemaPath)
	if err != nil {
		return nil, err
	}
	var schema any
	if err := json.Unmarshal(schemaBytes, &schema); err != nil {
		return nil, fmt.Errorf("schema.json: %w", err)
	}
	validator := New(schema)
	referenced := map[string]bool{}
	for _, entry := range manifest.Entries {
		referenced[entry.File] = true
	}
	present, err := collectFixtureFiles(root)
	if err != nil {
		return nil, err
	}
	for _, file := range present {
		if file != "cases.json" && !referenced[file] {
			return nil, fmt.Errorf("fixture file not registered in cases.json: %s", file)
		}
	}
	report := &MatrixReport{OK: true}
	for _, entry := range manifest.Entries {
		documentBytes, err := os.ReadFile(filepath.Join(root, filepath.FromSlash(entry.File)))
		if err != nil {
			return nil, err
		}
		var document any
		if err := json.Unmarshal(documentBytes, &document); err != nil {
			return nil, fmt.Errorf("%s: %w", entry.File, err)
		}
		verdict, issues := validator.Validate(document)
		expected := entry.Issues
		if expected == nil {
			expected = []Issue{}
		}
		matches := verdict == entry.Expect && reflect.DeepEqual(issues, expected)
		if !matches {
			report.OK = false
		}
		report.Results = append(report.Results, EntryResult{
			File:            entry.File,
			Verdict:         verdict,
			Issues:          issues,
			MatchesManifest: matches,
		})
	}
	return report, nil
}
