// Command kdocsymmetry runs the Go side of the cross-language symmetry matrix
// (markdownToKdoc, applyBlockOps, extractIndex) and prints JSON results so
// scripts/kdoc-symmetry.test.mjs can assert exact Go/TS parity.
package main

import (
	"encoding/json"
	"fmt"
	"os"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/markdown"
)

type markdownFixture struct {
	Cases []markdownCase `json:"cases"`
}

type markdownCase struct {
	Name      string `json:"name"`
	Markdown  string `json:"markdown"`
	FileName  string `json:"file_name,omitempty"`
	EntryPath string `json:"entry_path,omitempty"`
}

type markdownImageOut struct {
	Kind               string `json:"kind"`
	SourceRef          string `json:"source_ref"`
	PlaceholderAssetID string `json:"placeholder_asset_id"`
	AltText            string `json:"alt_text"`
	MediaType          string `json:"media_type"`
	ByteSize           *int   `json:"byte_size,omitempty"`
}

type markdownWarningOut struct {
	Code    string `json:"code"`
	Message string `json:"message"`
	Path    string `json:"path"`
}

type markdownLinkStatsOut struct {
	External      int `json:"external"`
	RelativeTotal int `json:"relative_total"`
	Resolved      int `json:"resolved"`
	Unresolved    int `json:"unresolved"`
}

type markdownCaseResult struct {
	Name               string               `json:"name"`
	Error              string               `json:"error,omitempty"`
	SuggestedTitle     string               `json:"suggested_title,omitempty"`
	ExplicitTitle      string               `json:"explicit_title,omitempty"`
	Document           map[string]any       `json:"document,omitempty"`
	Images             []markdownImageOut   `json:"images,omitempty"`
	Warnings           []markdownWarningOut `json:"warnings,omitempty"`
	LinkStats          markdownLinkStatsOut `json:"link_stats"`
	HeadingSlugToBlock map[string]string    `json:"heading_slug_to_block,omitempty"`
	SourceSHA256       string               `json:"source_sha256,omitempty"`
	ByteSize           int                  `json:"byte_size"`
}

type patchFixture struct {
	Cases []patchCase `json:"cases"`
}

type patchCase struct {
	Name                  string              `json:"name"`
	Doc                   kdoc.Document       `json:"doc"`
	Ops                   []kdoc.BlockPatchOp `json:"ops"`
	DisableMarkdownParser bool                `json:"disable_markdown_parser,omitempty"`
}

type patchErrorOut struct {
	OpIndex            int    `json:"op_index"`
	Op                 string `json:"op"`
	Code               string `json:"code"`
	TargetBlockID      string `json:"target_block_id"`
	EnclosingBlockID   string `json:"enclosing_block_id"`
	EnclosingBlockType string `json:"enclosing_block_type"`
	Path               string `json:"path"`
	Message            string `json:"message"`
}

type patchCaseResult struct {
	Name             string         `json:"name"`
	OK               bool           `json:"ok"`
	Doc              kdoc.Document  `json:"doc,omitempty"`
	AffectedBlockIDs []string       `json:"affected_block_ids,omitempty"`
	Error            *patchErrorOut `json:"error,omitempty"`
}

type extractFixture struct {
	Cases []extractCase `json:"cases"`
}

type extractCase struct {
	Name         string            `json:"name"`
	Doc          kdoc.Document     `json:"doc"`
	DrawingTexts map[string]string `json:"drawing_texts,omitempty"`
}

type extractCaseResult struct {
	Name  string              `json:"name"`
	Index kdoc.ExtractedIndex `json:"index"`
}

type chunkFixture struct {
	Cases []chunkCase `json:"cases"`
}

type chunkCase struct {
	Name          string            `json:"name"`
	Doc           kdoc.Document     `json:"doc"`
	DocumentID    string            `json:"document_id,omitempty"`
	MaxTokens     int               `json:"max_tokens,omitempty"`
	MinTokens     int               `json:"min_tokens,omitempty"`
	OverlapBlocks int               `json:"overlap_blocks,omitempty"`
	DrawingTexts  map[string]string `json:"drawing_texts,omitempty"`
}

type chunkCaseResult struct {
	Name   string               `json:"name"`
	Chunks []kdoc.DocumentChunk `json:"chunks"`
}

func runMarkdown(path string) (any, error) {
	raw, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var fixture markdownFixture
	if err := json.Unmarshal(raw, &fixture); err != nil {
		return nil, err
	}
	out := make([]markdownCaseResult, 0, len(fixture.Cases))
	for _, c := range fixture.Cases {
		parsed, err := markdown.Parse([]byte(c.Markdown), markdown.ParseOptions{
			FileName:  c.FileName,
			EntryPath: c.EntryPath,
		})
		if err != nil {
			out = append(out, markdownCaseResult{
				Name:  c.Name,
				Error: err.Error(),
			})
			continue
		}
		imgs := make([]markdownImageOut, 0, len(parsed.Images))
		for _, img := range parsed.Images {
			imgs = append(imgs, markdownImageOut{
				Kind:               string(img.Kind),
				SourceRef:          img.SourceRef,
				PlaceholderAssetID: img.PlaceholderAssetID,
				AltText:            img.AltText,
				MediaType:          img.MediaType,
				ByteSize:           img.ByteSize,
			})
		}
		warns := make([]markdownWarningOut, 0, len(parsed.Warnings))
		for _, w := range parsed.Warnings {
			warns = append(warns, markdownWarningOut{
				Code:    string(w.Code),
				Message: w.Message,
				Path:    w.Path,
			})
		}
		slugMap := parsed.HeadingSlugToBlock
		if slugMap == nil {
			slugMap = map[string]string{}
		}
		out = append(out, markdownCaseResult{
			Name:           c.Name,
			SuggestedTitle: parsed.SuggestedTitle,
			ExplicitTitle:  parsed.ExplicitTitle,
			Document:       parsed.Body,
			Images:         imgs,
			Warnings:       warns,
			LinkStats: markdownLinkStatsOut{
				External:      parsed.LinkStats.External,
				RelativeTotal: parsed.LinkStats.RelativeTotal,
				Resolved:      parsed.LinkStats.Resolved,
				Unresolved:    parsed.LinkStats.Unresolved,
			},
			HeadingSlugToBlock: slugMap,
			SourceSHA256:       parsed.SourceSHA256,
			ByteSize:           parsed.ByteSize,
		})
	}
	return out, nil
}

func runPatch(path string) (any, error) {
	raw, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var fixture patchFixture
	if err := json.Unmarshal(raw, &fixture); err != nil {
		return nil, err
	}
	out := make([]patchCaseResult, 0, len(fixture.Cases))
	for _, c := range fixture.Cases {
		var parser func(string) ([]kdoc.Block, error)
		if !c.DisableMarkdownParser {
			parser = markdown.ParseBlocks
		}
		res, err := kdoc.ApplyBlockOps(c.Doc, c.Ops, parser)
		if err != nil {
			pe, ok := err.(*kdoc.PatchError)
			if !ok {
				return nil, fmt.Errorf("case %s: unexpected error type %T: %v", c.Name, err, err)
			}
			out = append(out, patchCaseResult{
				Name: c.Name,
				OK:   false,
				Error: &patchErrorOut{
					OpIndex:            pe.OpIndex,
					Op:                 pe.Op,
					Code:               string(pe.Code),
					TargetBlockID:      pe.TargetBlockID,
					EnclosingBlockID:   pe.EnclosingBlockID,
					EnclosingBlockType: pe.EnclosingBlockType,
					Path:               pe.Path,
					Message:            pe.Message,
				},
			})
			continue
		}
		affected := res.AffectedBlockIDs
		if affected == nil {
			affected = []string{}
		}
		out = append(out, patchCaseResult{
			Name:             c.Name,
			OK:               true,
			Doc:              res.Doc,
			AffectedBlockIDs: affected,
		})
	}
	return out, nil
}

func runExtract(path string) (any, error) {
	raw, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var fixture extractFixture
	if err := json.Unmarshal(raw, &fixture); err != nil {
		return nil, err
	}
	out := make([]extractCaseResult, 0, len(fixture.Cases))
	for _, c := range fixture.Cases {
		if c.Doc != nil {
			transfer.NormalizeKDocArrays(c.Doc)
		}
		idx := kdoc.ExtractIndexWithOptions(c.Doc, kdoc.ExtractOptions{
			DrawingTexts: c.DrawingTexts,
		})
		out = append(out, extractCaseResult{
			Name:  c.Name,
			Index: idx,
		})
	}
	return out, nil
}

func runChunk(path string) (any, error) {
	raw, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var fixture chunkFixture
	if err := json.Unmarshal(raw, &fixture); err != nil {
		return nil, err
	}
	out := make([]chunkCaseResult, 0, len(fixture.Cases))
	for _, c := range fixture.Cases {
		if c.Doc != nil {
			transfer.NormalizeKDocArrays(c.Doc)
		}
		chunks := kdoc.ChunkDocument(c.Doc, kdoc.ChunkOptions{
			DocumentID:    c.DocumentID,
			MaxTokens:     c.MaxTokens,
			MinTokens:     c.MinTokens,
			OverlapBlocks: c.OverlapBlocks,
			DrawingTexts:  c.DrawingTexts,
		})
		out = append(out, chunkCaseResult{
			Name:   c.Name,
			Chunks: chunks,
		})
	}
	return out, nil
}

func main() {
	if len(os.Args) != 3 {
		fmt.Fprintln(os.Stderr, "usage: kdocsymmetry <markdown|patch|extract|chunk> <fixture-path>")
		os.Exit(2)
	}
	var (
		result any
		err    error
	)
	switch os.Args[1] {
	case "markdown":
		result, err = runMarkdown(os.Args[2])
	case "patch":
		result, err = runPatch(os.Args[2])
	case "extract":
		result, err = runExtract(os.Args[2])
	case "chunk":
		result, err = runChunk(os.Args[2])
	default:
		fmt.Fprintf(os.Stderr, "kdocsymmetry: unknown subcommand %q\n", os.Args[1])
		os.Exit(2)
	}
	if err != nil {
		fmt.Fprintf(os.Stderr, "kdocsymmetry: %v\n", err)
		os.Exit(1)
	}
	encoded, err := json.Marshal(result)
	if err != nil {
		fmt.Fprintf(os.Stderr, "kdocsymmetry: %v\n", err)
		os.Exit(1)
	}
	fmt.Println(string(encoded))
}
