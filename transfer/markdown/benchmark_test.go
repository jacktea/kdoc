package markdown_test

import (
	"archive/zip"
	"bytes"
	"fmt"
	"image"
	"image/color"
	"image/png"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/transfer/markdown"
)

func buildRichMarkdownSection(idx int) string {
	return fmt.Sprintf(`## Section %d: Architecture & Performance

This section covers **bold**, *italic*, ~~strike~~, `+"`inline_code`"+`, ==highlighted text==, and inline math $E = mc^2 + \alpha_{%d}$.
See also [specification](https://example.org/spec/%d) and local reference [details](./doc-%02d.md).

> [!NOTE]
> Informational callout for section %d with **important** notes and $a^2 + b^2 = c^2$.

:::columns{gap=20}
:::column{width=50}
Left column content for section %d:

- [x] Precompile regex patterns
- [ ] Eliminate redundant clones
:::
:::column{width=50}
Right column content for section %d:

$$
\frac{\partial f_%d}{\partial x} = \sum_{i=1}^{n} w_i x_i + b
$$
:::
:::

| Metric | Baseline | Target | Notes |
| --- | ---: | ---: | --- |
| Latency | %d ms | %d ms | ==improved== |
| Memory | %d KB | %d KB | zero CGO |

`+"```go"+`
func processSection%d(items []int) int {
	total := 0
	for _, v := range items {
		total += v * 2
	}
	return total
}
`+"```"+`

`, idx, idx, idx, (idx%10)+1, idx, idx, idx, idx, 100+idx, 30+idx, 512+idx*8, 128+idx*4, idx)
}

func buildMarkdownDoc(sections int) []byte {
	var sb strings.Builder
	sb.WriteString("---\ntitle: Benchmark Specification\nauthor: docfabric-bench\n---\n\n")
	sb.WriteString("# Benchmark Specification\n\n")
	for i := 1; i <= sections; i++ {
		sb.WriteString(buildRichMarkdownSection(i))
	}
	return []byte(sb.String())
}

func makeBenchPNG(tb testing.TB, w, h int, seed byte) []byte {
	tb.Helper()
	img := image.NewRGBA(image.Rect(0, 0, w, h))
	for y := 0; y < h; y++ {
		for x := 0; x < w; x++ {
			img.SetRGBA(x, y, color.RGBA{
				R: uint8((x*3 + int(seed)*17) % 256),
				G: uint8((y*5 + int(seed)*31) % 256),
				B: uint8((x + y + int(seed)*47) % 256),
				A: 255,
			})
		}
	}
	var buf bytes.Buffer
	if err := png.Encode(&buf, img); err != nil {
		tb.Fatalf("png.Encode: %v", err)
	}
	return buf.Bytes()
}

func buildMarkdownArchiveZip(tb testing.TB) []byte {
	tb.Helper()
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)

	addFile := func(name string, data []byte) {
		w, err := zw.Create(name)
		if err != nil {
			tb.Fatalf("zip Create(%s): %v", name, err)
		}
		if _, err := w.Write(data); err != nil {
			tb.Fatalf("zip Write(%s): %v", name, err)
		}
	}

	addFile("README.md", []byte("---\ntitle: Knowledge Base\n---\n\n# Knowledge Base\n\n- [Overview](./guide/index.md)\n- [API](./api/doc-01.md)\n- [Arch](./arch/doc-01.md)\n"))

	dirs := []string{"guide", "api", "arch", "ops"}
	for d, dir := range dirs {
		indexContent := fmt.Sprintf("# %s\n\nSee [first doc](./doc-01.md) and ![diagram](../images/img-%02d.png).\n", strings.ToUpper(dir), d+1)
		addFile(dir+"/index.md", []byte(indexContent))
		for i := 1; i <= 5; i++ {
			nextIdx := (i % 5) + 1
			var sb strings.Builder
			fmt.Fprintf(&sb, "---\ntitle: %s Doc %02d\n---\n\n", dir, i)
			fmt.Fprintf(&sb, "# %s Doc %02d\n\n", dir, i)
			fmt.Fprintf(&sb, "Cross link to [next](./doc-%02d.md) and [root](../README.md).\n\n", nextIdx)
			fmt.Fprintf(&sb, "![asset](../images/img-%02d.png)\n\n", ((d+i)%4)+1)
			sb.WriteString(buildRichMarkdownSection(d*5 + i))
			addFile(fmt.Sprintf("%s/doc-%02d.md", dir, i), []byte(sb.String()))
		}
	}
	for i := 1; i <= 4; i++ {
		addFile(fmt.Sprintf("images/img-%02d.png", i), makeBenchPNG(tb, 160, 120, byte(i)))
	}
	if err := zw.Close(); err != nil {
		tb.Fatalf("zip Close: %v", err)
	}
	return buf.Bytes()
}

func BenchmarkParse(b *testing.B) {
	small := buildMarkdownDoc(1)
	large := buildMarkdownDoc(40)
	opts := markdown.ParseOptions{FileName: "spec.md", EntryPath: "docs/spec.md"}

	cases := []struct {
		name string
		raw  []byte
	}{
		{name: "Small", raw: small},
		{name: "Large", raw: large},
	}

	for _, tc := range cases {
		b.Run(tc.name, func(b *testing.B) {
			doc, err := markdown.Parse(tc.raw, opts)
			if err != nil || doc == nil {
				b.Fatalf("Parse(%s) failed: %v", tc.name, err)
			}
			b.SetBytes(int64(len(tc.raw)))
			b.ReportAllocs()
			b.ResetTimer()
			for i := 0; i < b.N; i++ {
				if _, err := markdown.Parse(tc.raw, opts); err != nil {
					b.Fatalf("Parse(%s) failed: %v", tc.name, err)
				}
			}
		})
	}
}

func BenchmarkParseArchive(b *testing.B) {
	zipBytes := buildMarkdownArchiveZip(b)
	opts := markdown.ArchiveParseOptions{}

	b.Run("MultiDoc", func(b *testing.B) {
		parsed, err := markdown.ParseArchive(zipBytes, opts)
		if err != nil || parsed == nil {
			b.Fatalf("ParseArchive failed: %v", err)
		}
		if parsed.DocumentCount < 20 {
			b.Fatalf("expected >= 20 docs, got %d", parsed.DocumentCount)
		}
		b.SetBytes(int64(len(zipBytes)))
		b.ReportAllocs()
		b.ResetTimer()
		for i := 0; i < b.N; i++ {
			if _, err := markdown.ParseArchive(zipBytes, opts); err != nil {
				b.Fatalf("ParseArchive failed: %v", err)
			}
		}
	})
}
