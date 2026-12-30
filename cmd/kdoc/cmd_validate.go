package main

import (
	"fmt"

	"github.com/jacktea/kdoc/kdoc"
)

func runValidate(env ioEnv, args []string) int {
	jsonHint := hasJSONFlag(args)
	fs := newFlagSet("validate", env.stderr)
	layer := fs.String("layer", "all", "validation layer: all|authoring|formal|integrity|structure")
	jsonMode := fs.Bool("json", false, "output JSON")
	pos, err := parseArgsInterspersed(fs, args)
	if err != nil {
		return handleFlagError(env, jsonHint, err)
	}
	if len(pos) > 1 {
		return emitError(env, *jsonMode, "USAGE_ERROR", fmt.Sprintf("expected at most 1 input file, got %d", len(pos)), "", exitUsage)
	}

	normalizedLayer := *layer
	if normalizedLayer == "all" || normalizedLayer == "authoring" {
		normalizedLayer = "formal"
	}
	switch normalizedLayer {
	case "formal", "integrity", "structure":
	default:
		return emitError(env, *jsonMode, "USAGE_ERROR", fmt.Sprintf("invalid --layer %q (expected all|authoring|formal|integrity|structure)", *layer), "", exitUsage)
	}

	inputPath := "-"
	if len(pos) == 1 {
		inputPath = pos[0]
	}
	raw, err := readInput(env, inputPath)
	if err != nil {
		return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	var doc any
	if err := decodeStrictJSON(raw, &doc); err != nil {
		return emitError(env, *jsonMode, "INVALID_JSON", err.Error(), "", exitRuntime)
	}

	v := kdoc.NewFormal()
	var (
		verdict string
		issues  []kdoc.Issue
	)
	switch normalizedLayer {
	case "formal":
		verdict, issues = v.Validate(doc)
	case "integrity":
		verdict, issues = v.ValidateIntegrity(doc)
	case "structure":
		issues = v.ValidateStructure(doc)
		if len(issues) == 0 {
			verdict = kdoc.VerdictValid
		} else {
			verdict = kdoc.VerdictInvalid
		}
	}
	if issues == nil {
		issues = []kdoc.Issue{}
	}
	ok := verdict == kdoc.VerdictValid

	if *jsonMode {
		if err := writeJSON(env.stdout, map[string]any{
			"ok":      ok,
			"layer":   normalizedLayer,
			"verdict": verdict,
			"issues":  issues,
		}); err != nil {
			fmt.Fprintf(env.stderr, "kdoc validate: %v\n", err)
			return exitRuntime
		}
		if ok {
			return exitOK
		}
		return exitValidation
	}

	if ok {
		fmt.Fprintf(env.stdout, "valid (layer: %s)\n", normalizedLayer)
		return exitOK
	}
	fmt.Fprintf(env.stderr, "invalid (layer: %s, %d issue(s)):\n", normalizedLayer, len(issues))
	for _, iss := range issues {
		path := iss.Path
		if path == "" {
			path = "/"
		}
		fmt.Fprintf(env.stderr, "  - [%s] %s: %s\n", iss.Code, path, iss.Message)
	}
	return exitValidation
}
