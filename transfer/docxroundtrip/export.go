package docxroundtrip

import (
	"bytes"
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/xml"
	"errors"
	"fmt"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/docx"
)

var (
	// ErrInvalidExportRequest reports invalid export inputs or modes.
	ErrInvalidExportRequest = errors.New("transfer/docxroundtrip: invalid export request")
	// ErrUnexpandedDocumentInclude refuses exports containing unexpanded documentInclude blocks
	// so composed content is never silently dropped.
	ErrUnexpandedDocumentInclude = errors.New("transfer/docxroundtrip: document contains unexpanded documentInclude block")
)

// DFReqTitleStyleXML defines the non-Heading paragraph style for Requirement/TestCase/Risk/Issue titles.
// It intentionally contains NO <w:outlineLvl> so items never pollute Word's navigation outline/TOC.
const DFReqTitleStyleXML = `<w:style w:type="paragraph" w:styleId="DFReqTitle"><w:name w:val="DFReqTitle"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="140" w:after="60"/></w:pPr><w:rPr><w:b/><w:color w:val="0F172A"/><w:sz w:val="23"/><w:szCs w:val="23"/></w:rPr></w:style>` +
	`<w:style w:type="character" w:styleId="DFReadonlyHint"><w:name w:val="DFReadonlyHint"/><w:basedOn w:val="DefaultParagraphFont"/><w:rPr><w:color w:val="64748B"/><w:sz w:val="18"/><w:szCs w:val="18"/></w:rPr></w:style>`

// R1 lossless round-trip block whitelist (excluding top-level section container).
var losslessBlockTypes = map[string]bool{
	"section":     true,
	"heading":     true,
	"paragraph":   true,
	"bulletList":  true,
	"orderedList": true,
	"listItem":    true,
	"blockquote":  true,
	"table":       true,
	"tableRow":    true,
	"tableHeader": true,
	"tableCell":   true,
	"codeBlock":   true,
	"divider":     true,
	"image":       true,
	"attachment":  true,
	"hardBreak":   true,
}

// ExportRequest configures a Word round-trip export.
type ExportRequest struct {
	ExportID              string
	Mode                  ExportMode
	ScopeType             ScopeType
	IsComposite           bool
	ScopeID               string
	Title                 string
	Locale                string
	BaseRevision          int
	CutTxSeq              int64
	CreatedAt             string
	CreatedBy             string
	Document              map[string]any
	SectionMeta           map[string]SectionMeta
	SourceScopes          map[string]SourceScope
	ComposeSourceMap      map[string]any
	ScopeFilter           *ExportScopeFilter
	Resolver              transfer.Resolver
	EmbedCoreFallback     *bool
	ReadonlyMarker        string
	MarkHeadingNumbers    *bool
	IncludeBlockBookmarks *bool
}

// ExportOutput holds the generated .docx bytes and matching ExportSnapshot.
type ExportOutput struct {
	DocxBytes []byte
	Snapshot  ExportSnapshot
	Filename  string
}

// Export builds an unlocked OOXML .docx document with three-layer redundant anchors
// (L0 custom.xml + core.xml fallback, L1 short bookmarks <=40 chars, L2 Heading/DFReqTitle/Normal
// separation) and returns its paired ExportSnapshot.
func Export(ctx context.Context, req ExportRequest) (*ExportOutput, error) {
	if req.Document == nil {
		return nil, fmt.Errorf("%w: nil document", ErrInvalidExportRequest)
	}
	if err := transfer.ValidateKDocBody(req.Document); err != nil {
		return nil, err
	}
	if blockID := findUnexpandedDocumentInclude(req.Document); blockID != "" {
		return nil, fmt.Errorf("%w: %s", ErrUnexpandedDocumentInclude, blockID)
	}

	mode := req.Mode
	if mode == "" {
		mode = ExportModeCollaboration
	}
	if mode != ExportModeCollaboration && mode != ExportModeReview {
		return nil, fmt.Errorf("%w: unsupported docx export mode %q", ErrInvalidExportRequest, mode)
	}
	scopeType := req.ScopeType
	if scopeType == "" {
		scopeType = ScopeTypeSpecification
	}
	if scopeType != ScopeTypeSpecification {
		return nil, fmt.Errorf("%w: unsupported scope type %q (must be %q)", ErrInvalidExportRequest, scopeType, ScopeTypeSpecification)
	}
	isComposite := req.IsComposite || len(req.SourceScopes) > 1
	if !isComposite {
		for _, src := range req.SourceScopes {
			if src.IncludeMode != "" && src.IncludeMode != IncludeModeOwn {
				isComposite = true
				break
			}
			if src.SpecID != "" && req.ScopeID != "" && src.SpecID != req.ScopeID {
				isComposite = true
				break
			}
		}
	}
	locale := strings.TrimSpace(req.Locale)
	if locale == "" {
		locale = "zh-CN"
	}
	exportID := strings.TrimSpace(req.ExportID)
	if exportID == "" {
		exportID = randomExportID()
	}
	createdAt := strings.TrimSpace(req.CreatedAt)
	if createdAt == "" {
		createdAt = time.Now().UTC().Format(time.RFC3339)
	}
	readonlyMarker := strings.TrimSpace(req.ReadonlyMarker)
	if readonlyMarker == "" {
		readonlyMarker = DefaultReadonlyMarker
	}
	embedCoreFallback := true
	if req.EmbedCoreFallback != nil {
		embedCoreFallback = *req.EmbedCoreFallback
	}
	markHeadingNumbers := true
	if req.MarkHeadingNumbers != nil {
		markHeadingNumbers = *req.MarkHeadingNumbers
	}
	includeBlockBookmarks := true
	if req.IncludeBlockBookmarks != nil {
		includeBlockBookmarks = *req.IncludeBlockBookmarks
	}
	title := strings.TrimSpace(req.Title)
	if title == "" {
		title = "Specification Export"
	}

	rev64 := int64(req.BaseRevision)
	bundle, err := transfer.BuildSingleDocumentBundle(ctx, &transfer.DocumentContent{
		DocumentID: firstNonEmpty(req.ScopeID, "rt-doc"),
		Locale:     locale,
		Title:      title,
		Revision:   &rev64,
		Body:       req.Document,
	}, req.Resolver)
	if err != nil {
		return nil, err
	}

	// Collect bookmarks (<=40 chars, unique, disjoint from blk_*), degraded blocks, and normalized section meta.
	sectionBookmarks := make(map[string]string)
	blockBookmarks := make(map[string]string)
	bookmarkMap := make(map[string]BookmarkTarget)
	usedBookmarks := make(map[string]bool)
	claimToken := func(prefix, seed string) string {
		sum := sha256.Sum256([]byte(prefix + ":" + seed))
		hexStr := hex.EncodeToString(sum[:])
		for length := 10; length <= len(hexStr); length += 2 {
			cand := prefix + hexStr[:length]
			if len(cand) > MaxBookmarkLength {
				break
			}
			if !usedBookmarks[cand] {
				usedBookmarks[cand] = true
				return cand
			}
		}
		for i := 2; ; i++ {
			suffix := "_" + strconv.Itoa(i)
			maxHash := MaxBookmarkLength - len(prefix) - len(suffix)
			if maxHash > len(hexStr) {
				maxHash = len(hexStr)
			}
			cand := prefix + hexStr[:maxHash] + suffix
			if !usedBookmarks[cand] {
				usedBookmarks[cand] = true
				return cand
			}
		}
	}

	sectionMetaMap := make(map[string]SectionMeta)
	var degradedIDs []string
	var collectDegraded func(blocks []any)
	collectDegraded = func(blocks []any) {
		for _, raw := range blocks {
			m, ok := raw.(map[string]any)
			if !ok {
				continue
			}
			typ, _ := m["type"].(string)
			id, _ := m["id"].(string)
			if !losslessBlockTypes[typ] && id != "" {
				degradedIDs = append(degradedIDs, id)
			}
			if children, ok := m["content"].([]any); ok {
				collectDegraded(children)
			}
		}
	}

	rawTop, _ := req.Document["content"].([]any)
	firstSectionID := ""
	for _, raw := range rawTop {
		m, ok := raw.(map[string]any)
		if !ok {
			continue
		}
		typ, _ := m["type"].(string)
		id, _ := m["id"].(string)
		if typ == "section" && id != "" {
			if firstSectionID == "" {
				firstSectionID = id
			}
			bm := claimToken(BookmarkPrefixSection, id)
			sectionBookmarks[id] = bm
			bookmarkMap[bm] = BookmarkTarget{
				Kind:      "section",
				TargetID:  id,
				SectionID: id,
			}
			meta := req.SectionMeta[id]
			if meta.SectionID == "" {
				meta.SectionID = id
			}
			if meta.ObjectID == "" {
				meta.ObjectID = id
			}
			if meta.RoleKind == "" {
				meta.RoleKind = inferSectionRole(m)
			}
			if meta.SourceID != "" {
				if src, ok := req.SourceScopes[meta.SourceID]; ok {
					if meta.SourceSpecID == "" && src.SpecID != "" {
						meta.SourceSpecID = src.SpecID
					}
					if meta.IncludeMode == "" {
						meta.IncludeMode = src.IncludeMode
					}
					if src.IncludeMode == IncludeModePinned {
						meta.ReadOnly = true
					}
				}
			}
			if meta.SourceSpecID == "" {
				meta.SourceSpecID = req.ScopeID
			}
			if meta.IncludeMode == IncludeModePinned {
				meta.ReadOnly = true
			}
			if meta.RoleKind == RoleHeading && meta.HierarchyDepth <= 0 {
				meta.HierarchyDepth = inferHeadingDepth(m)
			}
			sectionMetaMap[id] = meta

			if includeBlockBookmarks {
				children, _ := m["content"].([]any)
				for _, childRaw := range children {
					child, ok := childRaw.(map[string]any)
					if !ok {
						continue
					}
					cid, _ := child["id"].(string)
					if cid == "" {
						continue
					}
					cbm := claimToken(BookmarkPrefixBlock, id+"/"+cid)
					blockBookmarks[cid] = cbm
					bookmarkMap[cbm] = BookmarkTarget{
						Kind:      "block",
						TargetID:  cid,
						SectionID: id,
					}
				}
			}
			if children, ok := m["content"].([]any); ok {
				collectDegraded(children)
			}
		} else {
			collectDegraded([]any{m})
		}
	}

	// Track all visible soft markers so S3 import normalization can strip them accurately.
	markerSet := make(map[string]bool)
	var readonlyMarkers []string
	addMarker := func(s string) {
		s = strings.TrimSpace(s)
		if s == "" || markerSet[s] {
			return
		}
		markerSet[s] = true
		readonlyMarkers = append(readonlyMarkers, s)
	}
	if mode == ExportModeReview {
		addMarker(DefaultReviewBannerText)
		addMarker(readonlyMarker)
	}
	for _, meta := range sectionMetaMap {
		if meta.RoleKind.IsItemTitleRole() && (meta.ReadOnly || meta.IncludeMode == IncludeModePinned || mode == ExportModeReview) {
			addMarker(readonlyMarker)
			break
		}
	}

	// Build SectionDecorator implementing Heading / DFReqTitle / Information separation
	// without mutating outer snapshot state.
	decorator := func(sec transfer.ResolvedBlock) docx.SectionDecoration {
		meta := sectionMetaMap[sec.ID]
		var dec docx.SectionDecoration
		var prefix strings.Builder
		if mode == ExportModeReview && sec.ID == firstSectionID {
			prefix.WriteString(renderReviewBannerXML(DefaultReviewBannerText))
		}
		switch {
		case meta.RoleKind == RoleHeading:
			if !sectionStartsWithHeading(sec.Content) {
				depth := meta.HierarchyDepth
				if depth < 1 {
					depth = 1
				}
				if depth > 6 {
					depth = 6
				}
				headingText := strings.TrimSpace(meta.Title)
				if headingText != "" {
					fmt.Fprintf(&prefix, `<w:p><w:pPr><w:pStyle w:val="Heading%d"/></w:pPr><w:r><w:t xml:space="preserve">%s</w:t></w:r></w:p>`,
						depth, xmlEscapeText(headingText))
				}
			}
		case meta.RoleKind.IsItemTitleRole():
			nest := meta.ReqNestingLevel
			if nest < 0 {
				nest = 0
			}
			dec.ExtraIndentTwips = nest * 360
			dec.SuppressHeadingNumbering = true
			titleText := formatItemTitle(meta.ForeignKey, meta.Title)
			showReadOnly := meta.ReadOnly || meta.IncludeMode == IncludeModePinned || mode == ExportModeReview
			if titleText != "" || showReadOnly {
				prefix.WriteString(renderReqTitleParagraphXML(titleText, dec.ExtraIndentTwips, showReadOnly, readonlyMarker))
			}
		case meta.RoleKind == RoleInformation:
			dec.SuppressHeadingNumbering = true
		}
		dec.PrefixXML = prefix.String()
		return dec
	}

	// Compute pure-Go asset fingerprints for every embedded image/attachment/drawing.
	assetFingerprints := make(map[string]AssetFingerprint)
	for assetID, asset := range bundle.Assets {
		if asset == nil {
			continue
		}
		data := asset.Data
		if len(data) == 0 && asset.OpenStream != nil {
			if loaded, err := asset.LoadBytes(ctx); err == nil {
				data = loaded
			}
		}
		if len(data) > 0 {
			assetFingerprints[assetID] = ComputeAssetFingerprint(data, asset.MediaType)
		}
	}
	for key, drawing := range bundle.Drawings {
		if drawing == nil {
			continue
		}
		switch {
		case len(drawing.PngData) > 0:
			assetFingerprints["drawing:"+key] = ComputeAssetFingerprint(drawing.PngData, "image/png")
		case len(drawing.SvgData) > 0:
			assetFingerprints["drawing:"+key] = ComputeAssetFingerprint(drawing.SvgData, "image/svg+xml")
		}
	}

	// L0 metadata: docProps/custom.xml + optional docProps/core.xml fallback.
	customProps := []docx.CustomProperty{
		{Name: "df_rt_version", Value: strconv.Itoa(ProtocolVersion)},
		{Name: "df_rt_export_id", Value: exportID},
		{Name: "df_rt_scope_type", Value: string(scopeType)},
		{Name: "df_rt_is_composite", Value: strconv.FormatBool(isComposite)},
		{Name: "df_rt_scope_id", Value: req.ScopeID},
		{Name: "df_rt_base_rev", Value: strconv.Itoa(req.BaseRevision)},
		{Name: "df_rt_mode", Value: string(mode)},
	}
	var coreProps *docx.CoreProperties
	if embedCoreFallback {
		coreProps = &docx.CoreProperties{
			Title:       title,
			Creator:     firstNonEmpty(req.CreatedBy, "DocFabric"),
			Description: title + " " + FormatCoreFallback(exportID),
			Created:     createdAt,
			Modified:    createdAt,
		}
	}

	expRes, err := docx.ExportSingleDocument(bundle, docx.Options{
		DocProps: &docx.DocProperties{
			Core:   coreProps,
			Custom: customProps,
		},
		RoundTrip: &docx.RoundTripRenderOptions{
			ExtraStylesXML:     DFReqTitleStyleXML,
			MarkHeadingNumbers: markHeadingNumbers,
			SectionBookmarks:   sectionBookmarks,
			BlockBookmarks:     blockBookmarks,
			SectionDecorator:   decorator,
		},
	})
	if err != nil {
		return nil, err
	}

	sort.Strings(degradedIDs)
	var copiedScopes map[string]SourceScope
	if len(req.SourceScopes) > 0 {
		copiedScopes = make(map[string]SourceScope, len(req.SourceScopes))
		for k, v := range req.SourceScopes {
			copiedScopes[k] = v
		}
	}
	var copiedFilter *ExportScopeFilter
	if req.ScopeFilter != nil {
		copiedFilter = &ExportScopeFilter{}
		if len(req.ScopeFilter.ExportedObjectIDs) > 0 {
			copiedFilter.ExportedObjectIDs = append([]string(nil), req.ScopeFilter.ExportedObjectIDs...)
		}
		if len(req.ScopeFilter.ExportedAttributesByType) > 0 {
			copiedFilter.ExportedAttributesByType = make(map[string][]string, len(req.ScopeFilter.ExportedAttributesByType))
			for k, v := range req.ScopeFilter.ExportedAttributesByType {
				copiedFilter.ExportedAttributesByType[k] = append([]string(nil), v...)
			}
		}
	}
	snapshot := ExportSnapshot{
		ExportID:          exportID,
		ProtocolVersion:   ProtocolVersion,
		SourceFormat:      "docx",
		ExportMode:        mode,
		ScopeType:         scopeType,
		IsComposite:       isComposite,
		ScopeID:           req.ScopeID,
		BaseRevision:      req.BaseRevision,
		CutTxSeq:          req.CutTxSeq,
		CreatedAt:         createdAt,
		CreatedBy:         req.CreatedBy,
		SourceScopes:      copiedScopes,
		ComposeSourceMap:  req.ComposeSourceMap,
		ScopeFilter:       copiedFilter,
		BookmarkMap:       bookmarkMap,
		SectionMeta:       sectionMetaMap,
		BaseDocument:      req.Document,
		AssetFingerprints: assetFingerprints,
		ReadonlyMarkers:   readonlyMarkers,
		DegradedBlockIDs:  degradedIDs,
	}

	return &ExportOutput{
		DocxBytes: expRes.Data,
		Snapshot:  snapshot,
		Filename:  expRes.Filename,
	}, nil
}

func renderReviewBannerXML(text string) string {
	return `<w:p><w:pPr><w:spacing w:before="0" w:after="140"/><w:pBdr><w:bottom w:val="single" w:sz="6" w:space="6" w:color="CBD5E1"/></w:pBdr><w:shd w:val="clear" w:color="auto" w:fill="F1F5F9"/></w:pPr>` +
		`<w:r><w:rPr><w:rStyle w:val="DFReadonlyHint"/></w:rPr><w:t xml:space="preserve">` + xmlEscapeText(text) + `</w:t></w:r></w:p>`
}

func renderReqTitleParagraphXML(title string, indentTwips int, showReadOnly bool, readonlyMarker string) string {
	var b strings.Builder
	b.WriteString(`<w:p><w:pPr><w:pStyle w:val="` + StyleIDReqTitle + `"/>`)
	if indentTwips > 0 {
		fmt.Fprintf(&b, `<w:ind w:left="%d"/>`, indentTwips)
	}
	if showReadOnly {
		b.WriteString(`<w:shd w:val="clear" w:color="auto" w:fill="F1F5F9"/>`)
	}
	b.WriteString(`</w:pPr>`)
	if title != "" {
		fmt.Fprintf(&b, `<w:r><w:t xml:space="preserve">%s</w:t></w:r>`, xmlEscapeText(title))
	}
	if showReadOnly && readonlyMarker != "" {
		sep := ""
		if title != "" {
			sep = " "
		}
		fmt.Fprintf(&b, `<w:r><w:rPr><w:rStyle w:val="%s"/></w:rPr><w:t xml:space="preserve">%s%s</w:t></w:r>`,
			StyleIDReadonlyHint, sep, xmlEscapeText(readonlyMarker))
	}
	b.WriteString(`</w:p>`)
	return b.String()
}

func formatItemTitle(foreignKey, title string) string {
	fk := strings.TrimSpace(foreignKey)
	t := strings.TrimSpace(title)
	switch {
	case fk != "" && t != "":
		return "[" + fk + "] " + t
	case fk != "":
		return "[" + fk + "]"
	default:
		return t
	}
}

func inferSectionRole(sec map[string]any) RoleKind {
	children, _ := sec["content"].([]any)
	if len(children) > 0 {
		if first, ok := children[0].(map[string]any); ok && first["type"] == "heading" {
			return RoleHeading
		}
	}
	return RoleInformation
}

func inferHeadingDepth(sec map[string]any) int {
	children, _ := sec["content"].([]any)
	if len(children) > 0 {
		if first, ok := children[0].(map[string]any); ok && first["type"] == "heading" {
			if attrs, ok := first["attrs"].(map[string]any); ok {
				return transfer.NormalizeHeadingLevel(attrs["level"])
			}
		}
	}
	return 1
}

func sectionStartsWithHeading(blocks []transfer.ResolvedBlock) bool {
	return len(blocks) > 0 && blocks[0].Type == "heading"
}

func findUnexpandedDocumentInclude(node any) string {
	switch v := node.(type) {
	case map[string]any:
		if v["type"] == "documentInclude" {
			if id, ok := v["id"].(string); ok && id != "" {
				return id
			}
			return "documentInclude"
		}
		if children, ok := v["content"].([]any); ok {
			for _, ch := range children {
				if found := findUnexpandedDocumentInclude(ch); found != "" {
					return found
				}
			}
		}
	case []any:
		for _, item := range v {
			if found := findUnexpandedDocumentInclude(item); found != "" {
				return found
			}
		}
	}
	return ""
}

func randomExportID() string {
	var buf [8]byte
	if _, err := rand.Read(buf[:]); err == nil {
		return "exp-" + hex.EncodeToString(buf[:])
	}
	return fmt.Sprintf("exp-%d", time.Now().UTC().UnixNano())
}

func firstNonEmpty(vals ...string) string {
	for _, v := range vals {
		if s := strings.TrimSpace(v); s != "" {
			return s
		}
	}
	return ""
}

func xmlEscapeText(s string) string {
	var buf bytes.Buffer
	_ = xml.EscapeText(&buf, []byte(s))
	return buf.String()
}
