package imgfp_test

import (
	"bytes"
	"encoding/base64"
	"fmt"
	"image"
	"image/color"
	"image/color/palette"
	"image/gif"
	"image/jpeg"
	"image/png"
	"testing"

	"github.com/jacktea/kdoc/transfer/internal/imgfp"
	_ "golang.org/x/image/webp"
)

func refComputeDHashHex(img image.Image) string {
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

func assertDHashMatchesRef(t *testing.T, name string, img image.Image) {
	t.Helper()
	got := imgfp.ComputeDHashHex(img)
	want := refComputeDHashHex(img)
	if got != want {
		t.Fatalf("%s: ComputeDHashHex = %q, want %q", name, got, want)
	}
}

func TestComputeDHashHexBitExactParityAllFormats(t *testing.T) {
	t.Parallel()

	// Empty image returns empty string.
	if got := imgfp.ComputeDHashHex(image.NewRGBA(image.Rect(0, 0, 0, 0))); got != "" {
		t.Fatalf("empty image dHash = %q, want empty", got)
	}

	// *image.RGBA including non-zero origin subimage and premultiplied semi-transparency.
	fullRGBA := image.NewRGBA(image.Rect(0, 0, 64, 48))
	for y := 0; y < 48; y++ {
		for x := 0; x < 64; x++ {
			a := uint8((x*7 + y*11) % 256)
			r := uint8(int(a) * ((x * 5) % 256) / 255)
			g := uint8(int(a) * ((y * 7) % 256) / 255)
			b := uint8(int(a) * (((x ^ y) * 3) % 256) / 255)
			fullRGBA.SetRGBA(x, y, color.RGBA{R: r, G: g, B: b, A: a})
		}
	}
	assertDHashMatchesRef(t, "RGBA", fullRGBA)
	assertDHashMatchesRef(t, "RGBA-SubImage", fullRGBA.SubImage(image.Rect(7, 5, 59, 43)))

	// *image.NRGBA explicitly testing alpha=0, 1, 127, 128, 200, 255 premultiplication.
	alphas := []uint8{0, 1, 127, 128, 200, 255}
	nrgba := image.NewNRGBA(image.Rect(3, 2, 40, 31))
	for y := 2; y < 31; y++ {
		for x := 3; x < 40; x++ {
			a := alphas[(x+y)%len(alphas)]
			nrgba.SetNRGBA(x, y, color.NRGBA{
				R: uint8((x*37 + y*13) % 256),
				G: uint8((y*29 + x*11) % 256),
				B: uint8(((x * y) + 17) % 256),
				A: a,
			})
		}
	}
	assertDHashMatchesRef(t, "NRGBA", nrgba)
	assertDHashMatchesRef(t, "NRGBA-SubImage", nrgba.SubImage(image.Rect(6, 4, 37, 29)))

	// *image.YCbCr for every subsample ratio with odd dimensions and non-zero bounds.
	ratios := []image.YCbCrSubsampleRatio{
		image.YCbCrSubsampleRatio444,
		image.YCbCrSubsampleRatio422,
		image.YCbCrSubsampleRatio420,
		image.YCbCrSubsampleRatio440,
		image.YCbCrSubsampleRatio411,
		image.YCbCrSubsampleRatio410,
	}
	for _, ratio := range ratios {
		yc := image.NewYCbCr(image.Rect(1, 3, 38, 32), ratio)
		for i := range yc.Y {
			yc.Y[i] = uint8((i*17 + 13) % 256)
		}
		for i := range yc.Cb {
			yc.Cb[i] = uint8((i*23 + 97) % 256)
			yc.Cr[i] = uint8((i*31 + 151) % 256)
		}
		assertDHashMatchesRef(t, "YCbCr-"+ratio.String(), yc)
	}

	// *image.Gray covering all 0..255 values (catches 1-ULP IEEE-754 drift).
	gray := image.NewGray(image.Rect(2, 1, 34, 25))
	for y := 1; y < 25; y++ {
		for x := 2; x < 34; x++ {
			gray.SetGray(x, y, color.Gray{Y: uint8(((y-1)*32 + (x - 2)) % 256)})
		}
	}
	assertDHashMatchesRef(t, "Gray", gray)

	// *image.Paletted with Plan9 256-color palette and semi-transparent entry.
	pal := make(color.Palette, len(palette.Plan9))
	copy(pal, palette.Plan9)
	pal[0] = color.NRGBA{R: 255, G: 120, B: 40, A: 127}
	paletted := image.NewPaletted(image.Rect(4, 2, 41, 31), pal)
	for y := 2; y < 31; y++ {
		for x := 4; x < 41; x++ {
			paletted.SetColorIndex(x, y, uint8((x*13+y*7)%len(pal)))
		}
	}
	assertDHashMatchesRef(t, "Paletted", paletted)

	// Generic fallback (*image.RGBA64).
	r64 := image.NewRGBA64(image.Rect(0, 0, 27, 24))
	for y := 0; y < 24; y++ {
		for x := 0; x < 27; x++ {
			r64.SetRGBA64(x, y, color.RGBA64{
				R: uint16((x*2000 + y*500) % 65536),
				G: uint16((y*2300 + x*300) % 65536),
				B: uint16(((x ^ y) * 1900) % 65536),
				A: 65535,
			})
		}
	}
	assertDHashMatchesRef(t, "RGBA64-Fallback", r64)

	// Encoded PNG, JPEG, GIF, WebP round-trips.
	var pngBuf, jpgBuf, gifBuf bytes.Buffer
	if err := png.Encode(&pngBuf, nrgba); err != nil {
		t.Fatalf("png.Encode: %v", err)
	}
	pngImg, _, err := image.Decode(bytes.NewReader(pngBuf.Bytes()))
	if err != nil {
		t.Fatalf("png decode: %v", err)
	}
	assertDHashMatchesRef(t, "Decoded-PNG", pngImg)

	if err := jpeg.Encode(&jpgBuf, fullRGBA, &jpeg.Options{Quality: 80}); err != nil {
		t.Fatalf("jpeg.Encode: %v", err)
	}
	jpgImg, _, err := image.Decode(bytes.NewReader(jpgBuf.Bytes()))
	if err != nil {
		t.Fatalf("jpeg decode: %v", err)
	}
	assertDHashMatchesRef(t, "Decoded-JPEG", jpgImg)

	if err := gif.Encode(&gifBuf, paletted, nil); err != nil {
		t.Fatalf("gif.Encode: %v", err)
	}
	gifImg, _, err := image.Decode(bytes.NewReader(gifBuf.Bytes()))
	if err != nil {
		t.Fatalf("gif decode: %v", err)
	}
	assertDHashMatchesRef(t, "Decoded-GIF", gifImg)

	// Valid WebP sample from existing repo fixture (transfer/typst/fuzz_test.go).
	webpBytes, err := base64.StdEncoding.DecodeString("UklGRjgAAABXRUJQVlA4ICwAAABwAQCdASoBAAEAAgA0JaACdAFAAAD+7/3DBskU3I/+5wP/9sn//2yf+pAAAA==")
	if err != nil {
		t.Fatalf("decode base64 webp: %v", err)
	}
	webpImg, fmtName, err := image.Decode(bytes.NewReader(webpBytes))
	if err != nil || fmtName != "webp" {
		t.Fatalf("webp decode failed: fmt=%q err=%v", fmtName, err)
	}
	assertDHashMatchesRef(t, "Decoded-WebP", webpImg)

	// Rasterized SVG direct RGBA vs PNG decode round-trip must produce identical dHash.
	svg := []byte(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 60"><rect width="120" height="60" rx="8" fill="#1D4ED8"/><circle cx="30" cy="30" r="14" fill="#F8FAFC"/><rect x="56" y="20" width="48" height="20" rx="4" fill="#93C5FD"/></svg>`)
	rgba, err := imgfp.RasterizeSVGToRGBA(svg)
	if err != nil {
		t.Fatalf("RasterizeSVGToRGBA: %v", err)
	}
	assertDHashMatchesRef(t, "SVG-RGBA", rgba)
	if got := imgfp.ComputeDHashHex(rgba); got != "2449272323232449" {
		t.Fatalf("sample SVG dHash = %q, want pinned baseline 2449272323232449", got)
	}

	pngBytes, iw, ih, err := imgfp.RasterizeSVGToPNG(svg)
	if err != nil {
		t.Fatalf("RasterizeSVGToPNG: %v", err)
	}
	if iw != 120 || ih != 60 {
		t.Fatalf("RasterizeSVGToPNG dims = (%d,%d), want (120,60)", iw, ih)
	}
	svgPNGImg, _, err := image.Decode(bytes.NewReader(pngBytes))
	if err != nil {
		t.Fatalf("decode RasterizeSVGToPNG: %v", err)
	}
	if got, want := imgfp.ComputeDHashHex(svgPNGImg), imgfp.ComputeDHashHex(rgba); got != want {
		t.Fatalf("SVG PNG round-trip dHash %q != direct RGBA dHash %q", got, want)
	}
}

func TestWithinDecodeLimitsAndSVGClamping(t *testing.T) {
	t.Parallel()

	if imgfp.WithinDecodeLimits(0, 10) || imgfp.WithinDecodeLimits(16385, 1) || imgfp.WithinDecodeLimits(5001, 5000) {
		t.Fatalf("expected out-of-range dimensions rejected")
	}
	if !imgfp.WithinDecodeLimits(16384, 1) || !imgfp.WithinDecodeLimits(5000, 5000) {
		t.Fatalf("expected boundary dimensions accepted")
	}

	largeSVG := []byte(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 2400 1200"><rect width="2400" height="1200" fill="#0f172a"/></svg>`)
	rgba, err := imgfp.RasterizeSVGToRGBA(largeSVG)
	if err != nil {
		t.Fatalf("RasterizeSVGToRGBA(large): %v", err)
	}
	if rgba.Bounds().Dx() != 1200 || rgba.Bounds().Dy() != 600 {
		t.Fatalf("large SVG clamped dims = (%d,%d), want (1200,600)", rgba.Bounds().Dx(), rgba.Bounds().Dy())
	}

	noViewBox := []byte(`<svg xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10" fill="#fff"/></svg>`)
	rgbaDef, err := imgfp.RasterizeSVGToRGBA(noViewBox)
	if err != nil {
		t.Fatalf("RasterizeSVGToRGBA(noViewBox): %v", err)
	}
	if rgbaDef.Bounds().Dx() != 400 || rgbaDef.Bounds().Dy() != 300 {
		t.Fatalf("default SVG dims = (%d,%d), want (400,300)", rgbaDef.Bounds().Dx(), rgbaDef.Bounds().Dy())
	}
}
