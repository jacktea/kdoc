package main

import (
	"bytes"
	"encoding/json"
	"fmt"

	"github.com/jacktea/kdoc/kdoc"
)

func runMigrate(env ioEnv, args []string) int {
	jsonHint := hasJSONFlag(args)
	fs := newFlagSet("migrate", env.stderr)
	var output string
	fs.StringVar(&output, "output", "", "write migrated document to file")
	fs.StringVar(&output, "o", "", "write migrated document to file")
	jsonMode := fs.Bool("json", false, "output JSON envelope")
	pos, err := parseArgsInterspersed(fs, args)
	if err != nil {
		return handleFlagError(env, jsonHint, err)
	}
	if len(pos) > 1 {
		return emitError(env, *jsonMode, "USAGE_ERROR", fmt.Sprintf("expected at most 1 input file, got %d", len(pos)), "", exitUsage)
	}

	inputPath := "-"
	if len(pos) == 1 {
		inputPath = pos[0]
	}
	raw, err := readInput(env, inputPath)
	if err != nil {
		return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	var input any
	if err := decodeStrictJSON(raw, &input); err != nil {
		return emitError(env, *jsonMode, "INVALID_JSON", err.Error(), "", exitRuntime)
	}

	migrator, err := kdoc.NewMigrator(kdoc.FormalSchemaResource())
	if err != nil {
		return emitError(env, *jsonMode, "MIGRATOR_INIT_ERROR", err.Error(), "", exitRuntime)
	}
	result := migrator.Migrate(input)
	issues := result.Issues
	if issues == nil {
		issues = []kdoc.Issue{}
	}

	if result.Status != "current" {
		if *jsonMode {
			_ = writeJSON(env.stdout, map[string]any{
				"ok":     false,
				"status": result.Status,
				"issues": issues,
			})
			return exitValidation
		}
		fmt.Fprintf(env.stderr, "migration rejected (status: %s, %d issue(s)):\n", result.Status, len(issues))
		for _, iss := range issues {
			path := iss.Path
			if path == "" {
				path = "/"
			}
			fmt.Fprintf(env.stderr, "  - [%s] %s: %s\n", iss.Code, path, iss.Message)
		}
		return exitValidation
	}

	var docBuf bytes.Buffer
	enc := json.NewEncoder(&docBuf)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", "  ")
	if err := enc.Encode(result.Document); err != nil {
		return emitError(env, *jsonMode, "ENCODE_ERROR", err.Error(), "", exitRuntime)
	}

	if output != "" {
		if err := writeFileAtomic(output, docBuf.Bytes(), 0o644); err != nil {
			return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
		}
		if *jsonMode {
			if err := writeJSON(env.stdout, map[string]any{
				"ok":     true,
				"status": result.Status,
				"output": output,
				"issues": issues,
			}); err != nil {
				fmt.Fprintf(env.stderr, "kdoc migrate: %v\n", err)
				return exitRuntime
			}
		}
		return exitOK
	}

	if *jsonMode {
		if err := writeJSON(env.stdout, map[string]any{
			"ok":       true,
			"status":   result.Status,
			"document": result.Document,
			"issues":   issues,
		}); err != nil {
			fmt.Fprintf(env.stderr, "kdoc migrate: %v\n", err)
			return exitRuntime
		}
		return exitOK
	}

	if _, err := env.stdout.Write(docBuf.Bytes()); err != nil {
		fmt.Fprintf(env.stderr, "kdoc migrate: %v\n", err)
		return exitRuntime
	}
	return exitOK
}
