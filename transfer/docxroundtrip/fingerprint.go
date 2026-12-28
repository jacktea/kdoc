package docxroundtrip

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"image"
	_ "image/gif"
	_ "image/jpeg"
	"image/png"
	"sort"
	"strconv"
	"strings"

	"github.com/jacktea/kdoc/transfer"
	"github.com/srwiley/oksvg"
	"github.com/srwiley/rasterx"
	_ "golang.org/x/image/webp"
)

const (
	maxDecodeDimension = 16384
	maxDecodePixels    = int64(25_000_000)
	maxSVGRasterEdge   = 1200
)

func withinDecodeLimits(w, h int) bool {
	return w > 0 && h > 0 && w <= maxDecodeDimension && h <= maxDecodeDimension && int64(w)*int64(h) <= maxDecodePixels
}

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
		if pngBytes, err := rasterizeSVG(data); err == nil {
			if cfg, _, err := image.DecodeConfig(bytes.NewReader(pngBytes)); err == nil && withinDecodeLimits(cfg.Width, cfg.Height) {
				if img, _, err := image.Decode(bytes.NewReader(pngBytes)); err == nil {
					fp.DHash = computeDHashHex(img)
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
					fp.DHash = computeDHashHex(img)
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

func computeDHashHex(img image.Image) string {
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

func rasterizeSVG(svgData []byte) ([]byte, error) {
	icon, err := oksvg.ReadIconStream(bytes.NewReader(svgData))
	if err != nil {
		return nil, err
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
		return nil, fmt.Errorf("docxroundtrip: svg raster dimensions exceed limit: %dx%d", iw, ih)
	}
	icon.SetTarget(0, 0, float64(iw), float64(ih))
	rgba := image.NewRGBA(image.Rect(0, 0, iw, ih))
	scanner := rasterx.NewScannerGV(iw, ih, rgba, rgba.Bounds())
	raster := rasterx.NewDasher(iw, ih, scanner)
	icon.Draw(raster, 1.0)
	var out bytes.Buffer
	if err := png.Encode(&out, rgba); err != nil {
		return nil, err
	}
	return out.Bytes(), nil
}
