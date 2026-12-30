package confluence_test

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/confluence"
	"github.com/jacktea/kdoc/transfer/markdown"
)

func TestParseRichConfluenceStorageFormat(t *testing.T) {
	t.Parallel()

	sample := `
<h1 style="text-align: center;">API Migration Guide</h1>
<p style="margin-left: 60px;">Formula H<sub>2</sub>O and note<sup>1</sup> with <span style="color: #2563eb; font-size: 16px; background-color: #fef08a;">styled</span> <ac:structured-macro ac:name="status"><ac:parameter ac:name="title">BETA</ac:parameter><ac:parameter ac:name="colour">yellow</ac:parameter></ac:structured-macro></p>
<p>Contact <ac:link><ri:user ri:account-id="user_42" /></ac:link> or view <ac:link><ri:page ri:space-key="ENG" ri:content-title="Auth Spec" /><ac:plain-text-link-body>Auth Docs</ac:plain-text-link-body></ac:link>.</p>
<ac:structured-macro ac:name="code">
  <ac:parameter ac:name="language">go</ac:parameter>
  <ac:parameter ac:name="title">Example</ac:parameter>
  <ac:parameter ac:name="linenumbers">true</ac:parameter>
  <ac:parameter ac:name="collapse">true</ac:parameter>
  <ac:plain-text-body><![CDATA[package main
func main() {}]]></ac:plain-text-body>
</ac:structured-macro>
<ac:structured-macro ac:name="warning">
  <ac:parameter ac:name="title">Heads Up</ac:parameter>
  <ac:rich-text-body><p>Rotate keys quarterly.</p></ac:rich-text-body>
</ac:structured-macro>
<ac:structured-macro ac:name="expand">
  <ac:parameter ac:name="title">Advanced</ac:parameter>
  <ac:rich-text-body><p>Hidden details.</p></ac:rich-text-body>
</ac:structured-macro>
<ac:task-list>
  <ac:task><ac:task-status>complete</ac:task-status><ac:task-body>Verify schema</ac:task-body></ac:task>
  <ac:task><ac:task-status>incomplete</ac:task-status><ac:task-body>Deploy</ac:task-body></ac:task>
</ac:task-list>
<table>
  <thead><tr><th style="text-align: center;" data-highlight-colour="#eef2ff">Col A</th><th align="right">Col B</th></tr></thead>
  <tbody><tr><td>Val 1</td><td style="text-align: right;">100</td></tr></tbody>
</table>
<ac:layout>
  <ac:layout-section ac:type="two_equal">
    <ac:layout-cell><p>Left col</p></ac:layout-cell>
    <ac:layout-cell><p>Right col</p></ac:layout-cell>
  </ac:layout-section>
</ac:layout>
<p><ac:image ac:alt="Arch" ac:width="400"><ri:attachment ri:filename="arch.png" /></ac:image></p>
<ac:structured-macro ac:name="toc" />
<ac:structured-macro ac:name="custom-widget"><ac:rich-text-body><p>Fallback text</p></ac:rich-text-body></ac:structured-macro>
`

	parsed, err := confluence.Parse([]byte(sample), confluence.ParseOptions{
		FileName: "guide.xhtml",
		ResolveAttachment: func(name string) (confluence.ResolvedAttachment, bool) {
			if name == "arch.png" {
				return confluence.ResolvedAttachment{
					AssetID:   "ast_arch_1",
					MediaType: "image/png",
					Data:      []byte{0x89, 'P', 'N', 'G'},
				}, true
			}
			return confluence.ResolvedAttachment{}, false
		},
		ResolvePageLink: func(spaceKey, title string) (string, string, bool) {
			if spaceKey == "ENG" && title == "Auth Spec" {
				return "doc_auth", "blk_intro", true
			}
			return "", "", false
		},
	})
	if err != nil {
		t.Fatalf("confluence.Parse failed: %v", err)
	}
	if parsed.ExplicitTitle != "API Migration Guide" {
		t.Fatalf("unexpected title: %q", parsed.ExplicitTitle)
	}

	verdict, issues := kdoc.NewFormal().Validate(parsed.Body)
	if verdict != kdoc.VerdictValid {
		t.Fatalf("generated invalid KDoc: %+v", issues)
	}

	encoded, _ := json.Marshal(parsed.Body)
	jsonStr := string(encoded)
	for _, want := range []string{
		`"type":"sub"`,
		`"type":"sup"`,
		`"type":"mention"`,
		`"userId":"user_42"`,
		`"type":"documentLink"`,
		`"documentId":"doc_auth"`,
		`"showLineNumbers":true`,
		`"collapsed":true`,
		`"type":"callout"`,
		`"kind":"warning"`,
		`"type":"details"`,
		`"type":"taskList"`,
		`"align":"center"`,
		`"align":"right"`,
		`"type":"columns"`,
		`"assetId":"ast_arch_1"`,
		`Fallback text`,
	} {
		if !strings.Contains(jsonStr, want) {
			t.Fatalf("expected %s in KDoc output:\n%s", want, jsonStr)
		}
	}

	// Verify Block ID inheritance on re-import.
	prev := cloneMap(t, parsed.Body)
	reimported, err := confluence.Parse([]byte(sample), confluence.ParseOptions{
		FileName:     "guide.xhtml",
		PreviousBody: prev,
	})
	if err != nil {
		t.Fatalf("reimport failed: %v", err)
	}
	prevH := prev["content"].([]any)[0].(map[string]any)["id"]
	reH := reimported.Body["content"].([]any)[0].(map[string]any)["id"]
	if prevH != reH {
		t.Fatalf("expected inherited heading block ID %v, got %v", prevH, reH)
	}

	// Verify downstream export to Markdown works cleanly.
	md, err := markdown.RenderKDoc(parsed.Body, markdown.Options{})
	if err != nil {
		t.Fatalf("markdown.RenderKDoc failed: %v", err)
	}
	if !strings.Contains(md, "| :---: | ---: |") {
		t.Fatalf("expected aligned Markdown separator row:\n%s", md)
	}
	_ = context.Background()
	_ = transfer.ErrInvalidKDoc
}

func TestConfluenceSecurityBoundaries(t *testing.T) {
	t.Parallel()

	// XXE / DOCTYPE / ENTITY must fail closed.
	for _, evil := range []string{
		`<!DOCTYPE html [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><p>&xxe;</p>`,
		`<!ENTITY lol "lol"><p>hi</p>`,
	} {
		if _, err := confluence.Parse([]byte(evil), confluence.ParseOptions{}); !errors.Is(err, confluence.ErrInvalidInput) {
			t.Fatalf("expected ErrInvalidInput for %q, got %v", evil, err)
		}
	}

	// Excessive nesting depth fails closed.
	deep := strings.Repeat("<div>", 200) + "<p>x</p>" + strings.Repeat("</div>", 200)
	if _, err := confluence.Parse([]byte(deep), confluence.ParseOptions{MaxXMLDepth: 32}); !errors.Is(err, confluence.ErrInvalidInput) {
		t.Fatalf("expected depth error, got %v", err)
	}

	// Oversized input fails closed.
	if _, err := confluence.Parse([]byte("<p>abcdef</p>"), confluence.ParseOptions{MaxInputBytes: 8}); !errors.Is(err, confluence.ErrInvalidInput) {
		t.Fatalf("expected size error, got %v", err)
	}

	// Scripts, iframes, javascript: links, event handlers, and unsafe images are stripped with warnings.
	xss := `<p onclick="alert(1)"><script>evil()</script><iframe src="https://evil.test"></iframe><a href="javascript:alert(1)">Click</a></p><ac:image><ri:url ri:value="javascript:alert(1)" /></ac:image>`
	parsed, err := confluence.Parse([]byte(xss), confluence.ParseOptions{})
	if err != nil {
		t.Fatalf("expected sanitized XSS input to parse, got %v", err)
	}
	raw, _ := json.Marshal(parsed.Body)
	if strings.Contains(string(raw), "javascript:") || strings.Contains(string(raw), "evil()") || strings.Contains(string(raw), "onclick") {
		t.Fatalf("unsafe XSS content survived sanitization: %s", string(raw))
	}
	if len(parsed.Warnings) == 0 {
		t.Fatal("expected html_stripped warnings")
	}

	// Entities must be decoded exactly once and HTML align must coexist with style background-color.
	entHTML := `<p>&amp;lt;literal&amp;gt;</p><table><tr><td style="background-color:#fee2e2" align="center"><p>Centered</p></td></tr></table>`
	entParsed, err := confluence.Parse([]byte(entHTML), confluence.ParseOptions{})
	if err != nil {
		t.Fatalf("entity/align parse failed: %v", err)
	}
	var entBuf bytes.Buffer
	entEnc := json.NewEncoder(&entBuf)
	entEnc.SetEscapeHTML(false)
	if err := entEnc.Encode(entParsed.Body); err != nil {
		t.Fatal(err)
	}
	entStr := entBuf.String()
	if !strings.Contains(entStr, "&lt;literal&gt;") {
		t.Fatalf("expected single-decoded entity &lt;literal&gt;, got %s", entStr)
	}
	if !strings.Contains(entStr, `"align":"center"`) || !strings.Contains(strings.ToLower(entStr), `"backgroundcolor":"#fee2e2"`) {
		t.Fatalf("expected both align and backgroundColor on tableCell, got %s", entStr)
	}
}

func TestConfluenceMarkdownRoundTripValidation(t *testing.T) {
	t.Parallel()

	src := `<h1>Round Trip</h1><p>H<sub>2</sub>O and x<sup>2</sup>.</p><table><tr><th align="center"><p>Col</p></th></tr><tr><td align="right"><p>Val</p></td></tr></table>`
	parsed, err := confluence.Parse([]byte(src), confluence.ParseOptions{})
	if err != nil {
		t.Fatal(err)
	}
	bundle, err := transfer.BuildSingleDocumentBundle(context.Background(), &transfer.DocumentContent{
		DocumentID: "rt-conf",
		Locale:     "en",
		Title:      "Round Trip",
		Body:       parsed.Body,
	}, nil)
	if err != nil {
		t.Fatal(err)
	}
	mdRes, err := markdown.ExportSingleDocument(bundle, markdown.Options{})
	if err != nil {
		t.Fatal(err)
	}
	reparsed, err := markdown.Parse(mdRes.Data, markdown.ParseOptions{FileName: "rt.md"})
	if err != nil {
		t.Fatalf("re-parse exported markdown failed: %v\nmd:\n%s", err, string(mdRes.Data))
	}
	if err := transfer.ValidateKDocBody(reparsed.Body); err != nil {
		t.Fatalf("round-tripped KDoc invalid: %v", err)
	}
}

func cloneMap(t *testing.T, src map[string]any) map[string]any {
	t.Helper()
	raw, err := json.Marshal(src)
	if err != nil {
		t.Fatal(err)
	}
	var out map[string]any
	if err := json.Unmarshal(raw, &out); err != nil {
		t.Fatal(err)
	}
	return out
}
