package main

import "fmt"

var (
	version = "dev"
	commit  = "none"
	date    = "unknown"
)

func runVersion(env ioEnv, args []string) int {
	jsonHint := hasJSONFlag(args)
	fs := newFlagSet("version", env.stderr)
	jsonMode := fs.Bool("json", false, "output JSON")
	pos, err := parseArgsInterspersed(fs, args)
	if err != nil {
		return handleFlagError(env, jsonHint, err)
	}
	if len(pos) > 0 {
		return emitError(env, *jsonMode, "USAGE_ERROR", fmt.Sprintf("unexpected arguments: %v", pos), "", exitUsage)
	}
	if *jsonMode {
		if err := writeJSON(env.stdout, map[string]any{
			"ok":      true,
			"version": version,
			"commit":  commit,
			"date":    date,
		}); err != nil {
			fmt.Fprintf(env.stderr, "kdoc version: %v\n", err)
			return exitRuntime
		}
		return exitOK
	}
	fmt.Fprintf(env.stdout, "kdoc %s (commit %s, built %s)\n", version, commit, date)
	return exitOK
}
