package reqif

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/xml"
	"fmt"
	"image"
	_ "image/gif"
	_ "image/jpeg"
	"image/png"
	"io"
	"path"
	"regexp"
	"sort"
	"strconv"
	"strings"

	"github.com/jacktea/kdoc/transfer"
	"github.com/srwiley/oksvg"
	"github.com/srwiley/rasterx"
	_ "golang.org/x/image/webp"
)

const (
	// WarningCodeXHTMLHeadingFlattened is emitted when h1..h6 appear in ReqIF.Text or bodyKdoc.
	WarningCodeXHTMLHeadingFlattened = "xhtml_heading_flattened"
	// WarningCodeDegradedBlockTypes is emitted when non-whitelist KDoc extension blocks are degraded.
	WarningCodeDegradedBlockTypes = "degraded_block_types"
	// WarningCodeOrderedListStartLost is emitted when orderedList.start != 1 in XHTML export.
	WarningCodeOrderedListStartLost = "ordered_list_start_degraded"
	// WarningCodeCodeClassStripped is emitted when StrictNoClass removes class="language-..." from <xhtml:code>.
	WarningCodeCodeClassStripped = "xhtml_code_class_stripped"
	// WarningCodeExternalMediaBlocked is emitted when an external URI in <xhtml:object> or <img> is refused.
	WarningCodeExternalMediaBlocked = "external_media_ref_blocked"
	// WarningCodeSubSupFlattened is emitted when <sub>/<sup> are converted to plain text (unsupported mark in KDoc V1).
	WarningCodeSubSupFlattened = "xhtml_sub_sup_flattened"
	// WarningCodeImgConverted is emitted when non-standard <xhtml:img> is converted to a KDoc image block.
	WarningCodeImgConverted = "xhtml_img_converted"
	// WarningCodeMediaMissing is emitted when an <xhtml:object> points to a file absent from the package.
	WarningCodeMediaMissing = "media_file_missing"
)

// MediaResource carries binary media bytes and metadata supplied to KDocToXHTML.
type MediaResource struct {
	AssetID   string
	Filename  string
	MediaType string
	AltText   string
	Data      []byte
}

// KDocToXHTMLOptions controls KDoc V1 -> ReqIF XHTML 1.1 conversion.
type KDocToXHTMLOptions struct {
	Assets         map[string]MediaResource
	ResolveAsset   func(assetID string) (MediaResource, bool)
	MermaidRenders map[string]MediaResource
	Drawings       map[string]MediaResource
	RasterizeSVG   bool
	StrictNoClass  bool
	// UsedMediaPaths optionally tracks already-emitted zip paths across multiple
	// objects in one ReqIF archive so distinct objects never overwrite files/*.
	UsedMediaPaths map[string]bool
}

// XHTMLConversionResult holds the generated ReqIF XHTML 1.1 fragment and associated media/warnings.
type XHTMLConversionResult struct {
	XHTML              string
	MediaFiles         map[string][]byte
	AssetFingerprints  map[string]AssetFingerprint
	DegradedBlockIDs   []string
	DegradedBlockTypes []string
	Warnings           []ConversionWarning
}

// ImportedMedia records one resolved or newly discovered media asset extracted from XHTML.
type ImportedMedia struct {
	AssetID     string
	SourcePath  string
	MediaType   string
	AltText     string
	Data        []byte
	Restored    bool
	Fingerprint AssetFingerprint
}

// XHTMLToKDocOptions controls ReqIF XHTML 1.1 -> KDoc V1 conversion.
type XHTMLToKDocOptions struct {
	BaseReqIFPath     string
	PackageFiles      map[string][]byte
	KnownFingerprints map[string]AssetFingerprint
	IDAllocator       *transfer.BlockIDAllocator
}

// KDocConversionResult holds the converted KDoc V1 document, media mapping, and warnings.
type KDocConversionResult struct {
	Body          map[string]any
	Media         []ImportedMedia
	Warnings      []ConversionWarning
	RestoredCount int
}

// KDocToXHTML converts a KDoc V1 document (or fragment) into ReqIF XHTML 1.1 wrapped in <xhtml:div>.
// Images and attachments are ALWAYS emitted as <xhtml:object data="files/..." type="..."> (never <xhtml:img>).
func KDocToXHTML(doc map[string]any, opts KDocToXHTMLOptions) (*XHTMLConversionResult, error) {
	res := &XHTMLConversionResult{
		MediaFiles:        make(map[string][]byte),
		AssetFingerprints: make(map[string]AssetFingerprint),
	}
	usedPaths := opts.UsedMediaPaths
	if usedPaths == nil {
		usedPaths = make(map[string]bool)
	}
	conv := &kdocToXHTMLConverter{
		opts:             opts,
		res:              res,
		assetToPath:      make(map[string]string),
		usedPaths:        usedPaths,
		degradedTypeSeen: make(map[string]bool),
	}

	rawBlocks, _ := doc["content"].([]any)
	var inner strings.Builder
	conv.writeBlocks(&inner, rawBlocks)
	res.XHTML = `<xhtml:div>` + inner.String() + `</xhtml:div>`

	if len(res.DegradedBlockTypes) > 0 {
		res.Warnings = append(res.Warnings, ConversionWarning{
			Code:    WarningCodeDegradedBlockTypes,
			Message: "non-XHTML KDoc extension blocks deterministically degraded: " + strings.Join(res.DegradedBlockTypes, ", "),
		})
	}
	return res, nil
}

type kdocToXHTMLConverter struct {
	opts             KDocToXHTMLOptions
	res              *XHTMLConversionResult
	assetToPath      map[string]string
	usedPaths        map[string]bool
	mediaSeq         int
	degradedTypeSeen map[string]bool
}

func (c *kdocToXHTMLConverter) markDegraded(blkType, blkID string) {
	if blkID != "" {
		c.res.DegradedBlockIDs = append(c.res.DegradedBlockIDs, blkID)
	}
	if !c.degradedTypeSeen[blkType] {
		c.degradedTypeSeen[blkType] = true
		c.res.DegradedBlockTypes = append(c.res.DegradedBlockTypes, blkType)
	}
}

func (c *kdocToXHTMLConverter) resolveAsset(assetID string) (MediaResource, bool) {
	if assetID == "" {
		return MediaResource{}, false
	}
	if c.opts.Assets != nil {
		if m, ok := c.opts.Assets[assetID]; ok {
			if m.AssetID == "" {
				m.AssetID = assetID
			}
			return m, true
		}
	}
	if c.opts.ResolveAsset != nil {
		if m, ok := c.opts.ResolveAsset(assetID); ok {
			if m.AssetID == "" {
				m.AssetID = assetID
			}
			return m, true
		}
	}
	return MediaResource{}, false
}

func (c *kdocToXHTMLConverter) storeMedia(cacheKey string, res MediaResource, fallbackStem, fallbackExt string, forceRasterizeSVG bool) (zipPath string, fp AssetFingerprint, ok bool) {
	if len(res.Data) == 0 {
		return "", AssetFingerprint{}, false
	}
	data := res.Data
	mime := strings.TrimSpace(strings.ToLower(res.MediaType))
	if mime == "" {
		if sniffed, supported := transfer.SniffImportImageMediaType(data, res.Filename); supported {
			mime = sniffed
		} else {
			mime = "application/octet-stream"
		}
	}
	ext := path.Ext(res.Filename)
	if ext == "" {
		ext = extensionForMime(mime, fallbackExt)
	}

	if (forceRasterizeSVG || c.opts.RasterizeSVG) && (mime == "image/svg+xml" || strings.EqualFold(ext, ".svg")) {
		if pngBytes, _, _, err := rasterizeSVGToPNG(data); err == nil {
			data = pngBytes
			mime = "image/png"
			ext = ".png"
		}
	}

	if existing, exists := c.assetToPath[cacheKey]; exists {
		return existing, c.res.AssetFingerprints[cacheKey], true
	}

	c.mediaSeq++
	rawName := res.Filename
	if rawName == "" {
		rawName = fmt.Sprintf("%s_%03d%s", fallbackStem, c.mediaSeq, ext)
	}
	safeName := SanitizeMediaFilename(rawName, fmt.Sprintf("%s_%03d", fallbackStem, c.mediaSeq), ext)
	if ext != "" && path.Ext(safeName) == "" {
		safeName += sanitizeASCIIExt(ext)
	}
	// If SVG was rasterized to PNG, ensure .png extension.
	if mime == "image/png" && !strings.EqualFold(path.Ext(safeName), ".png") {
		stem := strings.TrimSuffix(safeName, path.Ext(safeName))
		safeName = stem + ".png"
	}
	candidate := "files/" + safeName
	if c.usedPaths[candidate] {
		extOnly := path.Ext(safeName)
		stem := strings.TrimSuffix(safeName, extOnly)
		for i := 2; ; i++ {
			alt := fmt.Sprintf("files/%s_%d%s", stem, i, extOnly)
			if !c.usedPaths[alt] {
				candidate = alt
				break
			}
		}
	}
	c.usedPaths[candidate] = true
	c.assetToPath[cacheKey] = candidate
	c.res.MediaFiles[candidate] = data
	fp = ComputeAssetFingerprint(data, mime)
	if cacheKey != "" {
		c.res.AssetFingerprints[cacheKey] = fp
	}
	return candidate, fp, true
}

func (c *kdocToXHTMLConverter) writeBlocks(b *strings.Builder, rawBlocks []any) {
	for _, raw := range rawBlocks {
		m, ok := raw.(map[string]any)
		if !ok {
			continue
		}
		c.writeBlock(b, m)
	}
}

func (c *kdocToXHTMLConverter) writeBlock(b *strings.Builder, blk map[string]any) {
	typ, _ := blk["type"].(string)
	id, _ := blk["id"].(string)
	attrs, _ := blk["attrs"].(map[string]any)
	children, _ := blk["content"].([]any)

	switch typ {
	case "section":
		// Unwrap section container deterministically for XHTML object text.
		c.writeBlocks(b, children)

	case "heading":
		// Heading tags are forbidden inside ReqIF.Text; flatten to bold paragraph + warning.
		c.res.Warnings = append(c.res.Warnings, ConversionWarning{
			Code:    WarningCodeXHTMLHeadingFlattened,
			Message: "heading inside ReqIF.Text was flattened to a bold paragraph",
			BlockID: id,
		})
		b.WriteString(`<xhtml:p><xhtml:strong>`)
		c.writeInlines(b, children)
		b.WriteString(`</xhtml:strong></xhtml:p>`)

	case "paragraph":
		b.WriteString(`<xhtml:p>`)
		c.writeInlines(b, children)
		b.WriteString(`</xhtml:p>`)

	case "bulletList":
		b.WriteString(`<xhtml:ul>`)
		for _, itemRaw := range children {
			item, ok := itemRaw.(map[string]any)
			if !ok {
				continue
			}
			b.WriteString(`<xhtml:li>`)
			ic, _ := item["content"].([]any)
			c.writeBlocks(b, ic)
			b.WriteString(`</xhtml:li>`)
		}
		b.WriteString(`</xhtml:ul>`)

	case "orderedList":
		start := intFromAny(attrs["start"])
		if start > 1 {
			c.res.Warnings = append(c.res.Warnings, ConversionWarning{
				Code:    WarningCodeOrderedListStartLost,
				Message: fmt.Sprintf("orderedList start=%d cannot be represented natively in strict XHTML 1.1", start),
				BlockID: id,
			})
		}
		b.WriteString(`<xhtml:ol>`)
		for _, itemRaw := range children {
			item, ok := itemRaw.(map[string]any)
			if !ok {
				continue
			}
			b.WriteString(`<xhtml:li>`)
			ic, _ := item["content"].([]any)
			c.writeBlocks(b, ic)
			b.WriteString(`</xhtml:li>`)
		}
		b.WriteString(`</xhtml:ol>`)

	case "blockquote":
		b.WriteString(`<xhtml:blockquote>`)
		c.writeBlocks(b, children)
		b.WriteString(`</xhtml:blockquote>`)

	case "table":
		b.WriteString(`<xhtml:table><xhtml:tbody>`)
		for _, rowRaw := range children {
			row, ok := rowRaw.(map[string]any)
			if !ok || row["type"] != "tableRow" {
				continue
			}
			b.WriteString(`<xhtml:tr>`)
			cells, _ := row["content"].([]any)
			for _, cellRaw := range cells {
				cell, ok := cellRaw.(map[string]any)
				if !ok {
					continue
				}
				tag := "xhtml:td"
				if cell["type"] == "tableHeader" {
					tag = "xhtml:th"
				}
				cAttrs, _ := cell["attrs"].(map[string]any)
				fmt.Fprintf(b, `<%s`, tag)
				if cs := intFromAny(cAttrs["colspan"]); cs > 1 {
					fmt.Fprintf(b, ` colspan="%d"`, cs)
				}
				if rs := intFromAny(cAttrs["rowspan"]); rs > 1 {
					fmt.Fprintf(b, ` rowspan="%d"`, rs)
				}
				b.WriteString(`>`)
				cc, _ := cell["content"].([]any)
				c.writeBlocks(b, cc)
				fmt.Fprintf(b, `</%s>`, tag)
			}
			b.WriteString(`</xhtml:tr>`)
		}
		b.WriteString(`</xhtml:tbody></xhtml:table>`)

	case "codeBlock":
		lang, _ := attrs["language"].(string)
		lang = strings.TrimSpace(lang)
		if c.opts.StrictNoClass && lang != "" {
			c.res.Warnings = append(c.res.Warnings, ConversionWarning{
				Code:    WarningCodeCodeClassStripped,
				Message: "codeBlock language class attribute stripped in strict XHTML mode",
				BlockID: id,
			})
			b.WriteString(`<xhtml:pre><xhtml:code>`)
		} else if lang != "" && transfer.IsValidKDocCodeLanguage(lang) {
			fmt.Fprintf(b, `<xhtml:pre><xhtml:code class="language-%s">`, xmlEscapeAttr(lang))
		} else {
			b.WriteString(`<xhtml:pre><xhtml:code>`)
		}
		for _, inlRaw := range children {
			if inl, ok := inlRaw.(map[string]any); ok {
				if txt, _ := inl["text"].(string); txt != "" {
					b.WriteString(xmlEscapeText(txt))
				}
			}
		}
		b.WriteString(`</xhtml:code></xhtml:pre>`)

	case "divider":
		b.WriteString(`<xhtml:hr/>`)

	case "image":
		assetID, _ := attrs["assetId"].(string)
		alt, _ := attrs["altText"].(string)
		reqW := intFromAny(attrs["width"])
		reqH := intFromAny(attrs["height"])
		res, ok := c.resolveAsset(assetID)
		if !ok || len(res.Data) == 0 {
			label := strings.TrimSpace(alt)
			if label == "" {
				label = assetID
			}
			fmt.Fprintf(b, `<xhtml:p>[Image unavailable: %s]</xhtml:p>`, xmlEscapeText(label))
			return
		}
		if alt == "" {
			alt = res.AltText
		}
		zipPath, fp, stored := c.storeMedia(assetID, res, "img", ".png", false)
		if !stored {
			fmt.Fprintf(b, `<xhtml:p>[Image unavailable: %s]</xhtml:p>`, xmlEscapeText(assetID))
			return
		}
		w := reqW
		h := reqH
		if w <= 0 {
			w = fp.Width
		}
		if h <= 0 {
			h = fp.Height
		}
		writeXHTMLObject(b, zipPath, fp.MimeType, w, h, alt)

	case "attachment":
		assetID, _ := attrs["assetId"].(string)
		res, ok := c.resolveAsset(assetID)
		if !ok || len(res.Data) == 0 {
			fmt.Fprintf(b, `<xhtml:p>[Attachment unavailable: %s]</xhtml:p>`, xmlEscapeText(assetID))
			return
		}
		zipPath, fp, stored := c.storeMedia(assetID, res, "att", ".bin", false)
		if !stored {
			fmt.Fprintf(b, `<xhtml:p>[Attachment unavailable: %s]</xhtml:p>`, xmlEscapeText(assetID))
			return
		}
		label := res.Filename
		if label == "" {
			label = path.Base(zipPath)
		}
		writeXHTMLObject(b, zipPath, fp.MimeType, 0, 0, label)

	// --- Non-XHTML extension blocks: deterministic degradation + explicit warning ---

	case "callout":
		c.markDegraded("callout", id)
		kind, _ := attrs["kind"].(string)
		if kind == "" {
			kind = "info"
		}
		b.WriteString(`<xhtml:blockquote>`)
		fmt.Fprintf(b, `<xhtml:p><xhtml:strong>[%s]</xhtml:strong></xhtml:p>`, xmlEscapeText(strings.ToUpper(kind)))
		c.writeBlocks(b, children)
		b.WriteString(`</xhtml:blockquote>`)

	case "taskList":
		c.markDegraded("taskList", id)
		b.WriteString(`<xhtml:ul>`)
		for _, itemRaw := range children {
			item, ok := itemRaw.(map[string]any)
			if !ok {
				continue
			}
			iAttrs, _ := item["attrs"].(map[string]any)
			checked, _ := iAttrs["checked"].(bool)
			prefix := "[ ] "
			if checked {
				prefix = "[x] "
			}
			b.WriteString(`<xhtml:li><xhtml:p>`)
			b.WriteString(prefix)
			ic, _ := item["content"].([]any)
			wroteInline := false
			for idx, childRaw := range ic {
				child, ok := childRaw.(map[string]any)
				if !ok {
					continue
				}
				if idx == 0 && child["type"] == "paragraph" {
					cc, _ := child["content"].([]any)
					c.writeInlines(b, cc)
					b.WriteString(`</xhtml:p>`)
					wroteInline = true
				} else {
					if !wroteInline {
						b.WriteString(`</xhtml:p>`)
						wroteInline = true
					}
					c.writeBlock(b, child)
				}
			}
			if !wroteInline {
				b.WriteString(`</xhtml:p>`)
			}
			b.WriteString(`</xhtml:li>`)
		}
		b.WriteString(`</xhtml:ul>`)

	case "steps":
		c.markDegraded("steps", id)
		b.WriteString(`<xhtml:ol>`)
		for _, stepRaw := range children {
			step, ok := stepRaw.(map[string]any)
			if !ok {
				continue
			}
			b.WriteString(`<xhtml:li>`)
			sc, _ := step["content"].([]any)
			c.writeBlocks(b, sc)
			b.WriteString(`</xhtml:li>`)
		}
		b.WriteString(`</xhtml:ol>`)

	case "tabs":
		c.markDegraded("tabs", id)
		for _, tabRaw := range children {
			tab, ok := tabRaw.(map[string]any)
			if !ok {
				continue
			}
			tAttrs, _ := tab["attrs"].(map[string]any)
			label, _ := tAttrs["label"].(string)
			if label == "" {
				label = "Tab"
			}
			fmt.Fprintf(b, `<xhtml:p><xhtml:strong>[Tab: %s]</xhtml:strong></xhtml:p>`, xmlEscapeText(label))
			tc, _ := tab["content"].([]any)
			c.writeBlocks(b, tc)
		}

	case "details":
		c.markDegraded("details", id)
		summary, _ := attrs["summary"].(string)
		if summary == "" {
			summary = "Details"
		}
		b.WriteString(`<xhtml:blockquote>`)
		fmt.Fprintf(b, `<xhtml:p><xhtml:strong>%s</xhtml:strong></xhtml:p>`, xmlEscapeText(summary))
		c.writeBlocks(b, children)
		b.WriteString(`</xhtml:blockquote>`)

	case "mathBlock":
		c.markDegraded("mathBlock", id)
		latex, _ := attrs["latex"].(string)
		fmt.Fprintf(b, `<xhtml:pre><xhtml:code>%s</xhtml:code></xhtml:pre>`, xmlEscapeText(latex))

	case "mermaidBlock":
		c.markDegraded("mermaidBlock", id)
		code, _ := attrs["code"].(string)
		sha := transfer.MermaidCodeSha256(code)
		if mr, ok := c.opts.MermaidRenders[sha]; ok && len(mr.Data) > 0 {
			zipPath, fp, stored := c.storeMedia("mermaid:"+sha, mr, "mermaid", ".png", true)
			if stored {
				writeXHTMLObject(b, zipPath, fp.MimeType, fp.Width, fp.Height, "Mermaid diagram")
				return
			}
		}
		fmt.Fprintf(b, `<xhtml:pre><xhtml:code>%s</xhtml:code></xhtml:pre>`, xmlEscapeText(code))

	case "drawingBlock":
		c.markDegraded("drawingBlock", id)
		drawingID, _ := attrs["drawingId"].(string)
		ver := int64FromAny(attrs["version"])
		title, _ := attrs["title"].(string)
		key := transfer.DrawingKey(drawingID, ver)
		if dr, ok := c.opts.Drawings[key]; ok && len(dr.Data) > 0 {
			zipPath, fp, stored := c.storeMedia("drawing:"+key, dr, "drawing", ".png", true)
			if stored {
				if title == "" {
					title = dr.AltText
				}
				if title == "" {
					title = "Drawing"
				}
				writeXHTMLObject(b, zipPath, fp.MimeType, fp.Width, fp.Height, title)
				return
			}
		}
		label := title
		if label == "" {
			label = drawingID
		}
		fmt.Fprintf(b, `<xhtml:p>[Drawing: %s]</xhtml:p>`, xmlEscapeText(label))

	case "columns":
		c.markDegraded("columns", id)
		for _, colRaw := range children {
			col, ok := colRaw.(map[string]any)
			if !ok {
				continue
			}
			cc, _ := col["content"].([]any)
			c.writeBlocks(b, cc)
		}

	case "documentRef":
		c.markDegraded("documentRef", id)
		docID, _ := attrs["documentId"].(string)
		blkID, _ := attrs["blockId"].(string)
		label := docID
		if blkID != "" {
			label += "#" + blkID
		}
		fmt.Fprintf(b, `<xhtml:p>[Document reference: %s]</xhtml:p>`, xmlEscapeText(label))

	case "documentInclude":
		c.markDegraded("documentInclude", id)
		docID, _ := attrs["documentId"].(string)
		fmt.Fprintf(b, `<xhtml:p>[Document include: %s]</xhtml:p>`, xmlEscapeText(docID))

	case "snippetRef":
		c.markDegraded("snippetRef", id)
		snipID, _ := attrs["snippetId"].(string)
		rev := int64FromAny(attrs["revision"])
		fmt.Fprintf(b, `<xhtml:p>[Snippet reference: %s@%d]</xhtml:p>`, xmlEscapeText(snipID), rev)

	case "apiRef":
		c.markDegraded("apiRef", id)
		apiID, _ := attrs["apiDefinitionId"].(string)
		opID, _ := attrs["operationId"].(string)
		label := apiID
		if opID != "" {
			label += "#" + opID
		}
		fmt.Fprintf(b, `<xhtml:p>[API reference: %s]</xhtml:p>`, xmlEscapeText(label))

	case "embed":
		c.markDegraded("embed", id)
		provider, _ := attrs["provider"].(string)
		resID, _ := attrs["resourceId"].(string)
		fmt.Fprintf(b, `<xhtml:p>[Embed %s: %s]</xhtml:p>`, xmlEscapeText(provider), xmlEscapeText(resID))

	default:
		if len(children) > 0 {
			c.markDegraded(typ, id)
			c.writeBlocks(b, children)
		}
	}
}

func writeXHTMLObject(b *strings.Builder, dataPath, mimeType string, width, height int, alt string) {
	fmt.Fprintf(b, `<xhtml:object data="%s" type="%s"`, xmlEscapeAttr(dataPath), xmlEscapeAttr(mimeType))
	if width > 0 {
		fmt.Fprintf(b, ` width="%d"`, width)
	}
	if height > 0 {
		fmt.Fprintf(b, ` height="%d"`, height)
	}
	b.WriteString(`>`)
	if strings.TrimSpace(alt) != "" {
		fmt.Fprintf(b, `<xhtml:span>%s</xhtml:span>`, xmlEscapeText(strings.TrimSpace(alt)))
	}
	b.WriteString(`</xhtml:object>`)
}

func (c *kdocToXHTMLConverter) writeInlines(b *strings.Builder, inlines []any) {
	for _, raw := range inlines {
		inl, ok := raw.(map[string]any)
		if !ok {
			continue
		}
		typ, _ := inl["type"].(string)
		switch typ {
		case "hardBreak":
			b.WriteString(`<xhtml:br/>`)
		case "inlineMath":
			attrs, _ := inl["attrs"].(map[string]any)
			latex, _ := attrs["latex"].(string)
			fmt.Fprintf(b, `<xhtml:code>%s</xhtml:code>`, xmlEscapeText(latex))
		case "mention":
			attrs, _ := inl["attrs"].(map[string]any)
			userID, _ := attrs["userId"].(string)
			fmt.Fprintf(b, `<xhtml:span>@%s</xhtml:span>`, xmlEscapeText(userID))
		case "text":
			txt, _ := inl["text"].(string)
			if txt == "" {
				continue
			}
			rawMarks, _ := inl["marks"].([]any)
			writeMarkedText(b, txt, rawMarks)
		}
	}
}

func writeMarkedText(b *strings.Builder, txt string, rawMarks []any) {
	var linkHref string
	var styleParts []string
	var hasBold, hasItalic, hasUnderline, hasStrike, hasCode bool

	for _, rm := range rawMarks {
		m, ok := rm.(map[string]any)
		if !ok {
			continue
		}
		mt, _ := m["type"].(string)
		ma, _ := m["attrs"].(map[string]any)
		switch mt {
		case "bold", "strong":
			hasBold = true
		case "italic", "em":
			hasItalic = true
		case "underline":
			hasUnderline = true
		case "strike":
			hasStrike = true
		case "code":
			hasCode = true
		case "link":
			href, _ := ma["href"].(string)
			if transfer.IsSafeKDocLinkHref(href) {
				linkHref = href
			}
		case "textStyle":
			if color, _ := ma["color"].(string); transfer.IsValidKDocHex6(color) {
				styleParts = append(styleParts, "color: "+strings.ToLower(color))
			}
			if fs := intFromAny(ma["fontSize"]); fs >= 10 && fs <= 72 {
				styleParts = append(styleParts, fmt.Sprintf("font-size: %dpx", fs))
			}
		case "highlight":
			if color, _ := ma["color"].(string); transfer.IsValidKDocHex6(color) {
				styleParts = append(styleParts, "background-color: "+strings.ToLower(color))
			}
		}
	}

	var closeTags []string
	if linkHref != "" {
		fmt.Fprintf(b, `<xhtml:a href="%s">`, xmlEscapeAttr(linkHref))
		closeTags = append(closeTags, `</xhtml:a>`)
	}
	if len(styleParts) > 0 {
		fmt.Fprintf(b, `<xhtml:span style="%s">`, xmlEscapeAttr(strings.Join(styleParts, "; ")))
		closeTags = append(closeTags, `</xhtml:span>`)
	}
	if hasCode {
		b.WriteString(`<xhtml:code>`)
		closeTags = append(closeTags, `</xhtml:code>`)
	}
	if hasStrike {
		b.WriteString(`<xhtml:del>`)
		closeTags = append(closeTags, `</xhtml:del>`)
	}
	if hasUnderline {
		b.WriteString(`<xhtml:ins>`)
		closeTags = append(closeTags, `</xhtml:ins>`)
	}
	if hasItalic {
		b.WriteString(`<xhtml:em>`)
		closeTags = append(closeTags, `</xhtml:em>`)
	}
	if hasBold {
		b.WriteString(`<xhtml:strong>`)
		closeTags = append(closeTags, `</xhtml:strong>`)
	}
	b.WriteString(xmlEscapeText(txt))
	for i := len(closeTags) - 1; i >= 0; i-- {
		b.WriteString(closeTags[i])
	}
}

// --- XHTML 1.1 -> KDoc V1 ---

var (
	xmlDeclRe       = regexp.MustCompile(`(?s)^\s*<\?xml[^>]*\?>\s*`)
	unsafeDirTextRe = regexp.MustCompile(`(?i)<!\s*(?:doctype|entity)\b`)
	hex3Re          = regexp.MustCompile(`^#([0-9a-fA-F])([0-9a-fA-F])([0-9a-fA-F])$`)
	fontSizePxRe    = regexp.MustCompile(`(?i)^([0-9]+(?:\.[0-9]+)?)\s*px$`)
)

// XHTMLToKDoc parses a ReqIF XHTML 1.1 fragment into a schema-validated KDoc V1 document.
// Any <xhtml:h1>..<xhtml:h6> tags are flattened into bold paragraphs with warning
// xhtml_heading_flattened (never turned into heading nodes).
func XHTMLToKDoc(xhtml string, opts XHTMLToKDocOptions) (*KDocConversionResult, error) {
	raw := strings.TrimPrefix(xhtml, "\xef\xbb\xbf")
	if unsafeDirTextRe.MatchString(raw) {
		return nil, fmt.Errorf("%w: DOCTYPE or ENTITY declaration forbidden in XHTML fragment", ErrUnsafeXML)
	}
	raw = xmlDeclRe.ReplaceAllString(raw, "")

	alloc := opts.IDAllocator
	if alloc == nil {
		alloc = transfer.NewBlockIDAllocator()
	}
	res := &KDocConversionResult{}
	conv := &xhtmlToKDocConverter{
		opts:      opts,
		res:       res,
		ids:       alloc,
		seenMedia: make(map[string]int),
	}

	wrapped := `<__reqif_root xmlns:xhtml="` + XHTMLNamespace + `">` + raw + `</__reqif_root>`
	root, err := parseXHTMLFragment(wrapped)
	if err != nil {
		return nil, err
	}

	blocks, err := conv.convertContainer(root.children)
	if err != nil {
		return nil, err
	}

	body := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": blocks,
	}
	transfer.NormalizeKDocNesting(body, alloc)
	transfer.NormalizeKDocArrays(body)
	if err := transfer.ValidateKDocBody(body); err != nil {
		return nil, err
	}
	res.Body = body
	return res, nil
}

type xhtmlNode struct {
	isText   bool
	text     string
	local    string
	attrs    map[string]string
	children []*xhtmlNode
}

func (n *xhtmlNode) attr(name string) string {
	if n == nil || n.attrs == nil {
		return ""
	}
	return n.attrs[strings.ToLower(name)]
}

func (n *xhtmlNode) plainText() string {
	if n == nil {
		return ""
	}
	if n.isText {
		return n.text
	}
	var b strings.Builder
	for _, ch := range n.children {
		b.WriteString(ch.plainText())
	}
	return b.String()
}

func parseXHTMLFragment(xmlStr string) (*xhtmlNode, error) {
	dec := xml.NewDecoder(strings.NewReader(xmlStr))
	dec.Entity = map[string]string{}
	dec.Strict = true

	var stack []*xhtmlNode
	var root *xhtmlNode
	depth := 0
	tokens := 0

	for {
		tok, err := dec.Token()
		if err == io.EOF {
			break
		}
		if err != nil {
			return nil, fmt.Errorf("%w: invalid XHTML fragment: %v", ErrInvalidReqIF, err)
		}
		tokens++
		if tokens > DefaultMaxXMLTokens {
			return nil, fmt.Errorf("%w: XHTML token count exceeds limit", ErrUnsafeXML)
		}
		switch t := tok.(type) {
		case xml.Directive:
			if isUnsafeDirective(t) {
				return nil, fmt.Errorf("%w: DOCTYPE or ENTITY declaration forbidden in XHTML", ErrUnsafeXML)
			}
		case xml.StartElement:
			depth++
			if depth > DefaultMaxXMLDepth {
				return nil, fmt.Errorf("%w: XHTML nesting depth exceeds limit", ErrUnsafeXML)
			}
			attrs := make(map[string]string, len(t.Attr))
			for _, a := range t.Attr {
				attrs[strings.ToLower(a.Name.Local)] = a.Value
			}
			node := &xhtmlNode{
				local: strings.ToLower(t.Name.Local),
				attrs: attrs,
			}
			if len(stack) == 0 {
				root = node
			} else {
				parent := stack[len(stack)-1]
				parent.children = append(parent.children, node)
			}
			stack = append(stack, node)
		case xml.EndElement:
			depth--
			if len(stack) > 0 {
				stack = stack[:len(stack)-1]
			}
		case xml.CharData:
			if len(stack) > 0 {
				stack[len(stack)-1].children = append(stack[len(stack)-1].children, &xhtmlNode{
					isText: true,
					text:   string(t),
				})
			}
		}
	}
	if root == nil {
		return nil, fmt.Errorf("%w: empty XHTML fragment", ErrInvalidReqIF)
	}
	return root, nil
}

type xhtmlToKDocConverter struct {
	opts      XHTMLToKDocOptions
	res       *KDocConversionResult
	ids       *transfer.BlockIDAllocator
	seenMedia map[string]int
}

func (c *xhtmlToKDocConverter) convertContainer(nodes []*xhtmlNode) ([]any, error) {
	var blocks []any
	var pendingInlines []any

	flushPending := func() {
		if len(pendingInlines) == 0 {
			return
		}
		// Skip whitespace-only orphan text runs between block elements.
		if isWhitespaceOnlyInlines(pendingInlines) {
			pendingInlines = nil
			return
		}
		blocks = append(blocks, map[string]any{
			"type":    "paragraph",
			"id":      c.ids.NextBlockID(),
			"content": coalesceKDocInlines(pendingInlines),
		})
		pendingInlines = nil
	}

	for _, n := range nodes {
		if n.isText {
			if n.text != "" {
				pendingInlines = append(pendingInlines, map[string]any{
					"type": "text",
					"text": n.text,
				})
			}
			continue
		}

		switch n.local {
		case "div":
			flushPending()
			sub, err := c.convertContainer(n.children)
			if err != nil {
				return nil, err
			}
			blocks = append(blocks, sub...)

		case "p":
			flushPending()
			subBlocks, err := c.convertParagraphNode(n)
			if err != nil {
				return nil, err
			}
			blocks = append(blocks, subBlocks...)

		case "h1", "h2", "h3", "h4", "h5", "h6":
			flushPending()
			c.res.Warnings = append(c.res.Warnings, ConversionWarning{
				Code:    WarningCodeXHTMLHeadingFlattened,
				Message: fmt.Sprintf("<%s> inside ReqIF.Text flattened to bold paragraph", n.local),
			})
			inlines, mediaBlocks, err := c.collectInlinesAndObjects(n.children, inlineStyleState{bold: true})
			if err != nil {
				return nil, err
			}
			blocks = append(blocks, map[string]any{
				"type":    "paragraph",
				"id":      c.ids.NextBlockID(),
				"content": coalesceKDocInlines(inlines),
			})
			blocks = append(blocks, mediaBlocks...)

		case "ul":
			flushPending()
			items, err := c.convertListItems(n.children)
			if err != nil {
				return nil, err
			}
			if len(items) > 0 {
				blocks = append(blocks, map[string]any{
					"type":    "bulletList",
					"id":      c.ids.NextBlockID(),
					"content": items,
				})
			}

		case "ol":
			flushPending()
			items, err := c.convertListItems(n.children)
			if err != nil {
				return nil, err
			}
			if len(items) > 0 {
				blocks = append(blocks, map[string]any{
					"type":    "orderedList",
					"id":      c.ids.NextBlockID(),
					"attrs":   map[string]any{"start": float64(1)},
					"content": items,
				})
			}

		case "blockquote":
			flushPending()
			inner, err := c.convertContainer(n.children)
			if err != nil {
				return nil, err
			}
			if len(inner) == 0 {
				inner = []any{c.emptyParagraph()}
			}
			blocks = append(blocks, map[string]any{
				"type":    "blockquote",
				"id":      c.ids.NextBlockID(),
				"content": inner,
			})

		case "table":
			flushPending()
			tbl, err := c.convertTable(n)
			if err != nil {
				return nil, err
			}
			if tbl != nil {
				blocks = append(blocks, tbl)
			}

		case "pre":
			flushPending()
			blocks = append(blocks, c.convertPreBlock(n))

		case "hr":
			flushPending()
			blocks = append(blocks, map[string]any{
				"type": "divider",
				"id":   c.ids.NextBlockID(),
			})

		case "object":
			flushPending()
			blk, err := c.convertObjectNode(n)
			if err != nil {
				return nil, err
			}
			if blk != nil {
				blocks = append(blocks, blk)
			}

		case "img":
			flushPending()
			blk, err := c.convertImgNode(n)
			if err != nil {
				return nil, err
			}
			if blk != nil {
				blocks = append(blocks, blk)
			}

		default:
			inlines, mediaBlocks, err := c.collectInlinesAndObjects([]*xhtmlNode{n}, inlineStyleState{})
			if err != nil {
				return nil, err
			}
			pendingInlines = append(pendingInlines, inlines...)
			if len(mediaBlocks) > 0 {
				flushPending()
				blocks = append(blocks, mediaBlocks...)
			}
		}
	}
	flushPending()
	return blocks, nil
}

func (c *xhtmlToKDocConverter) convertParagraphNode(p *xhtmlNode) ([]any, error) {
	var out []any
	var cur []any

	flush := func() {
		if len(cur) == 0 {
			return
		}
		out = append(out, map[string]any{
			"type":    "paragraph",
			"id":      c.ids.NextBlockID(),
			"content": coalesceKDocInlines(cur),
		})
		cur = nil
	}

	var walk func(nodes []*xhtmlNode, st inlineStyleState) error
	walk = func(nodes []*xhtmlNode, st inlineStyleState) error {
		for _, ch := range nodes {
			if ch.isText {
				if ch.text != "" {
					cur = append(cur, makeStyledText(ch.text, st))
				}
				continue
			}
			switch ch.local {
			case "object":
				flush()
				blk, err := c.convertObjectNode(ch)
				if err != nil {
					return err
				}
				if blk != nil {
					out = append(out, blk)
				}
			case "img":
				flush()
				blk, err := c.convertImgNode(ch)
				if err != nil {
					return err
				}
				if blk != nil {
					out = append(out, blk)
				}
			case "br":
				cur = append(cur, map[string]any{"type": "hardBreak"})
			default:
				nextSt, warnSubSup := applyInlineElementStyle(st, ch)
				if warnSubSup {
					c.res.Warnings = append(c.res.Warnings, ConversionWarning{
						Code:    WarningCodeSubSupFlattened,
						Message: fmt.Sprintf("<%s> flattened to plain text (no sub/sup mark in KDoc V1)", ch.local),
					})
				}
				if err := walk(ch.children, nextSt); err != nil {
					return err
				}
			}
		}
		return nil
	}

	if err := walk(p.children, inlineStyleState{}); err != nil {
		return nil, err
	}
	if len(out) == 0 && len(cur) == 0 {
		return []any{c.emptyParagraph()}, nil
	}
	flush()
	return out, nil
}

func (c *xhtmlToKDocConverter) convertListItems(nodes []*xhtmlNode) ([]any, error) {
	var items []any
	for _, n := range nodes {
		if n.isText || n.local != "li" {
			continue
		}
		inner, err := c.convertContainer(n.children)
		if err != nil {
			return nil, err
		}
		if len(inner) == 0 {
			inner = []any{c.emptyParagraph()}
		}
		items = append(items, map[string]any{
			"type":    "listItem",
			"id":      c.ids.NextBlockID(),
			"content": inner,
		})
	}
	return items, nil
}

func (c *xhtmlToKDocConverter) convertTable(tbl *xhtmlNode) (map[string]any, error) {
	var rowNodes []*xhtmlNode
	var collectRows func(n *xhtmlNode)
	collectRows = func(n *xhtmlNode) {
		for _, ch := range n.children {
			if ch.isText {
				continue
			}
			switch ch.local {
			case "tr":
				rowNodes = append(rowNodes, ch)
			case "thead", "tbody", "tfoot":
				collectRows(ch)
			}
		}
	}
	collectRows(tbl)

	var outRows []any
	for _, tr := range rowNodes {
		var cells []any
		for _, ch := range tr.children {
			if ch.isText || (ch.local != "td" && ch.local != "th") {
				continue
			}
			inner, err := c.convertContainer(ch.children)
			if err != nil {
				return nil, err
			}
			if len(inner) == 0 {
				inner = []any{c.emptyParagraph()}
			}
			cellType := "tableCell"
			if ch.local == "th" {
				cellType = "tableHeader"
			}
			cellAttrs := map[string]any{}
			if v, err := strconv.Atoi(strings.TrimSpace(ch.attr("colspan"))); err == nil && v > 1 && v <= 1000 {
				cellAttrs["colspan"] = float64(v)
			}
			if v, err := strconv.Atoi(strings.TrimSpace(ch.attr("rowspan"))); err == nil && v > 1 && v <= 1000 {
				cellAttrs["rowspan"] = float64(v)
			}
			cell := map[string]any{
				"type":    cellType,
				"id":      c.ids.NextBlockID(),
				"content": inner,
			}
			if len(cellAttrs) > 0 {
				cell["attrs"] = cellAttrs
			}
			cells = append(cells, cell)
		}
		if len(cells) > 0 {
			outRows = append(outRows, map[string]any{
				"type":    "tableRow",
				"id":      c.ids.NextBlockID(),
				"content": cells,
			})
		}
	}
	if len(outRows) == 0 {
		return nil, nil
	}
	return map[string]any{
		"type":    "table",
		"id":      c.ids.NextBlockID(),
		"content": outRows,
	}, nil
}

func (c *xhtmlToKDocConverter) convertPreBlock(pre *xhtmlNode) map[string]any {
	lang := ""
	for _, ch := range pre.children {
		if !ch.isText && ch.local == "code" {
			cls := strings.TrimSpace(ch.attr("class"))
			for _, part := range strings.Fields(cls) {
				if strings.HasPrefix(part, "language-") {
					cand := strings.TrimPrefix(part, "language-")
					if transfer.IsValidKDocCodeLanguage(cand) {
						lang = cand
						break
					}
				}
			}
		}
	}
	txt := pre.plainText()
	attrs := map[string]any{}
	if lang != "" {
		attrs["language"] = lang
	}
	content := []any{}
	if txt != "" {
		content = append(content, map[string]any{
			"type": "text",
			"text": txt,
		})
	}
	return map[string]any{
		"type":    "codeBlock",
		"id":      c.ids.NextBlockID(),
		"attrs":   attrs,
		"content": content,
	}
}

func (c *xhtmlToKDocConverter) convertObjectNode(obj *xhtmlNode) (map[string]any, error) {
	dataRef := strings.TrimSpace(obj.attr("data"))
	mimeAttr := strings.TrimSpace(strings.ToLower(obj.attr("type")))
	alt := strings.TrimSpace(obj.plainText())
	width, _ := strconv.Atoi(strings.TrimSpace(obj.attr("width")))
	height, _ := strconv.Atoi(strings.TrimSpace(obj.attr("height")))
	return c.resolveMediaBlock(dataRef, mimeAttr, alt, width, height)
}

func (c *xhtmlToKDocConverter) convertImgNode(img *xhtmlNode) (map[string]any, error) {
	c.res.Warnings = append(c.res.Warnings, ConversionWarning{
		Code:    WarningCodeImgConverted,
		Message: "non-standard <xhtml:img> converted to KDoc image block",
	})
	src := strings.TrimSpace(img.attr("src"))
	alt := strings.TrimSpace(img.attr("alt"))
	width, _ := strconv.Atoi(strings.TrimSpace(img.attr("width")))
	height, _ := strconv.Atoi(strings.TrimSpace(img.attr("height")))
	return c.resolveMediaBlock(src, "image/", alt, width, height)
}

func (c *xhtmlToKDocConverter) resolveMediaBlock(rawRef, mimeHint, alt string, width, height int) (map[string]any, error) {
	if isExternalMediaURI(rawRef) {
		c.res.Warnings = append(c.res.Warnings, ConversionWarning{
			Code:    WarningCodeExternalMediaBlocked,
			Message: fmt.Sprintf("external media reference %q blocked (no remote fetch allowed)", rawRef),
			Path:    rawRef,
		})
		label := alt
		if label == "" {
			label = rawRef
		}
		return map[string]any{
			"type":    "paragraph",
			"id":      c.ids.NextBlockID(),
			"content": []any{map[string]any{"type": "text", "text": "[External media blocked: " + label + "]"}},
		}, nil
	}

	resolvedPath, err := ResolveMediaPath(c.opts.BaseReqIFPath, rawRef)
	if err != nil {
		return nil, err
	}

	data, found := c.opts.PackageFiles[resolvedPath]
	if !found || len(data) == 0 {
		c.res.Warnings = append(c.res.Warnings, ConversionWarning{
			Code:    WarningCodeMediaMissing,
			Message: fmt.Sprintf("media entry %q not found in ReqIF package", resolvedPath),
			Path:    resolvedPath,
		})
		label := alt
		if label == "" {
			label = resolvedPath
		}
		return map[string]any{
			"type":    "paragraph",
			"id":      c.ids.NextBlockID(),
			"content": []any{map[string]any{"type": "text", "text": "[Media unavailable: " + label + "]"}},
		}, nil
	}

	mime := mimeHint
	if mime == "" || mime == "image/" || mime == "application/octet-stream" {
		if sniffed, ok := transfer.SniffImportImageMediaType(data, resolvedPath); ok {
			mime = sniffed
		} else if mime == "" || mime == "image/" {
			mime = "application/octet-stream"
		}
	}

	fp := ComputeAssetFingerprint(data, mime)
	assetID, restored := matchKnownFingerprint(fp, c.opts.KnownFingerprints)
	if !restored {
		assetID = transfer.DeterministicPlaceholderAssetID(transfer.ImportImageKindEmbedded, resolvedPath)
	}
	if _, seen := c.seenMedia[assetID]; !seen {
		c.seenMedia[assetID] = len(c.res.Media)
		c.res.Media = append(c.res.Media, ImportedMedia{
			AssetID:     assetID,
			SourcePath:  resolvedPath,
			MediaType:   mime,
			AltText:     alt,
			Data:        data,
			Restored:    restored,
			Fingerprint: fp,
		})
		if restored {
			c.res.RestoredCount++
		}
	}

	if strings.HasPrefix(mime, "image/") {
		attrs := map[string]any{"assetId": assetID}
		if alt != "" {
			attrs["altText"] = alt
		}
		if width >= 1 && width <= 2000 {
			attrs["width"] = float64(width)
		}
		if height >= 1 && height <= 2000 {
			attrs["height"] = float64(height)
		}
		return map[string]any{
			"type":  "image",
			"id":    c.ids.NextBlockID(),
			"attrs": attrs,
		}, nil
	}

	return map[string]any{
		"type":  "attachment",
		"id":    c.ids.NextBlockID(),
		"attrs": map[string]any{"assetId": assetID},
	}, nil
}

type inlineStyleState struct {
	bold        bool
	italic      bool
	underline   bool
	strike      bool
	code        bool
	linkHref    string
	color       string
	fontSize    int
	highlightBg string
}

func (c *xhtmlToKDocConverter) collectInlinesAndObjects(nodes []*xhtmlNode, st inlineStyleState) ([]any, []any, error) {
	var inlines []any
	var mediaBlocks []any
	for _, n := range nodes {
		if n.isText {
			if n.text != "" {
				inlines = append(inlines, makeStyledText(n.text, st))
			}
			continue
		}
		switch n.local {
		case "br":
			inlines = append(inlines, map[string]any{"type": "hardBreak"})
		case "object":
			blk, err := c.convertObjectNode(n)
			if err != nil {
				return nil, nil, err
			}
			if blk != nil {
				mediaBlocks = append(mediaBlocks, blk)
			}
		case "img":
			blk, err := c.convertImgNode(n)
			if err != nil {
				return nil, nil, err
			}
			if blk != nil {
				mediaBlocks = append(mediaBlocks, blk)
			}
		default:
			nextSt, warnSubSup := applyInlineElementStyle(st, n)
			if warnSubSup {
				c.res.Warnings = append(c.res.Warnings, ConversionWarning{
					Code:    WarningCodeSubSupFlattened,
					Message: fmt.Sprintf("<%s> flattened to plain text (no sub/sup mark in KDoc V1)", n.local),
				})
			}
			subInl, subMed, err := c.collectInlinesAndObjects(n.children, nextSt)
			if err != nil {
				return nil, nil, err
			}
			inlines = append(inlines, subInl...)
			mediaBlocks = append(mediaBlocks, subMed...)
		}
	}
	return inlines, mediaBlocks, nil
}

func applyInlineElementStyle(base inlineStyleState, el *xhtmlNode) (inlineStyleState, bool) {
	st := base
	warnSubSup := false
	switch el.local {
	case "b", "strong":
		st.bold = true
	case "i", "em":
		st.italic = true
	case "ins", "u":
		st.underline = true
	case "del", "s", "strike":
		st.strike = true
	case "code":
		st.code = true
	case "a":
		href := strings.TrimSpace(el.attr("href"))
		if transfer.IsSafeKDocLinkHref(href) {
			st.linkHref = href
		}
	case "sub", "sup":
		warnSubSup = true
	}
	if styleAttr := el.attr("style"); styleAttr != "" {
		for _, decl := range strings.Split(styleAttr, ";") {
			parts := strings.SplitN(decl, ":", 2)
			if len(parts) != 2 {
				continue
			}
			prop := strings.ToLower(strings.TrimSpace(parts[0]))
			val := strings.TrimSpace(parts[1])
			switch prop {
			case "color":
				if hex := normalizeCSSHexColor(val); hex != "" {
					st.color = hex
				}
			case "background-color":
				if hex := normalizeCSSHexColor(val); hex != "" {
					st.highlightBg = hex
				}
			case "font-size":
				if m := fontSizePxRe.FindStringSubmatch(val); len(m) == 2 {
					if f, err := strconv.ParseFloat(m[1], 64); err == nil {
						px := int(f + 0.5)
						if px >= 10 && px <= 72 {
							st.fontSize = px
						}
					}
				}
			case "text-decoration":
				lower := strings.ToLower(val)
				if strings.Contains(lower, "underline") {
					st.underline = true
				}
				if strings.Contains(lower, "line-through") {
					st.strike = true
				}
			case "font-weight":
				lower := strings.ToLower(val)
				if lower == "bold" || lower == "700" || lower == "800" || lower == "900" {
					st.bold = true
				}
			case "font-style":
				if strings.EqualFold(val, "italic") {
					st.italic = true
				}
			}
		}
	}
	return st, warnSubSup
}

func makeStyledText(text string, st inlineStyleState) map[string]any {
	node := map[string]any{
		"type": "text",
		"text": text,
	}
	var marks []any
	if st.code {
		marks = append(marks, map[string]any{"type": "code"})
	}
	if st.bold {
		marks = append(marks, map[string]any{"type": "bold"})
	}
	if st.italic {
		marks = append(marks, map[string]any{"type": "italic"})
	}
	if st.underline {
		marks = append(marks, map[string]any{"type": "underline"})
	}
	if st.strike {
		marks = append(marks, map[string]any{"type": "strike"})
	}
	if st.highlightBg != "" {
		marks = append(marks, map[string]any{
			"type":  "highlight",
			"attrs": map[string]any{"color": st.highlightBg},
		})
	}
	tsAttrs := map[string]any{}
	if st.color != "" {
		tsAttrs["color"] = st.color
	}
	if st.fontSize >= 10 && st.fontSize <= 72 {
		tsAttrs["fontSize"] = float64(st.fontSize)
	}
	if len(tsAttrs) > 0 {
		marks = append(marks, map[string]any{
			"type":  "textStyle",
			"attrs": tsAttrs,
		})
	}
	if st.linkHref != "" {
		marks = append(marks, map[string]any{
			"type":  "link",
			"attrs": map[string]any{"href": st.linkHref},
		})
	}
	if len(marks) > 0 {
		node["marks"] = marks
	}
	return node
}

func coalesceKDocInlines(inlines []any) []any {
	if len(inlines) == 0 {
		return []any{}
	}
	out := make([]any, 0, len(inlines))
	for _, raw := range inlines {
		m, ok := raw.(map[string]any)
		if !ok {
			continue
		}
		if m["type"] != "text" {
			out = append(out, m)
			continue
		}
		txt, _ := m["text"].(string)
		if txt == "" {
			continue
		}
		if len(out) > 0 {
			prev := out[len(out)-1].(map[string]any)
			if prev["type"] == "text" && fmt.Sprint(prev["marks"]) == fmt.Sprint(m["marks"]) {
				prev["text"] = prev["text"].(string) + txt
				continue
			}
		}
		out = append(out, m)
	}
	return out
}

func isWhitespaceOnlyInlines(inlines []any) bool {
	for _, raw := range inlines {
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

func (c *xhtmlToKDocConverter) emptyParagraph() map[string]any {
	return map[string]any{
		"type":    "paragraph",
		"id":      c.ids.NextBlockID(),
		"content": []any{},
	}
}

func normalizeCSSHexColor(raw string) string {
	s := strings.ToLower(strings.TrimSpace(raw))
	if m := hex3Re.FindStringSubmatch(s); len(m) == 4 {
		s = "#" + m[1] + m[1] + m[2] + m[2] + m[3] + m[3]
	}
	if transfer.IsValidKDocHex6(s) {
		return s
	}
	return ""
}

// --- Pure-Go asset fingerprinting & SVG rasterization (zero CGO) ---

const (
	maxDecodeDimension = 16384
	maxDecodePixels    = int64(25_000_000)
	maxSVGRasterEdge   = 1200
)

func withinDecodeLimits(w, h int) bool {
	return w > 0 && h > 0 && w <= maxDecodeDimension && h <= maxDecodeDimension && int64(w)*int64(h) <= maxDecodePixels
}

// ComputeAssetFingerprint computes SHA-256, dimensions, and a 64-bit dHash (for images)
// using pure Go standard library and oksvg/rasterx (zero CGO).
func ComputeAssetFingerprint(data []byte, mimeType string) AssetFingerprint {
	sum := sha256.Sum256(data)
	fp := AssetFingerprint{
		SHA256:   hex.EncodeToString(sum[:]),
		MimeType: strings.ToLower(strings.TrimSpace(mimeType)),
	}
	if fp.MimeType == "" {
		if sniffed, ok := transfer.SniffImportImageMediaType(data, ""); ok {
			fp.MimeType = sniffed
		} else {
			fp.MimeType = "application/octet-stream"
		}
	}
	if fp.MimeType == "image/svg+xml" {
		w, h := transfer.ExtractSVGDimensions(data)
		fp.Width, fp.Height = w, h
		if pngBytes, _, _, err := rasterizeSVGToPNG(data); err == nil {
			if cfg, _, err := image.DecodeConfig(bytes.NewReader(pngBytes)); err == nil && withinDecodeLimits(cfg.Width, cfg.Height) {
				if img, _, err := image.Decode(bytes.NewReader(pngBytes)); err == nil {
					fp.DHash = computeImageDHashHex(img)
				}
			}
		}
		return fp
	}
	if strings.HasPrefix(fp.MimeType, "image/") {
		if cfg, _, err := image.DecodeConfig(bytes.NewReader(data)); err == nil {
			fp.Width, fp.Height = cfg.Width, cfg.Height
			if withinDecodeLimits(cfg.Width, cfg.Height) {
				if img, _, err := image.Decode(bytes.NewReader(data)); err == nil {
					b := img.Bounds()
					fp.Width, fp.Height = b.Dx(), b.Dy()
					fp.DHash = computeImageDHashHex(img)
				}
			}
		}
	}
	return fp
}

func computeImageDHashHex(img image.Image) string {
	const w, h = 9, 8
	bounds := img.Bounds()
	srcW := bounds.Dx()
	srcH := bounds.Dy()
	if srcW <= 0 || srcH <= 0 {
		return ""
	}
	var gray [h][w]float64
	for y := 0; y < h; y++ {
		y0 := bounds.Min.Y + y*srcH/h
		y1 := bounds.Min.Y + (y+1)*srcH/h
		if y1 <= y0 {
			y1 = y0 + 1
		}
		if y1 > bounds.Max.Y {
			y1 = bounds.Max.Y
		}
		for x := 0; x < w; x++ {
			x0 := bounds.Min.X + x*srcW/w
			x1 := bounds.Min.X + (x+1)*srcW/w
			if x1 <= x0 {
				x1 = x0 + 1
			}
			if x1 > bounds.Max.X {
				x1 = bounds.Max.X
			}
			var sum float64
			var count int
			for sy := y0; sy < y1; sy++ {
				for sx := x0; sx < x1; sx++ {
					r, g, b, _ := img.At(sx, sy).RGBA()
					sum += 0.299*float64(r) + 0.587*float64(g) + 0.114*float64(b)
					count++
				}
			}
			if count > 0 {
				gray[y][x] = sum / float64(count)
			}
		}
	}
	var hash uint64
	for y := 0; y < h; y++ {
		for x := 0; x < w-1; x++ {
			hash <<= 1
			if gray[y][x] > gray[y][x+1] {
				hash |= 1
			}
		}
	}
	return fmt.Sprintf("%016x", hash)
}

func dHashDistance(a, b string) (int, bool) {
	if len(a) != 16 || len(b) != 16 {
		return 0, false
	}
	va, err1 := strconv.ParseUint(a, 16, 64)
	vb, err2 := strconv.ParseUint(b, 16, 64)
	if err1 != nil || err2 != nil {
		return 0, false
	}
	x := va ^ vb
	dist := 0
	for x != 0 {
		x &= x - 1
		dist++
	}
	return dist, true
}

func matchKnownFingerprint(fp AssetFingerprint, known map[string]AssetFingerprint) (string, bool) {
	if len(known) == 0 {
		return "", false
	}
	keys := make([]string, 0, len(known))
	for k := range known {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, id := range keys {
		k := known[id]
		if k.SHA256 != "" && k.SHA256 == fp.SHA256 {
			return id, true
		}
	}
	if fp.DHash == "" {
		return "", false
	}
	bestID := ""
	bestDist := 5 // threshold <= 4
	for _, id := range keys {
		k := known[id]
		if k.DHash == "" {
			continue
		}
		if k.Width > 0 && fp.Width > 0 && k.Width != fp.Width {
			continue
		}
		if k.Height > 0 && fp.Height > 0 && k.Height != fp.Height {
			continue
		}
		if d, ok := dHashDistance(fp.DHash, k.DHash); ok && d <= 4 && d < bestDist {
			bestDist = d
			bestID = id
		}
	}
	if bestID != "" {
		return bestID, true
	}
	return "", false
}

func rasterizeSVGToPNG(svgData []byte) ([]byte, int, int, error) {
	icon, err := oksvg.ReadIconStream(bytes.NewReader(svgData))
	if err != nil {
		return nil, 0, 0, err
	}
	w := icon.ViewBox.W
	h := icon.ViewBox.H
	if w <= 0 {
		w = 400
	}
	if h <= 0 {
		h = 300
	}
	if w > maxSVGRasterEdge {
		scale := maxSVGRasterEdge / w
		w = maxSVGRasterEdge
		h = h * scale
	}
	if h > maxSVGRasterEdge {
		scale := maxSVGRasterEdge / h
		h = maxSVGRasterEdge
		w = w * scale
	}
	iw, ih := int(w+0.5), int(h+0.5)
	if iw < 1 {
		iw = 1
	}
	if ih < 1 {
		ih = 1
	}
	if int64(iw)*int64(ih) > int64(maxSVGRasterEdge)*int64(maxSVGRasterEdge) {
		return nil, 0, 0, fmt.Errorf("reqif: svg raster dimensions exceed limit: %dx%d", iw, ih)
	}
	icon.SetTarget(0, 0, float64(iw), float64(ih))
	rgba := image.NewRGBA(image.Rect(0, 0, iw, ih))
	scanner := rasterx.NewScannerGV(iw, ih, rgba, rgba.Bounds())
	raster := rasterx.NewDasher(iw, ih, scanner)
	icon.Draw(raster, 1.0)
	var out bytes.Buffer
	if err := png.Encode(&out, rgba); err != nil {
		return nil, 0, 0, err
	}
	return out.Bytes(), iw, ih, nil
}

func extensionForMime(mime, fallback string) string {
	switch strings.ToLower(strings.TrimSpace(mime)) {
	case "image/png":
		return ".png"
	case "image/jpeg", "image/jpg":
		return ".jpg"
	case "image/gif":
		return ".gif"
	case "image/webp":
		return ".webp"
	case "image/svg+xml":
		return ".svg"
	case "application/pdf":
		return ".pdf"
	case "text/plain":
		return ".txt"
	default:
		return fallback
	}
}

func intFromAny(val any) int {
	switch v := val.(type) {
	case int:
		return v
	case int64:
		return int(v)
	case float64:
		return int(v)
	default:
		return 0
	}
}

func int64FromAny(val any) int64 {
	switch v := val.(type) {
	case int:
		return int64(v)
	case int64:
		return v
	case float64:
		return int64(v)
	default:
		return 0
	}
}
