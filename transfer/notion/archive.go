package notion

import (
	"archive/zip"
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io/fs"
	"net/url"
	"path"
	"sort"
	"strings"
	"time"

	"github.com/jacktea/kdoc/transfer"
)

const (
	DefaultMaxArchiveFiles             = 20000
	DefaultMaxArchiveDocuments         = 5000
	DefaultMaxMarkdownEntryBytes int64 = 16 << 20
	DefaultMaxImageEntryBytes    int64 = 16 << 20
	DefaultMaxNestedZipBytes     int64 = 64 << 20
	DefaultMaxExpansionRatio           = 20
	DefaultMaxNestedZipDepth           = 1
)

var (
	// ErrInvalidArchive indicates a corrupt or unsafe Notion ZIP export.
	ErrInvalidArchive = errors.New("transfer/notion: invalid or unsafe zip archive")
)

// ArchiveParseOptions configures safety bounds for Notion ZIP archive imports.
type ArchiveParseOptions struct {
	MaxFiles              int
	MaxDocuments          int
	MaxMarkdownEntryBytes int64
	MaxImageEntryBytes    int64
	MaxNestedZipBytes     int64
	MaxExpansionRatio     int
	MaxTreeDepth          int
}

func (o ArchiveParseOptions) withDefaults() ArchiveParseOptions {
	if o.MaxFiles <= 0 {
		o.MaxFiles = DefaultMaxArchiveFiles
	}
	if o.MaxDocuments <= 0 {
		o.MaxDocuments = DefaultMaxArchiveDocuments
	}
	if o.MaxMarkdownEntryBytes <= 0 {
		o.MaxMarkdownEntryBytes = DefaultMaxMarkdownEntryBytes
	}
	if o.MaxImageEntryBytes <= 0 {
		o.MaxImageEntryBytes = DefaultMaxImageEntryBytes
	}
	if o.MaxNestedZipBytes <= 0 {
		o.MaxNestedZipBytes = DefaultMaxNestedZipBytes
	}
	if o.MaxExpansionRatio <= 0 {
		o.MaxExpansionRatio = DefaultMaxExpansionRatio
	}
	if o.MaxTreeDepth <= 0 {
		o.MaxTreeDepth = transfer.MaxSpaceTreeDepth
	}
	return o
}

// ParsedArchiveDocument represents one converted Notion page in a ZIP export.
type ParsedArchiveDocument struct {
	PlaceholderDocID string
	NotionPageID     string
	EntryPath        string
	NodePath         string
	Title            string
	Depth            int
	Parsed           *ParsedDocument
}

// ParsedArchiveNode represents one folder or document node in the imported tree.
type ParsedArchiveNode struct {
	Path             string
	Kind             transfer.NodeKind
	Title            string
	Depth            int
	EntryPath        string
	PlaceholderDocID string
	DocumentCount    int
	ByteSize         int
	Children         []*ParsedArchiveNode
}

// ParsedArchive holds the complete result of parsing a Notion ZIP archive.
type ParsedArchive struct {
	State          transfer.ImportArchiveState
	Tree           []*ParsedArchiveNode
	Documents      map[string]*ParsedArchiveDocument
	OrderedDocs    []*ParsedArchiveDocument
	DocumentCount  int
	FolderCount    int
	ImageCount     int
	Images         []transfer.ImportImageRef
	ImageBytes     map[string][]byte
	LinkStats      transfer.ImportLinkStats
	Warnings       []transfer.ImportWarning
	BlockingErrors []transfer.ImportBlockingError
	SourceSHA256   string
	ByteSize       int
}

// ToArchiveImportPreview converts ParsedArchive into the domain preview summary.
func (a *ParsedArchive) ToArchiveImportPreview(previewJobID *string, expiresAt *time.Time) transfer.ArchiveImportPreview {
	outTree := make([]transfer.ImportTreeNode, 0, len(a.Tree))
	for _, n := range a.Tree {
		outTree = append(outTree, toDomainNode(n))
	}
	warnings := a.Warnings
	if warnings == nil {
		warnings = []transfer.ImportWarning{}
	}
	blocking := a.BlockingErrors
	if blocking == nil {
		blocking = []transfer.ImportBlockingError{}
	}
	var jobID *string
	var exp *time.Time
	if a.State == transfer.ImportArchiveStateReady && previewJobID != nil && *previewJobID != "" && expiresAt != nil {
		idCopy := *previewJobID
		expCopy := *expiresAt
		jobID = &idCopy
		exp = &expCopy
	}
	return transfer.ArchiveImportPreview{
		State:          a.State,
		Mode:           "archive",
		Format:         "archive_notion",
		Tree:           outTree,
		DocumentCount:  a.DocumentCount,
		FolderCount:    a.FolderCount,
		ImageCount:     a.ImageCount,
		LinkStats:      a.LinkStats,
		Warnings:       warnings,
		BlockingErrors: blocking,
		SourceSHA256:   a.SourceSHA256,
		ByteSize:       a.ByteSize,
		PreviewJobID:   jobID,
		ExpiresAt:      exp,
	}
}

func toDomainNode(n *ParsedArchiveNode) transfer.ImportTreeNode {
	children := make([]transfer.ImportTreeNode, 0, len(n.Children))
	for _, c := range n.Children {
		children = append(children, toDomainNode(c))
	}
	return transfer.ImportTreeNode{
		Path:          n.Path,
		Kind:          n.Kind,
		Title:         n.Title,
		Depth:         n.Depth,
		EntryPath:     n.EntryPath,
		DocumentCount: n.DocumentCount,
		ByteSize:      n.ByteSize,
		Children:      children,
	}
}

// ParseArchive parses a single- or double-nested Notion ZIP export with zip-bomb
// and path-traversal guards, cross-page link resolution, and local image extraction.
func ParseArchive(raw []byte, opts ArchiveParseOptions) (*ParsedArchive, error) {
	opts = opts.withDefaults()
	sum := sha256.Sum256(raw)
	archive := &ParsedArchive{
		State:          transfer.ImportArchiveStateReady,
		Documents:      make(map[string]*ParsedArchiveDocument),
		ImageBytes:     make(map[string][]byte),
		SourceSHA256:   hex.EncodeToString(sum[:]),
		ByteSize:       len(raw),
		Warnings:       []transfer.ImportWarning{},
		BlockingErrors: []transfer.ImportBlockingError{},
	}

	mdEntries := make(map[string][]byte)
	imgEntries := make(map[string][]byte)
	totalFiles := 0

	var collectZip func(zipBytes []byte, nestedDepth int) error
	collectZip = func(zipBytes []byte, nestedDepth int) error {
		zr, err := zip.NewReader(bytes.NewReader(zipBytes), int64(len(zipBytes)))
		if err != nil {
			return fmt.Errorf("%w: %v", ErrInvalidArchive, err)
		}
		for _, f := range zr.File {
			totalFiles++
			if totalFiles > opts.MaxFiles {
				archive.block(transfer.ImportBlockingCodeImportTransferLimitExceeded, fmt.Sprintf("archive exceeds %d files", opts.MaxFiles), "")
				return nil
			}
			if f.Mode()&fs.ModeSymlink != 0 || (f.ExternalAttrs>>16)&0o170000 == 0o120000 {
				archive.block(transfer.ImportBlockingCodeImportArchiveUnsafe, fmt.Sprintf("symlink entry %q is forbidden", f.Name), f.Name)
				return nil
			}
			norm, safe := validateArchivePath(f.Name)
			if !safe {
				archive.block(transfer.ImportBlockingCodeImportArchiveUnsafe, fmt.Sprintf("unsafe archive entry path %q", f.Name), f.Name)
				return nil
			}
			if norm == "" || f.FileInfo().IsDir() {
				continue
			}
			if isSystemEntry(norm) {
				archive.warn(transfer.ImportWarningSystemFileIgnored, "ignored system metadata entry", norm)
				continue
			}
			lower := strings.ToLower(norm)
			if strings.HasSuffix(lower, ".zip") {
				if nestedDepth >= DefaultMaxNestedZipDepth {
					archive.block(transfer.ImportBlockingCodeImportArchiveUnsafe, "nested zip depth limit exceeded", norm)
					return nil
				}
				innerBytes, err := transfer.ReadZipEntryBounded(f, opts.MaxNestedZipBytes, opts.MaxExpansionRatio, transfer.ZipBombRatioThreshold)
				if err != nil {
					archive.block(transfer.ImportBlockingCodeImportPayloadTooLarge, err.Error(), norm)
					return nil
				}
				if err := collectZip(innerBytes, nestedDepth+1); err != nil {
					return err
				}
				continue
			}
			if strings.HasSuffix(lower, ".md") || strings.HasSuffix(lower, ".markdown") {
				if len(mdEntries) >= opts.MaxDocuments {
					archive.block(transfer.ImportBlockingCodeImportTransferLimitExceeded, fmt.Sprintf("archive exceeds %d markdown documents", opts.MaxDocuments), norm)
					return nil
				}
				data, err := transfer.ReadZipEntryBounded(f, opts.MaxMarkdownEntryBytes, opts.MaxExpansionRatio, transfer.ZipBombRatioThreshold)
				if err != nil {
					archive.block(transfer.ImportBlockingCodeImportPayloadTooLarge, err.Error(), norm)
					return nil
				}
				mdEntries[norm] = data
				continue
			}
			if isSupportedImageExt(lower) {
				data, err := transfer.ReadZipEntryBounded(f, opts.MaxImageEntryBytes, opts.MaxExpansionRatio, transfer.ZipBombRatioThreshold)
				if err != nil {
					archive.block(transfer.ImportBlockingCodeImportPayloadTooLarge, err.Error(), norm)
					return nil
				}
				imgEntries[norm] = data
			}
		}
		return nil
	}

	if err := collectZip(raw, 0); err != nil {
		return nil, err
	}
	if archive.State == transfer.ImportArchiveStateBlocked {
		return archive, nil
	}
	if len(mdEntries) == 0 {
		archive.block(transfer.ImportBlockingCodeImportInvalidPackageStructure, "Notion archive contains no Markdown documents", "")
		return archive, nil
	}

	mdPaths := make([]string, 0, len(mdEntries))
	for p := range mdEntries {
		mdPaths = append(mdPaths, p)
	}
	sort.Strings(mdPaths)

	// Index documents by normalized entry path and stripped Notion ID for Phase 2 link resolution.
	docIDByEntry := make(map[string]string, len(mdPaths))
	docIDByNotionID := make(map[string]string, len(mdPaths))
	seenImg := make(map[string]bool)

	for i, entryPath := range mdPaths {
		rawDepth := strings.Count(entryPath, "/") + 1
		if rawDepth > opts.MaxTreeDepth {
			archive.block(transfer.ImportBlockingCodeImportTreeDepthExceeded, fmt.Sprintf("document depth %d exceeds max %d", rawDepth, opts.MaxTreeDepth), entryPath)
			return archive, nil
		}
		placeholderDocID := transfer.DeterministicDocPlaceholderID(entryPath, i+1)
		docDir := path.Dir(entryPath)
		if docDir == "." {
			docDir = ""
		}

		parsed, err := ParseMarkdown(mdEntries[entryPath], ParseOptions{
			FileName:   path.Base(entryPath),
			EntryPath:  entryPath,
			DeferLinks: true,
			ResolveLocalImage: func(rawDest string) (string, []byte, string, bool) {
				targetPath := resolveRelativeZipPath(docDir, rawDest)
				if targetPath == "" {
					return "", nil, "", false
				}
				data, ok := imgEntries[targetPath]
				if !ok {
					return "", nil, "", false
				}
				mediaType, ok := transfer.SniffImportImageMediaType(data, targetPath)
				if !ok {
					return "", nil, "", false
				}
				return targetPath, data, mediaType, true
			},
		})
		if err != nil {
			archive.block(transfer.ImportBlockingCodeImportInvalidPackageStructure, err.Error(), entryPath)
			return archive, nil
		}

		cleanNodePath := stripNotionPathSegments(entryPath)
		doc := &ParsedArchiveDocument{
			PlaceholderDocID: placeholderDocID,
			NotionPageID:     parsed.NotionPageID,
			EntryPath:        entryPath,
			NodePath:         cleanNodePath,
			Title:            parsed.SuggestedTitle,
			Depth:            rawDepth,
			Parsed:           parsed,
		}
		archive.Documents[placeholderDocID] = doc
		archive.OrderedDocs = append(archive.OrderedDocs, doc)
		docIDByEntry[entryPath] = placeholderDocID
		if parsed.NotionPageID != "" {
			docIDByNotionID[parsed.NotionPageID] = placeholderDocID
		}

		for _, img := range parsed.Images {
			if !seenImg[img.PlaceholderAssetID] {
				seenImg[img.PlaceholderAssetID] = true
				archive.Images = append(archive.Images, img)
				if data, ok := parsed.ImageBytes[img.PlaceholderAssetID]; ok {
					archive.ImageBytes[img.PlaceholderAssetID] = data
				}
			}
		}
		archive.Warnings = append(archive.Warnings, parsed.Warnings...)
	}

	// Phase 2: resolve percent-encoded relative links and Notion ID references, then validate KDoc.
	for _, doc := range archive.OrderedDocs {
		resolvePendingLinks(doc, docIDByEntry, docIDByNotionID, archive)
		if err := transfer.ValidateKDocBody(doc.Parsed.Body); err != nil {
			archive.block(transfer.ImportBlockingCodeImportInvalidPackageStructure, err.Error(), doc.EntryPath)
			return archive, nil
		}
		archive.LinkStats.External += doc.Parsed.LinkStats.External
	}

	archive.DocumentCount = len(archive.OrderedDocs)
	archive.ImageCount = len(archive.Images)
	archive.Tree, archive.FolderCount = buildNotionTree(archive.OrderedDocs)
	return archive, nil
}

func resolvePendingLinks(
	doc *ParsedArchiveDocument,
	docIDByEntry map[string]string,
	docIDByNotionID map[string]string,
	archive *ParsedArchive,
) {
	docDir := path.Dir(doc.EntryPath)
	if docDir == "." {
		docDir = ""
	}
	var walk func(node any)
	walk = func(node any) {
		switch typed := node.(type) {
		case map[string]any:
			if marks, ok := typed["marks"].([]any); ok {
				nextMarks := make([]any, 0, len(marks))
				for _, rm := range marks {
					m, ok := rm.(map[string]any)
					if !ok || m["type"] != "__pendingLink" {
						nextMarks = append(nextMarks, rm)
						continue
					}
					attrs, _ := m["attrs"].(map[string]any)
					rawHref, _ := attrs["rawHref"].(string)
					if rawHref == "" {
						rawHref, _ = attrs["href"].(string)
					}
					occID, _ := attrs["occurrenceId"].(string)
					archive.LinkStats.RelativeTotal++

					targetDocID := matchNotionLinkTarget(docDir, rawHref, docIDByEntry, docIDByNotionID)
					if targetDocID != "" {
						archive.LinkStats.Resolved++
						nextMarks = append(nextMarks, map[string]any{
							"type": "documentLink",
							"attrs": map[string]any{
								"occurrenceId": occID,
								"documentId":   targetDocID,
							},
						})
					} else {
						archive.LinkStats.Unresolved++
						archive.warn(transfer.ImportWarningLinkTargetUnresolved, fmt.Sprintf("unresolved Notion link %q", rawHref), doc.EntryPath)
					}
				}
				if len(nextMarks) > 0 {
					typed["marks"] = nextMarks
				} else {
					delete(typed, "marks")
				}
			}
			for _, child := range typed {
				walk(child)
			}
		case []any:
			for _, child := range typed {
				walk(child)
			}
		}
	}
	walk(doc.Parsed.Body)
}

func matchNotionLinkTarget(docDir, rawHref string, byEntry, byNotionID map[string]string) string {
	trimmed := strings.TrimSpace(rawHref)
	if trimmed == "" || strings.HasPrefix(trimmed, "#") {
		return ""
	}
	filePart := trimmed
	if hash := strings.IndexByte(filePart, '#'); hash >= 0 {
		filePart = filePart[:hash]
	}
	if decoded, err := url.PathUnescape(filePart); err == nil {
		filePart = decoded
	}
	resolved := resolveRelativeZipPathDecoded(docDir, filePart)
	if resolved != "" {
		if id, ok := byEntry[resolved]; ok {
			return id
		}
	}
	stem := strings.TrimSuffix(path.Base(filePart), path.Ext(filePart))
	if _, nid := StripNotionID(stem); nid != "" {
		if id, ok := byNotionID[nid]; ok {
			return id
		}
	}
	return ""
}

func buildNotionTree(docs []*ParsedArchiveDocument) ([]*ParsedArchiveNode, int) {
	var roots []*ParsedArchiveNode
	folders := make(map[string]*ParsedArchiveNode)

	ensureFolder := func(folderPath string) *ParsedArchiveNode {
		if existing, ok := folders[folderPath]; ok {
			return existing
		}
		parts := strings.Split(folderPath, "/")
		title := parts[len(parts)-1]
		node := &ParsedArchiveNode{
			Path:  folderPath,
			Kind:  transfer.NodeKindFolder,
			Title: transfer.ClampTitle(title, "Folder"),
			Depth: len(parts),
		}
		folders[folderPath] = node
		if len(parts) == 1 {
			roots = append(roots, node)
		} else {
			parent := strings.Join(parts[:len(parts)-1], "/")
			pNode := folders[parent]
			pNode.Children = append(pNode.Children, node)
		}
		return node
	}

	for _, doc := range docs {
		cleanParts := strings.Split(doc.NodePath, "/")
		for d := 1; d < len(cleanParts); d++ {
			ensureFolder(strings.Join(cleanParts[:d], "/"))
		}
		docNode := &ParsedArchiveNode{
			Path:             doc.NodePath,
			Kind:             transfer.NodeKindDocument,
			Title:            doc.Title,
			Depth:            len(cleanParts),
			EntryPath:        doc.EntryPath,
			PlaceholderDocID: doc.PlaceholderDocID,
			DocumentCount:    1,
			ByteSize:         doc.Parsed.ByteSize,
		}
		if len(cleanParts) == 1 {
			roots = append(roots, docNode)
		} else {
			parent := folders[strings.Join(cleanParts[:len(cleanParts)-1], "/")]
			parent.Children = append(parent.Children, docNode)
		}
	}
	var countDocs func(n *ParsedArchiveNode) int
	countDocs = func(n *ParsedArchiveNode) int {
		if n.Kind == transfer.NodeKindDocument {
			return 1
		}
		sum := 0
		for _, ch := range n.Children {
			sum += countDocs(ch)
		}
		n.DocumentCount = sum
		return sum
	}
	for _, r := range roots {
		countDocs(r)
	}
	return roots, len(folders)
}

func validateArchivePath(raw string) (string, bool) {
	if raw == "" || strings.ContainsRune(raw, 0) {
		return "", false
	}
	slashed := strings.ReplaceAll(raw, "\\", "/")
	if strings.HasPrefix(slashed, "/") {
		return "", false
	}
	trimmed := strings.TrimRight(slashed, "/")
	if trimmed == "" {
		return "", true
	}
	if len(trimmed) >= 2 && trimmed[1] == ':' {
		return "", false
	}
	for _, seg := range strings.Split(trimmed, "/") {
		if seg == "" || seg == "." || seg == ".." {
			return "", false
		}
	}
	return path.Clean(trimmed), true
}

func resolveRelativeZipPath(baseDir, rawDest string) string {
	trimmed := strings.TrimSpace(rawDest)
	if trimmed == "" {
		return ""
	}
	if decoded, err := url.PathUnescape(trimmed); err == nil {
		trimmed = decoded
	}
	return resolveRelativeZipPathDecoded(baseDir, trimmed)
}

func resolveRelativeZipPathDecoded(baseDir, decodedDest string) string {
	trimmed := strings.TrimSpace(decodedDest)
	if trimmed == "" {
		return ""
	}
	trimmed = strings.ReplaceAll(trimmed, "\\", "/")
	if strings.HasPrefix(trimmed, "/") || strings.Contains(trimmed, "://") {
		return ""
	}
	joined := path.Clean(path.Join(baseDir, trimmed))
	if joined == "." || joined == ".." || strings.HasPrefix(joined, "../") {
		return ""
	}
	return joined
}

func stripNotionPathSegments(entryPath string) string {
	parts := strings.Split(entryPath, "/")
	for i, seg := range parts {
		if i == len(parts)-1 {
			ext := path.Ext(seg)
			stem := strings.TrimSuffix(seg, ext)
			clean, _ := StripNotionID(stem)
			parts[i] = clean
		} else {
			clean, _ := StripNotionID(seg)
			parts[i] = clean
		}
	}
	return strings.Join(parts, "/")
}

func isSystemEntry(norm string) bool {
	base := path.Base(norm)
	return strings.HasPrefix(norm, "__MACOSX/") || base == ".DS_Store" || base == "Thumbs.db"
}

func isSupportedImageExt(lower string) bool {
	return strings.HasSuffix(lower, ".png") ||
		strings.HasSuffix(lower, ".jpg") ||
		strings.HasSuffix(lower, ".jpeg") ||
		strings.HasSuffix(lower, ".gif") ||
		strings.HasSuffix(lower, ".webp") ||
		strings.HasSuffix(lower, ".svg")
}

func (a *ParsedArchive) warn(code transfer.ImportWarningCode, msg, entryPath string) {
	if len(a.Warnings) < transfer.MaxImportWarnings {
		a.Warnings = append(a.Warnings, transfer.NewImportWarning(code, msg, entryPath))
	}
}

func (a *ParsedArchive) block(code transfer.ImportBlockingCode, msg, entryPath string) {
	a.State = transfer.ImportArchiveStateBlocked
	a.BlockingErrors = append(a.BlockingErrors, transfer.NewImportBlockingError(code, msg, entryPath))
}
