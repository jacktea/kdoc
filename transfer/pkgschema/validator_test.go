package pkgschema

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"

	"github.com/jacktea/kdoc/kdoc"
)

func TestEmbeddedPackageSchemas(t *testing.T) {
	wantIDs := []string{
		ManifestSchemaID,
		SpaceSchemaID,
		DocumentSchemaID,
		VariantSchemaID,
		ResourcesSchemaID,
		kdoc.FormalSchemaID,
	}
	if len(formalSchemas) != len(wantIDs) {
		t.Fatalf("expected %d schemas (5 package + kdoc v1 ref), got %d", len(wantIDs), len(formalSchemas))
	}
	for _, id := range wantIDs {
		if formalSchemas[id] == nil {
			t.Fatalf("missing embedded schema %q", id)
		}
	}
	for id := range formalSchemas {
		if strings.Contains(id, "/schemas/publication") {
			t.Fatalf("unexpected publication schema %q in pkgschema", id)
		}
	}
}

func TestPackageSchemaMatrix(t *testing.T) {
	casesPath := filepath.Join("..", "..", "schema", "dfpkg", "fixtures", "cases.json")
	report, err := RunMatrix(casesPath)
	if err != nil {
		t.Fatalf("RunMatrix failed: %v", err)
	}
	if !report.OK {
		for _, r := range report.Results {
			if !r.Matches {
				t.Errorf("case %s (%s) mismatch: verdict=%s issues=%+v", r.ID, r.Target, r.Verdict, r.Issues)
			}
		}
	}
	if len(report.Results) < 20 {
		t.Fatalf("expected >= 20 matrix entries, got %d", len(report.Results))
	}
}

func TestCachedValidatorsAndConcurrentValidate(t *testing.T) {
	targets := []string{
		"manifest", "space", "document", "variant",
		"assets", "drawings", "snippets", "files", "boards",
	}
	first := make(map[string]*kdoc.Validator, len(targets))
	for _, target := range targets {
		v := structuralValidator(target)
		if v == nil {
			t.Fatalf("expected non-nil validator for target %q", target)
		}
		if again := structuralValidator(target); again != v {
			t.Fatalf("target %q returned different *kdoc.Validator instance on repeat call", target)
		}
		first[target] = v
	}
	if got := structuralValidator("nonexistent"); got != nil {
		t.Fatalf("expected nil validator for unknown target, got %v", got)
	}

	casesPath := filepath.Join("..", "..", "schema", "dfpkg", "fixtures", "cases.json")
	raw, err := os.ReadFile(casesPath)
	if err != nil {
		t.Fatalf("read cases.json: %v", err)
	}
	var manifest MatrixManifest
	if err := json.Unmarshal(raw, &manifest); err != nil {
		t.Fatalf("unmarshal cases.json: %v", err)
	}

	var wg sync.WaitGroup
	errs := make(chan string, 32)
	for g := 0; g < 8; g++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for _, entry := range manifest.Entries {
				verdict, _, err := Validate(entry.Target, entry.Input)
				if err != nil {
					errs <- "Validate error: " + entry.ID + ": " + err.Error()
					return
				}
				if verdict != entry.Expect {
					errs <- "Validate verdict mismatch: " + entry.ID
					return
				}
			}
			if _, _, err := Validate("unknown", nil); err == nil {
				errs <- "expected error for unknown target"
				return
			}
		}()
	}
	wg.Wait()
	close(errs)
	for msg := range errs {
		t.Fatal(msg)
	}
}
