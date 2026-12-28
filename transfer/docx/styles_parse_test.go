package docx

import (
	"errors"
	"fmt"
	"io"
	"strings"
	"testing"
)

func TestParseXMLTree_AttrPrecedenceAndNamespaceFallback(t *testing.T) {
	// Duplicate local names across namespaces and empty override in the first space.
	// Expected semantics:
	// - attr(local): first attribute with matching Local wins.
	// - attrNS(local, sp1, sp2): for each space in order, last attribute with matching
	//   (Space, Local) wins; if its value is empty, continue to the next space; finally
	//   fall back to attr(local).
	raw := []byte(`<?xml version="1.0" encoding="UTF-8"?>
<root xmlns:a="urn:a" xmlns:b="urn:b" xmlns:c="urn:c">
  <dup id="bare-first" a:id="a-first" a:id="a-last" b:id="b-val" id="bare-second"/>
  <empty-override a:id="a-nonempty" a:id="" b:id="b-fallback"/>
  <all-empty a:id="a-before-empty" a:id="" b:id="" c:id="c-val"/>
  <local-fallback id="bare-winner" a:id="" b:id=""/>
  <first-empty-local a:id="" b:id="" id="bare-after"/>
  <empty-children><child/><child></child></empty-children>
</root>`)

	root, err := parseXMLTree(raw)
	if err != nil {
		t.Fatalf("parseXMLTree failed: %v", err)
	}

	dup := root.child("dup")
	if got := dup.attr("id"); got != "bare-first" {
		t.Fatalf("dup.attr(id) = %q, want %q", got, "bare-first")
	}
	if got := dup.attrNS("id", "urn:a", "urn:b"); got != "a-last" {
		t.Fatalf("dup.attrNS(id, urn:a, urn:b) = %q, want %q", got, "a-last")
	}
	if got := dup.attrNS("id", "urn:missing", "urn:b"); got != "b-val" {
		t.Fatalf("dup.attrNS(id, urn:missing, urn:b) = %q, want %q", got, "b-val")
	}
	if got := dup.attrNS("id", "", "urn:b"); got != "b-val" {
		t.Fatalf("dup.attrNS(id, empty, urn:b) = %q, want %q", got, "b-val")
	}

	emptyOverride := root.child("empty-override")
	if got := emptyOverride.attr("id"); got != "a-nonempty" {
		t.Fatalf("emptyOverride.attr(id) = %q, want %q", got, "a-nonempty")
	}
	if got := emptyOverride.attrNS("id", "urn:a", "urn:b"); got != "b-fallback" {
		t.Fatalf("emptyOverride.attrNS(id, urn:a, urn:b) = %q, want %q", got, "b-fallback")
	}

	allEmpty := root.child("all-empty")
	if got := allEmpty.attrNS("id", "urn:a", "urn:b"); got != "a-before-empty" {
		t.Fatalf("allEmpty.attrNS(id, urn:a, urn:b) = %q, want %q (local fallback)", got, "a-before-empty")
	}

	localFallback := root.child("local-fallback")
	if got := localFallback.attrNS("id", "urn:a", "urn:b"); got != "bare-winner" {
		t.Fatalf("localFallback.attrNS(id, urn:a, urn:b) = %q, want %q", got, "bare-winner")
	}

	firstEmptyLocal := root.child("first-empty-local")
	if got := firstEmptyLocal.attrNS("id", "urn:a", "urn:b"); got != "" {
		t.Fatalf("firstEmptyLocal.attrNS(id, urn:a, urn:b) = %q, want empty (first local attr wins)", got)
	}

	emptyChildren := root.child("empty-children")
	if got := len(emptyChildren.children("child")); got != 2 {
		t.Fatalf("len(emptyChildren.children(child)) = %d, want 2", got)
	}
	for i, ch := range emptyChildren.children("child") {
		if ch.attr("id") != "" || ch.attrNS("id", "urn:a") != "" {
			t.Fatalf("child %d unexpectedly had attr value", i)
		}
	}
}

func TestParseXMLTree_MultiChunkCharData(t *testing.T) {
	// Comments and child elements split character data into multiple CharData tokens.
	raw := []byte(`<?xml version="1.0" encoding="UTF-8"?>
<root>
  <single>hello</single>
  <multi>alpha<!-- c1 -->beta<![CDATA[gamma]]>&amp;<!-- c2 -->delta</multi>
  <large>` + strings.Repeat("chunk<!--sep-->", 64) + `end</large>
</root>`)

	root, err := parseXMLTree(raw)
	if err != nil {
		t.Fatalf("parseXMLTree failed: %v", err)
	}
	if got := root.child("single").Text; got != "hello" {
		t.Fatalf("single.Text = %q, want %q", got, "hello")
	}
	if got := root.child("multi").Text; got != "alphabetagamma&delta" {
		t.Fatalf("multi.Text = %q, want %q", got, "alphabetagamma&delta")
	}
	wantLarge := strings.Repeat("chunk", 64) + "end"
	if got := root.child("large").Text; got != wantLarge {
		t.Fatalf("large.Text len=%d, want len=%d", len(got), len(wantLarge))
	}
}

func TestParseXMLTree_MultiChunkFrameReuseNoLeak(t *testing.T) {
	// Repeated sibling and nested elements at the same stack depths exercise
	// frame reuse across single-chunk, empty, multi-chunk, and >4096-byte texts.
	var b strings.Builder
	b.WriteString(`<root>`)
	const repeats = 40
	for i := 0; i < repeats; i++ {
		if i%4 == 0 {
			fmt.Fprintf(&b, `<item>head-%d<!--c1-->mid-%d<!--c2-->tail-%d</item>`, i, i, i)
		} else if i%4 == 1 {
			fmt.Fprintf(&b, `<item>s%d</item>`, i)
		} else if i%4 == 2 {
			b.WriteString(`<item/>`)
		} else {
			fmt.Fprintf(&b, `<item>x<!--c-->y-%d</item>`, i)
		}
	}
	b.WriteString(`<huge>`)
	b.WriteString(strings.Repeat("H", 2500))
	b.WriteString(`<!--split-->`)
	b.WriteString(strings.Repeat("T", 2500))
	b.WriteString(`</huge>`)
	b.WriteString(`<after>ok<!--c-->1</after>`)
	b.WriteString(`<group><nested>g1a<!--c-->g1b</nested></group>`)
	b.WriteString(`<group><nested>g2<!--c-->!</nested></group>`)
	b.WriteString(`<group><nested>solo</nested></group>`)
	b.WriteString(`</root>`)

	root, err := parseXMLTree([]byte(b.String()))
	if err != nil {
		t.Fatalf("parseXMLTree failed: %v", err)
	}
	items := root.children("item")
	if len(items) != repeats {
		t.Fatalf("len(items) = %d, want %d", len(items), repeats)
	}
	for i, it := range items {
		var want string
		switch i % 4 {
		case 0:
			want = fmt.Sprintf("head-%dmid-%dtail-%d", i, i, i)
		case 1:
			want = fmt.Sprintf("s%d", i)
		case 2:
			want = ""
		case 3:
			want = fmt.Sprintf("xy-%d", i)
		}
		if it.Text != want {
			t.Fatalf("item[%d].Text = %q, want %q", i, it.Text, want)
		}
	}
	wantHuge := strings.Repeat("H", 2500) + strings.Repeat("T", 2500)
	if got := root.child("huge").Text; got != wantHuge {
		t.Fatalf("huge.Text len=%d, want %d", len(got), len(wantHuge))
	}
	if got := root.child("after").Text; got != "ok1" {
		t.Fatalf("after.Text = %q, want %q", got, "ok1")
	}
	groups := root.children("group")
	wantNested := []string{"g1ag1b", "g2!", "solo"}
	if len(groups) != len(wantNested) {
		t.Fatalf("len(groups) = %d, want %d", len(groups), len(wantNested))
	}
	for i, want := range wantNested {
		if got := groups[i].child("nested").Text; got != want {
			t.Fatalf("group[%d].nested.Text = %q, want %q", i, got, want)
		}
	}
}

func TestParseXMLTree_MaxDepthEnforcement(t *testing.T) {
	buildNested := func(depth int) []byte {
		var b strings.Builder
		for i := 0; i < depth; i++ {
			b.WriteString("<a>")
		}
		b.WriteString("x")
		for i := 0; i < depth; i++ {
			b.WriteString("</a>")
		}
		return []byte(b.String())
	}

	if _, err := parseXMLTree(buildNested(maxXMLTreeDepth)); err != nil {
		t.Fatalf("depth %d unexpectedly failed: %v", maxXMLTreeDepth, err)
	}
	if _, err := parseXMLTree(buildNested(maxXMLTreeDepth + 1)); !errors.Is(err, io.ErrShortBuffer) {
		t.Fatalf("depth %d: got %v, want io.ErrShortBuffer", maxXMLTreeDepth+1, err)
	}
}

func TestParseXMLTree_SlabAndAttrArenaBoundaries(t *testing.T) {
	const count = 600 // spans multiple 256-node slabs and attr arena chunks
	var b strings.Builder
	b.WriteString(`<root xmlns:w="urn:w">`)
	for i := 0; i < count; i++ {
		if i%3 == 0 {
			fmt.Fprintf(&b, `<item idx="%d" w:val="v%d" flag="1">t%d</item>`, i, i, i)
		} else {
			fmt.Fprintf(&b, `<empty/>`)
		}
	}
	b.WriteString(`</root>`)

	root, err := parseXMLTree([]byte(b.String()))
	if err != nil {
		t.Fatalf("parseXMLTree failed: %v", err)
	}
	if len(root.Children) != count {
		t.Fatalf("len(root.Children) = %d, want %d", len(root.Children), count)
	}
	for i, ch := range root.Children {
		if i%3 == 0 {
			wantIdx := fmt.Sprintf("%d", i)
			wantVal := fmt.Sprintf("v%d", i)
			if ch.attr("idx") != wantIdx || ch.attrNS("val", "urn:w") != wantVal || ch.attr("flag") != "1" || ch.Text != "t"+wantIdx {
				t.Fatalf("node %d corrupted: local=%q idx=%q w:val=%q flag=%q text=%q",
					i, ch.Local, ch.attr("idx"), ch.attrNS("val", "urn:w"), ch.attr("flag"), ch.Text)
			}
		} else if ch.Local != "empty" || ch.attr("idx") != "" {
			t.Fatalf("empty node %d corrupted: local=%q", i, ch.Local)
		}
	}
}
