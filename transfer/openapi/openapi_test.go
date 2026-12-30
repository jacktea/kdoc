package openapi_test

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/docx"
	"github.com/jacktea/kdoc/transfer/epub"
	"github.com/jacktea/kdoc/transfer/markdown"
	"github.com/jacktea/kdoc/transfer/openapi"
	"github.com/jacktea/kdoc/transfer/typst"
)

const sampleYAML = `
openapi: "3.0.3"
info:
  title: Orders API
  version: "1.2.0"
  description: Manage customer orders.
servers:
  - url: https://api.example.com/v1
components:
  parameters:
    OrderID:
      name: orderId
      in: path
      required: true
      schema:
        type: string
      description: Order identifier
paths:
  /orders/{orderId}:
    get:
      operationId: getOrder
      summary: Fetch one order
      description: Returns full order details.
      deprecated: true
      tags: [orders]
      parameters:
        - $ref: "#/components/parameters/OrderID"
      responses:
        "200":
          description: OK
        "404":
          description: Not found
`

func TestParseYAMLResolveExportAndGenerateKDoc(t *testing.T) {
	t.Parallel()

	reg := openapi.NewRegistry()
	spec, err := reg.RegisterBytes("orders_api", []byte(sampleYAML))
	if err != nil {
		t.Fatalf("RegisterBytes failed: %v", err)
	}
	if spec.Title != "Orders API" || len(spec.Operations) != 1 {
		t.Fatalf("unexpected spec: %+v", spec)
	}
	op := spec.Operations[0]
	if op.Method != "GET" || !op.Deprecated || len(op.Parameters) != 1 || op.Parameters[0].Name != "orderId" {
		t.Fatalf("unexpected operation: %+v", op)
	}

	doc, err := openapi.GenerateKDoc(spec, openapi.GenerateOptions{APIDefinitionID: "orders_api"})
	if err != nil {
		t.Fatalf("GenerateKDoc failed: %v", err)
	}
	if verdict, issues := kdoc.NewFormal().Validate(doc); verdict != kdoc.VerdictValid {
		t.Fatalf("generated invalid KDoc: %+v", issues)
	}

	bundle, err := transfer.BuildSingleDocumentBundle(context.Background(), &transfer.DocumentContent{
		DocumentID: "doc-api",
		Locale:     "en",
		Title:      "Orders API",
		Body:       doc,
	}, reg.AsResolver(nil))
	if err != nil {
		t.Fatalf("BuildSingleDocumentBundle failed: %v", err)
	}

	mdRes, err := markdown.ExportSingleDocument(bundle, markdown.Options{})
	if err != nil {
		t.Fatalf("markdown export failed: %v", err)
	}
	md := string(mdRes.Data)
	if !strings.Contains(md, "Fetch one order") || !strings.Contains(md, "GET /orders/{orderId}") {
		t.Fatalf("expected resolved apiRef summary in markdown:\n%s", md)
	}

	typPkg, err := typst.Generate(bundle, typst.Options{SingleDocument: true})
	if err != nil {
		t.Fatalf("typst generate failed: %v", err)
	}
	if !strings.Contains(typPkg.CombinedTypst(), "Fetch one order") {
		t.Fatalf("expected resolved apiRef summary in typst")
	}

	if _, err := docx.ExportSingleDocument(bundle, docx.Options{}); err != nil {
		t.Fatalf("docx export failed: %v", err)
	}
	if _, err := epub.ExportSpaceWithResolver(context.Background(), bundle, epub.Options{BookTitle: "Orders API"}, reg.AsResolver(nil)); err != nil {
		t.Fatalf("epub export failed: %v", err)
	}
}

func TestOpenAPISecurityAndCycleGuards(t *testing.T) {
	t.Parallel()

	// Remote $ref must be rejected (no SSRF).
	remote := `{"openapi":"3.1.0","info":{"title":"Evil"},"paths":{"/x":{"get":{"parameters":[{"$ref":"https://evil.example/p.json"}]}}}}`
	if _, err := openapi.Parse([]byte(remote), openapi.ParseOptions{}); !errors.Is(err, openapi.ErrInvalidSpec) {
		t.Fatalf("expected remote $ref error, got %v", err)
	}

	// Cyclic $ref must be rejected.
	cyclic := `{"openapi":"3.0.0","info":{"title":"Loop"},"components":{"parameters":{"A":{"$ref":"#/components/parameters/B"},"B":{"$ref":"#/components/parameters/A"}}},"paths":{"/x":{"get":{"parameters":[{"$ref":"#/components/parameters/A"}]}}}}`
	if _, err := openapi.Parse([]byte(cyclic), openapi.ParseOptions{}); !errors.Is(err, openapi.ErrInvalidSpec) {
		t.Fatalf("expected cyclic $ref error, got %v", err)
	}

	// Unsupported Swagger 2.0 must fail closed.
	swagger2 := `{"swagger":"2.0","info":{"title":"Old"}}`
	if _, err := openapi.Parse([]byte(swagger2), openapi.ParseOptions{}); !errors.Is(err, openapi.ErrInvalidSpec) {
		t.Fatalf("expected unsupported version error, got %v", err)
	}

	// Explicit invalid APIDefinitionID must fail closed instead of rewriting silently.
	validSpec, err := openapi.Parse([]byte(`{"openapi":"3.0.3","info":{"title":"OK"},"paths":{}}`), openapi.ParseOptions{})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := openapi.GenerateKDoc(validSpec, openapi.GenerateOptions{APIDefinitionID: "bad id!"}); !errors.Is(err, openapi.ErrInvalidSpec) {
		t.Fatalf("expected invalid apiDefinitionId error, got %v", err)
	}
}
