package reqif

import (
	"archive/zip"
	"bytes"
	"errors"
	"fmt"
	"os"
	"path"
	"sort"
	"strings"
	"time"

	"github.com/jacktea/kdoc/transfer"
)

const (
	// DefaultMaxPackageCompressedBytes limits raw .reqifz size (50 MiB).
	DefaultMaxPackageCompressedBytes int64 = 50 << 20
	// DefaultMaxPackageUncompressedBytes limits total uncompressed bytes inside .reqifz (200 MiB).
	DefaultMaxPackageUncompressedBytes int64 = 200 << 20
	// DefaultMaxPackageEntries limits total archive entries in a .reqifz package.
	DefaultMaxPackageEntries = 2000
	// DefaultMaxPackageExpansionRatio limits per-entry decompression expansion ratio.
	DefaultMaxPackageExpansionRatio = 20
)

var (
	// ErrUnsafeArchivePath indicates a zip entry path that escapes the archive root.
	ErrUnsafeArchivePath = errors.New("transfer/reqif: unsafe archive entry path")
	// ErrUnsafeMediaPath indicates an XHTML <xhtml:object data="..."> path traversal or absolute path.
	ErrUnsafeMediaPath = errors.New("transfer/reqif: unsafe media path")
	// ErrZipBomb indicates an archive entry exceeded uncompressed size or expansion ratio limits.
	ErrZipBomb = errors.New("transfer/reqif: archive exceeds decompression safety limits")

	deterministicZipModTime = time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)
)

// Package represents an unpacked .reqif or .reqifz ReqIF exchange bundle.
type Package struct {
	ReqIFName           string
	Document            *Document
	AdditionalDocuments map[string]*Document
	Files               map[string][]byte
}

// ReadPackageOptions configures .reqif/.reqifz parsing and decompression bounds.
type ReadPackageOptions struct {
	MaxCompressedBytes   int64
	MaxUncompressedBytes int64
	MaxEntries           int
	MaxExpansionRatio    int
	XMLOptions           DecodeOptions
}

func (o ReadPackageOptions) withDefaults() ReadPackageOptions {
	if o.MaxCompressedBytes <= 0 {
		o.MaxCompressedBytes = DefaultMaxPackageCompressedBytes
	}
	if o.MaxUncompressedBytes <= 0 {
		o.MaxUncompressedBytes = DefaultMaxPackageUncompressedBytes
	}
	if o.MaxEntries <= 0 {
		o.MaxEntries = DefaultMaxPackageEntries
	}
	if o.MaxExpansionRatio <= 0 {
		o.MaxExpansionRatio = DefaultMaxPackageExpansionRatio
	}
	o.XMLOptions = o.XMLOptions.withDefaults()
	return o
}

// IsZipArchive reports whether data begins with a ZIP local header or empty archive signature.
func IsZipArchive(data []byte) bool {
	return len(data) >= 4 &&
		((data[0] == 'P' && data[1] == 'K' && data[2] == 0x03 && data[3] == 0x04) ||
			(data[0] == 'P' && data[1] == 'K' && data[2] == 0x05 && data[3] == 0x06))
}

// ReadPackage reads either a standalone .reqif XML payload or a .reqifz ZIP package,
// enforcing symlink, path-traversal, XXE, and Zip-Bomb protections.
func ReadPackage(data []byte, opts ReadPackageOptions) (*Package, error) {
	opts = opts.withDefaults()
	if !IsZipArchive(data) {
		doc, err := DecodeXML(data, opts.XMLOptions)
		if err != nil {
			return nil, err
		}
		return &Package{
			ReqIFName: "document.reqif",
			Document:  doc,
			Files:     map[string][]byte{},
		}, nil
	}

	if int64(len(data)) > opts.MaxCompressedBytes {
		return nil, fmt.Errorf("%w: compressed size %d exceeds limit %d", ErrZipBomb, len(data), opts.MaxCompressedBytes)
	}
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		return nil, fmt.Errorf("%w: invalid zip archive: %v", ErrInvalidReqIF, err)
	}
	if len(zr.File) > opts.MaxEntries {
		return nil, fmt.Errorf("%w: entry count %d exceeds limit %d", ErrZipBomb, len(zr.File), opts.MaxEntries)
	}

	rawEntries := make(map[string][]byte, len(zr.File))
	var reqifNames []string
	var totalUncompressed int64

	for _, f := range zr.File {
		if f.Mode()&os.ModeSymlink != 0 {
			return nil, fmt.Errorf("%w: symlink entry %q forbidden", ErrUnsafeArchivePath, f.Name)
		}
		if f.FileInfo().IsDir() || strings.HasSuffix(f.Name, "/") {
			if _, err := validateArchivePath(strings.TrimSuffix(f.Name, "/")); err != nil && strings.TrimSuffix(f.Name, "/") != "" {
				return nil, err
			}
			continue
		}
		clean, err := validateArchivePath(f.Name)
		if err != nil {
			return nil, err
		}
		remaining := opts.MaxUncompressedBytes - totalUncompressed
		if remaining < 0 {
			remaining = 0
		}
		entryBytes, err := transfer.ReadZipEntryBounded(f, remaining, opts.MaxExpansionRatio, transfer.ZipBombRatioThreshold)
		if err != nil {
			if errors.Is(err, transfer.ErrZipEntryTooLarge) || errors.Is(err, transfer.ErrZipExpansionTooLarge) {
				return nil, fmt.Errorf("%w: %v", ErrZipBomb, err)
			}
			return nil, fmt.Errorf("%w: read %q: %v", ErrInvalidReqIF, clean, err)
		}
		totalUncompressed += int64(len(entryBytes))
		rawEntries[clean] = entryBytes
		if strings.HasSuffix(strings.ToLower(clean), ".reqif") {
			reqifNames = append(reqifNames, clean)
		}
	}

	if len(reqifNames) == 0 {
		return nil, fmt.Errorf("%w: archive contains no .reqif entry", ErrInvalidReqIF)
	}
	sort.Strings(reqifNames)

	pkg := &Package{
		ReqIFName:           reqifNames[0],
		AdditionalDocuments: make(map[string]*Document),
		Files:               make(map[string][]byte),
	}
	for i, name := range reqifNames {
		doc, err := DecodeXML(rawEntries[name], opts.XMLOptions)
		if err != nil {
			return nil, fmt.Errorf("decode %s: %w", name, err)
		}
		if i == 0 {
			pkg.Document = doc
		} else {
			pkg.AdditionalDocuments[name] = doc
		}
		delete(rawEntries, name)
	}
	for k, v := range rawEntries {
		pkg.Files[k] = v
	}
	return pkg, nil
}

// WriteReqIF serializes a Document as standalone .reqif XML bytes.
func WriteReqIF(doc *Document, opts EncodeOptions) ([]byte, error) {
	return EncodeXML(doc, opts)
}

// WriteReqIFZ serializes a Package into a deterministic .reqifz ZIP archive.
func WriteReqIFZ(pkg *Package, opts EncodeOptions) ([]byte, error) {
	if pkg == nil || pkg.Document == nil {
		return nil, fmt.Errorf("%w: nil package or document", ErrInvalidReqIF)
	}
	reqifName := strings.TrimSpace(pkg.ReqIFName)
	if reqifName == "" {
		reqifName = "document.reqif"
	}
	if !strings.HasSuffix(strings.ToLower(reqifName), ".reqif") {
		reqifName += ".reqif"
	}
	cleanMain, err := validateArchivePath(reqifName)
	if err != nil {
		return nil, err
	}
	mainXML, err := EncodeXML(pkg.Document, opts)
	if err != nil {
		return nil, err
	}

	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	if err := writeDeterministicZipEntry(zw, cleanMain, mainXML); err != nil {
		_ = zw.Close()
		return nil, err
	}

	if len(pkg.AdditionalDocuments) > 0 {
		names := make([]string, 0, len(pkg.AdditionalDocuments))
		for k := range pkg.AdditionalDocuments {
			names = append(names, k)
		}
		sort.Strings(names)
		for _, rawName := range names {
			cleanName, err := validateArchivePath(rawName)
			if err != nil {
				_ = zw.Close()
				return nil, err
			}
			if cleanName == cleanMain {
				continue
			}
			xmlBytes, err := EncodeXML(pkg.AdditionalDocuments[rawName], opts)
			if err != nil {
				_ = zw.Close()
				return nil, err
			}
			if err := writeDeterministicZipEntry(zw, cleanName, xmlBytes); err != nil {
				_ = zw.Close()
				return nil, err
			}
		}
	}

	if len(pkg.Files) > 0 {
		fileNames := make([]string, 0, len(pkg.Files))
		for k := range pkg.Files {
			fileNames = append(fileNames, k)
		}
		sort.Strings(fileNames)
		for _, rawName := range fileNames {
			cleanName, err := validateArchivePath(rawName)
			if err != nil {
				_ = zw.Close()
				return nil, err
			}
			if err := writeDeterministicZipEntry(zw, cleanName, pkg.Files[rawName]); err != nil {
				_ = zw.Close()
				return nil, err
			}
		}
	}

	if err := zw.Close(); err != nil {
		return nil, err
	}
	return buf.Bytes(), nil
}

func writeDeterministicZipEntry(zw *zip.Writer, name string, data []byte) error {
	hdr := &zip.FileHeader{
		Name:     name,
		Method:   zip.Deflate,
		Modified: deterministicZipModTime,
	}
	w, err := zw.CreateHeader(hdr)
	if err != nil {
		return err
	}
	_, err = w.Write(data)
	return err
}

func validateArchivePath(raw string) (string, error) {
	if raw == "" || strings.ContainsRune(raw, 0) {
		return "", fmt.Errorf("%w: empty or NUL path", ErrUnsafeArchivePath)
	}
	if strings.HasPrefix(raw, "/") || strings.HasPrefix(raw, "\\") {
		return "", fmt.Errorf("%w: absolute path %q forbidden", ErrUnsafeArchivePath, raw)
	}
	if strings.Contains(raw, ":") {
		return "", fmt.Errorf("%w: drive/scheme prefix in %q forbidden", ErrUnsafeArchivePath, raw)
	}
	normalized := strings.ReplaceAll(raw, "\\", "/")
	for _, seg := range strings.Split(normalized, "/") {
		if seg == "" || seg == "." || seg == ".." {
			return "", fmt.Errorf("%w: illegal path segment in %q", ErrUnsafeArchivePath, raw)
		}
	}
	return normalized, nil
}

// isExternalMediaURI reports whether ref specifies a URL scheme (http/https/data/javascript/file/etc.).
func isExternalMediaURI(ref string) bool {
	lower := strings.ToLower(strings.TrimSpace(ref))
	for _, prefix := range []string{"http:", "https:", "data:", "javascript:", "vbscript:", "file:", "ftp:", "//"} {
		if strings.HasPrefix(lower, prefix) {
			return true
		}
	}
	return false
}

// ResolveMediaPath validates an <xhtml:object data="..."> relative path against
// baseReqIFPath inside a .reqifz archive, rejecting path traversal, backslashes,
// absolute paths, and external URIs.
func ResolveMediaPath(baseReqIFPath, ref string) (string, error) {
	trimmed := strings.TrimSpace(ref)
	if trimmed == "" {
		return "", fmt.Errorf("%w: empty media path", ErrUnsafeMediaPath)
	}
	if strings.ContainsRune(trimmed, 0) {
		return "", fmt.Errorf("%w: NUL byte in media path", ErrUnsafeMediaPath)
	}
	if isExternalMediaURI(trimmed) {
		return "", fmt.Errorf("%w: external URI %q forbidden", ErrUnsafeMediaPath, trimmed)
	}
	if strings.HasPrefix(trimmed, "/") || strings.HasPrefix(trimmed, "\\") {
		return "", fmt.Errorf("%w: absolute path %q forbidden", ErrUnsafeMediaPath, trimmed)
	}
	if strings.Contains(trimmed, "\\") || strings.Contains(trimmed, ":") {
		return "", fmt.Errorf("%w: illegal separator or drive prefix in %q", ErrUnsafeMediaPath, trimmed)
	}
	for _, seg := range strings.Split(trimmed, "/") {
		if seg == ".." || seg == "" || seg == "." {
			return "", fmt.Errorf("%w: traversal segment in %q", ErrUnsafeMediaPath, trimmed)
		}
	}

	dir := ""
	if baseReqIFPath != "" {
		cleanBase := path.Clean(strings.ReplaceAll(baseReqIFPath, "\\", "/"))
		if d := path.Dir(cleanBase); d != "." && d != "/" {
			dir = d
		}
	}
	joined := path.Clean(path.Join(dir, trimmed))
	if joined == "." || joined == "" || strings.HasPrefix(joined, "/") || strings.HasPrefix(joined, "..") || strings.Contains(joined, "/../") {
		return "", fmt.Errorf("%w: resolved path %q escapes archive root", ErrUnsafeMediaPath, trimmed)
	}
	return joined, nil
}

// SanitizeMediaFilename restricts a media filename strictly to [A-Za-z0-9._-]
// suitable for .reqifz files/* entries.
func SanitizeMediaFilename(raw, fallbackStem, fallbackExt string) string {
	base := path.Base(strings.ReplaceAll(strings.TrimSpace(raw), "\\", "/"))
	ext := path.Ext(base)
	stem := strings.TrimSuffix(base, ext)
	cleanExt := sanitizeASCIIExt(ext)
	if cleanExt == "" {
		cleanExt = sanitizeASCIIExt(fallbackExt)
	}
	cleanStem := sanitizeASCIIStem(stem)
	if cleanStem == "" {
		cleanStem = sanitizeASCIIStem(fallbackStem)
	}
	if cleanStem == "" {
		cleanStem = "asset"
	}
	const maxLen = 96
	if len(cleanStem)+len(cleanExt) > maxLen {
		maxStem := maxLen - len(cleanExt)
		if maxStem < 1 {
			maxStem = 1
		}
		cleanStem = strings.TrimRight(cleanStem[:maxStem], "._-")
		if cleanStem == "" {
			cleanStem = "asset"
		}
	}
	return cleanStem + cleanExt
}

func sanitizeASCIIStem(s string) string {
	var b strings.Builder
	for i := 0; i < len(s); i++ {
		c := s[i]
		if (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '-' || c == '.' {
			b.WriteByte(c)
		} else {
			b.WriteByte('_')
		}
	}
	out := strings.Trim(b.String(), "._-")
	for strings.Contains(out, "..") {
		out = strings.ReplaceAll(out, "..", ".")
	}
	switch strings.ToUpper(out) {
	case "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "LPT1", "LPT2", "LPT3", "LPT4":
		out += "_"
	}
	return out
}

func sanitizeASCIIExt(ext string) string {
	e := strings.TrimSpace(strings.ToLower(ext))
	if e == "" || e == "." {
		return ""
	}
	if !strings.HasPrefix(e, ".") {
		e = "." + e
	}
	var b strings.Builder
	b.WriteByte('.')
	for i := 1; i < len(e); i++ {
		c := e[i]
		if (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') {
			b.WriteByte(c)
		}
	}
	if b.Len() <= 1 {
		return ""
	}
	return b.String()
}
