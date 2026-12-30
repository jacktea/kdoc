package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/docx"
	"github.com/jacktea/kdoc/transfer/epub"
	"github.com/jacktea/kdoc/transfer/markdown"
	"github.com/jacktea/kdoc/transfer/nativepkg"
	"github.com/jacktea/kdoc/transfer/openapi"
	"github.com/jacktea/kdoc/transfer/reqif"
	"github.com/jacktea/kdoc/transfer/typst"
)

type stringListFlag []string

func (s *stringListFlag) String() string { return strings.Join(*s, ",") }
func (s *stringListFlag) Set(v string) error {
	*s = append(*s, v)
	return nil
}

type exportSourceDoc struct {
	id    string
	title string
	body  map[string]any
}

type exportInput struct {
	bundle    *transfer.ExportBundle
	resolver  transfer.Resolver
	singleDoc bool
	title     string
	docs      []exportSourceDoc
	closer    func() error
}

func runExport(env ioEnv, args []string) int {
	jsonHint := hasJSONFlag(args)
	fs := newFlagSet("export", env.stderr)
	to := fs.String("to", "", "target format: markdown|docx|typst|pdf|epub|reqif")
	var output string
	fs.StringVar(&output, "output", "", "output file path (or directory for --to typst)")
	fs.StringVar(&output, "o", "", "output file path (or directory for --to typst)")
	title := fs.String("title", "", "override exported document/book title")
	typstBin := fs.String("typst-bin", "", "path to external typst binary (for --to pdf)")
	fontDir := fs.String("font-dir", "", "optional font directory passed to typst (for --to pdf)")
	templateFlag := fs.String("template", "", "built-in Typst template name or path to custom .typ template")
	themeFlag := fs.String("theme", "", "path to JSON or YAML Typst theme file")
	var openAPIFlags stringListFlag
	fs.Var(&openAPIFlags, "openapi", "OpenAPI 3.x spec for apiRef resolution: [apiDefId=]path (repeatable)")
	jsonMode := fs.Bool("json", false, "output JSON metadata (requires -o for binary exports)")
	pos, err := parseArgsInterspersed(fs, args)
	if err != nil {
		return handleFlagError(env, jsonHint, err)
	}
	if len(pos) > 1 {
		return emitError(env, *jsonMode, "USAGE_ERROR", fmt.Sprintf("expected at most 1 input file, got %d", len(pos)), "", exitUsage)
	}
	switch *to {
	case "markdown", "docx", "typst", "pdf", "epub", "reqif":
	default:
		if *to == "" {
			return emitError(env, *jsonMode, "USAGE_ERROR", "--to is required (markdown|docx|typst|pdf|epub|reqif)", "", exitUsage)
		}
		return emitError(env, *jsonMode, "USAGE_ERROR", fmt.Sprintf("invalid --to %q (expected markdown|docx|typst|pdf|epub|reqif)", *to), "", exitUsage)
	}

	inputPath := "-"
	if len(pos) == 1 {
		inputPath = pos[0]
	}

	ctx := context.Background()
	openAPIReg, err := loadOpenAPIRegistry(openAPIFlags)
	if err != nil {
		return emitError(env, *jsonMode, "OPENAPI_ERROR", err.Error(), "", exitRuntime)
	}
	src, code := loadExportInput(ctx, env, *jsonMode, inputPath, *title, openAPIReg)
	if code != exitOK {
		return code
	}
	if src.closer != nil {
		defer func() { _ = src.closer() }()
	}

	typstTheme, customTpl, pdfTplPreset, err := loadTypstCustomization(*templateFlag, *themeFlag)
	if err != nil {
		return emitError(env, *jsonMode, "TEMPLATE_ERROR", err.Error(), "", exitRuntime)
	}

	var (
		data      []byte
		mediaType string
		isBinary  bool
		warnings  = append([]transfer.ExportWarning{}, src.bundle.Warnings...)
	)

	switch *to {
	case "markdown":
		var res *markdown.ExportResult
		if src.singleDoc {
			res, err = markdown.ExportSingleDocument(src.bundle, markdown.Options{})
		} else {
			res, err = markdown.ExportSpaceZip(src.bundle, markdown.Options{})
		}
		if err != nil {
			return emitError(env, *jsonMode, "EXPORT_ERROR", err.Error(), "", exitRuntime)
		}
		data = res.Data
		mediaType = res.MediaType
		isBinary = res.IsZip

	case "docx":
		var res *docx.ExportResult
		if src.singleDoc {
			res, err = docx.ExportSingleDocument(src.bundle, docx.Options{})
		} else {
			res, err = docx.ExportSpaceSingleDocument(src.bundle, docx.Options{})
		}
		if err != nil {
			return emitError(env, *jsonMode, "EXPORT_ERROR", err.Error(), "", exitRuntime)
		}
		data = res.Data
		mediaType = res.MediaType
		isBinary = true

	case "typst":
		typOpts := typst.Options{
			SingleDocument: src.singleDoc,
			Theme:          typstTheme,
			CustomTemplate: customTpl,
		}
		if pdfTplPreset != nil {
			typOpts.PdfOptions = &transfer.PDFOptions{Template: pdfTplPreset}
		}
		if !src.singleDoc && src.resolver != nil && src.bundle.SpaceCoverImageAssetID != "" {
			typOpts.CoverImageAsset = transfer.ResolveOptionalCoverAsset(ctx, src.resolver, src.bundle.SpaceCoverImageAssetID, "cover image", src.bundle)
		}
		pkg, err := typst.Generate(src.bundle, typOpts)
		if err != nil {
			return emitError(env, *jsonMode, "EXPORT_ERROR", err.Error(), "", exitRuntime)
		}
		warnings = append(warnings, pkg.Warnings...)
		if isTypstDirTarget(output) {
			if *jsonMode && output == "" {
				return emitError(env, true, "USAGE_ERROR", "--output is required", "", exitUsage)
			}
			cleanDir := strings.TrimRight(output, "/")
			if cleanDir == "" {
				cleanDir = "."
			}
			if err := os.MkdirAll(cleanDir, 0o755); err != nil {
				return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
			}
			totalBytes := 0
			if err := writeFileAtomic(filepath.Join(cleanDir, "main.typ"), []byte(pkg.MainTypst), 0o644); err != nil {
				return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
			}
			totalBytes += len(pkg.MainTypst)
			for _, f := range pkg.Files {
				dst, err := safeJoinDir(cleanDir, f.RelPath)
				if err != nil {
					return emitError(env, *jsonMode, "UNSAFE_OUTPUT_PATH", err.Error(), "", exitRuntime)
				}
				if err := writeFileAtomic(dst, f.Data, 0o644); err != nil {
					return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
				}
				totalBytes += len(f.Data)
			}
			if *jsonMode {
				_ = writeJSON(env.stdout, map[string]any{
					"ok":         true,
					"format":     "typst",
					"output":     cleanDir,
					"bytes":      totalBytes,
					"files":      len(pkg.Files) + 1,
					"media_type": "text/x-typst",
					"warnings":   warnings,
				})
			}
			return exitOK
		}
		data = []byte(pkg.CombinedTypst())
		mediaType = "text/x-typst"
		isBinary = false

	case "pdf":
		bin := strings.TrimSpace(*typstBin)
		if bin == "" {
			resolved, lookErr := exec.LookPath("typst")
			if lookErr != nil {
				return emitError(
					env,
					*jsonMode,
					typst.ErrorCodeRendererUnavailable,
					"typst CLI not found in PATH",
					"install Typst (https://typst.app) or pass --typst-bin /path/to/typst",
					exitRuntime,
				)
			}
			bin = resolved
		}
		compiler := typst.NewCompiler(typst.CompilerConfig{
			BinPath: bin,
			FontDir: *fontDir,
		})
		typOpts := typst.Options{
			SingleDocument: src.singleDoc,
			Theme:          typstTheme,
			CustomTemplate: customTpl,
		}
		if pdfTplPreset != nil {
			typOpts.PdfOptions = &transfer.PDFOptions{Template: pdfTplPreset}
		}
		res, err := typst.ExportPDF(ctx, src.bundle, typOpts, src.resolver, compiler)
		if err != nil {
			if errors.Is(err, typst.ErrRendererUnavailable) {
				return emitError(
					env,
					*jsonMode,
					typst.ErrorCodeRendererUnavailable,
					err.Error(),
					"install Typst (https://typst.app) or pass --typst-bin /path/to/typst",
					exitRuntime,
				)
			}
			return emitError(env, *jsonMode, "EXPORT_ERROR", err.Error(), "", exitRuntime)
		}
		data = res.PDF
		mediaType = "application/pdf"
		isBinary = true
		warnings = append(warnings, res.Warnings...)

	case "epub":
		res, err := epub.ExportSpaceWithResolver(ctx, src.bundle, epub.Options{BookTitle: src.title}, src.resolver)
		if err != nil {
			return emitError(env, *jsonMode, "EXPORT_ERROR", err.Error(), "", exitRuntime)
		}
		data = res.Data
		mediaType = res.MediaType
		isBinary = true

	case "reqif":
		mapped := buildReqIFFromDocs(src.title, src.docs)
		xhtmlOpts := reqif.KDocToXHTMLOptions{}
		if src.resolver != nil {
			xhtmlOpts.ResolveAsset = func(assetID string) (reqif.MediaResource, bool) {
				asset, resolveErr := src.resolver.ResolveAsset(ctx, assetID)
				if resolveErr != nil || asset == nil || len(asset.Data) == 0 {
					return reqif.MediaResource{}, false
				}
				return reqif.MediaResource{
					AssetID:   asset.AssetID,
					Filename:  asset.Filename,
					MediaType: asset.MediaType,
					AltText:   asset.DefaultAltText,
					Data:      asset.Data,
				}, true
			}
		}
		built, media, buildWarnings, err := reqif.BuildDocument(mapped, reqif.OMGStandardProfile(), xhtmlOpts)
		if err != nil {
			return emitError(env, *jsonMode, "EXPORT_ERROR", err.Error(), "", exitRuntime)
		}
		for _, w := range buildWarnings {
			warnings = append(warnings, transfer.ExportWarning{
				Code:    transfer.ExportWarningCode(w.Code),
				Message: w.Message,
			})
		}
		if strings.EqualFold(filepath.Ext(output), ".reqifz") {
			data, err = reqif.WriteReqIFZ(&reqif.Package{
				ReqIFName: "document.reqif",
				Document:  built,
				Files:     media,
			}, reqif.EncodeOptions{})
			mediaType = "application/zip"
			isBinary = true
		} else {
			data, err = reqif.WriteReqIF(built, reqif.EncodeOptions{})
			mediaType = "application/xml"
			isBinary = false
		}
		if err != nil {
			return emitError(env, *jsonMode, "EXPORT_ERROR", err.Error(), "", exitRuntime)
		}
	}

	if warnings == nil {
		warnings = []transfer.ExportWarning{}
	}

	if output == "" {
		if *jsonMode {
			if isBinary {
				return emitError(env, true, "USAGE_ERROR", fmt.Sprintf("--output (-o) is required when combining --json with binary format %q", *to), "", exitUsage)
			}
			if err := writeJSON(env.stdout, map[string]any{
				"ok":         true,
				"format":     *to,
				"bytes":      len(data),
				"media_type": mediaType,
				"content":    string(data),
				"warnings":   warnings,
			}); err != nil {
				fmt.Fprintf(env.stderr, "kdoc export: %v\n", err)
				return exitRuntime
			}
			return exitOK
		}
		if _, err := env.stdout.Write(data); err != nil {
			fmt.Fprintf(env.stderr, "kdoc export: %v\n", err)
			return exitRuntime
		}
		return exitOK
	}

	if err := writeFileAtomic(output, data, 0o644); err != nil {
		return emitError(env, *jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	if *jsonMode {
		if err := writeJSON(env.stdout, map[string]any{
			"ok":         true,
			"format":     *to,
			"output":     output,
			"bytes":      len(data),
			"media_type": mediaType,
			"warnings":   warnings,
		}); err != nil {
			fmt.Fprintf(env.stderr, "kdoc export: %v\n", err)
			return exitRuntime
		}
	}
	return exitOK
}

func isTypstDirTarget(output string) bool {
	if output == "" {
		return false
	}
	if strings.HasSuffix(output, "/") || strings.HasSuffix(output, string(filepath.Separator)) {
		return true
	}
	if info, err := os.Stat(output); err == nil && info.IsDir() {
		return true
	}
	return false
}

func loadExportInput(ctx context.Context, env ioEnv, jsonMode bool, inputPath, titleOverride string, openAPIReg *openapi.Registry) (*exportInput, int) {
	if inputPath != "-" && strings.EqualFold(filepath.Ext(inputPath), ".dfpkg") {
		return loadDfpkgExportInput(ctx, env, jsonMode, inputPath, titleOverride, openAPIReg)
	}

	raw, err := readInput(env, inputPath)
	if err != nil {
		return nil, emitError(env, jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	doc, code := parseKDocDocument(env, jsonMode, raw)
	if code != exitOK {
		return nil, code
	}

	docTitle := strings.TrimSpace(titleOverride)
	if docTitle == "" {
		idx := kdoc.ExtractIndex(doc)
		if len(idx.Headings) > 0 && strings.TrimSpace(idx.Headings[0].Text) != "" {
			docTitle = strings.TrimSpace(idx.Headings[0].Text)
		} else if inputPath != "-" {
			base := filepath.Base(inputPath)
			docTitle = strings.TrimSuffix(base, filepath.Ext(base))
		}
		if docTitle == "" {
			docTitle = "Document"
		}
	}

	var resolver transfer.Resolver
	if openAPIReg != nil {
		resolver = openAPIReg.AsResolver(nil)
	}
	dc := &transfer.DocumentContent{
		DocumentID: "doc-1",
		Locale:     "en",
		Title:      docTitle,
		Slug:       "document",
		Body:       doc,
	}
	bundle, err := transfer.BuildSingleDocumentBundle(ctx, dc, resolver)
	if err != nil {
		return nil, emitError(env, jsonMode, "EXPORT_ERROR", err.Error(), "", exitRuntime)
	}
	return &exportInput{
		bundle:    bundle,
		resolver:  resolver,
		singleDoc: true,
		title:     docTitle,
		docs:      []exportSourceDoc{{id: dc.DocumentID, title: docTitle, body: doc}},
	}, exitOK
}

func loadDfpkgExportInput(ctx context.Context, env ioEnv, jsonMode bool, path, titleOverride string, openAPIReg *openapi.Registry) (*exportInput, int) {
	arch, closer, err := nativepkg.OpenArchiveFile(path, nil)
	if err != nil {
		var pe *nativepkg.PackageError
		if errors.As(err, &pe) {
			return nil, emitError(env, jsonMode, string(pe.Code), pe.Error(), "", exitValidation)
		}
		return nil, emitError(env, jsonMode, "IO_ERROR", err.Error(), "", exitRuntime)
	}
	closeFn := func() error {
		if closer != nil {
			return closer.Close()
		}
		return nil
	}

	var resolver transfer.Resolver = buildArchiveResolver(arch)
	if openAPIReg != nil {
		resolver = openAPIReg.AsResolver(resolver)
	}
	primaryLocale := "en"
	if len(arch.Manifest.Locales) > 0 && arch.Manifest.Locales[0] != "" {
		primaryLocale = arch.Manifest.Locales[0]
	}

	docsByID := make(map[string]nativepkg.DocumentBundle, len(arch.Documents))
	for _, db := range arch.Documents {
		docsByID[db.Document.OriginalID] = db
	}

	pickVariant := func(db nativepkg.DocumentBundle) (nativepkg.Variant, bool) {
		for _, v := range db.Variants {
			if v.Locale == primaryLocale {
				return v, true
			}
		}
		if len(db.Variants) > 0 {
			return db.Variants[0], true
		}
		return nativepkg.Variant{}, false
	}

	var srcDocs []exportSourceDoc
	for _, db := range arch.Documents {
		if db.Document.EffectiveKind() != nativepkg.DocumentKindKDoc {
			continue
		}
		if v, ok := pickVariant(db); ok {
			srcDocs = append(srcDocs, exportSourceDoc{
				id:    db.Document.OriginalID,
				title: v.Title,
				body:  v.Body,
			})
		}
	}

	if len(srcDocs) == 0 {
		_ = closeFn()
		return nil, emitError(env, jsonMode, "EXPORT_EMPTY", "archive contains no KDoc documents", "", exitRuntime)
	}

	if arch.Space != nil {
		bookTitle := strings.TrimSpace(titleOverride)
		if bookTitle == "" {
			bookTitle = arch.Space.Space.Name
		}
		roots := buildSpaceTreeInputs(arch.Space.Nodes, docsByID, pickVariant)
		bundle, err := transfer.BuildSpaceBundle(ctx, transfer.SpaceBundleInput{
			SpaceID:                arch.Space.Space.OriginalID,
			SpaceName:              bookTitle,
			SpaceCoverImageAssetID: derefString(arch.Space.Space.CoverImageAssetID),
			Locale:                 primaryLocale,
			ContentMode:            transfer.ContentModeLatestDraft,
			Roots:                  roots,
		}, resolver)
		if err != nil {
			_ = closeFn()
			return nil, emitError(env, jsonMode, "EXPORT_ERROR", err.Error(), "", exitRuntime)
		}
		return &exportInput{
			bundle:    bundle,
			resolver:  resolver,
			singleDoc: false,
			title:     bookTitle,
			docs:      srcDocs,
			closer:    closeFn,
		}, exitOK
	}

	first := srcDocs[0]
	docTitle := strings.TrimSpace(titleOverride)
	if docTitle == "" {
		docTitle = first.title
	}
	if docTitle == "" {
		docTitle = "Document"
	}
	slug := "document"
	if db, ok := docsByID[first.id]; ok && db.Document.Slug != nil && *db.Document.Slug != "" {
		slug = *db.Document.Slug
	}
	bundle, err := transfer.BuildSingleDocumentBundle(ctx, &transfer.DocumentContent{
		DocumentID: first.id,
		Locale:     primaryLocale,
		Title:      docTitle,
		Slug:       slug,
		Body:       first.body,
	}, resolver)
	if err != nil {
		_ = closeFn()
		return nil, emitError(env, jsonMode, "EXPORT_ERROR", err.Error(), "", exitRuntime)
	}
	return &exportInput{
		bundle:    bundle,
		resolver:  resolver,
		singleDoc: true,
		title:     docTitle,
		docs:      srcDocs[:1],
		closer:    closeFn,
	}, exitOK
}

func buildArchiveResolver(arch *nativepkg.Archive) transfer.FuncResolver {
	assets := make(map[string]nativepkg.AssetEntry, len(arch.Assets))
	for _, a := range arch.Assets {
		assets[a.OriginalID] = a
	}
	drawings := make(map[string]nativepkg.DrawingEntry, len(arch.Drawings))
	for _, d := range arch.Drawings {
		drawings[fmt.Sprintf("%s:%d", d.OriginalID, d.Version)] = d
	}
	snippets := make(map[string]nativepkg.SnippetEntry, len(arch.Snippets))
	for _, s := range arch.Snippets {
		snippets[fmt.Sprintf("%s:%d", s.OriginalID, s.Revision)] = s
	}
	return transfer.FuncResolver{
		Asset: func(_ context.Context, assetID string) (*transfer.ExportAsset, error) {
			a, ok := assets[assetID]
			if !ok {
				return nil, nil
			}
			data, err := arch.ReadBlobBytes(a.SHA256)
			if err != nil {
				return nil, err
			}
			return &transfer.ExportAsset{
				AssetID:        a.OriginalID,
				Filename:       a.Name,
				MediaType:      a.MediaType,
				ByteSize:       a.ByteSize,
				Data:           data,
				DefaultAltText: derefString(a.DefaultAltText),
				SHA256:         a.SHA256,
			}, nil
		},
		Drawing: func(_ context.Context, drawingID string, version int64) (*transfer.ExportDrawing, error) {
			d, ok := drawings[fmt.Sprintf("%s:%d", drawingID, version)]
			if !ok {
				return nil, nil
			}
			svg, err := arch.ReadBlobBytes(d.SVGSHA256)
			if err != nil {
				return nil, err
			}
			schema, err := arch.ReadBlobBytes(d.SchemaSHA256)
			if err != nil {
				return nil, err
			}
			var png []byte
			if d.PNGSHA256 != nil && *d.PNGSHA256 != "" {
				png, _ = arch.ReadBlobBytes(*d.PNGSHA256)
			}
			return &transfer.ExportDrawing{
				DrawingID:  d.OriginalID,
				Version:    int64(d.Version),
				Title:      d.Title,
				WidthPx:    d.WidthPx,
				HeightPx:   d.HeightPx,
				SvgData:    svg,
				PngData:    png,
				SchemaData: schema,
			}, nil
		},
		Snippet: func(_ context.Context, snippetID string, revision int64) (*transfer.SnippetContent, error) {
			s, ok := snippets[fmt.Sprintf("%s:%d", snippetID, revision)]
			if !ok || len(s.Variants) == 0 {
				return nil, nil
			}
			v := s.Variants[0]
			var blocks []map[string]any
			if raw, ok := v.Body["content"].([]any); ok {
				for _, item := range raw {
					if m, ok := item.(map[string]any); ok {
						blocks = append(blocks, m)
					}
				}
			}
			return &transfer.SnippetContent{
				SnippetID: s.OriginalID,
				Revision:  int64(s.Revision),
				Locale:    v.Locale,
				Blocks:    blocks,
			}, nil
		},
	}
}

func buildSpaceTreeInputs(
	nodes []nativepkg.SpaceNode,
	docsByID map[string]nativepkg.DocumentBundle,
	pickVariant func(nativepkg.DocumentBundle) (nativepkg.Variant, bool),
) []*transfer.TreeNodeInput {
	inputs := make(map[string]*transfer.TreeNodeInput, len(nodes))
	for _, n := range nodes {
		in := &transfer.TreeNodeInput{
			ID:       n.OriginalID,
			Position: n.Position,
			Readable: true,
		}
		if n.Kind == nativepkg.NodeKindFolder {
			in.Kind = transfer.NodeKindFolder
			in.Title = derefString(n.Name)
			in.Slug = derefString(n.Slug)
		} else {
			in.Kind = transfer.NodeKindDocument
			docID := derefString(n.DocumentID)
			in.DocumentID = docID
			in.DocumentKind = string(n.DocumentKind)
			if db, ok := docsByID[docID]; ok {
				if v, hasVar := pickVariant(db); hasVar {
					in.Title = v.Title
					in.Slug = derefString(db.Document.Slug)
					in.HasLocale = true
					in.HasApprovedRevision = v.SourceState == nativepkg.ContentModeApproved
					in.Content = &transfer.DocumentContent{
						DocumentID: docID,
						Locale:     v.Locale,
						Title:      v.Title,
						Slug:       in.Slug,
						Body:       v.Body,
					}
				}
			}
		}
		inputs[n.OriginalID] = in
	}

	var roots []*transfer.TreeNodeInput
	for _, n := range nodes {
		in := inputs[n.OriginalID]
		if n.ParentOriginalID == nil || *n.ParentOriginalID == "" {
			roots = append(roots, in)
			continue
		}
		if parent, ok := inputs[*n.ParentOriginalID]; ok {
			parent.Children = append(parent.Children, in)
		} else {
			roots = append(roots, in)
		}
	}
	return roots
}

func buildReqIFFromDocs(title string, docs []exportSourceDoc) reqif.MappedDocument {
	var objs []reqif.MappedObject
	var children []reqif.MappedHierarchyNode
	for i, d := range docs {
		objID := fmt.Sprintf("obj-%d", i+1)
		objs = append(objs, reqif.MappedObject{
			ID:       objID,
			RoleKind: reqif.RoleRequirement,
			Title:    d.title,
			BodyKDoc: d.body,
		})
		children = append(children, reqif.MappedHierarchyNode{
			ID:       fmt.Sprintf("hier-%d", i+1),
			ObjectID: objID,
		})
	}
	return reqif.MappedDocument{
		Header:  reqif.Header{Identifier: "kdoc-export", Title: title},
		Objects: objs,
		Specifications: []reqif.MappedSpecification{
			{
				ID:       "spec-1",
				LongName: title,
				Children: children,
			},
		},
	}
}

func derefString(s *string) string {
	if s == nil {
		return ""
	}
	return *s
}

func loadOpenAPIRegistry(entries []string) (*openapi.Registry, error) {
	if len(entries) == 0 {
		return nil, nil
	}
	reg := openapi.NewRegistry()
	for _, rawEntry := range entries {
		entry := strings.TrimSpace(rawEntry)
		if entry == "" {
			continue
		}
		var apiDefID, specPath string
		if eq := strings.IndexByte(entry, '='); eq > 0 {
			apiDefID = strings.TrimSpace(entry[:eq])
			specPath = strings.TrimSpace(entry[eq+1:])
		} else {
			specPath = entry
			base := filepath.Base(specPath)
			apiDefID = strings.TrimSuffix(base, filepath.Ext(base))
		}
		data, err := os.ReadFile(specPath)
		if err != nil {
			return nil, fmt.Errorf("read OpenAPI spec %q: %w", specPath, err)
		}
		if _, err := reg.RegisterBytes(apiDefID, data); err != nil {
			return nil, fmt.Errorf("parse OpenAPI spec %q: %w", specPath, err)
		}
	}
	return reg, nil
}

func loadTypstCustomization(templateSpec, themePath string) (*typst.Theme, *typst.CustomTemplate, *transfer.PDFTemplate, error) {
	var theme *typst.Theme
	if tp := strings.TrimSpace(themePath); tp != "" {
		raw, err := os.ReadFile(tp)
		if err != nil {
			return nil, nil, nil, fmt.Errorf("read theme %q: %w", tp, err)
		}
		ext := strings.ToLower(filepath.Ext(tp))
		if ext == ".yaml" || ext == ".yml" {
			theme, err = typst.ParseThemeYAML(raw)
		} else {
			theme, err = typst.ParseThemeJSON(raw)
		}
		if err != nil {
			return nil, nil, nil, err
		}
	}

	var custom *typst.CustomTemplate
	var preset *transfer.PDFTemplate
	if ts := strings.TrimSpace(templateSpec); ts != "" {
		candidate := transfer.PDFTemplate(ts)
		if candidate.Valid() {
			preset = &candidate
		} else {
			raw, err := os.ReadFile(ts)
			if err != nil {
				return nil, nil, nil, fmt.Errorf("read custom template %q: %w", ts, err)
			}
			custom = &typst.CustomTemplate{
				Name:   filepath.Base(ts),
				Source: string(raw),
			}
			if err := custom.Validate(); err != nil {
				return nil, nil, nil, err
			}
		}
	}
	return theme, custom, preset, nil
}
