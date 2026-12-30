package main

import (
	"fmt"
	"os"
	"strings"

	"github.com/jacktea/kdoc/kdoc"
)

func runExtract(env ioEnv, args []string) int {
	jsonHint := hasJSONFlag(args)
	fs := newFlagSet("extract", env.stderr)
	only := fs.String("only", "all", "section to extract: all|plain|blocks|headings|links|assets|drawings")
	drawingTextsPath := fs.String("drawing-texts", "", "JSON file mapping <drawingId>:<version> to searchable text")
	jsonMode := fs.Bool("json", false, "output JSON")
	pos, err := parseArgsInterspersed(fs, args)
	if err != nil {
		return handleFlagError(env, jsonHint, err)
	}
	if len(pos) > 1 {
		return emitError(env, *jsonMode, "USAGE_ERROR", fmt.Sprintf("expected at most 1 input file, got %d", len(pos)), "", exitUsage)
	}

	switch *only {
	case "all", "plain", "blocks", "headings", "links", "assets", "drawings":
	default:
		return emitError(env, *jsonMode, "USAGE_ERROR", fmt.Sprintf("invalid --only %q (expected all|plain|blocks|headings|links|assets|drawings)", *only), "", exitUsage)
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

	var opts kdoc.ExtractOptions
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

	idx := kdoc.ExtractIndexWithOptions(doc, opts)
	if idx.Blocks == nil {
		idx.Blocks = []kdoc.ExtractedBlock{}
	}
	if idx.Headings == nil {
		idx.Headings = []kdoc.HeadingItem{}
	}
	if idx.DocLinks == nil {
		idx.DocLinks = []kdoc.DocumentLinkRef{}
	}
	if idx.AssetIDs == nil {
		idx.AssetIDs = []string{}
	}
	if idx.DrawingRefs == nil {
		idx.DrawingRefs = []kdoc.DrawingRef{}
	}

	if *jsonMode {
		var payload any
		switch *only {
		case "all":
			payload = idx
		case "plain":
			payload = map[string]any{"plain_text": idx.PlainText}
		case "blocks":
			payload = idx.Blocks
		case "headings":
			payload = idx.Headings
		case "links":
			payload = idx.DocLinks
		case "assets":
			payload = idx.AssetIDs
		case "drawings":
			payload = idx.DrawingRefs
		}
		if err := writeJSON(env.stdout, payload); err != nil {
			fmt.Fprintf(env.stderr, "kdoc extract: %v\n", err)
			return exitRuntime
		}
		return exitOK
	}

	writeExtractHuman(env.stdout, *only, idx)
	return exitOK
}

func parseKDocDocument(env ioEnv, jsonMode bool, raw []byte) (kdoc.Document, int) {
	var parsed any
	if err := decodeStrictJSON(raw, &parsed); err != nil {
		return nil, emitError(env, jsonMode, "INVALID_JSON", err.Error(), "", exitRuntime)
	}
	doc, ok := parsed.(map[string]any)
	if !ok {
		return nil, emitError(env, jsonMode, "INVALID_DOCUMENT", "expected a KDoc JSON object", "", exitValidation)
	}
	return kdoc.Document(doc), exitOK
}

func writeExtractHuman(w interface{ Write([]byte) (int, error) }, only string, idx kdoc.ExtractedIndex) {
	writePlain := func() {
		if idx.PlainText != "" {
			fmt.Fprintln(w, idx.PlainText)
		}
	}
	writeBlocks := func() {
		for _, b := range idx.Blocks {
			fmt.Fprintf(w, "%s (%s): %s\n", b.BlockID, b.BlockType, b.Text)
		}
	}
	writeHeadings := func() {
		for _, h := range idx.Headings {
			level := h.Level
			if level < 1 {
				level = 1
			}
			fmt.Fprintf(w, "%s %s [%s]\n", strings.Repeat("#", level), h.Text, h.BlockID)
		}
	}
	writeLinks := func() {
		for _, l := range idx.DocLinks {
			if l.BlockID != "" {
				fmt.Fprintf(w, "%s -> %s#%s\n", l.SourceBlockID, l.DocumentID, l.BlockID)
			} else {
				fmt.Fprintf(w, "%s -> %s\n", l.SourceBlockID, l.DocumentID)
			}
		}
	}
	writeAssets := func() {
		for _, id := range idx.AssetIDs {
			fmt.Fprintln(w, id)
		}
	}
	writeDrawings := func() {
		for _, d := range idx.DrawingRefs {
			fmt.Fprintf(w, "%s:%d\n", d.DrawingID, d.Version)
		}
	}

	switch only {
	case "plain":
		writePlain()
	case "blocks":
		writeBlocks()
	case "headings":
		writeHeadings()
	case "links":
		writeLinks()
	case "assets":
		writeAssets()
	case "drawings":
		writeDrawings()
	case "all":
		fmt.Fprintln(w, "Headings:")
		writeHeadings()
		fmt.Fprintln(w, "Links:")
		writeLinks()
		fmt.Fprintln(w, "Assets:")
		writeAssets()
		fmt.Fprintln(w, "Drawings:")
		writeDrawings()
		fmt.Fprintln(w, "Plain Text:")
		writePlain()
	}
}
