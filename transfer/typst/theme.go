package typst

import (
	"encoding/json"
	"errors"
	"fmt"
	"path"
	"regexp"
	"strings"
	"unicode"

	"gopkg.in/yaml.v3"
)

const (
	maxThemeFontCount    = 8
	maxThemeFontLen      = 100
	maxCoverMetaItems    = 12
	maxTemplateAssets    = 32
	maxTemplateSourceLen = 512 << 10
	maxTemplateAssetSize = 4 << 20
)

var (
	// ErrInvalidTheme indicates a Theme configuration failed strict validation.
	ErrInvalidTheme = errors.New("transfer/typst: invalid theme configuration")
	// ErrInvalidTemplate indicates a CustomTemplate failed safety or format checks.
	ErrInvalidTemplate = errors.New("transfer/typst: invalid custom template")

	typstEntryFuncRe = regexp.MustCompile(`^[A-Za-z_][A-Za-z0-9_-]{0,63}$`)
	pageNumTokenRe   = regexp.MustCompile(`\{page\}|\{total\}`)
)

// CoverMetaItem renders one label/value entry on the cover page metadata grid.
type CoverMetaItem struct {
	Label string `json:"label" yaml:"label"`
	Value string `json:"value" yaml:"value"`
}

// Theme defines brand styling variables injected safely as data into template.typ.
type Theme struct {
	AccentColor      string          `json:"accentColor,omitempty" yaml:"accentColor,omitempty"`
	TextColor        string          `json:"textColor,omitempty" yaml:"textColor,omitempty"`
	MutedColor       string          `json:"mutedColor,omitempty" yaml:"mutedColor,omitempty"`
	SurfaceColor     string          `json:"surfaceColor,omitempty" yaml:"surfaceColor,omitempty"`
	BorderColor      string          `json:"borderColor,omitempty" yaml:"borderColor,omitempty"`
	LinkColor        string          `json:"linkColor,omitempty" yaml:"linkColor,omitempty"`
	BodyFonts        []string        `json:"bodyFonts,omitempty" yaml:"bodyFonts,omitempty"`
	HeadingFonts     []string        `json:"headingFonts,omitempty" yaml:"headingFonts,omitempty"`
	MonoFonts        []string        `json:"monoFonts,omitempty" yaml:"monoFonts,omitempty"`
	BodyFontSizePt   float64         `json:"bodyFontSizePt,omitempty" yaml:"bodyFontSizePt,omitempty"`
	MarginTopMM      float64         `json:"marginTopMm,omitempty" yaml:"marginTopMm,omitempty"`
	MarginBottomMM   float64         `json:"marginBottomMm,omitempty" yaml:"marginBottomMm,omitempty"`
	MarginLeftMM     float64         `json:"marginLeftMm,omitempty" yaml:"marginLeftMm,omitempty"`
	MarginRightMM    float64         `json:"marginRightMm,omitempty" yaml:"marginRightMm,omitempty"`
	CoverStyle       string          `json:"coverStyle,omitempty" yaml:"coverStyle,omitempty"`
	CoverBackground  string          `json:"coverBackground,omitempty" yaml:"coverBackground,omitempty"`
	CoverTextColor   string          `json:"coverTextColor,omitempty" yaml:"coverTextColor,omitempty"`
	CoverMeta        []CoverMetaItem `json:"coverMeta,omitempty" yaml:"coverMeta,omitempty"`
	HeaderLeft       string          `json:"headerLeft,omitempty" yaml:"headerLeft,omitempty"`
	HeaderRight      string          `json:"headerRight,omitempty" yaml:"headerRight,omitempty"`
	FooterLeft       string          `json:"footerLeft,omitempty" yaml:"footerLeft,omitempty"`
	FooterRight      string          `json:"footerRight,omitempty" yaml:"footerRight,omitempty"`
	ShowPageNumbers  *bool           `json:"showPageNumbers,omitempty" yaml:"showPageNumbers,omitempty"`
	PageNumberFormat string          `json:"pageNumberFormat,omitempty" yaml:"pageNumberFormat,omitempty"`
	ShowHeaderRule   *bool           `json:"showHeaderRule,omitempty" yaml:"showHeaderRule,omitempty"`
	ShowFooterRule   *bool           `json:"showFooterRule,omitempty" yaml:"showFooterRule,omitempty"`
}

// CustomTemplate supplies a pluggable Typst wrapper template staged at /template.typ.
// The built-in template remains available at /template-base.typ and is automatically
// imported before /template.typ in main.typ and docs/*.typ, so brand templates can
// `#import "/template-base.typ" as base` to wrap `base.docfabric-handbook(..args)` or
// selectively override `df-*` helpers without re-exporting every component.
type CustomTemplate struct {
	Name          string
	Source        string
	EntryFunction string
	Assets        []SourceFile
	DefaultTheme  *Theme
}

// ParseThemeJSON decodes and strictly validates a JSON theme configuration.
func ParseThemeJSON(raw []byte) (*Theme, error) {
	if len(raw) == 0 {
		return nil, fmt.Errorf("%w: empty JSON payload", ErrInvalidTheme)
	}
	var th Theme
	dec := json.NewDecoder(strings.NewReader(string(raw)))
	dec.DisallowUnknownFields()
	if err := dec.Decode(&th); err != nil {
		return nil, fmt.Errorf("%w: %v", ErrInvalidTheme, err)
	}
	if err := th.Validate(); err != nil {
		return nil, err
	}
	return &th, nil
}

// ParseThemeYAML decodes and strictly validates a YAML theme configuration.
func ParseThemeYAML(raw []byte) (*Theme, error) {
	if len(raw) == 0 {
		return nil, fmt.Errorf("%w: empty YAML payload", ErrInvalidTheme)
	}
	var th Theme
	dec := yaml.NewDecoder(strings.NewReader(string(raw)))
	dec.KnownFields(true)
	if err := dec.Decode(&th); err != nil {
		return nil, fmt.Errorf("%w: %v", ErrInvalidTheme, err)
	}
	if err := th.Validate(); err != nil {
		return nil, err
	}
	return &th, nil
}

// Validate checks every color, font stack, numeric range, cover style and string limit.
func (t *Theme) Validate() error {
	if t == nil {
		return nil
	}
	checkColor := func(field, val string) error {
		v := strings.TrimSpace(val)
		if v == "" {
			return nil
		}
		if !hexColorRe.MatchString(v) {
			return fmt.Errorf("%w: %s must be 6-digit hex color (#RRGGBB), got %q", ErrInvalidTheme, field, val)
		}
		return nil
	}
	for _, pair := range [][2]string{
		{"accentColor", t.AccentColor},
		{"textColor", t.TextColor},
		{"mutedColor", t.MutedColor},
		{"surfaceColor", t.SurfaceColor},
		{"borderColor", t.BorderColor},
		{"linkColor", t.LinkColor},
		{"coverBackground", t.CoverBackground},
		{"coverTextColor", t.CoverTextColor},
	} {
		if err := checkColor(pair[0], pair[1]); err != nil {
			return err
		}
	}

	checkFonts := func(field string, fonts []string) error {
		if len(fonts) > maxThemeFontCount {
			return fmt.Errorf("%w: %s supports at most %d fonts", ErrInvalidTheme, field, maxThemeFontCount)
		}
		for _, f := range fonts {
			trimmed := strings.TrimSpace(f)
			if trimmed == "" || len([]rune(trimmed)) > maxThemeFontLen {
				return fmt.Errorf("%w: %s entry must be 1..%d chars", ErrInvalidTheme, field, maxThemeFontLen)
			}
			for _, r := range trimmed {
				if unicode.IsControl(r) {
					return fmt.Errorf("%w: %s contains control character", ErrInvalidTheme, field)
				}
			}
		}
		return nil
	}
	if err := checkFonts("bodyFonts", t.BodyFonts); err != nil {
		return err
	}
	if err := checkFonts("headingFonts", t.HeadingFonts); err != nil {
		return err
	}
	if err := checkFonts("monoFonts", t.MonoFonts); err != nil {
		return err
	}

	if t.BodyFontSizePt != 0 && (t.BodyFontSizePt < 8 || t.BodyFontSizePt > 14) {
		return fmt.Errorf("%w: bodyFontSizePt must be in [8, 14]", ErrInvalidTheme)
	}
	for _, m := range []struct {
		name string
		val  float64
	}{
		{"marginTopMm", t.MarginTopMM},
		{"marginBottomMm", t.MarginBottomMM},
		{"marginLeftMm", t.MarginLeftMM},
		{"marginRightMm", t.MarginRightMM},
	} {
		if m.val != 0 && (m.val < 10 || m.val > 40) {
			return fmt.Errorf("%w: %s must be in [10, 40]", ErrInvalidTheme, m.name)
		}
	}
	switch strings.TrimSpace(t.CoverStyle) {
	case "", "default", "centered", "banner", "minimal":
	default:
		return fmt.Errorf("%w: unsupported coverStyle %q", ErrInvalidTheme, t.CoverStyle)
	}
	if len(t.CoverMeta) > maxCoverMetaItems {
		return fmt.Errorf("%w: coverMeta supports at most %d items", ErrInvalidTheme, maxCoverMetaItems)
	}
	return nil
}

// Merge overlays non-zero fields of override on top of t, returning a new Theme.
func (t *Theme) Merge(override *Theme) *Theme {
	if t == nil && override == nil {
		return nil
	}
	var out Theme
	if t != nil {
		out = *t
		if len(t.BodyFonts) > 0 {
			out.BodyFonts = append([]string(nil), t.BodyFonts...)
		}
		if len(t.HeadingFonts) > 0 {
			out.HeadingFonts = append([]string(nil), t.HeadingFonts...)
		}
		if len(t.MonoFonts) > 0 {
			out.MonoFonts = append([]string(nil), t.MonoFonts...)
		}
		if len(t.CoverMeta) > 0 {
			out.CoverMeta = append([]CoverMetaItem(nil), t.CoverMeta...)
		}
		if t.ShowPageNumbers != nil {
			v := *t.ShowPageNumbers
			out.ShowPageNumbers = &v
		}
		if t.ShowHeaderRule != nil {
			v := *t.ShowHeaderRule
			out.ShowHeaderRule = &v
		}
		if t.ShowFooterRule != nil {
			v := *t.ShowFooterRule
			out.ShowFooterRule = &v
		}
	}
	if override == nil {
		return &out
	}
	if v := strings.TrimSpace(override.AccentColor); v != "" {
		out.AccentColor = v
	}
	if v := strings.TrimSpace(override.TextColor); v != "" {
		out.TextColor = v
	}
	if v := strings.TrimSpace(override.MutedColor); v != "" {
		out.MutedColor = v
	}
	if v := strings.TrimSpace(override.SurfaceColor); v != "" {
		out.SurfaceColor = v
	}
	if v := strings.TrimSpace(override.BorderColor); v != "" {
		out.BorderColor = v
	}
	if v := strings.TrimSpace(override.LinkColor); v != "" {
		out.LinkColor = v
	}
	if len(override.BodyFonts) > 0 {
		out.BodyFonts = append([]string(nil), override.BodyFonts...)
	}
	if len(override.HeadingFonts) > 0 {
		out.HeadingFonts = append([]string(nil), override.HeadingFonts...)
	}
	if len(override.MonoFonts) > 0 {
		out.MonoFonts = append([]string(nil), override.MonoFonts...)
	}
	if override.BodyFontSizePt != 0 {
		out.BodyFontSizePt = override.BodyFontSizePt
	}
	if override.MarginTopMM != 0 {
		out.MarginTopMM = override.MarginTopMM
	}
	if override.MarginBottomMM != 0 {
		out.MarginBottomMM = override.MarginBottomMM
	}
	if override.MarginLeftMM != 0 {
		out.MarginLeftMM = override.MarginLeftMM
	}
	if override.MarginRightMM != 0 {
		out.MarginRightMM = override.MarginRightMM
	}
	if v := strings.TrimSpace(override.CoverStyle); v != "" {
		out.CoverStyle = v
	}
	if v := strings.TrimSpace(override.CoverBackground); v != "" {
		out.CoverBackground = v
	}
	if v := strings.TrimSpace(override.CoverTextColor); v != "" {
		out.CoverTextColor = v
	}
	if len(override.CoverMeta) > 0 {
		out.CoverMeta = append([]CoverMetaItem(nil), override.CoverMeta...)
	}
	if override.HeaderLeft != "" {
		out.HeaderLeft = override.HeaderLeft
	}
	if override.HeaderRight != "" {
		out.HeaderRight = override.HeaderRight
	}
	if override.FooterLeft != "" {
		out.FooterLeft = override.FooterLeft
	}
	if override.FooterRight != "" {
		out.FooterRight = override.FooterRight
	}
	if override.ShowPageNumbers != nil {
		v := *override.ShowPageNumbers
		out.ShowPageNumbers = &v
	}
	if override.PageNumberFormat != "" {
		out.PageNumberFormat = override.PageNumberFormat
	}
	if override.ShowHeaderRule != nil {
		v := *override.ShowHeaderRule
		out.ShowHeaderRule = &v
	}
	if override.ShowFooterRule != nil {
		v := *override.ShowFooterRule
		out.ShowFooterRule = &v
	}
	return &out
}

// Validate checks custom template source, entry function identifier, default theme,
// and auxiliary asset paths so templates cannot escape or clobber sandbox files.
func (c *CustomTemplate) Validate() error {
	if c == nil {
		return nil
	}
	if strings.TrimSpace(c.Source) == "" {
		return fmt.Errorf("%w: empty template source", ErrInvalidTemplate)
	}
	if len(c.Source) > maxTemplateSourceLen {
		return fmt.Errorf("%w: template source exceeds %d bytes", ErrInvalidTemplate, maxTemplateSourceLen)
	}
	entry := strings.TrimSpace(c.EntryFunction)
	if entry != "" && !typstEntryFuncRe.MatchString(entry) {
		return fmt.Errorf("%w: invalid entry function %q", ErrInvalidTemplate, c.EntryFunction)
	}
	if c.DefaultTheme != nil {
		if err := c.DefaultTheme.Validate(); err != nil {
			return fmt.Errorf("%w: default theme: %v", ErrInvalidTemplate, err)
		}
	}
	if len(c.Assets) > maxTemplateAssets {
		return fmt.Errorf("%w: too many template assets (max %d)", ErrInvalidTemplate, maxTemplateAssets)
	}
	seen := make(map[string]bool, len(c.Assets))
	for _, asset := range c.Assets {
		rel := strings.TrimSpace(asset.RelPath)
		if rel == "" || strings.ContainsRune(rel, 0) || strings.HasPrefix(rel, "/") || strings.HasPrefix(rel, "\\") {
			return fmt.Errorf("%w: unsafe asset path %q", ErrInvalidTemplate, asset.RelPath)
		}
		slashed := strings.ReplaceAll(rel, "\\", "/")
		for _, seg := range strings.Split(slashed, "/") {
			if seg == "" || seg == "." || seg == ".." {
				return fmt.Errorf("%w: unsafe asset path %q", ErrInvalidTemplate, asset.RelPath)
			}
		}
		clean := path.Clean(slashed)
		lower := strings.ToLower(clean)
		if lower == "main.typ" || lower == "template.typ" || lower == "template-base.typ" || strings.HasPrefix(lower, "docs/") {
			return fmt.Errorf("%w: asset path %q conflicts with reserved sandbox path", ErrInvalidTemplate, asset.RelPath)
		}
		if seen[lower] {
			return fmt.Errorf("%w: duplicate asset path %q", ErrInvalidTemplate, asset.RelPath)
		}
		seen[lower] = true
		if len(asset.Data) > maxTemplateAssetSize {
			return fmt.Errorf("%w: asset %q exceeds %d bytes", ErrInvalidTemplate, asset.RelPath, maxTemplateAssetSize)
		}
	}
	return nil
}

// effectiveEntryFunction returns the sanitized entry function name for /template.typ.
func (c *CustomTemplate) effectiveEntryFunction() string {
	if c == nil || strings.TrimSpace(c.EntryFunction) == "" {
		return "docfabric-handbook"
	}
	return strings.TrimSpace(c.EntryFunction)
}

type pageNumPart struct {
	kind  string // "text" | "page" | "total"
	value string
}

func splitPageNumberFormat(fmtStr string) []pageNumPart {
	if fmtStr == "" {
		return nil
	}
	idxs := pageNumTokenRe.FindAllStringIndex(fmtStr, -1)
	if len(idxs) == 0 {
		return []pageNumPart{{kind: "text", value: fmtStr}}
	}
	var parts []pageNumPart
	last := 0
	for _, span := range idxs {
		if span[0] > last {
			parts = append(parts, pageNumPart{kind: "text", value: fmtStr[last:span[0]]})
		}
		tok := fmtStr[span[0]:span[1]]
		if tok == "{page}" {
			parts = append(parts, pageNumPart{kind: "page"})
		} else {
			parts = append(parts, pageNumPart{kind: "total"})
		}
		last = span[1]
	}
	if last < len(fmtStr) {
		parts = append(parts, pageNumPart{kind: "text", value: fmtStr[last:]})
	}
	return parts
}

func typstStringArray(items []string) string {
	parts := make([]string, 0, len(items))
	for _, item := range items {
		parts = append(parts, typstString(strings.TrimSpace(item)))
	}
	if len(parts) == 1 {
		return "(" + parts[0] + ",)"
	}
	return "(" + strings.Join(parts, ", ") + ")"
}

// renderThemeDict serializes validated theme data as a pure Typst dictionary literal.
// Every user string passes through typstString(...) so injection syntax is impossible.
func renderThemeDict(th *Theme) string {
	if th == nil {
		return "(:)"
	}
	var entries []string
	addStr := func(key, val string) {
		if val != "" {
			entries = append(entries, fmt.Sprintf("%s: %s", key, typstString(val)))
		}
	}
	addHex := func(key, val string) {
		if v := strings.ToUpper(strings.TrimSpace(val)); v != "" && hexColorRe.MatchString(v) {
			entries = append(entries, fmt.Sprintf("%s: %s", key, typstString(v)))
		}
	}
	addHex("text-color", th.TextColor)
	addHex("muted-color", th.MutedColor)
	addHex("surface-color", th.SurfaceColor)
	addHex("border-color", th.BorderColor)
	addHex("link-color", th.LinkColor)
	if len(th.BodyFonts) > 0 {
		entries = append(entries, fmt.Sprintf("body-fonts: %s", typstStringArray(th.BodyFonts)))
	}
	if len(th.HeadingFonts) > 0 {
		entries = append(entries, fmt.Sprintf("heading-fonts: %s", typstStringArray(th.HeadingFonts)))
	}
	if len(th.MonoFonts) > 0 {
		entries = append(entries, fmt.Sprintf("mono-fonts: %s", typstStringArray(th.MonoFonts)))
	}
	if th.BodyFontSizePt >= 8 && th.BodyFontSizePt <= 14 {
		entries = append(entries, fmt.Sprintf("body-size: %.2fpt", th.BodyFontSizePt))
	}
	if th.MarginTopMM >= 10 && th.MarginTopMM <= 40 {
		entries = append(entries, fmt.Sprintf("margin-top: %.2fmm", th.MarginTopMM))
	}
	if th.MarginBottomMM >= 10 && th.MarginBottomMM <= 40 {
		entries = append(entries, fmt.Sprintf("margin-bottom: %.2fmm", th.MarginBottomMM))
	}
	if th.MarginLeftMM >= 10 && th.MarginLeftMM <= 40 {
		entries = append(entries, fmt.Sprintf("margin-left: %.2fmm", th.MarginLeftMM))
	}
	if th.MarginRightMM >= 10 && th.MarginRightMM <= 40 {
		entries = append(entries, fmt.Sprintf("margin-right: %.2fmm", th.MarginRightMM))
	}
	addStr("cover-style", strings.TrimSpace(th.CoverStyle))
	addHex("cover-bg", th.CoverBackground)
	addHex("cover-text", th.CoverTextColor)
	if len(th.CoverMeta) > 0 {
		items := make([]string, 0, len(th.CoverMeta))
		for _, item := range th.CoverMeta {
			items = append(items, fmt.Sprintf("(label: %s, value: %s)", typstString(item.Label), typstString(item.Value)))
		}
		if len(items) == 1 {
			entries = append(entries, fmt.Sprintf("cover-meta: (%s,)", items[0]))
		} else {
			entries = append(entries, fmt.Sprintf("cover-meta: (%s)", strings.Join(items, ", ")))
		}
	}
	if th.HeaderLeft != "" {
		entries = append(entries, fmt.Sprintf("header-left: %s", typstString(th.HeaderLeft)))
	}
	if th.HeaderRight != "" {
		entries = append(entries, fmt.Sprintf("header-right: %s", typstString(th.HeaderRight)))
	}
	if th.FooterLeft != "" {
		entries = append(entries, fmt.Sprintf("footer-left: %s", typstString(th.FooterLeft)))
	}
	if th.FooterRight != "" {
		entries = append(entries, fmt.Sprintf("footer-right: %s", typstString(th.FooterRight)))
	}
	if th.ShowPageNumbers != nil {
		entries = append(entries, fmt.Sprintf("show-page-numbers: %t", *th.ShowPageNumbers))
	}
	if th.PageNumberFormat != "" {
		parts := splitPageNumberFormat(th.PageNumberFormat)
		encoded := make([]string, 0, len(parts))
		for _, p := range parts {
			encoded = append(encoded, fmt.Sprintf("(kind: %s, value: %s)", typstString(p.kind), typstString(p.value)))
		}
		if len(encoded) == 1 {
			entries = append(entries, fmt.Sprintf("page-number-parts: (%s,)", encoded[0]))
		} else {
			entries = append(entries, fmt.Sprintf("page-number-parts: (%s)", strings.Join(encoded, ", ")))
		}
	}
	if th.ShowHeaderRule != nil {
		entries = append(entries, fmt.Sprintf("show-header-rule: %t", *th.ShowHeaderRule))
	}
	if th.ShowFooterRule != nil {
		entries = append(entries, fmt.Sprintf("show-footer-rule: %t", *th.ShowFooterRule))
	}
	if len(entries) == 0 {
		return "(:)"
	}
	return "(" + strings.Join(entries, ", ") + ")"
}
