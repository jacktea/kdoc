package nativepkg

import (
	"archive/zip"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"sort"
	"strings"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/pkgschema"
)

// ReadOptions configures size and safety guards for OpenArchive.
type ReadOptions struct {
	MaxExpansionRatio     int
	RatioThreshold        int64
	MaxFiles              int
	MaxDocuments          int
	MaxTreeDepth          int
	MaxAssetBytes         int64
	MaxFileBytes          int64
	MaxKDocJSONBytes      int64
	MaxDrawingSchemaBytes int64
	MaxDrawingSVGBytes    int64
	MaxDrawingPNGBytes    int64
	MaxMetadataBytes      int64
}

func (o *ReadOptions) withDefaults() ReadOptions {
	var out ReadOptions
	if o != nil {
		out = *o
	}
	if out.MaxExpansionRatio <= 0 {
		out.MaxExpansionRatio = DefaultMaxExpansionRatio
	}
	if out.RatioThreshold <= 0 {
		out.RatioThreshold = transfer.ZipBombRatioThreshold
	}
	if out.MaxFiles <= 0 {
		out.MaxFiles = DefaultMaxFiles
	}
	if out.MaxDocuments <= 0 {
		out.MaxDocuments = DefaultMaxDocuments
	}
	if out.MaxTreeDepth <= 0 {
		out.MaxTreeDepth = DefaultMaxTreeDepth
	}
	if out.MaxAssetBytes <= 0 {
		out.MaxAssetBytes = DefaultMaxAssetBytes
	}
	if out.MaxFileBytes <= 0 {
		out.MaxFileBytes = DefaultMaxFileBytes
	}
	if out.MaxKDocJSONBytes <= 0 {
		out.MaxKDocJSONBytes = DefaultMaxKDocJSONBytes
	}
	if out.MaxDrawingSchemaBytes <= 0 {
		out.MaxDrawingSchemaBytes = DefaultMaxDrawingSchemaBytes
	}
	if out.MaxDrawingSVGBytes <= 0 {
		out.MaxDrawingSVGBytes = DefaultMaxDrawingSVGBytes
	}
	if out.MaxDrawingPNGBytes <= 0 {
		out.MaxDrawingPNGBytes = DefaultMaxDrawingPNGBytes
	}
	if out.MaxMetadataBytes <= 0 {
		out.MaxMetadataBytes = DefaultMaxMetadataBytes
	}
	return out
}

// Archive represents a fully verified .dfpkg V1/V2 archive whose blobs can be
// streamed on demand without buffering binary assets or files in memory.
type Archive struct {
	Manifest  Manifest
	Space     *SpaceSnapshot
	Documents []DocumentBundle
	Assets    []AssetEntry
	Drawings  []DrawingEntry
	Snippets  []SnippetEntry
	Files     []FileDocumentEntry
	Boards    []BoardDocumentEntry

	opts         ReadOptions
	zipEntries   map[string]*zip.File
	blobEntries  map[string]FileEntry
	blobMaxBytes map[string]int64
	docsByID     map[string]DocumentBundle
	fileByDocID  map[string]FileDocumentEntry
	boardByDocID map[string]BoardDocumentEntry
}

// DocumentByID returns the parsed DocumentBundle for docID if present.
func (a *Archive) DocumentByID(docID string) (DocumentBundle, bool) {
	if a == nil {
		return DocumentBundle{}, false
	}
	b, ok := a.docsByID[docID]
	return b, ok
}

// FileForDocument returns the parsed FileDocumentEntry for a file document ID.
func (a *Archive) FileForDocument(docID string) (FileDocumentEntry, bool) {
	if a == nil {
		return FileDocumentEntry{}, false
	}
	f, ok := a.fileByDocID[docID]
	return f, ok
}

// BoardForDocument returns the parsed BoardDocumentEntry for a board document ID.
func (a *Archive) BoardForDocument(docID string) (BoardDocumentEntry, bool) {
	if a == nil {
		return BoardDocumentEntry{}, false
	}
	b, ok := a.boardByDocID[docID]
	return b, ok
}

// CopyBlob streams the blob identified by sha256Hex into dst while enforcing
// ZIP bomb guards, exact byte size, and SHA-256 verification.
func (a *Archive) CopyBlob(dst io.Writer, sha256Hex string) (int64, error) {
	if a == nil {
		return 0, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "", "nil archive", nil)
	}
	if !sha256HexPattern.MatchString(sha256Hex) {
		return 0, newPackageError(ErrCodeValidationFailed, ErrValidationFailed, "", fmt.Sprintf("invalid blob sha256 %q", sha256Hex), nil)
	}
	blobPath := "blobs/" + sha256Hex
	entry, ok := a.blobEntries[blobPath]
	if !ok {
		return 0, newPackageError(ErrCodeIntegrityFailed, ErrIntegrityFailed, blobPath, "requested blob not found in archive", nil)
	}
	zf, ok := a.zipEntries[blobPath]
	if !ok {
		return 0, newPackageError(ErrCodeIntegrityFailed, ErrIntegrityFailed, blobPath, "requested blob entry missing from zip", nil)
	}
	if dst == nil {
		dst = io.Discard
	}
	maxBytes := a.opts.MaxAssetBytes
	if capBytes, ok := a.blobMaxBytes[blobPath]; ok && capBytes > 0 {
		maxBytes = capBytes
	}
	hasher := sha256.New()
	mw := io.MultiWriter(dst, hasher)
	written, err := transfer.CopyZipEntryBounded(mw, zf, maxBytes, a.opts.MaxExpansionRatio, a.opts.RatioThreshold)
	if err != nil {
		return written, classifyZipReadErr(blobPath, err, true)
	}
	actualSHA := hex.EncodeToString(hasher.Sum(nil))
	if written != entry.Bytes || actualSHA != entry.SHA256 || actualSHA != sha256Hex {
		return written, newPackageError(ErrCodeIntegrityFailed, ErrIntegrityFailed, blobPath, fmt.Sprintf("blob integrity mismatch (bytes=%d/%d, sha=%s/%s)", written, entry.Bytes, actualSHA, entry.SHA256), nil)
	}
	return written, nil
}

// ReadBlobBytes reads a verified blob into memory (bounded by MaxAssetBytes).
func (a *Archive) ReadBlobBytes(sha256Hex string) ([]byte, error) {
	if a == nil {
		return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "", "nil archive", nil)
	}
	if !sha256HexPattern.MatchString(sha256Hex) {
		return nil, newPackageError(ErrCodeValidationFailed, ErrValidationFailed, "", fmt.Sprintf("invalid blob sha256 %q", sha256Hex), nil)
	}
	blobPath := "blobs/" + sha256Hex
	entry, ok := a.blobEntries[blobPath]
	if !ok {
		return nil, newPackageError(ErrCodeIntegrityFailed, ErrIntegrityFailed, blobPath, "requested blob not found in archive", nil)
	}
	zf := a.zipEntries[blobPath]
	data, err := transfer.ReadZipEntryBounded(zf, a.opts.MaxAssetBytes, a.opts.MaxExpansionRatio, a.opts.RatioThreshold)
	if err != nil {
		return nil, classifyZipReadErr(blobPath, err, true)
	}
	sum := sha256.Sum256(data)
	actualSHA := hex.EncodeToString(sum[:])
	if int64(len(data)) != entry.Bytes || actualSHA != entry.SHA256 || actualSHA != sha256Hex {
		return nil, newPackageError(ErrCodeIntegrityFailed, ErrIntegrityFailed, blobPath, "blob integrity mismatch", nil)
	}
	return data, nil
}

// OpenArchiveBytes opens and verifies a .dfpkg archive from an in-memory byte slice.
func OpenArchiveBytes(data []byte, opts *ReadOptions) (*Archive, error) {
	return OpenArchive(bytesReaderAt(data), int64(len(data)), opts)
}

type bytesReaderAt []byte

func (b bytesReaderAt) ReadAt(p []byte, off int64) (int, error) {
	if off < 0 {
		return 0, errors.New("nativepkg: negative offset")
	}
	if off >= int64(len(b)) {
		return 0, io.EOF
	}
	n := copy(p, b[off:])
	if n < len(p) {
		return n, io.EOF
	}
	return n, nil
}

// OpenArchiveFile opens a .dfpkg file from disk and returns the verified Archive
// alongside the underlying file closer (needed for subsequent CopyBlob calls).
func OpenArchiveFile(filePath string, opts *ReadOptions) (*Archive, io.Closer, error) {
	f, err := os.Open(filePath)
	if err != nil {
		return nil, nil, err
	}
	info, err := f.Stat()
	if err != nil {
		_ = f.Close()
		return nil, nil, err
	}
	arch, err := OpenArchive(f, info.Size(), opts)
	if err != nil {
		_ = f.Close()
		return nil, nil, err
	}
	return arch, f, nil
}

// OpenArchive executes the full .dfpkg V1 verification pipeline:
// path/symlink/duplicate entry safety, ZIP bomb & limit checks, version
// compatibility, 1:1 manifest.files[] streaming SHA-256 & byte-length checks,
// pkgschema + kdoc V1 validation, and cross-file consistency verification.
func OpenArchive(r io.ReaderAt, size int64, opts *ReadOptions) (*Archive, error) {
	if r == nil || size < 0 {
		return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "", "invalid archive reader", nil)
	}
	cfg := opts.withDefaults()

	zr, err := zip.NewReader(r, size)
	if err != nil {
		return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "", "invalid zip archive", err)
	}
	if len(zr.File) > cfg.MaxFiles {
		return nil, newPackageError(ErrCodeTransferLimit, ErrLimitExceeded, "", fmt.Sprintf("archive entry count %d exceeds max %d", len(zr.File), cfg.MaxFiles), nil)
	}

	zipEntries := make(map[string]*zip.File, len(zr.File))
	for _, f := range zr.File {
		if f.FileInfo().IsDir() || strings.HasSuffix(f.Name, "/") {
			return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, f.Name, "directory entries are not allowed in .dfpkg", nil)
		}
		if f.Mode()&os.ModeSymlink != 0 {
			return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, f.Name, "symbolic links are not allowed in .dfpkg", nil)
		}
		if !isSafeArchivePath(f.Name) {
			return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, f.Name, "unsafe archive entry path", nil)
		}
		if _, dup := zipEntries[f.Name]; dup {
			return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, f.Name, "duplicate archive entry", nil)
		}
		zipEntries[f.Name] = f
	}

	manifestFile, hasManifest := zipEntries["manifest.json"]
	if !hasManifest {
		return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "manifest.json", "missing manifest.json", nil)
	}

	manifestRawBytes, err := transfer.ReadZipEntryBounded(manifestFile, cfg.MaxMetadataBytes, cfg.MaxExpansionRatio, cfg.RatioThreshold)
	if err != nil {
		return nil, classifyZipReadErr("manifest.json", err, false)
	}

	var rawManifest any
	if err := json.Unmarshal(manifestRawBytes, &rawManifest); err != nil {
		return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "manifest.json", "malformed manifest.json", err)
	}
	manifestMap, ok := rawManifest.(map[string]any)
	if !ok {
		return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "manifest.json", "manifest.json must be a JSON object", nil)
	}

	if fmtVal, hasFmt := manifestMap["format"]; hasFmt {
		if fmtStr, ok := fmtVal.(string); ok && fmtStr != FormatName {
			return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "manifest.json", fmt.Sprintf("unexpected package format %q", fmtStr), nil)
		}
	}
	if fv, ok := asWholeNumber(manifestMap["formatVersion"]); ok && (fv < FormatVersionV1 || fv > MaxSupportedFormatVersion) {
		return nil, newPackageError(ErrCodeUnsupportedVersion, ErrUnsupportedVersion, "manifest.json", fmt.Sprintf("unsupported formatVersion %d", fv), nil)
	}
	if kv, ok := asWholeNumber(manifestMap["kdocSchemaVersion"]); ok && kv > SupportedKDocVersion {
		return nil, newPackageError(ErrCodeUnsupportedVersion, ErrUnsupportedVersion, "manifest.json", fmt.Sprintf("unsupported kdocSchemaVersion %d", kv), nil)
	}

	if verdict, issues, err := pkgschema.Validate("manifest", rawManifest); err != nil {
		return nil, newPackageError(ErrCodeValidationFailed, ErrValidationFailed, "manifest.json", err.Error(), err)
	} else if verdict != kdoc.VerdictValid {
		for _, iss := range issues {
			if iss.Code == "unsafe_path" || iss.Code == "reserved_path" || iss.Code == "duplicate_path" {
				return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "manifest.json", iss.Message, nil, issues...)
			}
		}
		return nil, newPackageError(ErrCodeValidationFailed, ErrValidationFailed, "manifest.json", issues[0].Message, nil, issues...)
	}

	manifest, err := decodeManifest(manifestMap)
	if err != nil {
		return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "manifest.json", "decode manifest.json failed", err)
	}

	// Stage 3: Verify layout whitelist & 1:1 correspondence between ZIP entries
	// (excluding manifest.json) and manifest.files[], then stream-verify SHA-256 and bytes.
	manifestFiles := make(map[string]FileEntry, len(manifest.Files))
	for _, fe := range manifest.Files {
		if _, kindOK := classifyPackagePath(fe.Path); !kindOK {
			return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, fe.Path, "unrecognized archive path layout", nil)
		}
		manifestFiles[fe.Path] = fe
		if _, exists := zipEntries[fe.Path]; !exists {
			return nil, newPackageError(ErrCodeIntegrityFailed, ErrIntegrityFailed, fe.Path, "file declared in manifest.files is missing from archive", nil)
		}
	}
	for entryPath := range zipEntries {
		if entryPath == "manifest.json" {
			continue
		}
		if _, declared := manifestFiles[entryPath]; !declared {
			return nil, newPackageError(ErrCodeIntegrityFailed, ErrIntegrityFailed, entryPath, "archive contains undeclared file missing from manifest.files", nil)
		}
	}

	// Stage 3a: Read and verify all JSON metadata entries first so per-blob
	// category caps (8 MiB for KDoc assets, 100 MiB for file documents) can be
	// applied during streaming blob verification without buffering blobs in RAM.
	jsonPayloads := make(map[string][]byte)
	declaredBlobs := make([]FileEntry, 0)
	for _, fe := range manifest.Files {
		zf := zipEntries[fe.Path]
		pathKind, _ := classifyPackagePath(fe.Path)

		if pathKind == pathKindFiles || pathKind == pathKindBoards {
			if manifest.FormatVersion == FormatVersionV1 {
				return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, fe.Path, "formatVersion 1 archive cannot contain v2 resource entries", nil)
			}
		}
		if pathKind == pathKindBlob {
			declaredBlobs = append(declaredBlobs, fe)
			continue
		}

		maxBytes := cfg.MaxMetadataBytes
		if pathKind == pathKindVariant {
			maxBytes = cfg.MaxKDocJSONBytes
		}
		data, err := transfer.ReadZipEntryBounded(zf, maxBytes, cfg.MaxExpansionRatio, cfg.RatioThreshold)
		if err != nil {
			return nil, classifyZipReadErr(fe.Path, err, false)
		}
		sum := sha256.Sum256(data)
		actualSHA := hex.EncodeToString(sum[:])
		if int64(len(data)) != fe.Bytes || actualSHA != fe.SHA256 {
			return nil, newPackageError(ErrCodeIntegrityFailed, ErrIntegrityFailed, fe.Path, fmt.Sprintf("file integrity check failed (bytes=%d/%d, sha=%s/%s)", len(data), fe.Bytes, actualSHA, fe.SHA256), nil)
		}
		jsonPayloads[fe.Path] = data
	}

	// Stage 4: Per-file pkgschema/kdoc validation & cross-file consistency checks.
	var spaceSnapshot *SpaceSnapshot
	spaceBytes, hasSpace := jsonPayloads["space.json"]
	switch manifest.Kind {
	case KindSpace:
		if !hasSpace {
			return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "space.json", "kind=space package missing space.json", nil)
		}
		var sp SpaceSnapshot
		if err := validateAndDecodeJSON("space", "space.json", spaceBytes, &sp); err != nil {
			return nil, err
		}
		delete(jsonPayloads, "space.json")
		_, _, _, err := validateSpaceTree(sp.Nodes, cfg.MaxTreeDepth)
		if err != nil {
			return nil, err
		}
		spaceSnapshot = &sp
	case KindDocument:
		if hasSpace {
			return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "space.json", "kind=document package cannot include space.json", nil)
		}
	}

	// Collect document & variant paths deterministically.
	docMetaPaths := make(map[string]string)
	docVariantPaths := make(map[string]map[string]string)
	for entryPath := range jsonPayloads {
		kind, _ := classifyPackagePath(entryPath)
		switch kind {
		case pathKindDocument:
			docID := parseDocumentIDFromDocPath(entryPath)
			docMetaPaths[docID] = entryPath
		case pathKindVariant:
			docID, loc := parseVariantPath(entryPath)
			if docVariantPaths[docID] == nil {
				docVariantPaths[docID] = make(map[string]string)
			}
			docVariantPaths[docID][loc] = entryPath
		}
	}

	for docID := range docVariantPaths {
		if _, ok := docMetaPaths[docID]; !ok {
			return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "documents/"+docID, "variant exists without document.json", nil)
		}
	}

	if len(docMetaPaths) > cfg.MaxDocuments {
		return nil, newPackageError(ErrCodeTransferLimit, ErrLimitExceeded, "", fmt.Sprintf("document count %d exceeds limit %d", len(docMetaPaths), cfg.MaxDocuments), nil)
	}
	if manifest.Kind == KindDocument && len(docMetaPaths) != 1 {
		return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "", fmt.Sprintf("kind=document package must contain exactly 1 document, got %d", len(docMetaPaths)), nil)
	}

	docIDs := make([]string, 0, len(docMetaPaths))
	for docID := range docMetaPaths {
		docIDs = append(docIDs, docID)
	}
	sort.Strings(docIDs)

	manifestLocaleSet := make(map[string]bool, len(manifest.Locales))
	for _, loc := range manifest.Locales {
		manifestLocaleSet[loc] = true
	}

	documents := make([]DocumentBundle, 0, len(docIDs))
	docsByID := make(map[string]DocumentBundle, len(docIDs))
	docKinds := make(map[string]DocumentKind, len(docIDs))
	totalVariants := 0
	for _, docID := range docIDs {
		docPath := docMetaPaths[docID]
		var docMeta DocumentMetadata
		if err := validateAndDecodeJSON("document", docPath, jsonPayloads[docPath], &docMeta); err != nil {
			return nil, err
		}
		delete(jsonPayloads, docPath)
		if docMeta.OriginalID != docID {
			return nil, newPackageError(ErrCodeValidationFailed, ErrValidationFailed, docPath, fmt.Sprintf("document originalId %q does not match path id %q", docMeta.OriginalID, docID), nil)
		}
		docKind := docMeta.EffectiveKind()
		if manifest.FormatVersion == FormatVersionV1 && docKind != DocumentKindKDoc {
			return nil, newPackageError(ErrCodeValidationFailed, ErrValidationFailed, docPath, fmt.Sprintf("formatVersion 1 cannot contain %s document %q", docKind, docID), nil)
		}
		docKinds[docID] = docKind

		varMap := docVariantPaths[docID]
		if docKind != DocumentKindKDoc {
			if len(varMap) > 0 {
				return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "documents/"+docID, fmt.Sprintf("%s document cannot contain locale variants", docKind), nil)
			}
			bundle := DocumentBundle{Document: docMeta}
			documents = append(documents, bundle)
			docsByID[docID] = bundle
			continue
		}

		if len(varMap) == 0 {
			return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "documents/"+docID, "document has no variants", nil)
		}
		locs := make([]string, 0, len(varMap))
		for loc := range varMap {
			locs = append(locs, loc)
		}
		sort.Strings(locs)

		variants := make([]Variant, 0, len(locs))
		for _, loc := range locs {
			varPath := varMap[loc]
			var variant Variant
			if err := validateAndDecodeJSON("variant", varPath, jsonPayloads[varPath], &variant); err != nil {
				return nil, err
			}
			delete(jsonPayloads, varPath)
			if variant.Locale != loc {
				return nil, newPackageError(ErrCodeValidationFailed, ErrValidationFailed, varPath, fmt.Sprintf("variant locale %q does not match path locale %q", variant.Locale, loc), nil)
			}
			if !manifestLocaleSet[loc] {
				return nil, newPackageError(ErrCodeValidationFailed, ErrValidationFailed, varPath, fmt.Sprintf("variant locale %q is missing from manifest.locales", loc), nil)
			}
			variants = append(variants, variant)
			totalVariants++
		}
		bundle := DocumentBundle{Document: docMeta, Variants: variants}
		documents = append(documents, bundle)
		docsByID[docID] = bundle
	}

	folderCount := 0
	if spaceSnapshot != nil {
		spaceDocIDs := make(map[string]bool)
		for _, n := range spaceSnapshot.Nodes {
			switch n.Kind {
			case NodeKindFolder:
				folderCount++
			case NodeKindDocument:
				if n.DocumentID != nil {
					spaceDocIDs[*n.DocumentID] = true
					nodeDK := n.DocumentKind
					if nodeDK == "" {
						nodeDK = DocumentKindKDoc
					}
					if actualDK, exists := docKinds[*n.DocumentID]; exists && nodeDK != actualDK {
						return nil, newPackageError(ErrCodeValidationFailed, ErrValidationFailed, "space.json", fmt.Sprintf("space node documentKind %q disagrees with document %q kind %q", nodeDK, *n.DocumentID, actualDK), nil)
					}
				}
			}
		}
		if len(spaceDocIDs) != len(docsByID) {
			return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "space.json", fmt.Sprintf("space document node count %d does not match packaged documents %d", len(spaceDocIDs), len(docsByID)), nil)
		}
		for docID := range spaceDocIDs {
			if _, ok := docsByID[docID]; !ok {
				return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "space.json", fmt.Sprintf("space references missing document %q", docID), nil)
			}
		}
	}

	assets := []AssetEntry{}
	if assetsBytes, ok := jsonPayloads["resources/assets.json"]; ok {
		if err := validateAndDecodeJSON("assets", "resources/assets.json", assetsBytes, &assets); err != nil {
			return nil, err
		}
		delete(jsonPayloads, "resources/assets.json")
	} else {
		return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "resources/assets.json", "missing resources/assets.json", nil)
	}

	drawings := []DrawingEntry{}
	if drawingsBytes, ok := jsonPayloads["resources/drawings.json"]; ok {
		if err := validateAndDecodeJSON("drawings", "resources/drawings.json", drawingsBytes, &drawings); err != nil {
			return nil, err
		}
		delete(jsonPayloads, "resources/drawings.json")
	} else {
		return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "resources/drawings.json", "missing resources/drawings.json", nil)
	}

	snippets := []SnippetEntry{}
	if snippetsBytes, ok := jsonPayloads["resources/snippets.json"]; ok {
		if err := validateAndDecodeJSON("snippets", "resources/snippets.json", snippetsBytes, &snippets); err != nil {
			return nil, err
		}
		delete(jsonPayloads, "resources/snippets.json")
	} else {
		return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "resources/snippets.json", "missing resources/snippets.json", nil)
	}

	files := []FileDocumentEntry{}
	if filesBytes, ok := jsonPayloads["resources/files.json"]; ok {
		if err := validateAndDecodeJSON("files", "resources/files.json", filesBytes, &files); err != nil {
			return nil, err
		}
		delete(jsonPayloads, "resources/files.json")
	}

	boards := []BoardDocumentEntry{}
	if boardsBytes, ok := jsonPayloads["resources/boards.json"]; ok {
		if err := validateAndDecodeJSON("boards", "resources/boards.json", boardsBytes, &boards); err != nil {
			return nil, err
		}
		delete(jsonPayloads, "resources/boards.json")
	}

	// Build per-blob streaming size caps from validated manifests before reading blobs.
	blobMaxBytes := make(map[string]int64, len(declaredBlobs))
	raiseCap := func(blobPath string, limit int64) {
		if limit > blobMaxBytes[blobPath] {
			blobMaxBytes[blobPath] = limit
		}
	}
	for _, a := range assets {
		if a.ByteSize > cfg.MaxAssetBytes {
			return nil, newPackageError(ErrCodeAssetTooLarge, ErrAssetTooLarge, a.BlobPath, fmt.Sprintf("asset %q exceeds max size %d", a.OriginalID, cfg.MaxAssetBytes), nil)
		}
		raiseCap(a.BlobPath, cfg.MaxAssetBytes)
	}
	for _, d := range drawings {
		if d.SchemaBytes > cfg.MaxDrawingSchemaBytes {
			return nil, newPackageError(ErrCodeAssetTooLarge, ErrAssetTooLarge, d.SchemaBlobPath, fmt.Sprintf("drawing %q schema exceeds max size %d", d.OriginalID, cfg.MaxDrawingSchemaBytes), nil)
		}
		if d.SVGBytes > cfg.MaxDrawingSVGBytes {
			return nil, newPackageError(ErrCodeAssetTooLarge, ErrAssetTooLarge, d.SVGBlobPath, fmt.Sprintf("drawing %q svg exceeds max size %d", d.OriginalID, cfg.MaxDrawingSVGBytes), nil)
		}
		raiseCap(d.SchemaBlobPath, cfg.MaxDrawingSchemaBytes)
		raiseCap(d.SVGBlobPath, cfg.MaxDrawingSVGBytes)
		if d.PNGBlobPath != nil && d.PNGBytes != nil {
			if *d.PNGBytes > cfg.MaxDrawingPNGBytes {
				return nil, newPackageError(ErrCodeAssetTooLarge, ErrAssetTooLarge, *d.PNGBlobPath, fmt.Sprintf("drawing %q png exceeds max size %d", d.OriginalID, cfg.MaxDrawingPNGBytes), nil)
			}
			raiseCap(*d.PNGBlobPath, cfg.MaxDrawingPNGBytes)
		}
	}
	fileByDocID := make(map[string]FileDocumentEntry, len(files))
	for _, f := range files {
		if docKinds[f.DocumentID] != DocumentKindFile {
			return nil, newPackageError(ErrCodeValidationFailed, ErrValidationFailed, "resources/files.json", fmt.Sprintf("file entry %q does not match a file document", f.DocumentID), nil)
		}
		if f.ByteSize > cfg.MaxFileBytes {
			return nil, newPackageError(ErrCodeAssetTooLarge, ErrAssetTooLarge, f.BlobPath, fmt.Sprintf("file %q exceeds max size %d", f.DocumentID, cfg.MaxFileBytes), nil)
		}
		fileByDocID[f.DocumentID] = f
		raiseCap(f.BlobPath, cfg.MaxFileBytes)
	}
	boardByDocID := make(map[string]BoardDocumentEntry, len(boards))
	for _, b := range boards {
		if docKinds[b.DocumentID] != DocumentKindBoard {
			return nil, newPackageError(ErrCodeValidationFailed, ErrValidationFailed, "resources/boards.json", fmt.Sprintf("board entry %q does not match a board document", b.DocumentID), nil)
		}
		if b.SchemaBytes > cfg.MaxDrawingSchemaBytes {
			return nil, newPackageError(ErrCodeAssetTooLarge, ErrAssetTooLarge, b.SchemaBlobPath, fmt.Sprintf("board %q schema exceeds max size %d", b.DocumentID, cfg.MaxDrawingSchemaBytes), nil)
		}
		if b.SVGBytes > cfg.MaxDrawingSVGBytes {
			return nil, newPackageError(ErrCodeAssetTooLarge, ErrAssetTooLarge, b.SVGBlobPath, fmt.Sprintf("board %q svg exceeds max size %d", b.DocumentID, cfg.MaxDrawingSVGBytes), nil)
		}
		raiseCap(b.SchemaBlobPath, cfg.MaxDrawingSchemaBytes)
		raiseCap(b.SVGBlobPath, cfg.MaxDrawingSVGBytes)
		if b.PNGBlobPath != nil && b.PNGBytes != nil {
			if *b.PNGBytes > cfg.MaxDrawingPNGBytes {
				return nil, newPackageError(ErrCodeAssetTooLarge, ErrAssetTooLarge, *b.PNGBlobPath, fmt.Sprintf("board %q png exceeds max size %d", b.DocumentID, cfg.MaxDrawingPNGBytes), nil)
			}
			raiseCap(*b.PNGBlobPath, cfg.MaxDrawingPNGBytes)
		}
		boardByDocID[b.DocumentID] = b
	}

	for docID, kind := range docKinds {
		if kind == DocumentKindFile {
			if _, ok := fileByDocID[docID]; !ok {
				return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "resources/files.json", fmt.Sprintf("file document %q missing entry in resources/files.json", docID), nil)
			}
		}
		if kind == DocumentKindBoard {
			if _, ok := boardByDocID[docID]; !ok {
				return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, "resources/boards.json", fmt.Sprintf("board document %q missing entry in resources/boards.json", docID), nil)
			}
		}
	}

	// Stage 3b: Stream-verify every declared blob against its category cap,
	// ZIP bomb guard, exact byte count, and SHA-256.
	blobEntries := make(map[string]FileEntry, len(declaredBlobs))
	for _, fe := range declaredBlobs {
		capBytes, referenced := blobMaxBytes[fe.Path]
		if !referenced {
			return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, fe.Path, "unreferenced orphan blob in archive", nil)
		}
		zf := zipEntries[fe.Path]
		hasher := sha256.New()
		written, err := transfer.CopyZipEntryBounded(hasher, zf, capBytes, cfg.MaxExpansionRatio, cfg.RatioThreshold)
		if err != nil {
			return nil, classifyZipReadErr(fe.Path, err, true)
		}
		actualSHA := hex.EncodeToString(hasher.Sum(nil))
		declaredBlobSHA := strings.TrimPrefix(fe.Path, "blobs/")
		if written != fe.Bytes || actualSHA != fe.SHA256 || actualSHA != declaredBlobSHA {
			return nil, newPackageError(ErrCodeIntegrityFailed, ErrIntegrityFailed, fe.Path, fmt.Sprintf("blob integrity check failed (bytes=%d/%d, sha=%s/%s)", written, fe.Bytes, actualSHA, fe.SHA256), nil)
		}
		blobEntries[fe.Path] = fe
	}

	referencedBlobs := make(map[string]bool)
	assetIDs := make(map[string]bool, len(assets))
	for _, a := range assets {
		assetIDs[a.OriginalID] = true
		if err := verifyBlobEntryMatch(blobEntries, a.BlobPath, a.SHA256, a.ByteSize); err != nil {
			return nil, err
		}
		referencedBlobs[a.BlobPath] = true
	}

	if spaceSnapshot != nil && spaceSnapshot.Space.CoverImageAssetID != nil {
		if !assetIDs[*spaceSnapshot.Space.CoverImageAssetID] {
			return nil, newPackageError(ErrCodeValidationFailed, ErrValidationFailed, "space.json", fmt.Sprintf("coverImageAssetId %q missing from resources/assets.json", *spaceSnapshot.Space.CoverImageAssetID), nil)
		}
	}

	for _, d := range drawings {
		if err := verifyBlobEntryMatch(blobEntries, d.SchemaBlobPath, d.SchemaSHA256, d.SchemaBytes); err != nil {
			return nil, err
		}
		if err := verifyBlobEntryMatch(blobEntries, d.SVGBlobPath, d.SVGSHA256, d.SVGBytes); err != nil {
			return nil, err
		}
		referencedBlobs[d.SchemaBlobPath] = true
		referencedBlobs[d.SVGBlobPath] = true
		if d.PNGBlobPath != nil && d.PNGSHA256 != nil && d.PNGBytes != nil {
			if err := verifyBlobEntryMatch(blobEntries, *d.PNGBlobPath, *d.PNGSHA256, *d.PNGBytes); err != nil {
				return nil, err
			}
			referencedBlobs[*d.PNGBlobPath] = true
		}
	}
	for _, f := range files {
		if err := verifyBlobEntryMatch(blobEntries, f.BlobPath, f.SHA256, f.ByteSize); err != nil {
			return nil, err
		}
		referencedBlobs[f.BlobPath] = true
	}
	for _, b := range boards {
		if err := verifyBlobEntryMatch(blobEntries, b.SchemaBlobPath, b.SchemaSHA256, b.SchemaBytes); err != nil {
			return nil, err
		}
		if err := verifyBlobEntryMatch(blobEntries, b.SVGBlobPath, b.SVGSHA256, b.SVGBytes); err != nil {
			return nil, err
		}
		referencedBlobs[b.SchemaBlobPath] = true
		referencedBlobs[b.SVGBlobPath] = true
		if b.PNGBlobPath != nil && b.PNGSHA256 != nil && b.PNGBytes != nil {
			if err := verifyBlobEntryMatch(blobEntries, *b.PNGBlobPath, *b.PNGSHA256, *b.PNGBytes); err != nil {
				return nil, err
			}
			referencedBlobs[*b.PNGBlobPath] = true
		}
	}

	for blobPath := range blobEntries {
		if !referencedBlobs[blobPath] {
			return nil, newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, blobPath, "unreferenced orphan blob in archive", nil)
		}
	}

	if manifest.Stats.DocumentCount != len(documents) ||
		manifest.Stats.VariantCount != totalVariants ||
		manifest.Stats.FolderCount != folderCount ||
		manifest.Stats.AssetCount != len(assets) ||
		manifest.Stats.DrawingCount != len(drawings) ||
		manifest.Stats.SnippetCount != len(snippets) ||
		manifest.Stats.BlobCount != len(blobEntries) ||
		manifest.Stats.FileCount != len(files) ||
		manifest.Stats.BoardCount != len(boards) {
		return nil, newPackageError(ErrCodeIntegrityFailed, ErrIntegrityFailed, "manifest.json", "manifest.stats counts do not match archive contents", nil)
	}

	return &Archive{
		Manifest:     manifest,
		Space:        spaceSnapshot,
		Documents:    documents,
		Assets:       assets,
		Drawings:     drawings,
		Snippets:     snippets,
		Files:        files,
		Boards:       boards,
		opts:         cfg,
		zipEntries:   zipEntries,
		blobEntries:  blobEntries,
		blobMaxBytes: blobMaxBytes,
		docsByID:     docsByID,
		fileByDocID:  fileByDocID,
		boardByDocID: boardByDocID,
	}, nil
}

func validateAndDecodeJSON(target, entryPath string, rawBytes []byte, out any) error {
	var generic any
	if err := json.Unmarshal(rawBytes, &generic); err != nil {
		return newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, entryPath, fmt.Sprintf("malformed JSON in %s", entryPath), err)
	}
	verdict, issues, err := pkgschema.Validate(target, generic)
	if err != nil {
		return newPackageError(ErrCodeValidationFailed, ErrValidationFailed, entryPath, err.Error(), err)
	}
	if verdict != kdoc.VerdictValid || len(issues) > 0 {
		return newPackageError(ErrCodeValidationFailed, ErrValidationFailed, entryPath, fmt.Sprintf("%s failed validation: %s", entryPath, issues[0].Message), nil, issues...)
	}
	if err := decodeValidatedPayload(generic, out); err != nil {
		return newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, entryPath, fmt.Sprintf("decode %s failed", entryPath), err)
	}
	return nil
}

func decodeValidatedPayload(generic, out any) error {
	switch dst := out.(type) {
	case *SpaceSnapshot:
		sp, err := decodeSpaceSnapshot(generic)
		if err != nil {
			return err
		}
		*dst = sp
	case *DocumentMetadata:
		doc, err := decodeDocumentMetadata(generic)
		if err != nil {
			return err
		}
		*dst = doc
	case *Variant:
		v, err := decodeVariant(generic)
		if err != nil {
			return err
		}
		*dst = v
	case *[]AssetEntry:
		items, err := decodeAssets(generic)
		if err != nil {
			return err
		}
		*dst = items
	case *[]DrawingEntry:
		items, err := decodeDrawings(generic)
		if err != nil {
			return err
		}
		*dst = items
	case *[]SnippetEntry:
		items, err := decodeSnippets(generic)
		if err != nil {
			return err
		}
		*dst = items
	case *[]FileDocumentEntry:
		items, err := decodeFiles(generic)
		if err != nil {
			return err
		}
		*dst = items
	case *[]BoardDocumentEntry:
		items, err := decodeBoards(generic)
		if err != nil {
			return err
		}
		*dst = items
	default:
		return fmt.Errorf("unsupported decode target %T", out)
	}
	return nil
}

func mapString(m map[string]any, key string) (string, error) {
	v, ok := m[key]
	if !ok || v == nil {
		return "", nil
	}
	s, ok := v.(string)
	if !ok {
		return "", fmt.Errorf("field %q must be string, got %T", key, v)
	}
	return s, nil
}

func mapStringPtr(m map[string]any, key string) (*string, error) {
	v, ok := m[key]
	if !ok || v == nil {
		return nil, nil
	}
	s, ok := v.(string)
	if !ok {
		return nil, fmt.Errorf("field %q must be string or null, got %T", key, v)
	}
	return &s, nil
}

func mapInt64(m map[string]any, key string) (int64, error) {
	v, ok := m[key]
	if !ok || v == nil {
		return 0, nil
	}
	n, ok := asWholeNumber(v)
	if !ok {
		return 0, fmt.Errorf("field %q must be integer, got %T", key, v)
	}
	return n, nil
}

func mapInt(m map[string]any, key string) (int, error) {
	n, err := mapInt64(m, key)
	if err != nil {
		return 0, err
	}
	if int64(int(n)) != n {
		return 0, fmt.Errorf("field %q overflows int: %d", key, n)
	}
	return int(n), nil
}

func mapIntPtr(m map[string]any, key string) (*int, error) {
	v, ok := m[key]
	if !ok || v == nil {
		return nil, nil
	}
	n, ok := asWholeNumber(v)
	if !ok || int64(int(n)) != n {
		return nil, fmt.Errorf("field %q must be integer or null, got %T", key, v)
	}
	iv := int(n)
	return &iv, nil
}

func mapInt64Ptr(m map[string]any, key string) (*int64, error) {
	v, ok := m[key]
	if !ok || v == nil {
		return nil, nil
	}
	n, ok := asWholeNumber(v)
	if !ok {
		return nil, fmt.Errorf("field %q must be integer or null, got %T", key, v)
	}
	return &n, nil
}

func mapStringSlice(m map[string]any, key string) ([]string, error) {
	v, ok := m[key]
	if !ok || v == nil {
		return nil, nil
	}
	arr, ok := v.([]any)
	if !ok {
		return nil, fmt.Errorf("field %q must be array, got %T", key, v)
	}
	out := make([]string, len(arr))
	for i, elem := range arr {
		s, ok := elem.(string)
		if !ok {
			return nil, fmt.Errorf("field %q[%d] must be string, got %T", key, i, elem)
		}
		out[i] = s
	}
	return out, nil
}

func mapStringMap(m map[string]any, key string) (map[string]string, error) {
	v, ok := m[key]
	if !ok || v == nil {
		return nil, nil
	}
	obj, ok := v.(map[string]any)
	if !ok {
		return nil, fmt.Errorf("field %q must be object, got %T", key, v)
	}
	out := make(map[string]string, len(obj))
	for k, elem := range obj {
		s, ok := elem.(string)
		if !ok {
			return nil, fmt.Errorf("field %q.%s must be string, got %T", key, k, elem)
		}
		out[k] = s
	}
	return out, nil
}

func mapObject(m map[string]any, key string) (map[string]any, error) {
	v, ok := m[key]
	if !ok || v == nil {
		return nil, nil
	}
	obj, ok := v.(map[string]any)
	if !ok {
		return nil, fmt.Errorf("field %q must be object, got %T", key, v)
	}
	return obj, nil
}

func decodeManifest(m map[string]any) (Manifest, error) {
	var out Manifest
	var err error
	if out.Format, err = mapString(m, "format"); err != nil {
		return out, err
	}
	if out.FormatVersion, err = mapInt(m, "formatVersion"); err != nil {
		return out, err
	}
	kindStr, err := mapString(m, "kind")
	if err != nil {
		return out, err
	}
	out.Kind = PackageKind(kindStr)
	scopeStr, err := mapString(m, "scope")
	if err != nil {
		return out, err
	}
	out.Scope = PackageScope(scopeStr)
	if out.KDocSchemaVersion, err = mapInt(m, "kdocSchemaVersion"); err != nil {
		return out, err
	}
	if out.ExportedAt, err = mapString(m, "exportedAt"); err != nil {
		return out, err
	}
	modeStr, err := mapString(m, "contentMode")
	if err != nil {
		return out, err
	}
	out.ContentMode = ContentMode(modeStr)
	if out.Locales, err = mapStringSlice(m, "locales"); err != nil {
		return out, err
	}
	if srcMap, err := mapObject(m, "source"); err != nil {
		return out, err
	} else if srcMap != nil {
		if out.Source.OrganizationID, err = mapStringPtr(srcMap, "organizationId"); err != nil {
			return out, err
		}
		if out.Source.ProjectID, err = mapStringPtr(srcMap, "projectId"); err != nil {
			return out, err
		}
		if out.Source.SpaceID, err = mapStringPtr(srcMap, "spaceId"); err != nil {
			return out, err
		}
		if out.Source.RootNodeID, err = mapStringPtr(srcMap, "rootNodeId"); err != nil {
			return out, err
		}
		if out.Source.RootDocumentID, err = mapStringPtr(srcMap, "rootDocumentId"); err != nil {
			return out, err
		}
	}
	if stMap, err := mapObject(m, "stats"); err != nil {
		return out, err
	} else if stMap != nil {
		if out.Stats.DocumentCount, err = mapInt(stMap, "documentCount"); err != nil {
			return out, err
		}
		if out.Stats.VariantCount, err = mapInt(stMap, "variantCount"); err != nil {
			return out, err
		}
		if out.Stats.FolderCount, err = mapInt(stMap, "folderCount"); err != nil {
			return out, err
		}
		if out.Stats.AssetCount, err = mapInt(stMap, "assetCount"); err != nil {
			return out, err
		}
		if out.Stats.DrawingCount, err = mapInt(stMap, "drawingCount"); err != nil {
			return out, err
		}
		if out.Stats.SnippetCount, err = mapInt(stMap, "snippetCount"); err != nil {
			return out, err
		}
		if out.Stats.BlobCount, err = mapInt(stMap, "blobCount"); err != nil {
			return out, err
		}
		if out.Stats.SkippedUnapprovedCount, err = mapInt(stMap, "skippedUnapprovedCount"); err != nil {
			return out, err
		}
		if out.Stats.FileCount, err = mapInt(stMap, "fileCount"); err != nil {
			return out, err
		}
		if out.Stats.BoardCount, err = mapInt(stMap, "boardCount"); err != nil {
			return out, err
		}
	}
	if rawFiles, ok := m["files"]; ok && rawFiles != nil {
		arr, ok := rawFiles.([]any)
		if !ok {
			return out, fmt.Errorf("field \"files\" must be array, got %T", rawFiles)
		}
		out.Files = make([]FileEntry, len(arr))
		for i, elem := range arr {
			fm, ok := elem.(map[string]any)
			if !ok {
				return out, fmt.Errorf("files[%d] must be object, got %T", i, elem)
			}
			var fe FileEntry
			if fe.Path, err = mapString(fm, "path"); err != nil {
				return out, err
			}
			if fe.SHA256, err = mapString(fm, "sha256"); err != nil {
				return out, err
			}
			if fe.Bytes, err = mapInt64(fm, "bytes"); err != nil {
				return out, err
			}
			out.Files[i] = fe
		}
	}
	if tmMap, err := mapObject(m, "templateMeta"); err != nil {
		return out, err
	} else if tmMap != nil {
		tm := &TemplateMeta{}
		if tm.Name, err = mapString(tmMap, "name"); err != nil {
			return out, err
		}
		if tm.Description, err = mapString(tmMap, "description"); err != nil {
			return out, err
		}
		if tm.Category, err = mapString(tmMap, "category"); err != nil {
			return out, err
		}
		if tm.TitlePattern, err = mapString(tmMap, "titlePattern"); err != nil {
			return out, err
		}
		out.TemplateMeta = tm
	}
	return out, nil
}

func decodeSpaceSnapshot(generic any) (SpaceSnapshot, error) {
	var out SpaceSnapshot
	m, ok := generic.(map[string]any)
	if !ok {
		return out, fmt.Errorf("space snapshot must be object, got %T", generic)
	}
	spMap, err := mapObject(m, "space")
	if err != nil {
		return out, err
	}
	if spMap != nil {
		if out.Space.OriginalID, err = mapString(spMap, "originalId"); err != nil {
			return out, err
		}
		if out.Space.Name, err = mapString(spMap, "name"); err != nil {
			return out, err
		}
		if out.Space.Slug, err = mapString(spMap, "slug"); err != nil {
			return out, err
		}
		if out.Space.Description, err = mapString(spMap, "description"); err != nil {
			return out, err
		}
		if out.Space.DefaultAudience, err = mapString(spMap, "defaultAudience"); err != nil {
			return out, err
		}
		if out.Space.DefaultLocale, err = mapStringPtr(spMap, "defaultLocale"); err != nil {
			return out, err
		}
		if out.Space.CoverImageAssetID, err = mapStringPtr(spMap, "coverImageAssetId"); err != nil {
			return out, err
		}
		if out.Space.OwnerUserID, err = mapStringPtr(spMap, "ownerUserId"); err != nil {
			return out, err
		}
		if out.Space.OwnerTeamID, err = mapStringPtr(spMap, "ownerTeamId"); err != nil {
			return out, err
		}
	}
	if rawNodes, ok := m["nodes"]; ok && rawNodes != nil {
		arr, ok := rawNodes.([]any)
		if !ok {
			return out, fmt.Errorf("field \"nodes\" must be array, got %T", rawNodes)
		}
		out.Nodes = make([]SpaceNode, len(arr))
		for i, elem := range arr {
			nm, ok := elem.(map[string]any)
			if !ok {
				return out, fmt.Errorf("nodes[%d] must be object, got %T", i, elem)
			}
			var n SpaceNode
			if n.OriginalID, err = mapString(nm, "originalId"); err != nil {
				return out, err
			}
			kindStr, err := mapString(nm, "kind")
			if err != nil {
				return out, err
			}
			n.Kind = SpaceNodeKind(kindStr)
			dkStr, err := mapString(nm, "documentKind")
			if err != nil {
				return out, err
			}
			n.DocumentKind = DocumentKind(dkStr)
			if n.ParentOriginalID, err = mapStringPtr(nm, "parentOriginalId"); err != nil {
				return out, err
			}
			if n.Position, err = mapInt(nm, "position"); err != nil {
				return out, err
			}
			if n.Name, err = mapStringPtr(nm, "name"); err != nil {
				return out, err
			}
			if n.Slug, err = mapStringPtr(nm, "slug"); err != nil {
				return out, err
			}
			if n.Labels, err = mapStringMap(nm, "labels"); err != nil {
				return out, err
			}
			if n.DocumentID, err = mapStringPtr(nm, "documentId"); err != nil {
				return out, err
			}
			out.Nodes[i] = n
		}
	}
	return out, nil
}

func decodeDocumentMetadata(generic any) (DocumentMetadata, error) {
	var out DocumentMetadata
	m, ok := generic.(map[string]any)
	if !ok {
		return out, fmt.Errorf("document metadata must be object, got %T", generic)
	}
	var err error
	if out.OriginalID, err = mapString(m, "originalId"); err != nil {
		return out, err
	}
	dkStr, err := mapString(m, "documentKind")
	if err != nil {
		return out, err
	}
	out.DocumentKind = DocumentKind(dkStr)
	if out.Description, err = mapString(m, "description"); err != nil {
		return out, err
	}
	if out.Slug, err = mapStringPtr(m, "slug"); err != nil {
		return out, err
	}
	if out.ReviewDate, err = mapStringPtr(m, "reviewDate"); err != nil {
		return out, err
	}
	if out.ExpirationDate, err = mapStringPtr(m, "expirationDate"); err != nil {
		return out, err
	}
	if out.OwnerUserID, err = mapStringPtr(m, "ownerUserId"); err != nil {
		return out, err
	}
	if out.CreatedAt, err = mapStringPtr(m, "createdAt"); err != nil {
		return out, err
	}
	if out.UpdatedAt, err = mapStringPtr(m, "updatedAt"); err != nil {
		return out, err
	}
	return out, nil
}

func decodeVariant(generic any) (Variant, error) {
	var out Variant
	m, ok := generic.(map[string]any)
	if !ok {
		return out, fmt.Errorf("variant must be object, got %T", generic)
	}
	var err error
	if out.Locale, err = mapString(m, "locale"); err != nil {
		return out, err
	}
	if out.Title, err = mapString(m, "title"); err != nil {
		return out, err
	}
	if out.Audience, err = mapString(m, "audience"); err != nil {
		return out, err
	}
	ssStr, err := mapString(m, "sourceState")
	if err != nil {
		return out, err
	}
	out.SourceState = ContentMode(ssStr)
	if out.SourceRevisionNo, err = mapIntPtr(m, "sourceRevisionNo"); err != nil {
		return out, err
	}
	if out.Body, err = mapObject(m, "body"); err != nil {
		return out, err
	}
	return out, nil
}

func decodeAssets(generic any) ([]AssetEntry, error) {
	if generic == nil {
		return nil, nil
	}
	arr, ok := generic.([]any)
	if !ok {
		return nil, fmt.Errorf("assets must be array, got %T", generic)
	}
	out := make([]AssetEntry, len(arr))
	for i, elem := range arr {
		m, ok := elem.(map[string]any)
		if !ok {
			return nil, fmt.Errorf("assets[%d] must be object, got %T", i, elem)
		}
		var a AssetEntry
		var err error
		if a.OriginalID, err = mapString(m, "originalId"); err != nil {
			return nil, err
		}
		if a.Name, err = mapString(m, "name"); err != nil {
			return nil, err
		}
		if a.MediaType, err = mapString(m, "mediaType"); err != nil {
			return nil, err
		}
		if a.ByteSize, err = mapInt64(m, "byteSize"); err != nil {
			return nil, err
		}
		if a.SHA256, err = mapString(m, "sha256"); err != nil {
			return nil, err
		}
		if a.DefaultAltText, err = mapStringPtr(m, "defaultAltText"); err != nil {
			return nil, err
		}
		if a.FolderName, err = mapStringPtr(m, "folderName"); err != nil {
			return nil, err
		}
		if a.BlobPath, err = mapString(m, "blobPath"); err != nil {
			return nil, err
		}
		out[i] = a
	}
	return out, nil
}

func decodeDrawings(generic any) ([]DrawingEntry, error) {
	if generic == nil {
		return nil, nil
	}
	arr, ok := generic.([]any)
	if !ok {
		return nil, fmt.Errorf("drawings must be array, got %T", generic)
	}
	out := make([]DrawingEntry, len(arr))
	for i, elem := range arr {
		m, ok := elem.(map[string]any)
		if !ok {
			return nil, fmt.Errorf("drawings[%d] must be object, got %T", i, elem)
		}
		var d DrawingEntry
		var err error
		if d.OriginalID, err = mapString(m, "originalId"); err != nil {
			return nil, err
		}
		if d.Version, err = mapInt(m, "version"); err != nil {
			return nil, err
		}
		if d.Title, err = mapString(m, "title"); err != nil {
			return nil, err
		}
		if d.WidthPx, err = mapInt(m, "widthPx"); err != nil {
			return nil, err
		}
		if d.HeightPx, err = mapInt(m, "heightPx"); err != nil {
			return nil, err
		}
		if d.ExtractedText, err = mapStringPtr(m, "extractedText"); err != nil {
			return nil, err
		}
		if d.SchemaSHA256, err = mapString(m, "schemaSha256"); err != nil {
			return nil, err
		}
		if d.SchemaBytes, err = mapInt64(m, "schemaBytes"); err != nil {
			return nil, err
		}
		if d.SchemaBlobPath, err = mapString(m, "schemaBlobPath"); err != nil {
			return nil, err
		}
		if d.SVGSHA256, err = mapString(m, "svgSha256"); err != nil {
			return nil, err
		}
		if d.SVGBytes, err = mapInt64(m, "svgBytes"); err != nil {
			return nil, err
		}
		if d.SVGBlobPath, err = mapString(m, "svgBlobPath"); err != nil {
			return nil, err
		}
		if d.PNGSHA256, err = mapStringPtr(m, "pngSha256"); err != nil {
			return nil, err
		}
		if d.PNGBytes, err = mapInt64Ptr(m, "pngBytes"); err != nil {
			return nil, err
		}
		if d.PNGBlobPath, err = mapStringPtr(m, "pngBlobPath"); err != nil {
			return nil, err
		}
		out[i] = d
	}
	return out, nil
}

func decodeSnippets(generic any) ([]SnippetEntry, error) {
	if generic == nil {
		return nil, nil
	}
	arr, ok := generic.([]any)
	if !ok {
		return nil, fmt.Errorf("snippets must be array, got %T", generic)
	}
	out := make([]SnippetEntry, len(arr))
	for i, elem := range arr {
		m, ok := elem.(map[string]any)
		if !ok {
			return nil, fmt.Errorf("snippets[%d] must be object, got %T", i, elem)
		}
		var s SnippetEntry
		var err error
		if s.OriginalID, err = mapString(m, "originalId"); err != nil {
			return nil, err
		}
		if s.Name, err = mapString(m, "name"); err != nil {
			return nil, err
		}
		if s.Revision, err = mapInt(m, "revision"); err != nil {
			return nil, err
		}
		if rawVars, ok := m["variants"]; ok && rawVars != nil {
			vArr, ok := rawVars.([]any)
			if !ok {
				return nil, fmt.Errorf("snippets[%d].variants must be array, got %T", i, rawVars)
			}
			s.Variants = make([]SnippetVariant, len(vArr))
			for j, vElem := range vArr {
				vm, ok := vElem.(map[string]any)
				if !ok {
					return nil, fmt.Errorf("snippets[%d].variants[%d] must be object, got %T", i, j, vElem)
				}
				var sv SnippetVariant
				if sv.Locale, err = mapString(vm, "locale"); err != nil {
					return nil, err
				}
				if sv.BodySHA256, err = mapString(vm, "bodySha256"); err != nil {
					return nil, err
				}
				if sv.Body, err = mapObject(vm, "body"); err != nil {
					return nil, err
				}
				s.Variants[j] = sv
			}
		}
		out[i] = s
	}
	return out, nil
}

func decodeFiles(generic any) ([]FileDocumentEntry, error) {
	if generic == nil {
		return nil, nil
	}
	arr, ok := generic.([]any)
	if !ok {
		return nil, fmt.Errorf("files must be array, got %T", generic)
	}
	out := make([]FileDocumentEntry, len(arr))
	for i, elem := range arr {
		m, ok := elem.(map[string]any)
		if !ok {
			return nil, fmt.Errorf("files[%d] must be object, got %T", i, elem)
		}
		var f FileDocumentEntry
		var err error
		if f.DocumentID, err = mapString(m, "documentId"); err != nil {
			return nil, err
		}
		if f.Title, err = mapString(m, "title"); err != nil {
			return nil, err
		}
		if f.OriginalFilename, err = mapString(m, "originalFilename"); err != nil {
			return nil, err
		}
		if f.Extension, err = mapString(m, "extension"); err != nil {
			return nil, err
		}
		if f.DeclaredMediaType, err = mapString(m, "declaredMediaType"); err != nil {
			return nil, err
		}
		if f.MediaType, err = mapString(m, "mediaType"); err != nil {
			return nil, err
		}
		if f.ByteSize, err = mapInt64(m, "byteSize"); err != nil {
			return nil, err
		}
		if f.SHA256, err = mapString(m, "sha256"); err != nil {
			return nil, err
		}
		if f.Note, err = mapStringPtr(m, "note"); err != nil {
			return nil, err
		}
		if f.BlobPath, err = mapString(m, "blobPath"); err != nil {
			return nil, err
		}
		ssStr, err := mapString(m, "sourceState")
		if err != nil {
			return nil, err
		}
		f.SourceState = ContentMode(ssStr)
		if f.SourceVersion, err = mapInt(m, "sourceVersion"); err != nil {
			return nil, err
		}
		out[i] = f
	}
	return out, nil
}

func decodeBoards(generic any) ([]BoardDocumentEntry, error) {
	if generic == nil {
		return nil, nil
	}
	arr, ok := generic.([]any)
	if !ok {
		return nil, fmt.Errorf("boards must be array, got %T", generic)
	}
	out := make([]BoardDocumentEntry, len(arr))
	for i, elem := range arr {
		m, ok := elem.(map[string]any)
		if !ok {
			return nil, fmt.Errorf("boards[%d] must be object, got %T", i, elem)
		}
		var b BoardDocumentEntry
		var err error
		if b.DocumentID, err = mapString(m, "documentId"); err != nil {
			return nil, err
		}
		if b.Title, err = mapString(m, "title"); err != nil {
			return nil, err
		}
		ssStr, err := mapString(m, "sourceState")
		if err != nil {
			return nil, err
		}
		b.SourceState = ContentMode(ssStr)
		if b.SourceVersion, err = mapIntPtr(m, "sourceVersion"); err != nil {
			return nil, err
		}
		if b.Note, err = mapStringPtr(m, "note"); err != nil {
			return nil, err
		}
		if b.WidthPx, err = mapInt(m, "widthPx"); err != nil {
			return nil, err
		}
		if b.HeightPx, err = mapInt(m, "heightPx"); err != nil {
			return nil, err
		}
		if b.ExtractedText, err = mapStringPtr(m, "extractedText"); err != nil {
			return nil, err
		}
		if b.SchemaSHA256, err = mapString(m, "schemaSha256"); err != nil {
			return nil, err
		}
		if b.SchemaBytes, err = mapInt64(m, "schemaBytes"); err != nil {
			return nil, err
		}
		if b.SchemaBlobPath, err = mapString(m, "schemaBlobPath"); err != nil {
			return nil, err
		}
		if b.SVGSHA256, err = mapString(m, "svgSha256"); err != nil {
			return nil, err
		}
		if b.SVGBytes, err = mapInt64(m, "svgBytes"); err != nil {
			return nil, err
		}
		if b.SVGBlobPath, err = mapString(m, "svgBlobPath"); err != nil {
			return nil, err
		}
		if b.PNGSHA256, err = mapStringPtr(m, "pngSha256"); err != nil {
			return nil, err
		}
		if b.PNGBytes, err = mapInt64Ptr(m, "pngBytes"); err != nil {
			return nil, err
		}
		if b.PNGBlobPath, err = mapStringPtr(m, "pngBlobPath"); err != nil {
			return nil, err
		}
		out[i] = b
	}
	return out, nil
}

func verifyBlobEntryMatch(blobs map[string]FileEntry, blobPath, expectedSHA string, expectedBytes int64) error {
	fe, ok := blobs[blobPath]
	if !ok {
		return newPackageError(ErrCodeIntegrityFailed, ErrIntegrityFailed, blobPath, fmt.Sprintf("missing referenced blob %s", blobPath), nil)
	}
	if fe.SHA256 != expectedSHA || fe.Bytes != expectedBytes {
		return newPackageError(ErrCodeIntegrityFailed, ErrIntegrityFailed, blobPath, fmt.Sprintf("blob %s metadata mismatch", blobPath), nil)
	}
	return nil
}

func classifyZipReadErr(entryPath string, err error, isAsset bool) error {
	if errors.Is(err, transfer.ErrZipExpansionTooLarge) {
		return newPackageError(ErrCodeTransferLimit, ErrLimitExceeded, entryPath, "zip entry exceeds max expansion ratio", err)
	}
	if errors.Is(err, transfer.ErrZipEntryTooLarge) {
		if isAsset {
			return newPackageError(ErrCodeAssetTooLarge, ErrAssetTooLarge, entryPath, "asset exceeds max size limit", err)
		}
		return newPackageError(ErrCodeValidationFailed, ErrValidationFailed, entryPath, "entry exceeds max size limit", err)
	}
	return newPackageError(ErrCodeInvalidStructure, ErrInvalidStructure, entryPath, "failed to read zip entry", err)
}

func asWholeNumber(v any) (int64, bool) {
	f, ok := v.(float64)
	if !ok {
		return 0, false
	}
	if f != float64(int64(f)) {
		return 0, false
	}
	return int64(f), true
}

func isSafeArchivePath(p string) bool {
	if p == "" || strings.HasPrefix(p, "/") || strings.Contains(p, "\\") || strings.HasSuffix(p, "/") {
		return false
	}
	for _, r := range p {
		if r < 0x20 || r == 0x7f {
			return false
		}
	}
	for _, seg := range strings.Split(p, "/") {
		if seg == "" || seg == "." || seg == ".." || !safeSegmentRegexp.MatchString(seg) {
			return false
		}
	}
	return true
}

type packagePathKind int

const (
	pathKindSpace packagePathKind = iota + 1
	pathKindDocument
	pathKindVariant
	pathKindAssets
	pathKindDrawings
	pathKindSnippets
	pathKindFiles
	pathKindBoards
	pathKindBlob
)

func classifyPackagePath(p string) (packagePathKind, bool) {
	switch p {
	case "space.json":
		return pathKindSpace, true
	case "resources/assets.json":
		return pathKindAssets, true
	case "resources/drawings.json":
		return pathKindDrawings, true
	case "resources/snippets.json":
		return pathKindSnippets, true
	case "resources/files.json":
		return pathKindFiles, true
	case "resources/boards.json":
		return pathKindBoards, true
	}
	if strings.HasPrefix(p, "blobs/") {
		sha := strings.TrimPrefix(p, "blobs/")
		if sha256HexPattern.MatchString(sha) {
			return pathKindBlob, true
		}
		return 0, false
	}
	if strings.HasPrefix(p, "documents/") {
		parts := strings.Split(p, "/")
		if len(parts) == 3 && idPattern.MatchString(parts[1]) && parts[2] == "document.json" {
			return pathKindDocument, true
		}
		if len(parts) == 4 && idPattern.MatchString(parts[1]) && parts[2] == "variants" && strings.HasSuffix(parts[3], ".json") {
			loc := strings.TrimSuffix(parts[3], ".json")
			if localePattern.MatchString(loc) {
				return pathKindVariant, true
			}
		}
	}
	return 0, false
}

func parseDocumentIDFromDocPath(p string) string {
	parts := strings.Split(p, "/")
	if len(parts) >= 2 {
		return parts[1]
	}
	return ""
}

func parseVariantPath(p string) (string, string) {
	parts := strings.Split(p, "/")
	if len(parts) == 4 {
		return parts[1], strings.TrimSuffix(parts[3], ".json")
	}
	return "", ""
}
