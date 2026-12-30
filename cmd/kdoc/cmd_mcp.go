package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"

	"github.com/jacktea/kdoc/kdoc"
)

const (
	defaultMCPMaxBytes = 10 * 1024 * 1024 // 10 MiB

	mcpProtocolLatest = "2025-03-26"
	mcpProtocolLegacy = "2024-11-05"

	rpcErrParseError     = -32700
	rpcErrInvalidRequest = -32600
	rpcErrMethodNotFound = -32601
	rpcErrInvalidParams  = -32602
)

var (
	errSandboxViolation = errors.New("path escapes sandbox root")
	errFileTooLarge     = errors.New("file exceeds max_bytes limit")
	errReadOnlyMode     = errors.New("write operations are disabled in --read-only mode")
)

type mcpServer struct {
	root      string
	maxBytes  int64
	readOnly  bool
	hasPolicy bool
	policy    kdoc.BlockPermissionConfig
	stderr    io.Writer
}

type rpcRequest struct {
	JSONRPC string          `json:"jsonrpc"`
	ID      json.RawMessage `json:"id,omitempty"`
	Method  string          `json:"method"`
	Params  json.RawMessage `json:"params,omitempty"`
}

type rpcResponse struct {
	JSONRPC string          `json:"jsonrpc"`
	ID      json.RawMessage `json:"id"`
	Result  any             `json:"result,omitempty"`
	Error   *rpcErrorObj    `json:"error,omitempty"`
}

type rpcErrorObj struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

type mcpToolDef struct {
	Name        string         `json:"name"`
	Description string         `json:"description"`
	InputSchema map[string]any `json:"inputSchema"`
}

type mcpToolContent struct {
	Type string `json:"type"`
	Text string `json:"text"`
}

type mcpToolResult struct {
	Content []mcpToolContent `json:"content"`
	IsError bool             `json:"isError"`
}

func runMCP(env ioEnv, args []string) int {
	fs := newFlagSet("mcp", env.stderr)
	rootFlag := fs.String("root", ".", "sandbox root directory for file reads and writes")
	policyFlag := fs.String("policy", "", "path to kdoc.BlockPermissionConfig JSON policy")
	maxBytes := fs.Int64("max-bytes", defaultMCPMaxBytes, "maximum JSON-RPC frame size and file read size in bytes")
	readOnly := fs.Bool("read-only", false, "disable all disk write operations")
	pos, err := parseArgsInterspersed(fs, args)
	if err != nil {
		return handleFlagError(env, false, err)
	}
	if len(pos) > 0 {
		return emitError(env, false, "USAGE_ERROR", fmt.Sprintf("unexpected arguments: %v", pos), "", exitUsage)
	}
	if *maxBytes <= 0 {
		return emitError(env, false, "USAGE_ERROR", "--max-bytes must be positive", "", exitUsage)
	}

	absRoot, err := filepath.Abs(*rootFlag)
	if err != nil {
		return emitError(env, false, "ROOT_ERROR", err.Error(), "", exitRuntime)
	}
	evalRoot, err := filepath.EvalSymlinks(absRoot)
	if err != nil {
		return emitError(env, false, "ROOT_ERROR", err.Error(), "", exitRuntime)
	}
	info, err := os.Stat(evalRoot)
	if err != nil || !info.IsDir() {
		return emitError(env, false, "ROOT_ERROR", fmt.Sprintf("sandbox root is not an accessible directory: %s", *rootFlag), "", exitRuntime)
	}

	srv := &mcpServer{
		root:     evalRoot,
		maxBytes: *maxBytes,
		readOnly: *readOnly,
		stderr:   env.stderr,
	}

	if *policyFlag != "" {
		rawPolicy, err := os.ReadFile(*policyFlag)
		if err != nil {
			return emitError(env, false, "POLICY_ERROR", err.Error(), "", exitRuntime)
		}
		var cfg kdoc.BlockPermissionConfig
		if err := decodeStrictJSON(rawPolicy, &cfg); err != nil {
			return emitError(env, false, "POLICY_ERROR", fmt.Sprintf("invalid permission policy JSON: %v", err), "", exitRuntime)
		}
		srv.hasPolicy = true
		srv.policy = cfg
	}

	if err := srv.serve(env.stdin, env.stdout); err != nil {
		fmt.Fprintf(env.stderr, "kdoc mcp: %v\n", err)
		return exitRuntime
	}
	return exitOK
}

func (s *mcpServer) serve(in io.Reader, out io.Writer) error {
	br := bufio.NewReaderSize(in, 64*1024)
	bw := bufio.NewWriter(out)

	writeResp := func(resp rpcResponse) error {
		if len(resp.ID) == 0 {
			resp.ID = json.RawMessage("null")
		}
		var buf bytes.Buffer
		enc := json.NewEncoder(&buf)
		enc.SetEscapeHTML(false)
		if err := enc.Encode(resp); err != nil {
			return err
		}
		if _, err := bw.Write(buf.Bytes()); err != nil {
			return err
		}
		return bw.Flush()
	}

	for {
		line, tooLarge, eof, err := readBoundedLine(br, s.maxBytes)
		if tooLarge {
			if wErr := writeResp(rpcResponse{
				JSONRPC: "2.0",
				ID:      json.RawMessage("null"),
				Error: &rpcErrorObj{
					Code:    rpcErrInvalidRequest,
					Message: fmt.Sprintf("request exceeds max_bytes limit (%d bytes)", s.maxBytes),
				},
			}); wErr != nil {
				return wErr
			}
			if eof {
				return nil
			}
			continue
		}
		if err != nil && !errors.Is(err, io.EOF) {
			return err
		}
		trimmed := bytes.TrimSpace(line)
		if len(trimmed) > 0 {
			if resp := s.handleLine(trimmed); resp != nil {
				if wErr := writeResp(*resp); wErr != nil {
					return wErr
				}
			}
		}
		if eof {
			return nil
		}
	}
}

func readBoundedLine(br *bufio.Reader, maxBytes int64) (line []byte, tooLarge bool, eof bool, err error) {
	var buf []byte
	for {
		chunk, rErr := br.ReadSlice('\n')
		if rErr == nil {
			if int64(len(buf))+int64(len(chunk)) > maxBytes+2 { // allow \r\n
				return nil, true, false, nil
			}
			buf = append(buf, chunk...)
			buf = bytes.TrimSuffix(buf, []byte{'\n'})
			buf = bytes.TrimSuffix(buf, []byte{'\r'})
			if int64(len(buf)) > maxBytes {
				return nil, true, false, nil
			}
			return buf, false, false, nil
		}
		if errors.Is(rErr, bufio.ErrBufferFull) {
			if int64(len(buf))+int64(len(chunk)) > maxBytes+2 {
				drainToNewline(br)
				return nil, true, false, nil
			}
			buf = append(buf, chunk...)
			continue
		}
		if errors.Is(rErr, io.EOF) {
			if int64(len(buf))+int64(len(chunk)) > maxBytes {
				return nil, true, true, nil
			}
			buf = append(buf, chunk...)
			buf = bytes.TrimSuffix(buf, []byte{'\r'})
			return buf, false, true, io.EOF
		}
		return nil, false, false, rErr
	}
}

func drainToNewline(br *bufio.Reader) {
	for {
		_, err := br.ReadSlice('\n')
		if err == nil || !errors.Is(err, bufio.ErrBufferFull) {
			return
		}
	}
}

func (s *mcpServer) handleLine(raw []byte) *rpcResponse {
	var req rpcRequest
	if err := json.Unmarshal(raw, &req); err != nil {
		return &rpcResponse{
			JSONRPC: "2.0",
			ID:      json.RawMessage("null"),
			Error:   &rpcErrorObj{Code: rpcErrParseError, Message: fmt.Sprintf("invalid JSON: %v", err)},
		}
	}
	if req.JSONRPC != "2.0" || req.Method == "" {
		return &rpcResponse{
			JSONRPC: "2.0",
			ID:      req.ID,
			Error:   &rpcErrorObj{Code: rpcErrInvalidRequest, Message: "expected jsonrpc 2.0 request with non-empty method"},
		}
	}
	// Notifications carry no id (or explicitly notifications/*).
	if req.Method == "notifications/initialized" || strings.HasPrefix(req.Method, "notifications/") {
		return nil
	}
	if len(req.ID) == 0 || bytes.Equal(bytes.TrimSpace(req.ID), []byte("null")) {
		// Unsolicited notification without id.
		return nil
	}

	switch req.Method {
	case "initialize":
		return s.handleInitialize(req)
	case "ping":
		return &rpcResponse{JSONRPC: "2.0", ID: req.ID, Result: map[string]any{}}
	case "tools/list":
		return &rpcResponse{
			JSONRPC: "2.0",
			ID:      req.ID,
			Result:  map[string]any{"tools": mcpToolDefinitions()},
		}
	case "tools/call":
		return s.handleToolsCall(req)
	default:
		return &rpcResponse{
			JSONRPC: "2.0",
			ID:      req.ID,
			Error:   &rpcErrorObj{Code: rpcErrMethodNotFound, Message: fmt.Sprintf("method not found: %s", req.Method)},
		}
	}
}

func (s *mcpServer) handleInitialize(req rpcRequest) *rpcResponse {
	var params struct {
		ProtocolVersion string `json:"protocolVersion"`
	}
	if len(req.Params) > 0 {
		if err := json.Unmarshal(req.Params, &params); err != nil {
			return &rpcResponse{
				JSONRPC: "2.0",
				ID:      req.ID,
				Error:   &rpcErrorObj{Code: rpcErrInvalidParams, Message: fmt.Sprintf("invalid initialize params: %v", err)},
			}
		}
	}
	negotiated := mcpProtocolLatest
	if params.ProtocolVersion == mcpProtocolLegacy || params.ProtocolVersion == mcpProtocolLatest {
		negotiated = params.ProtocolVersion
	}
	return &rpcResponse{
		JSONRPC: "2.0",
		ID:      req.ID,
		Result: map[string]any{
			"protocolVersion": negotiated,
			"capabilities":    map[string]any{"tools": map[string]any{}},
			"serverInfo": map[string]any{
				"name":    "kdoc-mcp",
				"version": version,
			},
		},
	}
}

func (s *mcpServer) handleToolsCall(req rpcRequest) *rpcResponse {
	var params struct {
		Name      string          `json:"name"`
		Arguments json.RawMessage `json:"arguments"`
	}
	if err := json.Unmarshal(req.Params, &params); err != nil || params.Name == "" {
		return &rpcResponse{
			JSONRPC: "2.0",
			ID:      req.ID,
			Error:   &rpcErrorObj{Code: rpcErrInvalidParams, Message: "tools/call requires params.name"},
		}
	}
	argsRaw := params.Arguments
	if len(bytes.TrimSpace(argsRaw)) == 0 {
		argsRaw = json.RawMessage("{}")
	}

	res, rpcErr := s.dispatchTool(params.Name, argsRaw)
	if rpcErr != nil {
		return &rpcResponse{
			JSONRPC: "2.0",
			ID:      req.ID,
			Error:   rpcErr,
		}
	}
	return &rpcResponse{
		JSONRPC: "2.0",
		ID:      req.ID,
		Result:  res,
	}
}

func toolJSONResult(payload any, isError bool) mcpToolResult {
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(payload); err != nil {
		return mcpToolResult{
			Content: []mcpToolContent{{Type: "text", Text: fmt.Sprintf(`{"ok":false,"code":"encode_error","message":%q}`, err.Error())}},
			IsError: true,
		}
	}
	return mcpToolResult{
		Content: []mcpToolContent{{Type: "text", Text: strings.TrimSuffix(buf.String(), "\n")}},
		IsError: isError,
	}
}

func toolError(code, message string) mcpToolResult {
	return toolJSONResult(map[string]any{
		"ok":      false,
		"code":    code,
		"message": message,
	}, true)
}

func isWithinRoot(root, candidate string, strict bool) bool {
	rel, err := filepath.Rel(root, candidate)
	if err != nil {
		return false
	}
	if rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
		return false
	}
	if strict && rel == "." {
		return false
	}
	return true
}

func (s *mcpServer) resolveSandboxPath(rawPath string, forWrite bool) (string, error) {
	if rawPath == "" {
		return "", fmt.Errorf("%w: empty path", errSandboxViolation)
	}
	if strings.ContainsRune(rawPath, 0) {
		return "", fmt.Errorf("%w: path contains NUL byte", errSandboxViolation)
	}
	var candidate string
	if filepath.IsAbs(rawPath) {
		candidate = filepath.Clean(rawPath)
	} else {
		candidate = filepath.Join(s.root, rawPath)
	}
	if !isWithinRoot(s.root, candidate, true) {
		return "", fmt.Errorf("%w: %s", errSandboxViolation, rawPath)
	}

	if !forWrite {
		eval, err := filepath.EvalSymlinks(candidate)
		if err == nil {
			if !isWithinRoot(s.root, eval, true) {
				return "", fmt.Errorf("%w: symlink resolves outside root: %s", errSandboxViolation, rawPath)
			}
			return eval, nil
		}
		if os.IsNotExist(err) {
			if err := s.checkExistingAncestorInRoot(candidate); err != nil {
				return "", err
			}
			return "", err
		}
		return "", err
	}

	// Write target: check existing path/symlink or deepest existing ancestor.
	if _, lerr := os.Lstat(candidate); lerr == nil {
		eval, err := filepath.EvalSymlinks(candidate)
		if err != nil {
			return "", fmt.Errorf("%w: cannot resolve symlink target: %s", errSandboxViolation, rawPath)
		}
		if !isWithinRoot(s.root, eval, true) {
			return "", fmt.Errorf("%w: symlink resolves outside root: %s", errSandboxViolation, rawPath)
		}
		return eval, nil
	} else if !os.IsNotExist(lerr) {
		return "", lerr
	}

	resolved, err := s.resolveNewWritePath(candidate)
	if err != nil {
		return "", err
	}
	return resolved, nil
}

func (s *mcpServer) checkExistingAncestorInRoot(candidate string) error {
	cur := filepath.Dir(candidate)
	for {
		eval, err := filepath.EvalSymlinks(cur)
		if err == nil {
			if !isWithinRoot(s.root, eval, false) {
				return fmt.Errorf("%w: parent escapes root", errSandboxViolation)
			}
			return nil
		}
		if !os.IsNotExist(err) {
			return err
		}
		parent := filepath.Dir(cur)
		if parent == cur {
			return fmt.Errorf("%w: no existing parent in root", errSandboxViolation)
		}
		cur = parent
	}
}

func (s *mcpServer) resolveNewWritePath(candidate string) (string, error) {
	var missing []string
	cur := candidate
	for {
		_, lerr := os.Lstat(cur)
		if lerr == nil {
			eval, err := filepath.EvalSymlinks(cur)
			if err != nil {
				return "", fmt.Errorf("%w: cannot resolve ancestor symlink", errSandboxViolation)
			}
			if !isWithinRoot(s.root, eval, false) {
				return "", fmt.Errorf("%w: parent symlink escapes root", errSandboxViolation)
			}
			full := eval
			for i := len(missing) - 1; i >= 0; i-- {
				seg := missing[i]
				if seg == "" || seg == "." || seg == ".." {
					return "", fmt.Errorf("%w: invalid path segment %q", errSandboxViolation, seg)
				}
				full = filepath.Join(full, seg)
			}
			if !isWithinRoot(s.root, full, true) {
				return "", fmt.Errorf("%w: output escapes root", errSandboxViolation)
			}
			return full, nil
		}
		if !os.IsNotExist(lerr) {
			return "", lerr
		}
		parent := filepath.Dir(cur)
		if parent == cur {
			return "", fmt.Errorf("%w: output escapes root", errSandboxViolation)
		}
		missing = append(missing, filepath.Base(cur))
		cur = parent
	}
}

func (s *mcpServer) readSandboxFile(rawPath string) ([]byte, string, error) {
	resolved, err := s.resolveSandboxPath(rawPath, false)
	if err != nil {
		return nil, "", err
	}
	f, err := os.Open(resolved)
	if err != nil {
		return nil, "", err
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil {
		return nil, "", err
	}
	if info.IsDir() {
		return nil, "", fmt.Errorf("path is a directory: %s", rawPath)
	}
	if info.Size() > s.maxBytes {
		return nil, "", fmt.Errorf("%w: %d > %d", errFileTooLarge, info.Size(), s.maxBytes)
	}
	data, err := io.ReadAll(io.LimitReader(f, s.maxBytes+1))
	if err != nil {
		return nil, "", err
	}
	if int64(len(data)) > s.maxBytes {
		return nil, "", fmt.Errorf("%w: > %d", errFileTooLarge, s.maxBytes)
	}
	return data, resolved, nil
}

func (s *mcpServer) writeSandboxFile(rawPath string, data []byte) (string, error) {
	if s.readOnly {
		return "", errReadOnlyMode
	}
	resolved, err := s.resolveSandboxPath(rawPath, true)
	if err != nil {
		return "", err
	}
	if err := writeFileAtomic(resolved, data, 0o644); err != nil {
		return "", err
	}
	return resolved, nil
}

func mapPathOrIOError(err error) mcpToolResult {
	switch {
	case errors.Is(err, errReadOnlyMode):
		return toolError("read_only_mode", err.Error())
	case errors.Is(err, errSandboxViolation):
		return toolError("sandbox_violation", err.Error())
	case errors.Is(err, errFileTooLarge):
		return toolError("file_too_large", err.Error())
	default:
		return toolError("io_error", err.Error())
	}
}
