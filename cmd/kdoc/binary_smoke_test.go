package main

import (
	"bytes"
	"encoding/json"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func TestCompiledBinarySmoke(t *testing.T) {
	dir := t.TempDir()
	binName := "kdoc"
	if runtime.GOOS == "windows" {
		binName += ".exe"
	}
	binPath := filepath.Join(dir, binName)

	build := exec.Command("go", "build",
		"-ldflags", "-X main.version=0.1.0-smoke -X main.commit=deadbeef -X main.date=2026-12-30",
		"-o", binPath, ".",
	)
	build.Env = append(build.Environ(), "CGO_ENABLED=0", "GOTOOLCHAIN=local")
	if out, err := build.CombinedOutput(); err != nil {
		t.Fatalf("go build failed: %v\n%s", err, string(out))
	}

	// 1. version --json verifies ldflags injection.
	verCmd := exec.Command(binPath, "version", "--json")
	verOut, err := verCmd.Output()
	if err != nil {
		t.Fatalf("version failed: %v", err)
	}
	var ver map[string]any
	if err := json.Unmarshal(verOut, &ver); err != nil {
		t.Fatalf("bad version json: %v (%s)", err, string(verOut))
	}
	if ver["version"] != "0.1.0-smoke" || ver["commit"] != "deadbeef" {
		t.Fatalf("unexpected ldflags version: %+v", ver)
	}

	// 2. convert | validate | extract via real subprocess stdin/stdout.
	conv := exec.Command(binPath, "convert", "-", "--filename", "smoke.md")
	conv.Stdin = strings.NewReader("# Smoke Title\n\nSubprocess body.\n")
	kdocJSON, err := conv.Output()
	if err != nil {
		t.Fatalf("convert failed: %v", err)
	}

	val := exec.Command(binPath, "validate", "-", "--json")
	val.Stdin = bytes.NewReader(kdocJSON)
	valOut, err := val.Output()
	if err != nil {
		t.Fatalf("validate failed: %v (%s)", err, string(valOut))
	}

	ext := exec.Command(binPath, "extract", "-", "--only", "headings", "--json")
	ext.Stdin = bytes.NewReader(kdocJSON)
	extOut, err := ext.Output()
	if err != nil {
		t.Fatalf("extract failed: %v", err)
	}
	if !strings.Contains(string(extOut), "Smoke Title") {
		t.Fatalf("expected Smoke Title in headings output, got %s", string(extOut))
	}

	// 3. pkg verify via compiled binary.
	pkgPath := filepath.Join(dir, "smoke.dfpkg")
	buildSampleDfpkgFile(t, pkgPath, false)
	pkgVerify := exec.Command(binPath, "pkg", "verify", pkgPath)
	if out, err := pkgVerify.CombinedOutput(); err != nil {
		t.Fatalf("pkg verify failed: %v\n%s", err, string(out))
	}
}
