// Package imgfp provides shared pure-Go (zero CGO) SVG rasterization and
// bit-exact 64-bit difference hash (dHash) computation for media deduplication.
package imgfp

import (
	"bytes"
	"fmt"
	"image"
	"image/color"
	"image/png"

	"github.com/srwiley/oksvg"
	"github.com/srwiley/rasterx"
)

const (
	MaxDecodeDimension = 16384
	MaxDecodePixels    = int64(25_000_000)
	MaxSVGRasterEdge   = 1200
)

// WithinDecodeLimits reports whether an image of size w x h is safe to decode.
func WithinDecodeLimits(w, h int) bool {
	return w > 0 && h > 0 && w <= MaxDecodeDimension && h <= MaxDecodeDimension && int64(w)*int64(h) <= MaxDecodePixels
}

// RasterizeSVGToRGBA renders svgData directly to an in-memory *image.RGBA
// bounded by MaxSVGRasterEdge per side without encoding to PNG.
func RasterizeSVGToRGBA(svgData []byte) (*image.RGBA, error) {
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
	if w > MaxSVGRasterEdge {
		scale := MaxSVGRasterEdge / w
		w = MaxSVGRasterEdge
		h = h * scale
	}
	if h > MaxSVGRasterEdge {
		scale := MaxSVGRasterEdge / h
		h = MaxSVGRasterEdge
		w = w * scale
	}
	iw, ih := int(w+0.5), int(h+0.5)
	if iw < 1 {
		iw = 1
	}
	if ih < 1 {
		ih = 1
	}
	if int64(iw)*int64(ih) > int64(MaxSVGRasterEdge)*int64(MaxSVGRasterEdge) {
		return nil, fmt.Errorf("imgfp: svg raster dimensions exceed limit: %dx%d", iw, ih)
	}
	icon.SetTarget(0, 0, float64(iw), float64(ih))
	rgba := image.NewRGBA(image.Rect(0, 0, iw, ih))
	scanner := rasterx.NewScannerGV(iw, ih, rgba, rgba.Bounds())
	raster := rasterx.NewDasher(iw, ih, scanner)
	icon.Draw(raster, 1.0)
	return rgba, nil
}

// RasterizeSVGToPNG renders svgData to PNG bytes and returns the rasterized dimensions.
func RasterizeSVGToPNG(svgData []byte) ([]byte, int, int, error) {
	rgba, err := RasterizeSVGToRGBA(svgData)
	if err != nil {
		return nil, 0, 0, err
	}
	var out bytes.Buffer
	if err := png.Encode(&out, rgba); err != nil {
		return nil, 0, 0, err
	}
	b := rgba.Bounds()
	return out.Bytes(), b.Dx(), b.Dy(), nil
}

// ComputeDHashHex computes the 16-hex-char 64-bit difference hash (dHash) of img.
// Fast paths read concrete pixel buffers directly while preserving bit-exact IEEE-754
// luminance and averaging parity with img.At(sx, sy).RGBA().
func ComputeDHashHex(img image.Image) string {
	const w, h = 9, 8
	bounds := img.Bounds()
	srcW := bounds.Dx()
	srcH := bounds.Dy()
	if srcW <= 0 || srcH <= 0 {
		return ""
	}

	var xs0 [w]int
	var xs1 [w]int
	for x := 0; x < w; x++ {
		x0 := bounds.Min.X + x*srcW/w
		x1 := bounds.Min.X + (x+1)*srcW/w
		if x1 <= x0 {
			x1 = x0 + 1
		}
		if x1 > bounds.Max.X {
			x1 = bounds.Max.X
		}
		xs0[x] = x0
		xs1[x] = x1
	}

	var palLUT [256]float64
	if pal, ok := img.(*image.Paletted); ok {
		limit := len(pal.Palette)
		if limit > len(palLUT) {
			limit = len(palLUT)
		}
		for i := 0; i < limit; i++ {
			r, g, b, _ := pal.Palette[i].RGBA()
			palLUT[i] = 0.299*float64(r) + 0.587*float64(g) + 0.114*float64(b)
		}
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
		switch src := img.(type) {
		case *image.RGBA:
			for x := 0; x < w; x++ {
				x0, x1 := xs0[x], xs1[x]
				var sum float64
				var count int
				for sy := y0; sy < y1; sy++ {
					rowOff := (sy - src.Rect.Min.Y) * src.Stride
					off := rowOff + (x0-src.Rect.Min.X)*4
					for sx := x0; sx < x1; sx++ {
						r := uint32(src.Pix[off]) * 0x101
						g := uint32(src.Pix[off+1]) * 0x101
						b := uint32(src.Pix[off+2]) * 0x101
						sum += 0.299*float64(r) + 0.587*float64(g) + 0.114*float64(b)
						count++
						off += 4
					}
				}
				if count > 0 {
					gray[y][x] = sum / float64(count)
				}
			}
		case *image.NRGBA:
			for x := 0; x < w; x++ {
				x0, x1 := xs0[x], xs1[x]
				var sum float64
				var count int
				for sy := y0; sy < y1; sy++ {
					rowOff := (sy - src.Rect.Min.Y) * src.Stride
					off := rowOff + (x0-src.Rect.Min.X)*4
					for sx := x0; sx < x1; sx++ {
						a := uint32(src.Pix[off+3])
						r := uint32(src.Pix[off])
						r |= r << 8
						r *= a
						r /= 0xff
						g := uint32(src.Pix[off+1])
						g |= g << 8
						g *= a
						g /= 0xff
						b := uint32(src.Pix[off+2])
						b |= b << 8
						b *= a
						b /= 0xff
						sum += 0.299*float64(r) + 0.587*float64(g) + 0.114*float64(b)
						count++
						off += 4
					}
				}
				if count > 0 {
					gray[y][x] = sum / float64(count)
				}
			}
		case *image.YCbCr:
			for x := 0; x < w; x++ {
				x0, x1 := xs0[x], xs1[x]
				var sum float64
				var count int
				for sy := y0; sy < y1; sy++ {
					for sx := x0; sx < x1; sx++ {
						yi := src.YOffset(sx, sy)
						ci := src.COffset(sx, sy)
						// Use color.YCbCr.RGBA directly to preserve full 16-bit precision
						// (YCbCrToRGB truncates to 8 bits and drifts from img.At().RGBA()).
						r, g, b, _ := color.YCbCr{Y: src.Y[yi], Cb: src.Cb[ci], Cr: src.Cr[ci]}.RGBA()
						sum += 0.299*float64(r) + 0.587*float64(g) + 0.114*float64(b)
						count++
					}
				}
				if count > 0 {
					gray[y][x] = sum / float64(count)
				}
			}
		case *image.Gray:
			for x := 0; x < w; x++ {
				x0, x1 := xs0[x], xs1[x]
				var sum float64
				var count int
				for sy := y0; sy < y1; sy++ {
					rowOff := (sy - src.Rect.Min.Y) * src.Stride
					off := rowOff + (x0 - src.Rect.Min.X)
					for sx := x0; sx < x1; sx++ {
						fy := float64(uint32(src.Pix[off]) * 0x101)
						// Preserve exact 3-term sum to avoid 1-ULP IEEE-754 drift.
						sum += 0.299*fy + 0.587*fy + 0.114*fy
						count++
						off++
					}
				}
				if count > 0 {
					gray[y][x] = sum / float64(count)
				}
			}
		case *image.Paletted:
			for x := 0; x < w; x++ {
				x0, x1 := xs0[x], xs1[x]
				var sum float64
				var count int
				for sy := y0; sy < y1; sy++ {
					rowOff := (sy - src.Rect.Min.Y) * src.Stride
					off := rowOff + (x0 - src.Rect.Min.X)
					for sx := x0; sx < x1; sx++ {
						sum += palLUT[src.Pix[off]]
						count++
						off++
					}
				}
				if count > 0 {
					gray[y][x] = sum / float64(count)
				}
			}
		default:
			for x := 0; x < w; x++ {
				x0, x1 := xs0[x], xs1[x]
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
