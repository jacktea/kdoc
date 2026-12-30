package main

import (
	"bytes"
	"encoding/json"
	"strings"
	"testing"
)

func execCLI(t *testing.T, args []string, stdin string) (int, string, string) {
	t.Helper()
	var stdout, stderr bytes.Buffer
	code := run(args, strings.NewReader(stdin), &stdout, &stderr)
	return code, stdout.String(), stderr.String()
}

func TestVersionAndHelp(t *testing.T) {
	origVersion, origCommit, origDate := version, commit, date
	version, commit, date = "0.1.0-test", "abc1234", "2026-12-30"
	defer func() { version, commit, date = origVersion, origCommit, origDate }()

	t.Run("version command", func(t *testing.T) {
		code, out, errOut := execCLI(t, []string{"version"}, "")
		if code != exitOK {
			t.Fatalf("expected exit 0, got %d (stderr=%q)", code, errOut)
		}
		if !strings.Contains(out, "0.1.0-test") || !strings.Contains(out, "abc1234") {
			t.Fatalf("unexpected version output: %q", out)
		}
	})

	t.Run("top-level flags", func(t *testing.T) {
		for _, flag := range []string{"--version", "-v"} {
			code, out, errOut := execCLI(t, []string{flag}, "")
			if code != exitOK {
				t.Fatalf("%s: expected exit 0, got %d (stderr=%q)", flag, code, errOut)
			}
			if !strings.Contains(out, "0.1.0-test") {
				t.Fatalf("%s: missing version in %q", flag, out)
			}
		}
	})

	t.Run("version json", func(t *testing.T) {
		code, out, errOut := execCLI(t, []string{"version", "--json"}, "")
		if code != exitOK {
			t.Fatalf("expected exit 0, got %d (stderr=%q)", code, errOut)
		}
		var payload struct {
			OK      bool   `json:"ok"`
			Version string `json:"version"`
			Commit  string `json:"commit"`
			Date    string `json:"date"`
		}
		if err := json.Unmarshal([]byte(out), &payload); err != nil {
			t.Fatalf("invalid json: %v (%q)", err, out)
		}
		if !payload.OK || payload.Version != "0.1.0-test" || payload.Commit != "abc1234" || payload.Date != "2026-12-30" {
			t.Fatalf("unexpected payload: %+v", payload)
		}
	})

	t.Run("help and unknown command", func(t *testing.T) {
		for _, args := range [][]string{{"--help"}, {"-h"}, {"help"}} {
			code, out, _ := execCLI(t, args, "")
			if code != exitOK {
				t.Fatalf("%v: expected exit 0, got %d", args, code)
			}
			if !strings.Contains(out, "validate") || !strings.Contains(out, "pkg") {
				t.Fatalf("%v: missing subcommands in help: %q", args, out)
			}
		}

		code, _, errOut := execCLI(t, []string{"no-such-cmd"}, "")
		if code != exitUsage {
			t.Fatalf("expected exit 2 for unknown command, got %d", code)
		}
		if errOut == "" {
			t.Fatalf("expected error message on stderr")
		}

		code, _, _ = execCLI(t, nil, "")
		if code != exitUsage {
			t.Fatalf("expected exit 2 when invoked without arguments, got %d", code)
		}
	})
}
