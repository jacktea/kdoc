package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"os"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer/markdown"
)

type patchErrorDetail struct {
	Code               string       `json:"code"`
	OpIndex            int          `json:"op_index"`
	Op                 string       `json:"op"`
	TargetBlockID      string       `json:"target_block_id"`
	EnclosingBlockID   string       `json:"enclosing_block_id"`
	EnclosingBlockType string       `json:"enclosing_block_type"`
	Path               string       `json:"path"`
	Message            string       `json:"message"`
	Issues             []kdoc.Issue `json:"issues"`
}

func runPatch(env ioEnv, args []string) int {
	jsonHint := hasJSONFlag(args)
	fs := newFlagSet("patch", env.stderr)
	var opsPath string
	var output string
	fs.StringVar(&opsPath, "ops", "", "JSON file of []kdoc.BlockPatchOp (or - for stdin)")
	fs.StringVar(&output, "output", "", "write patched document to file")
	fs.StringVar(&output, "o", "", "write patched document to file")
	inPlace := fs.Bool("in-place", false, "atomically overwrite the input file")
	jsonMode := fs.Bool("json", false, "output JSON envelope")
	pos, err := parseArgsInterspersed(fs, args)
	if err != nil {
		return handleFlagError(env, jsonHint, err)
	}
	if len(pos) > 1 {
		return emitError(env, *jsonMode, "USAGE_ERROR", fmt.Sprintf("expected at most 1 input file, got %d", len(pos)), "", exitUsage)
	}
	if opsPath == "" {
		return emitError(env, *jsonMode, "USAGE_ERROR", "--ops is required", "", exitUsage)
	}

	inputPath := "-"
	if len(pos) == 1 {
		inputPath = pos[0]
	}
	if inputPath == "-" && opsPath == "-" {
		return emitError(env, *jsonMode, "USAGE_ERROR", "cannot read both document and --ops from stdin", "", exitUsage)
	}
	if *inPlace && inputPath == "-" {
		return emitError(env, *jsonMode, "USAGE_ERROR", "--in-place requires an input file path", "", exitUsage)
	}
	if *inPlace && output != "" {
		return emitError(env, *jsonMode, "USAGE_ERROR", "--in-place cannot be combined with --output", "", exitUsage)
	}

	docRaw, err := readInput(env, inputPath)
	if err != nil {
		return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	doc, code := parseKDocDocument(env, *jsonMode, docRaw)
	if code != exitOK {
		return code
	}

	var opsRaw []byte
	if opsPath == "-" {
		opsRaw, err = readInput(env, "-")
	} else {
		opsRaw, err = os.ReadFile(opsPath)
	}
	if err != nil {
		return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	var ops []kdoc.BlockPatchOp
	if err := decodeStrictJSON(opsRaw, &ops); err != nil {
		return emitError(env, *jsonMode, "INVALID_PATCH_OPS", err.Error(), "", exitRuntime)
	}

	res, err := kdoc.ApplyBlockOps(doc, ops, markdown.ParseBlocks)
	if err != nil {
		var pe *kdoc.PatchError
		if errors.As(err, &pe) {
			issues := pe.Issues
			if issues == nil {
				issues = []kdoc.Issue{}
			}
			detail := patchErrorDetail{
				Code:               string(pe.Code),
				OpIndex:            pe.OpIndex,
				Op:                 pe.Op,
				TargetBlockID:      pe.TargetBlockID,
				EnclosingBlockID:   pe.EnclosingBlockID,
				EnclosingBlockType: pe.EnclosingBlockType,
				Path:               pe.Path,
				Message:            pe.Message,
				Issues:             issues,
			}
			if *jsonMode {
				_ = writeJSON(env.stdout, jsonErrorEnvelope{OK: false, Error: detail})
				return exitValidation
			}
			fmt.Fprintf(env.stderr, "patch rejected [%s] at op #%d (%s", detail.Code, detail.OpIndex, detail.Op)
			if detail.TargetBlockID != "" {
				fmt.Fprintf(env.stderr, " target=%s", detail.TargetBlockID)
			}
			fmt.Fprintf(env.stderr, "): %s\n", detail.Message)
			if detail.EnclosingBlockID != "" {
				fmt.Fprintf(env.stderr, "  hint: enclosing %s block id=%s\n", detail.EnclosingBlockType, detail.EnclosingBlockID)
			}
			if detail.Path != "" {
				fmt.Fprintf(env.stderr, "  path: %s\n", detail.Path)
			}
			for _, iss := range detail.Issues {
				fmt.Fprintf(env.stderr, "  - [%s] %s: %s\n", iss.Code, iss.Path, iss.Message)
			}
			return exitValidation
		}
		return emitError(env, *jsonMode, "PATCH_FAILED", err.Error(), "", exitValidation)
	}

	affected := res.AffectedBlockIDs
	if affected == nil {
		affected = []string{}
	}
	warnings := res.Warnings
	if warnings == nil {
		warnings = []string{}
	}

	var docBuf bytes.Buffer
	enc := json.NewEncoder(&docBuf)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", "  ")
	if err := enc.Encode(res.Doc); err != nil {
		return emitError(env, *jsonMode, "ENCODE_ERROR", err.Error(), "", exitRuntime)
	}

	targetPath := output
	if *inPlace {
		targetPath = inputPath
	}
	if targetPath != "" {
		if err := writeFileAtomic(targetPath, docBuf.Bytes(), 0o644); err != nil {
			return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
		}
		if *jsonMode {
			if err := writeJSON(env.stdout, map[string]any{
				"ok":                 true,
				"output":             targetPath,
				"affected_block_ids": affected,
				"warnings":           warnings,
			}); err != nil {
				fmt.Fprintf(env.stderr, "kdoc patch: %v\n", err)
				return exitRuntime
			}
		}
		return exitOK
	}

	if *jsonMode {
		if err := writeJSON(env.stdout, map[string]any{
			"ok":                 true,
			"affected_block_ids": affected,
			"warnings":           warnings,
			"doc":                res.Doc,
		}); err != nil {
			fmt.Fprintf(env.stderr, "kdoc patch: %v\n", err)
			return exitRuntime
		}
		return exitOK
	}

	if _, err := env.stdout.Write(docBuf.Bytes()); err != nil {
		fmt.Fprintf(env.stderr, "kdoc patch: %v\n", err)
		return exitRuntime
	}
	return exitOK
}
