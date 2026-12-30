package main

import (
	"fmt"
	"os"
	"strings"

	"github.com/jacktea/kdoc/kdoc"
)

func runChunk(env ioEnv, args []string) int {
	jsonHint := hasJSONFlag(args)
	fs := newFlagSet("chunk", env.stderr)
	maxTokens := fs.Int("max-tokens", 512, "target maximum estimated tokens per chunk")
	minTokens := fs.Int("min-tokens", 0, "optional minimum tokens for merging the final chunk")
	overlapBlocks := fs.Int("overlap-blocks", 0, "number of trailing non-heading atomic units to overlap within same section/heading")
	documentID := fs.String("document-id", "", "optional document ID provenance stamped on each chunk")
	drawingTextsPath := fs.String("drawing-texts", "", "JSON file mapping <drawingId>:<version> to searchable text")
	jsonMode := fs.Bool("json", false, "output JSON")
	pos, err := parseArgsInterspersed(fs, args)
	if err != nil {
		return handleFlagError(env, jsonHint, err)
	}
	if len(pos) > 1 {
		return emitError(env, *jsonMode, "USAGE_ERROR", fmt.Sprintf("expected at most 1 input file, got %d", len(pos)), "", exitUsage)
	}
	if *minTokens < 0 || *overlapBlocks < 0 {
		return emitError(env, *jsonMode, "USAGE_ERROR", "--min-tokens and --overlap-blocks must be non-negative", "", exitUsage)
	}

	inputPath := "-"
	if len(pos) == 1 {
		inputPath = pos[0]
	}
	raw, err := readInput(env, inputPath)
	if err != nil {
		return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	doc, code := parseKDocDocument(env, *jsonMode, raw)
	if code != exitOK {
		return code
	}

	opts := kdoc.ChunkOptions{
		DocumentID:    *documentID,
		MaxTokens:     *maxTokens,
		MinTokens:     *minTokens,
		OverlapBlocks: *overlapBlocks,
	}
	if *drawingTextsPath != "" {
		dtRaw, err := os.ReadFile(*drawingTextsPath)
		if err != nil {
			return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
		}
		var dt map[string]string
		if err := decodeStrictJSON(dtRaw, &dt); err != nil {
			return emitError(env, *jsonMode, "INVALID_JSON", fmt.Sprintf("drawing-texts: %v", err), "", exitRuntime)
		}
		opts.DrawingTexts = dt
	}

	chunks := kdoc.ChunkDocument(doc, opts)
	if chunks == nil {
		chunks = []kdoc.DocumentChunk{}
	}

	if *jsonMode {
		payload := map[string]any{
			"ok":     true,
			"count":  len(chunks),
			"chunks": chunks,
		}
		if *documentID != "" {
			payload["document_id"] = *documentID
		}
		if err := writeJSON(env.stdout, payload); err != nil {
			fmt.Fprintf(env.stderr, "kdoc chunk: %v\n", err)
			return exitRuntime
		}
		return exitOK
	}

	for _, c := range chunks {
		heading := strings.Join(c.HeadingPath, " > ")
		extra := ""
		if c.Oversized {
			extra = " oversized"
		}
		fmt.Fprintf(env.stdout, "--- chunk #%d (tokens=%d top=%s%s", c.ChunkIndex, c.TokenCount, c.TopLevelBlockID, extra)
		if c.SectionID != "" {
			fmt.Fprintf(env.stdout, " section=%s", c.SectionID)
		}
		if heading != "" {
			fmt.Fprintf(env.stdout, " heading=%q", heading)
		}
		fmt.Fprintln(env.stdout, ") ---")
		fmt.Fprintln(env.stdout, c.Text)
	}
	return exitOK
}
