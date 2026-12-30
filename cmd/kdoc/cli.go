// Command kdoc provides a unified pure-Go CLI over the kdoc core and transfer codecs.
package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
)

const (
	exitOK         = 0
	exitRuntime    = 1
	exitUsage      = 2
	exitValidation = 3
)

type cliError struct {
	Code    string `json:"code"`
	Message string `json:"message"`
	Hint    string `json:"hint,omitempty"`
}

type jsonErrorEnvelope struct {
	OK    bool `json:"ok"`
	Error any  `json:"error"`
}

type ioEnv struct {
	stdin  io.Reader
	stdout io.Writer
	stderr io.Writer
}

type commandInfo struct {
	name    string
	summary string
	usage   string
	run     func(env ioEnv, args []string) int
}

func commands() []commandInfo {
	return []commandInfo{
		{
			name:    "validate",
			summary: "Validate a KDoc V1 document (authoring/formal, integrity, or structure layer)",
			usage:   "kdoc validate [file|-] [--layer all|authoring|formal|integrity|structure] [--json]",
			run:     runValidate,
		},
		{
			name:    "migrate",
			summary: "Validate version dispatch and emit a migrated current-version KDoc document",
			usage:   "kdoc migrate [file|-] [--output|-o path] [--json]",
			run:     runMigrate,
		},
		{
			name:    "extract",
			summary: "Extract plain text, blocks, headings, links, assets, and drawing references",
			usage:   "kdoc extract [file|-] [--only all|plain|blocks|headings|links|assets|drawings] [--drawing-texts path.json] [--json]",
			run:     runExtract,
		},
		{
			name:    "chunk",
			summary: "Split a KDoc document into structure-aware RAG chunks with block provenance",
			usage:   "kdoc chunk [file|-] [--max-tokens N] [--min-tokens N] [--overlap-blocks N] [--document-id ID] [--drawing-texts path.json] [--json]",
			run:     runChunk,
		},
		{
			name:    "patch",
			summary: "Apply atomic block patch operations to a KDoc document",
			usage:   "kdoc patch [file|-] --ops <ops.json|-> [--output|-o path] [--in-place] [--json]",
			run:     runPatch,
		},
		{
			name:    "convert",
			summary: "Convert Markdown, DOCX, or ReqIF into a KDoc V1 document",
			usage:   "kdoc convert [file|-] [--from auto|markdown|docx|reqif] [--filename name] [--output|-o path] [--json]",
			run:     runConvert,
		},
		{
			name:    "export",
			summary: "Export a KDoc document or .dfpkg archive to Markdown, DOCX, Typst, PDF, EPUB, or ReqIF",
			usage:   "kdoc export [file|-] --to markdown|docx|typst|pdf|epub|reqif [--output|-o path] [--title title] [--typst-bin path] [--font-dir path] [--json]",
			run:     runExport,
		},
		{
			name:    "diff",
			summary: "Compare two KDoc/Markdown documents, ReqIF packages, or a Word round-trip export",
			usage:   "kdoc diff <left> <right> [--mode auto|kdoc|reqif|docx-roundtrip] [--snapshot path.json] [--json]",
			run:     runDiff,
		},
		{
			name:    "pkg",
			summary: "Verify, unpack, or pack .dfpkg native lossless packages",
			usage:   "kdoc pkg <verify|unpack|pack> ...",
			run:     runPkg,
		},
		{
			name:    "mcp",
			summary: "Run the official stdio MCP (JSON-RPC 2.0) server for AI agents",
			usage:   "kdoc mcp [--root <dir>] [--policy <permissions.json>] [--max-bytes <N>] [--read-only]",
			run:     runMCP,
		},
		{
			name:    "version",
			summary: "Print CLI version information",
			usage:   "kdoc version [--json]",
			run:     runVersion,
		},
	}
}

func run(args []string, stdin io.Reader, stdout, stderr io.Writer) int {
	env := ioEnv{stdin: stdin, stdout: stdout, stderr: stderr}
	if len(args) == 0 {
		printGlobalHelp(stderr)
		return exitUsage
	}

	switch args[0] {
	case "--help", "-h":
		printGlobalHelp(stdout)
		return exitOK
	case "help":
		return runHelp(env, args[1:])
	case "--version", "-v":
		return runVersion(env, args[1:])
	}

	for _, cmd := range commands() {
		if cmd.name == args[0] {
			return cmd.run(env, args[1:])
		}
	}

	fmt.Fprintf(stderr, "kdoc: unknown command %q\n\n", args[0])
	printGlobalHelp(stderr)
	return exitUsage
}

func runHelp(env ioEnv, args []string) int {
	if len(args) == 0 {
		printGlobalHelp(env.stdout)
		return exitOK
	}
	target := args[0]
	for _, cmd := range commands() {
		if cmd.name == target {
			fmt.Fprintf(env.stdout, "%s\n\nUsage:\n  %s\n", cmd.summary, cmd.usage)
			return exitOK
		}
	}
	fmt.Fprintf(env.stderr, "kdoc: unknown command %q\n", target)
	return exitUsage
}

func printGlobalHelp(w io.Writer) {
	fmt.Fprintln(w, "kdoc - structured document CLI (KDoc V1)")
	fmt.Fprintln(w, "")
	fmt.Fprintln(w, "Usage:")
	fmt.Fprintln(w, "  kdoc <command> [options]")
	fmt.Fprintln(w, "")
	fmt.Fprintln(w, "Commands:")
	for _, cmd := range commands() {
		fmt.Fprintf(w, "  %-10s %s\n", cmd.name, cmd.summary)
	}
	fmt.Fprintln(w, "")
	fmt.Fprintln(w, "Flags:")
	fmt.Fprintln(w, "  -v, --version  Print version information")
	fmt.Fprintln(w, "  -h, --help     Show help for kdoc or a subcommand")
	fmt.Fprintln(w, "")
	fmt.Fprintln(w, "Exit codes:")
	fmt.Fprintln(w, "  0  success")
	fmt.Fprintln(w, "  1  I/O, runtime, conversion, or external renderer unavailable error")
	fmt.Fprintln(w, "  2  argument / usage error")
	fmt.Fprintln(w, "  3  validation, migration, patch, or package integrity/schema failure")
}

type boolFlag interface {
	IsBoolFlag() bool
}

// parseArgsInterspersed parses flags interspersed with positional arguments using
// a standard library flag.FlagSet, stopping flag interpretation after "--".
func parseArgsInterspersed(fs *flag.FlagSet, args []string) ([]string, error) {
	var flagArgs []string
	var posArgs []string
	for i := 0; i < len(args); i++ {
		arg := args[i]
		if arg == "--" {
			posArgs = append(posArgs, args[i+1:]...)
			break
		}
		if len(arg) > 1 && arg[0] == '-' {
			trimmed := strings.TrimLeft(arg, "-")
			if trimmed == "" {
				posArgs = append(posArgs, arg)
				continue
			}
			name, _, hasEq := strings.Cut(trimmed, "=")
			f := fs.Lookup(name)
			flagArgs = append(flagArgs, arg)
			if !hasEq && f != nil {
				if bf, ok := f.Value.(boolFlag); !ok || !bf.IsBoolFlag() {
					if i+1 < len(args) {
						i++
						flagArgs = append(flagArgs, args[i])
					}
				}
			}
			continue
		}
		posArgs = append(posArgs, arg)
	}
	if err := fs.Parse(flagArgs); err != nil {
		return nil, err
	}
	posArgs = append(posArgs, fs.Args()...)
	return posArgs, nil
}

func hasJSONFlag(args []string) bool {
	for _, arg := range args {
		if arg == "--" {
			return false
		}
		if arg == "--json" || arg == "-json" || arg == "--json=true" || arg == "-json=true" {
			return true
		}
	}
	return false
}

func newFlagSet(name string, stderr io.Writer) *flag.FlagSet {
	fs := flag.NewFlagSet("kdoc "+name, flag.ContinueOnError)
	fs.SetOutput(stderr)
	return fs
}

func handleFlagError(env ioEnv, jsonMode bool, err error) int {
	if errors.Is(err, flag.ErrHelp) {
		return exitOK
	}
	if jsonMode {
		return emitError(env, true, "USAGE_ERROR", err.Error(), "", exitUsage)
	}
	return exitUsage
}

func writeJSON(w io.Writer, v any) error {
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", "  ")
	if err := enc.Encode(v); err != nil {
		return err
	}
	_, err := w.Write(buf.Bytes())
	return err
}

func emitError(env ioEnv, jsonMode bool, code, message, hint string, exitCode int) int {
	if jsonMode {
		_ = writeJSON(env.stdout, jsonErrorEnvelope{
			OK: false,
			Error: cliError{
				Code:    code,
				Message: message,
				Hint:    hint,
			},
		})
		return exitCode
	}
	if hint != "" {
		fmt.Fprintf(env.stderr, "error [%s]: %s (%s)\n", code, message, hint)
	} else {
		fmt.Fprintf(env.stderr, "error [%s]: %s\n", code, message)
	}
	return exitCode
}

func readInput(env ioEnv, path string) ([]byte, error) {
	if path == "" || path == "-" {
		return io.ReadAll(env.stdin)
	}
	return os.ReadFile(path)
}

func writeFileAtomic(path string, data []byte, perm os.FileMode) error {
	dir := filepath.Dir(path)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	tmp, err := os.CreateTemp(dir, ".kdoc-tmp-*")
	if err != nil {
		return err
	}
	tmpName := tmp.Name()
	cleanup := true
	defer func() {
		if cleanup {
			_ = os.Remove(tmpName)
		}
	}()
	if _, err := tmp.Write(data); err != nil {
		_ = tmp.Close()
		return err
	}
	if err := tmp.Chmod(perm); err != nil {
		_ = tmp.Close()
		return err
	}
	if err := tmp.Close(); err != nil {
		return err
	}
	if err := os.Rename(tmpName, path); err != nil {
		return err
	}
	cleanup = false
	return nil
}

func decodeStrictJSON(raw []byte, dst any) error {
	dec := json.NewDecoder(bytes.NewReader(raw))
	if err := dec.Decode(dst); err != nil {
		return err
	}
	var trailing any
	if err := dec.Decode(&trailing); err != io.EOF {
		if err == nil {
			return errors.New("unexpected trailing JSON data")
		}
		return err
	}
	return nil
}

// safeJoinDir validates a POSIX relative path and joins it under rootDir,
// rejecting absolute paths, drive prefixes, backslashes, NUL bytes, ".."
// traversal, and escaping symlinks.
func safeJoinDir(rootDir, relPosix string) (string, error) {
	if relPosix == "" {
		return "", errors.New("empty relative path")
	}
	if strings.ContainsRune(relPosix, 0) {
		return "", fmt.Errorf("path contains NUL byte: %q", relPosix)
	}
	if strings.ContainsRune(relPosix, '\\') {
		return "", fmt.Errorf("path must use forward slashes: %q", relPosix)
	}
	if strings.HasPrefix(relPosix, "/") || filepath.IsAbs(relPosix) {
		return "", fmt.Errorf("absolute path not allowed: %q", relPosix)
	}
	if len(relPosix) >= 2 && ((relPosix[0] >= 'A' && relPosix[0] <= 'Z') || (relPosix[0] >= 'a' && relPosix[0] <= 'z')) && relPosix[1] == ':' {
		return "", fmt.Errorf("drive-prefixed path not allowed: %q", relPosix)
	}
	parts := strings.Split(relPosix, "/")
	for _, p := range parts {
		if p == "" || p == "." || p == ".." {
			return "", fmt.Errorf("invalid path segment in %q", relPosix)
		}
	}
	absRoot, err := filepath.Abs(rootDir)
	if err != nil {
		return "", err
	}
	if evalRoot, err := filepath.EvalSymlinks(absRoot); err == nil {
		absRoot = evalRoot
	}
	full := filepath.Join(absRoot, filepath.FromSlash(relPosix))
	rel, err := filepath.Rel(absRoot, full)
	if err != nil || rel == "." || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
		return "", fmt.Errorf("path escapes target directory: %q", relPosix)
	}
	// Walk existing prefix components to reject symlinks that escape absRoot.
	cur := absRoot
	for _, p := range parts {
		cur = filepath.Join(cur, p)
		info, err := os.Lstat(cur)
		if err != nil {
			if os.IsNotExist(err) {
				break
			}
			return "", err
		}
		if info.Mode()&os.ModeSymlink != 0 {
			return "", fmt.Errorf("symlink not allowed: %q", relPosix)
		}
	}
	return full, nil
}
