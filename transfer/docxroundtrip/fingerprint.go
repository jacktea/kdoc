package docxroundtrip

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"image"
	_ "image/gif"
	_ "image/jpeg"
	_ "image/png"
	"sort"
	"strconv"
	"strings"

	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/internal/imgfp"
	_ "golang.org/x/image/webp"
)

// ComputeAssetFingerprint computes a pure-Go (zero CGO) SHA-256 digest, image dimensions,
// and 64-bit difference hash (dHash) hex string for round-trip image deduplication.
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
		if rgba, err := imgfp.RasterizeSVGToRGBA(data); err == nil {
			b := rgba.Bounds()
			if imgfp.WithinDecodeLimits(b.Dx(), b.Dy()) {
				fp.DHash = imgfp.ComputeDHashHex(rgba)
			}
		}
		return fp
	}
	if strings.HasPrefix(fp.MimeType, "image/") {
		if cfg, _, err := image.DecodeConfig(bytes.NewReader(data)); err == nil {
			fp.Width, fp.Height = cfg.Width, cfg.Height
			if imgfp.WithinDecodeLimits(cfg.Width, cfg.Height) {
				if img, _, err := image.Decode(bytes.NewReader(data)); err == nil {
					b := img.Bounds()
					fp.Width, fp.Height = b.Dx(), b.Dy()
					fp.DHash = imgfp.ComputeDHashHex(img)
				}
			}
		}
	}
	return fp
}

// DHashHammingDistance returns the bit distance between two 16-hex-char 64-bit dHashes.
func DHashHammingDistance(a, b string) (int, error) {
	if len(a) != 16 || len(b) != 16 {
		return 0, fmt.Errorf("docxroundtrip: dHash must be 16 hex chars, got %q and %q", a, b)
	}
	va, err := strconv.ParseUint(a, 16, 64)
	if err != nil {
		return 0, err
	}
	vb, err := strconv.ParseUint(b, 16, 64)
	if err != nil {
		return 0, err
	}
	x := va ^ vb
	dist := 0
	for x != 0 {
		x &= x - 1
		dist++
	}
	return dist, nil
}

// MatchAssetFingerprint matches raw media bytes against ExportSnapshot.AssetFingerprints
// first by exact SHA-256 digest and then by image dimensions (tolerance <=4px) plus 64-bit
// perceptual dHash (Hamming distance <=4).
func MatchAssetFingerprint(data []byte, mimeType string, known map[string]AssetFingerprint) (assetID string, matched bool, method string) {
	if len(data) == 0 || len(known) == 0 {
		return "", false, ""
	}
	fp := ComputeAssetFingerprint(data, mimeType)
	keys := make([]string, 0, len(known))
	for k := range known {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, id := range keys {
		k := known[id]
		if k.SHA256 != "" && k.SHA256 == fp.SHA256 {
			return id, true, "sha256"
		}
	}
	if fp.DHash == "" {
		return "", false, ""
	}
	bestID := ""
	bestDist := 5
	bestDimPenalty := 1 << 30
	for _, id := range keys {
		k := known[id]
		if k.DHash == "" {
			continue
		}
		dimPenalty := 0
		if k.Width > 0 && fp.Width > 0 {
			dw := absInt(k.Width - fp.Width)
			if dw > 4 {
				continue
			}
			dimPenalty += dw
		}
		if k.Height > 0 && fp.Height > 0 {
			dh := absInt(k.Height - fp.Height)
			if dh > 4 {
				continue
			}
			dimPenalty += dh
		}
		d, err := DHashHammingDistance(fp.DHash, k.DHash)
		if err != nil || d > 4 {
			continue
		}
		if d < bestDist || (d == bestDist && dimPenalty < bestDimPenalty) {
			bestDist = d
			bestDimPenalty = dimPenalty
			bestID = id
		}
	}
	if bestID != "" {
		return bestID, true, "dhash"
	}
	return "", false, ""
}
