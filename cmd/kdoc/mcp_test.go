package main

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
)

type rpcEnvelope struct {
	JSONRPC string          `json:"jsonrpc"`
	ID      any             `json:"id"`
	Result  json.RawMessage `json:"result"`
	Error   *struct {
		Code    int    `json:"code"`
		Message string `json:"message"`
	} `json:"error"`
}

type toolCallResult struct {
	Content []struct {
		Type string `json:"type"`
		Text string `json:"text"`
	} `json:"content"`
	IsError bool `json:"isError"`
}

func runMCPSession(t *testing.T, args []string, lines []string) ([]rpcEnvelope, int, string) {
	t.Helper()
	var stdin bytes.Buffer
	for _, line := range lines {
		stdin.WriteString(line)
		stdin.WriteByte('\n')
	}
	var stdout, stderr bytes.Buffer
	code := run(append([]string{"mcp"}, args...), &stdin, &stdout, &stderr)
	var out []rpcEnvelope
	for _, rawLine := range strings.Split(stdout.String(), "\n") {
		if strings.TrimSpace(rawLine) == "" {
			continue
		}
		var env rpcEnvelope
		if err := json.Unmarshal([]byte(rawLine), &env); err != nil {
			t.Fatalf("stdout emitted non-JSON line %q: %v (stderr=%s)", rawLine, err, stderr.String())
		}
		out = append(out, env)
	}
	return out, code, stderr.String()
}

func decodeToolPayload(t *testing.T, env rpcEnvelope) (toolCallResult, map[string]any) {
	t.Helper()
	if env.Error != nil {
		t.Fatalf("unexpected RPC error: %+v", env.Error)
	}
	var res toolCallResult
	if err := json.Unmarshal(env.Result, &res); err != nil {
		t.Fatalf("decode toolCallResult: %v (%s)", err, string(env.Result))
	}
	if len(res.Content) != 1 || res.Content[0].Type != "text" {
		t.Fatalf("unexpected tool content: %+v", res.Content)
	}
	var payload map[string]any
	if err := json.Unmarshal([]byte(res.Content[0].Text), &payload); err != nil {
		t.Fatalf("decode tool payload JSON: %v (%s)", err, res.Content[0].Text)
	}
	return res, payload
}

func sampleMCPDoc() map[string]any {
	return map[string]any{
		"schema":  "kdoc",
		"version": 1,
		"type":    "document",
		"content": []any{
			map[string]any{
				"type":    "heading",
				"id":      "h1",
				"attrs":   map[string]any{"level": 1},
				"content": []any{map[string]any{"type": "text", "text": "Service Spec"}},
			},
			map[string]any{
				"type":    "paragraph",
				"id":      "p_locked",
				"content": []any{map[string]any{"type": "text", "text": "Immutable SLA clause."}},
			},
			map[string]any{
				"type": "table",
				"id":   "tbl1",
				"content": []any{
					map[string]any{
						"type": "tableRow",
						"id":   "tr1",
						"content": []any{
							map[string]any{
								"type": "tableCell",
								"id":   "tc1",
								"content": []any{
									map[string]any{
										"type":    "paragraph",
										"id":      "tc1_p",
										"content": []any{map[string]any{"type": "text", "text": "Old Cell"}},
									},
								},
							},
						},
					},
				},
			},
		},
	}
}

func mustJSONLine(t *testing.T, v any) string {
	t.Helper()
	b, err := json.Marshal(v)
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}

func TestMCPProtocolAndAgentClosedLoop(t *testing.T) {
	dir := t.TempDir()
	docPath := filepath.Join(dir, "spec.json")
	origDoc := sampleMCPDoc()
	origBytes, _ := json.MarshalIndent(origDoc, "", "  ")
	if err := os.WriteFile(docPath, origBytes, 0o644); err != nil {
		t.Fatal(err)
	}

	reqs := []string{
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": map[string]any{"protocolVersion": "2024-11-05"}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "method": "notifications/initialized"}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 2, "method": "ping"}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": map[string]any{"name": "kdoc_get_outline", "arguments": map[string]any{"path": "spec.json"}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": map[string]any{"name": "kdoc_read_blocks", "arguments": map[string]any{"path": "spec.json", "block_ids": []string{"tc1", "tc1_p", "nope"}, "format": "both"}}}),
		// Patching protected tableCell must fail with enclosing_block_id hint.
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": map[string]any{"name": "kdoc_patch", "arguments": map[string]any{
			"path":  "spec.json",
			"write": true,
			"ops":   []any{map[string]any{"op": "replace", "target_block_id": "tc1", "markdown": "New Cell"}},
		}}}),
		// Self-healing retry: replace enclosing table block (id=tbl1).
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": map[string]any{"name": "kdoc_patch", "arguments": map[string]any{
			"path":  "spec.json",
			"write": true,
			"ops": []any{map[string]any{
				"op":              "replace",
				"target_block_id": "tbl1",
				"blocks": []any{
					map[string]any{
						"type": "table",
						"id":   "tbl1",
						"content": []any{
							map[string]any{
								"type": "tableRow",
								"id":   "tr1",
								"content": []any{
									map[string]any{
										"type": "tableCell",
										"id":   "tc1",
										"content": []any{
											map[string]any{
												"type":    "paragraph",
												"id":      "tc1_p",
												"content": []any{map[string]any{"type": "text", "text": "Healed Cell"}},
											},
										},
									},
								},
							},
						},
					},
				},
			}},
		}}}),
		// Diff original doc vs patched file on disk.
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 8, "method": "tools/call", "params": map[string]any{"name": "kdoc_diff", "arguments": map[string]any{"left_doc": origDoc, "right_path": "spec.json"}}}),
		// Protocol error checks.
		"{not-valid-json",
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 9, "method": "unknown/method"}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 10, "method": "tools/call", "params": map[string]any{"name": "missing_tool"}}),
	}

	resps, code, stderr := runMCPSession(t, []string{"--root", dir}, reqs)
	if code != exitOK {
		t.Fatalf("expected exit 0, got %d (stderr=%s)", code, stderr)
	}
	if len(resps) != 11 {
		t.Fatalf("expected 11 responses (no response for notification), got %d: %+v", len(resps), resps)
	}

	// initialize echoes supported protocolVersion 2024-11-05.
	var initRes struct {
		ProtocolVersion string `json:"protocolVersion"`
	}
	if err := json.Unmarshal(resps[0].Result, &initRes); err != nil || initRes.ProtocolVersion != "2024-11-05" {
		t.Fatalf("unexpected initialize result: %s", string(resps[0].Result))
	}

	// tools/list contains all 9 tools.
	var listRes struct {
		Tools []struct {
			Name string `json:"name"`
		} `json:"tools"`
	}
	if err := json.Unmarshal(resps[2].Result, &listRes); err != nil {
		t.Fatalf("decode tools/list: %v", err)
	}
	var names []string
	for _, tool := range listRes.Tools {
		names = append(names, tool.Name)
	}
	wantTools := []string{
		"kdoc_get_outline",
		"kdoc_read_blocks",
		"kdoc_patch",
		"kdoc_diff",
		"kdoc_validate",
		"kdoc_migrate",
		"kdoc_convert",
		"kdoc_export",
		"kdoc_chunk",
	}
	if !reflect.DeepEqual(names, wantTools) {
		t.Fatalf("tools/list = %v, want %v", names, wantTools)
	}

	// kdoc_get_outline.
	outlineRes, outline := decodeToolPayload(t, resps[3])
	if outlineRes.IsError {
		t.Fatalf("outline failed: %+v", outline)
	}
	if headings, _ := outline["headings"].([]any); len(headings) != 1 {
		t.Fatalf("unexpected outline headings: %+v", outline)
	}
	if blocks, _ := outline["blocks"].([]any); len(blocks) != 3 {
		t.Fatalf("unexpected outline blocks: %+v", outline)
	}

	// kdoc_read_blocks.
	readRes, readPayload := decodeToolPayload(t, resps[4])
	if readRes.IsError {
		t.Fatalf("read_blocks failed: %+v", readPayload)
	}
	missing, _ := readPayload["missing_block_ids"].([]any)
	if len(missing) != 1 || missing[0] != "nope" {
		t.Fatalf("expected missing_block_ids=[nope], got %+v", readPayload["missing_block_ids"])
	}
	foundBlocks, _ := readPayload["blocks"].([]any)
	if len(foundBlocks) != 2 {
		t.Fatalf("expected 2 found blocks, got %+v", foundBlocks)
	}
	first := foundBlocks[0].(map[string]any)
	if first["top_level_block_id"] != "tbl1" || first["enclosing_replaceable_block_id"] != "tbl1" {
		t.Fatalf("unexpected provenance on tc1: %+v", first)
	}
	if first["block"] == nil {
		t.Fatalf("expected kdoc block content for format=both: %+v", first)
	}
	if _, hasMD := first["markdown"]; !hasMD {
		t.Fatalf("expected markdown field for format=both: %+v", first)
	}

	// Protected structural node patch failure.
	failRes, failPayload := decodeToolPayload(t, resps[5])
	if !failRes.IsError {
		t.Fatalf("expected protected_structural_node error, got %+v", failPayload)
	}
	if failPayload["code"] != "protected_structural_node" || failPayload["enclosing_block_id"] != "tbl1" {
		t.Fatalf("unexpected patch failure payload: %+v", failPayload)
	}
	if sugg, _ := failPayload["suggestion"].(string); !strings.Contains(sugg, "tbl1") {
		t.Fatalf("expected self-healing suggestion mentioning tbl1, got %q", sugg)
	}

	// Self-healing retry succeeded and wrote to disk.
	healRes, healPayload := decodeToolPayload(t, resps[6])
	if healRes.IsError || healPayload["wrote"] != true {
		t.Fatalf("expected healed write success, got isError=%v payload=%+v", healRes.IsError, healPayload)
	}
	updatedBytes, err := os.ReadFile(docPath)
	if err != nil || !strings.Contains(string(updatedBytes), "Healed Cell") {
		t.Fatalf("expected Healed Cell persisted to disk, err=%v content=%s", err, string(updatedBytes))
	}

	// Diff reports tbl1 modified.
	diffRes, diffPayload := decodeToolPayload(t, resps[7])
	if diffRes.IsError {
		t.Fatalf("diff failed: %+v", diffPayload)
	}
	summary := diffPayload["summary"].(map[string]any)
	if summary["modified"] != float64(1) {
		t.Fatalf("expected 1 modified block in diff summary, got %+v", summary)
	}

	// JSON-RPC protocol errors.
	if resps[8].Error == nil || resps[8].Error.Code != -32700 {
		t.Fatalf("expected -32700 parse error, got %+v", resps[8])
	}
	if resps[9].Error == nil || resps[9].Error.Code != -32601 {
		t.Fatalf("expected -32601 method not found, got %+v", resps[9])
	}
	if resps[10].Error == nil || resps[10].Error.Code != -32602 {
		t.Fatalf("expected -32602 invalid params for unknown tool, got %+v", resps[10])
	}
}

func TestMCPOtherToolsValidateMigrateConvertExportChunk(t *testing.T) {
	dir := t.TempDir()
	docPath := filepath.Join(dir, "doc.json")
	docBytes, _ := json.Marshal(sampleMCPDoc())
	if err := os.WriteFile(docPath, docBytes, 0o644); err != nil {
		t.Fatal(err)
	}

	reqs := []string{
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": map[string]any{"name": "kdoc_validate", "arguments": map[string]any{"path": "doc.json", "layer": "authoring"}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": map[string]any{"name": "kdoc_migrate", "arguments": map[string]any{"path": "doc.json"}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": map[string]any{"name": "kdoc_convert", "arguments": map[string]any{"content": "# Hello\n\nConverted text.", "from": "markdown", "filename": "note.md"}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": map[string]any{"name": "kdoc_export", "arguments": map[string]any{"path": "doc.json", "to": "markdown"}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": map[string]any{"name": "kdoc_export", "arguments": map[string]any{"path": "doc.json", "to": "docx", "output_path": "out/spec.docx"}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": map[string]any{"name": "kdoc_chunk", "arguments": map[string]any{"path": "doc.json", "document_id": "d-1", "max_tokens": 512}}}),
	}

	resps, code, stderr := runMCPSession(t, []string{"--root", dir}, reqs)
	if code != exitOK {
		t.Fatalf("expected exit 0, got %d (stderr=%s)", code, stderr)
	}

	if res, p := decodeToolPayload(t, resps[0]); res.IsError || p["ok"] != true {
		t.Fatalf("kdoc_validate failed: %+v", p)
	}
	if res, p := decodeToolPayload(t, resps[1]); res.IsError || p["status"] != "current" {
		t.Fatalf("kdoc_migrate failed: %+v", p)
	}
	if res, p := decodeToolPayload(t, resps[2]); res.IsError || p["format"] != "markdown" || p["document"] == nil {
		t.Fatalf("kdoc_convert failed: %+v", p)
	}
	if res, p := decodeToolPayload(t, resps[3]); res.IsError || !strings.Contains(p["content"].(string), "Service Spec") {
		t.Fatalf("kdoc_export markdown failed: %+v", p)
	}
	if res, p := decodeToolPayload(t, resps[4]); res.IsError || p["output_path"] != "out/spec.docx" {
		t.Fatalf("kdoc_export docx failed: %+v", p)
	}
	if info, err := os.Stat(filepath.Join(dir, "out/spec.docx")); err != nil || info.Size() == 0 {
		t.Fatalf("expected exported docx file, err=%v", err)
	}
	if res, p := decodeToolPayload(t, resps[5]); res.IsError || p["count"].(float64) < 1 || p["document_id"] != "d-1" {
		t.Fatalf("kdoc_chunk failed: %+v", p)
	}
}

func TestMCPSecurityBoundariesPolicySandboxSizeAndReadOnly(t *testing.T) {
	dir := t.TempDir()
	outside := t.TempDir()

	docPath := filepath.Join(dir, "doc.json")
	docBytes, _ := json.Marshal(sampleMCPDoc())
	if err := os.WriteFile(docPath, docBytes, 0o644); err != nil {
		t.Fatal(err)
	}
	secretPath := filepath.Join(outside, "secret.json")
	if err := os.WriteFile(secretPath, docBytes, 0o644); err != nil {
		t.Fatal(err)
	}
	escapeLink := filepath.Join(dir, "escape.json")
	if err := os.Symlink(secretPath, escapeLink); err != nil {
		t.Fatal(err)
	}
	escapeDirLink := filepath.Join(dir, "escape-dir")
	if err := os.Symlink(outside, escapeDirLink); err != nil {
		t.Fatal(err)
	}

	policyPath := filepath.Join(outside, "policy.json")
	if err := os.WriteFile(policyPath, []byte(`{"blocks":{"p_locked":"readonly"}}`), 0o644); err != nil {
		t.Fatal(err)
	}

	// 1. Server policy blocks editing p_locked even if caller requests editable.
	//    Caller permissions can still further tighten editing h1.
	reqs := []string{
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": map[string]any{"name": "kdoc_patch", "arguments": map[string]any{
			"path":        "doc.json",
			"write":       true,
			"permissions": map[string]any{"blocks": map[string]any{"p_locked": "editable"}},
			"ops":         []any{map[string]any{"op": "replace", "target_block_id": "p_locked", "markdown": "Tampered"}},
		}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": map[string]any{"name": "kdoc_patch", "arguments": map[string]any{
			"path":        "doc.json",
			"write":       false,
			"permissions": map[string]any{"blocks": map[string]any{"h1": "readonly"}},
			"ops":         []any{map[string]any{"op": "replace", "target_block_id": "h1", "markdown": "# Changed"}},
		}}}),
		// Path traversal & symlink escapes.
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": map[string]any{"name": "kdoc_get_outline", "arguments": map[string]any{"path": "../secret.json"}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": map[string]any{"name": "kdoc_get_outline", "arguments": map[string]any{"path": secretPath}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": map[string]any{"name": "kdoc_get_outline", "arguments": map[string]any{"path": "escape.json"}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": map[string]any{"name": "kdoc_convert", "arguments": map[string]any{"content": "# x", "from": "markdown", "output_path": "escape-dir/out.json"}}}),
	}

	resps, code, stderr := runMCPSession(t, []string{"--root", dir, "--policy", policyPath}, reqs)
	if code != exitOK {
		t.Fatalf("expected exit 0, got %d (stderr=%s)", code, stderr)
	}
	if res, p := decodeToolPayload(t, resps[0]); !res.IsError || p["code"] != "permission_denied" {
		t.Fatalf("expected server policy permission_denied, got isError=%v payload=%+v", res.IsError, p)
	}
	if res, p := decodeToolPayload(t, resps[1]); !res.IsError || p["code"] != "permission_denied" {
		t.Fatalf("expected caller tightening permission_denied, got isError=%v payload=%+v", res.IsError, p)
	}
	for i := 2; i <= 5; i++ {
		if res, p := decodeToolPayload(t, resps[i]); !res.IsError || p["code"] != "sandbox_violation" {
			t.Fatalf("req %d expected sandbox_violation, got isError=%v payload=%+v", i, res.IsError, p)
		}
	}

	// 2. --read-only rejects disk writes while allowing dry-run patch.
	roReqs := []string{
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": map[string]any{"name": "kdoc_patch", "arguments": map[string]any{
			"path":  "doc.json",
			"write": true,
			"ops":   []any{map[string]any{"op": "insert_after", "target_block_id": "p_locked", "markdown": "New"}},
		}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": map[string]any{"name": "kdoc_patch", "arguments": map[string]any{
			"path":  "doc.json",
			"write": false,
			"ops":   []any{map[string]any{"op": "insert_after", "target_block_id": "p_locked", "markdown": "New"}},
		}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": map[string]any{"name": "kdoc_export", "arguments": map[string]any{"path": "doc.json", "to": "markdown", "output_path": "out.md"}}}),
	}
	roResps, code, stderr := runMCPSession(t, []string{"--root", dir, "--read-only"}, roReqs)
	if code != exitOK {
		t.Fatalf("read-only exit %d stderr=%s", code, stderr)
	}
	if res, p := decodeToolPayload(t, roResps[0]); !res.IsError || p["code"] != "read_only_mode" {
		t.Fatalf("expected read_only_mode for patch write, got %+v", p)
	}
	if res, p := decodeToolPayload(t, roResps[1]); res.IsError {
		t.Fatalf("expected dry-run patch allowed in read-only mode, got %+v", p)
	}
	if res, p := decodeToolPayload(t, roResps[2]); !res.IsError || p["code"] != "read_only_mode" {
		t.Fatalf("expected read_only_mode for export output_path, got %+v", p)
	}

	// 3. Large request > 64KB works when within --max-bytes, and oversized frame/file rejected.
	bigText := strings.Repeat("a", 80*1024)
	bigReq := mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": map[string]any{"name": "kdoc_convert", "arguments": map[string]any{"content": bigText, "from": "markdown"}}})
	bigResps, code, stderr := runMCPSession(t, []string{"--root", dir}, []string{bigReq})
	if code != exitOK {
		t.Fatalf("80KB request failed: code=%d stderr=%s", code, stderr)
	}
	if res, p := decodeToolPayload(t, bigResps[0]); res.IsError || p["format"] != "markdown" {
		t.Fatalf("expected 80KB request success, got %+v", p)
	}

	tinyFile := filepath.Join(dir, "big.json")
	if err := os.WriteFile(tinyFile, []byte(strings.Repeat("x", 2048)), 0o644); err != nil {
		t.Fatal(err)
	}
	overFrame := mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 1, "method": "ping", "pad": strings.Repeat("a", 1200)})
	readTooBig := mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": map[string]any{"name": "kdoc_get_outline", "arguments": map[string]any{"path": "big.json"}}})
	limitResps, code, stderr := runMCPSession(t, []string{"--root", dir, "--max-bytes", "1024"}, []string{overFrame, readTooBig})
	if code != exitOK {
		t.Fatalf("limit test exit %d stderr=%s", code, stderr)
	}
	if limitResps[0].Error == nil || !strings.Contains(limitResps[0].Error.Message, "max_bytes") {
		t.Fatalf("expected oversized frame error, got %+v", limitResps[0])
	}
	if res, p := decodeToolPayload(t, limitResps[1]); !res.IsError || p["code"] != "file_too_large" {
		t.Fatalf("expected file_too_large, got isError=%v payload=%+v", res.IsError, p)
	}
}

func TestMCPNullIDValidateLayerAndSymlinkHardening(t *testing.T) {
	dir := t.TempDir()
	outside := t.TempDir()

	docPath := filepath.Join(dir, "doc.json")
	docBytes, _ := json.Marshal(sampleMCPDoc())
	if err := os.WriteFile(docPath, docBytes, 0o644); err != nil {
		t.Fatal(err)
	}
	secretPath := filepath.Join(outside, "secret.json")
	secretContent := []byte(`{"schema":"kdoc","version":1,"type":"document","content":[]}`)
	if err := os.WriteFile(secretPath, secretContent, 0o644); err != nil {
		t.Fatal(err)
	}
	danglingTarget := filepath.Join(outside, "created-via-symlink.json")

	if err := os.Symlink(secretPath, filepath.Join(dir, "link-file.json")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(danglingTarget, filepath.Join(dir, "link-dangling.json")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(dir, "link-dir")); err != nil {
		t.Fatal(err)
	}

	reqs := []string{
		// True notification without id emits no response.
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "method": "ping"}),
		// Explicit notifications/* emits no response even if id is null.
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": nil, "method": "notifications/initialized"}),
		// Non-notification requests with explicit id: null must return JSON-RPC errors with id: null.
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": nil, "method": "unknown/method"}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": nil, "method": "tools/call", "params": map[string]any{"name": "missing_tool"}}),
		// kdoc_validate layer handling: "all" preserved, undeclared "formal" rejected.
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": map[string]any{"name": "kdoc_validate", "arguments": map[string]any{"path": "doc.json", "layer": "all"}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": map[string]any{"name": "kdoc_validate", "arguments": map[string]any{"path": "doc.json", "layer": "formal"}}}),
		// Symlink escape regressions (read + write existing + write dangling + symlinked parent with ..).
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": map[string]any{"name": "kdoc_get_outline", "arguments": map[string]any{"path": "link-file.json"}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": map[string]any{"name": "kdoc_get_outline", "arguments": map[string]any{"path": "link-dir/../secret.json"}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": map[string]any{"name": "kdoc_convert", "arguments": map[string]any{"content": "# hijack", "from": "markdown", "output_path": "link-file.json"}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": map[string]any{"name": "kdoc_convert", "arguments": map[string]any{"content": "# hijack", "from": "markdown", "output_path": "link-dangling.json"}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": map[string]any{"name": "kdoc_convert", "arguments": map[string]any{"content": "# hijack", "from": "markdown", "output_path": "link-dir/../escape.json"}}}),
		// Direct symlinked directory traversal (without "..") must also be rejected.
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 8, "method": "tools/call", "params": map[string]any{"name": "kdoc_get_outline", "arguments": map[string]any{"path": "link-dir/secret.json"}}}),
		mustJSONLine(t, map[string]any{"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": map[string]any{"name": "kdoc_convert", "arguments": map[string]any{"content": "# hijack", "from": "markdown", "output_path": "link-dir/escape-direct.json"}}}),
	}

	resps, code, stderr := runMCPSession(t, []string{"--root", dir}, reqs)
	if code != exitOK {
		t.Fatalf("expected exit 0, got %d (stderr=%s)", code, stderr)
	}
	if len(resps) != 11 {
		t.Fatalf("expected 11 responses (2 notifications skipped), got %d: %+v", len(resps), resps)
	}
	if resps[0].ID != nil || resps[0].Error == nil || resps[0].Error.Code != -32601 {
		t.Fatalf("id:null unknown method = %+v, want id=null code=-32601", resps[0])
	}
	if resps[1].ID != nil || resps[1].Error == nil || resps[1].Error.Code != -32602 {
		t.Fatalf("id:null unknown tool = %+v, want id=null code=-32602", resps[1])
	}

	if res, p := decodeToolPayload(t, resps[2]); res.IsError || p["ok"] != true || p["layer"] != "all" {
		t.Fatalf("kdoc_validate layer=all got isError=%v payload=%+v", res.IsError, p)
	}
	if res, p := decodeToolPayload(t, resps[3]); !res.IsError || p["code"] != "invalid_arguments" {
		t.Fatalf("kdoc_validate layer=formal expected invalid_arguments, got isError=%v payload=%+v", res.IsError, p)
	}

	for i := 4; i <= 10; i++ {
		if res, p := decodeToolPayload(t, resps[i]); !res.IsError || p["code"] != "sandbox_violation" {
			t.Fatalf("resp %d expected sandbox_violation, got isError=%v payload=%+v", i, res.IsError, p)
		}
	}

	gotSecret, err := os.ReadFile(secretPath)
	if err != nil || !bytes.Equal(gotSecret, secretContent) {
		t.Fatalf("outside secret modified! err=%v got=%s", err, string(gotSecret))
	}
	if _, err := os.Stat(danglingTarget); !os.IsNotExist(err) {
		t.Fatalf("dangling symlink target should not exist, err=%v", err)
	}
	if _, err := os.Stat(filepath.Join(outside, "escape-direct.json")); !os.IsNotExist(err) {
		t.Fatalf("direct symlink target should not exist, err=%v", err)
	}
}
