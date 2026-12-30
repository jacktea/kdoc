package main

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"github.com/jacktea/kdoc/transfer/docxroundtrip"
	"github.com/jacktea/kdoc/transfer/markdown"
	"github.com/jacktea/kdoc/transfer/reqif"
)

type kdocDiffSummary struct {
	Added     int `json:"added"`
	Removed   int `json:"removed"`
	Modified  int `json:"modified"`
	Moved     int `json:"moved"`
	Unchanged int `json:"unchanged"`
	Total     int `json:"total"`
}

type kdocDiffEntry struct {
	ID         string `json:"id"`
	Type       string `json:"type"`
	Status     string `json:"status"` // added|removed|modified|moved|unchanged
	LeftIndex  *int   `json:"left_index,omitempty"`
	RightIndex *int   `json:"right_index,omitempty"`
	Moved      bool   `json:"moved,omitempty"`
}

func runDiff(env ioEnv, args []string) int {
	jsonHint := hasJSONFlag(args)
	fs := newFlagSet("diff", env.stderr)
	mode := fs.String("mode", "auto", "diff mode: auto|kdoc|reqif|docx-roundtrip")
	snapshotPath := fs.String("snapshot", "", "path to round-trip snapshot JSON (for reqif or docx-roundtrip)")
	jsonMode := fs.Bool("json", false, "output JSON report")
	pos, err := parseArgsInterspersed(fs, args)
	if err != nil {
		return handleFlagError(env, jsonHint, err)
	}
	if len(pos) != 2 {
		return emitError(env, *jsonMode, "USAGE_ERROR", fmt.Sprintf("expected 2 input paths (<left> <right>), got %d", len(pos)), "", exitUsage)
	}
	switch *mode {
	case "auto", "kdoc", "reqif", "docx-roundtrip":
	default:
		return emitError(env, *jsonMode, "USAGE_ERROR", fmt.Sprintf("invalid --mode %q (expected auto|kdoc|reqif|docx-roundtrip)", *mode), "", exitUsage)
	}

	leftPath, rightPath := pos[0], pos[1]
	effectiveMode := *mode
	if effectiveMode == "auto" {
		effectiveMode = detectDiffMode(leftPath, rightPath, *snapshotPath)
	}

	switch effectiveMode {
	case "kdoc":
		return runKDocDiff(env, *jsonMode, leftPath, rightPath)
	case "reqif":
		return runReqIFDiff(env, *jsonMode, leftPath, rightPath, *snapshotPath)
	case "docx-roundtrip":
		return runDocxRoundTripDiff(env, *jsonMode, leftPath, rightPath, *snapshotPath)
	default:
		return exitUsage
	}
}

func detectDiffMode(leftPath, rightPath, snapshotPath string) string {
	le := strings.ToLower(filepath.Ext(leftPath))
	re := strings.ToLower(filepath.Ext(rightPath))
	if snapshotPath != "" && (le == ".docx" || re == ".docx") {
		return "docx-roundtrip"
	}
	if isReqIFExt(le) && isReqIFExt(re) {
		return "reqif"
	}
	return "kdoc"
}

func isReqIFExt(ext string) bool {
	return ext == ".reqif" || ext == ".reqifz"
}

func runKDocDiff(env ioEnv, jsonMode bool, leftPath, rightPath string) int {
	leftDoc, code := loadKDocOrMarkdown(env, jsonMode, leftPath)
	if code != exitOK {
		return code
	}
	rightDoc, code := loadKDocOrMarkdown(env, jsonMode, rightPath)
	if code != exitOK {
		return code
	}

	summary, entries := diffKDocBlocks(leftDoc, rightDoc)
	if jsonMode {
		if err := writeJSON(env.stdout, map[string]any{
			"ok":      true,
			"mode":    "kdoc",
			"left":    leftPath,
			"right":   rightPath,
			"summary": summary,
			"entries": entries,
		}); err != nil {
			fmt.Fprintf(env.stderr, "kdoc diff: %v\n", err)
			return exitRuntime
		}
		return exitOK
	}

	fmt.Fprintf(env.stdout, "kdoc diff: added=%d removed=%d modified=%d moved=%d unchanged=%d\n",
		summary.Added, summary.Removed, summary.Modified, summary.Moved, summary.Unchanged)
	for _, e := range entries {
		if e.Status == "unchanged" {
			continue
		}
		fmt.Fprintf(env.stdout, "  %-9s %s (%s)\n", e.Status, e.ID, e.Type)
	}
	return exitOK
}

func loadKDocOrMarkdown(env ioEnv, jsonMode bool, path string) (map[string]any, int) {
	raw, err := os.ReadFile(path)
	if err != nil {
		return nil, emitError(env, jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	ext := strings.ToLower(filepath.Ext(path))
	if ext == ".md" || ext == ".markdown" {
		parsed, err := markdown.Parse(raw, markdown.ParseOptions{FileName: filepath.Base(path)})
		if err != nil {
			return nil, emitError(env, jsonMode, "CONVERT_ERROR", err.Error(), "", exitRuntime)
		}
		return parsed.Body, exitOK
	}
	doc, code := parseKDocDocument(env, jsonMode, raw)
	if code != exitOK {
		return nil, code
	}
	return doc, exitOK
}

type blockItem struct {
	id        string
	blockType string
	index     int
	canonical string
}

func extractTopLevelBlocks(doc map[string]any) []blockItem {
	raw, _ := doc["content"].([]any)
	items := make([]blockItem, 0, len(raw))
	for i, elem := range raw {
		m, ok := elem.(map[string]any)
		if !ok {
			continue
		}
		id, _ := m["id"].(string)
		if id == "" {
			id = fmt.Sprintf("#%d", i)
		}
		bType, _ := m["type"].(string)
		canonBytes, _ := json.Marshal(m)
		items = append(items, blockItem{
			id:        id,
			blockType: bType,
			index:     i,
			canonical: string(canonBytes),
		})
	}
	return items
}

func diffKDocBlocks(leftDoc, rightDoc map[string]any) (kdocDiffSummary, []kdocDiffEntry) {
	left := extractTopLevelBlocks(leftDoc)
	right := extractTopLevelBlocks(rightDoc)

	leftByID := make(map[string]blockItem, len(left))
	for _, b := range left {
		leftByID[b.id] = b
	}
	rightByID := make(map[string]blockItem, len(right))
	for _, b := range right {
		rightByID[b.id] = b
	}

	var leftShared, rightShared []string
	for _, b := range left {
		if _, ok := rightByID[b.id]; ok {
			leftShared = append(leftShared, b.id)
		}
	}
	for _, b := range right {
		if _, ok := leftByID[b.id]; ok {
			rightShared = append(rightShared, b.id)
		}
	}
	stableIDs := lcsStrings(leftShared, rightShared)

	var summary kdocDiffSummary
	entries := make([]kdocDiffEntry, 0, len(left)+len(right))

	for _, rb := range right {
		rIdx := rb.index
		lb, exists := leftByID[rb.id]
		if !exists {
			summary.Added++
			entries = append(entries, kdocDiffEntry{
				ID:         rb.id,
				Type:       rb.blockType,
				Status:     "added",
				RightIndex: &rIdx,
			})
			continue
		}
		lIdx := lb.index
		moved := !stableIDs[rb.id]
		if lb.canonical != rb.canonical {
			summary.Modified++
			entries = append(entries, kdocDiffEntry{
				ID:         rb.id,
				Type:       rb.blockType,
				Status:     "modified",
				LeftIndex:  &lIdx,
				RightIndex: &rIdx,
				Moved:      moved,
			})
		} else if moved {
			summary.Moved++
			entries = append(entries, kdocDiffEntry{
				ID:         rb.id,
				Type:       rb.blockType,
				Status:     "moved",
				LeftIndex:  &lIdx,
				RightIndex: &rIdx,
				Moved:      true,
			})
		} else {
			summary.Unchanged++
			entries = append(entries, kdocDiffEntry{
				ID:         rb.id,
				Type:       rb.blockType,
				Status:     "unchanged",
				LeftIndex:  &lIdx,
				RightIndex: &rIdx,
			})
		}
	}

	for _, lb := range left {
		if _, exists := rightByID[lb.id]; !exists {
			lIdx := lb.index
			summary.Removed++
			entries = append(entries, kdocDiffEntry{
				ID:        lb.id,
				Type:      lb.blockType,
				Status:    "removed",
				LeftIndex: &lIdx,
			})
		}
	}

	summary.Total = len(entries)
	return summary, entries
}

func lcsStrings(a, b []string) map[string]bool {
	n, m := len(a), len(b)
	dp := make([][]int, n+1)
	for i := range dp {
		dp[i] = make([]int, m+1)
	}
	for i := n - 1; i >= 0; i-- {
		for j := m - 1; j >= 0; j-- {
			if a[i] == b[j] {
				dp[i][j] = dp[i+1][j+1] + 1
			} else if dp[i+1][j] >= dp[i][j+1] {
				dp[i][j] = dp[i+1][j]
			} else {
				dp[i][j] = dp[i][j+1]
			}
		}
	}
	keep := make(map[string]bool)
	i, j := 0, 0
	for i < n && j < m {
		if a[i] == b[j] {
			keep[a[i]] = true
			i++
			j++
		} else if dp[i+1][j] >= dp[i][j+1] {
			i++
		} else {
			j++
		}
	}
	return keep
}

func runReqIFDiff(env ioEnv, jsonMode bool, leftPath, rightPath, snapshotPath string) int {
	leftRaw, err := os.ReadFile(leftPath)
	if err != nil {
		return emitError(env, jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	rightRaw, err := os.ReadFile(rightPath)
	if err != nil {
		return emitError(env, jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	leftPkg, err := reqif.ReadPackage(leftRaw, reqif.ReadPackageOptions{})
	if err != nil {
		return emitError(env, jsonMode, "DIFF_ERROR", err.Error(), "", exitRuntime)
	}
	rightPkg, err := reqif.ReadPackage(rightRaw, reqif.ReadPackageOptions{})
	if err != nil {
		return emitError(env, jsonMode, "DIFF_ERROR", err.Error(), "", exitRuntime)
	}

	profile := profileForReqIF(leftPkg.Document)
	leftMapped, err := reqif.MapDocumentWithOptions(leftPkg.Document, profile, reqif.MapOptions{PackageFiles: leftPkg.Files})
	if err != nil {
		return emitError(env, jsonMode, "DIFF_ERROR", err.Error(), "", exitRuntime)
	}
	rightMapped, err := reqif.MapDocumentWithOptions(rightPkg.Document, profile, reqif.MapOptions{PackageFiles: rightPkg.Files})
	if err != nil {
		return emitError(env, jsonMode, "DIFF_ERROR", err.Error(), "", exitRuntime)
	}

	var snap *reqif.ExportSnapshot
	if snapshotPath != "" {
		snapRaw, err := os.ReadFile(snapshotPath)
		if err != nil {
			return emitError(env, jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
		}
		var s reqif.ExportSnapshot
		if err := decodeStrictJSON(snapRaw, &s); err != nil {
			return emitError(env, jsonMode, "INVALID_SNAPSHOT", err.Error(), "", exitRuntime)
		}
		snap = &s
	}

	report, err := reqif.Diff(reqif.DiffOptions{
		Base:     leftMapped,
		Imported: rightMapped,
		Current:  leftMapped,
		Snapshot: snap,
		Profile:  profile,
	})
	if err != nil {
		return emitError(env, jsonMode, "DIFF_ERROR", err.Error(), "", exitRuntime)
	}

	if jsonMode {
		if err := writeJSON(env.stdout, map[string]any{
			"ok":     true,
			"mode":   "reqif",
			"left":   leftPath,
			"right":  rightPath,
			"report": report,
		}); err != nil {
			fmt.Fprintf(env.stderr, "kdoc diff: %v\n", err)
			return exitRuntime
		}
		return exitOK
	}

	fmt.Fprintf(env.stdout, "reqif diff: items=%d comments=%d relations=%d warnings=%d\n",
		len(report.Items), len(report.Comments), len(report.RelationDiffs), len(report.Warnings))
	return exitOK
}

func runDocxRoundTripDiff(env ioEnv, jsonMode bool, leftPath, rightPath, snapshotPath string) int {
	if snapshotPath == "" {
		return emitError(env, jsonMode, "USAGE_ERROR", "--snapshot is required for docx-roundtrip mode", "", exitUsage)
	}
	snapRaw, err := os.ReadFile(snapshotPath)
	if err != nil {
		return emitError(env, jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	var snap docxroundtrip.ExportSnapshot
	if err := decodeStrictJSON(snapRaw, &snap); err != nil {
		return emitError(env, jsonMode, "INVALID_SNAPSHOT", err.Error(), "", exitRuntime)
	}

	docxPath := rightPath
	otherPath := leftPath
	if !strings.EqualFold(filepath.Ext(rightPath), ".docx") && strings.EqualFold(filepath.Ext(leftPath), ".docx") {
		docxPath = leftPath
		otherPath = rightPath
	}

	docxBytes, err := os.ReadFile(docxPath)
	if err != nil {
		return emitError(env, jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}

	opts := docxroundtrip.AnalyzeOptions{Snapshot: &snap}
	if strings.EqualFold(filepath.Ext(otherPath), ".json") {
		otherRaw, err := os.ReadFile(otherPath)
		if err != nil {
			return emitError(env, jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
		}
		doc, code := parseKDocDocument(env, jsonMode, otherRaw)
		if code != exitOK {
			return code
		}
		opts.CurrentDocument = doc
	}

	report, err := docxroundtrip.Analyze(docxBytes, opts)
	if err != nil {
		return emitError(env, jsonMode, "DIFF_ERROR", err.Error(), "", exitRuntime)
	}

	if jsonMode {
		if err := writeJSON(env.stdout, map[string]any{
			"ok":     true,
			"mode":   "docx-roundtrip",
			"left":   leftPath,
			"right":  rightPath,
			"report": report,
		}); err != nil {
			fmt.Fprintf(env.stderr, "kdoc diff: %v\n", err)
			return exitRuntime
		}
		return exitOK
	}

	fmt.Fprintf(env.stdout, "docx-roundtrip diff: items=%d comments=%d warnings=%d\n",
		len(report.Items), len(report.Comments), len(report.Warnings))
	return exitOK
}
