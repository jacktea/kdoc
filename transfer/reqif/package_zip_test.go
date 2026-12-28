package reqif_test

import (
	"archive/zip"
	"bytes"
	"errors"
	"os"
	"testing"

	"github.com/jacktea/kdoc/transfer/reqif"
)

func TestDecodeXMLRejectsXXEAndDepthLimit(t *testing.T) {
	t.Parallel()

	xxe := []byte(`<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE foo [
  <!ENTITY xxe SYSTEM "file:///etc/passwd">
]>
<REQ-IF xmlns="http://www.omg.org/spec/ReqIF/20110401/reqif.xsd">
  <THE-HEADER><REQ-IF-HEADER IDENTIFIER="h1"><TITLE>&xxe;</TITLE></REQ-IF-HEADER></THE-HEADER>
</REQ-IF>`)
	if _, err := reqif.DecodeXML(xxe, reqif.DecodeOptions{}); !errors.Is(err, reqif.ErrUnsafeXML) {
		t.Fatalf("expected ErrUnsafeXML for XXE payload, got %v", err)
	}

	billionLaughs := []byte(`<?xml version="1.0"?>
<!DOCTYPE lolz [<!ENTITY lol "lol">]>
<REQ-IF xmlns="http://www.omg.org/spec/ReqIF/20110401/reqif.xsd"/>`)
	if _, err := reqif.DecodeXML(billionLaughs, reqif.DecodeOptions{}); !errors.Is(err, reqif.ErrUnsafeXML) {
		t.Fatalf("expected ErrUnsafeXML for entity declaration, got %v", err)
	}

	deep := `<REQ-IF xmlns="http://www.omg.org/spec/ReqIF/20110401/reqif.xsd"><CORE-CONTENT><REQ-IF-CONTENT><SPECIFICATIONS><SPECIFICATION IDENTIFIER="s1"><CHILDREN><SPEC-HIERARCHY IDENTIFIER="h1"><CHILDREN><SPEC-HIERARCHY IDENTIFIER="h2"><CHILDREN><SPEC-HIERARCHY IDENTIFIER="h3"/></CHILDREN></SPEC-HIERARCHY></CHILDREN></SPEC-HIERARCHY></CHILDREN></SPECIFICATION></SPECIFICATIONS></REQ-IF-CONTENT></CORE-CONTENT></REQ-IF>`
	if _, err := reqif.DecodeXML([]byte(deep), reqif.DecodeOptions{MaxXMLDepth: 5}); !errors.Is(err, reqif.ErrUnsafeXML) {
		t.Fatalf("expected ErrUnsafeXML for excessive depth, got %v", err)
	}
}

func TestReadPackageRejectsZipBombAndPathTraversal(t *testing.T) {
	t.Parallel()

	// 1. Zip path traversal.
	var traversal bytes.Buffer
	zw := zip.NewWriter(&traversal)
	w, _ := zw.Create("doc.reqif")
	_, _ = w.Write([]byte(`<REQ-IF xmlns="http://www.omg.org/spec/ReqIF/20110401/reqif.xsd"/>`))
	w2, _ := zw.Create("../evil.txt")
	_, _ = w2.Write([]byte("pwn"))
	_ = zw.Close()

	if _, err := reqif.ReadPackage(traversal.Bytes(), reqif.ReadPackageOptions{}); !errors.Is(err, reqif.ErrUnsafeArchivePath) {
		t.Fatalf("expected ErrUnsafeArchivePath for ../ entry, got %v", err)
	}

	// 2. Symlink entry.
	var sym bytes.Buffer
	zw = zip.NewWriter(&sym)
	w, _ = zw.Create("doc.reqif")
	_, _ = w.Write([]byte(`<REQ-IF xmlns="http://www.omg.org/spec/ReqIF/20110401/reqif.xsd"/>`))
	hdr := &zip.FileHeader{Name: "files/link"}
	hdr.SetMode(os.ModeSymlink | 0o777)
	wsym, _ := zw.CreateHeader(hdr)
	_, _ = wsym.Write([]byte("/etc/passwd"))
	_ = zw.Close()

	if _, err := reqif.ReadPackage(sym.Bytes(), reqif.ReadPackageOptions{}); !errors.Is(err, reqif.ErrUnsafeArchivePath) {
		t.Fatalf("expected ErrUnsafeArchivePath for symlink entry, got %v", err)
	}

	// 3. Zip bomb (high expansion ratio on compressible zeroes).
	var bomb bytes.Buffer
	zw = zip.NewWriter(&bomb)
	w, _ = zw.Create("doc.reqif")
	_, _ = w.Write([]byte(`<REQ-IF xmlns="http://www.omg.org/spec/ReqIF/20110401/reqif.xsd"/>`))
	wb, _ := zw.Create("files/huge.bin")
	_, _ = wb.Write(bytes.Repeat([]byte("A"), 2<<20))
	_ = zw.Close()

	if _, err := reqif.ReadPackage(bomb.Bytes(), reqif.ReadPackageOptions{
		MaxExpansionRatio: 5,
	}); !errors.Is(err, reqif.ErrZipBomb) {
		t.Fatalf("expected ErrZipBomb for excessive expansion ratio, got %v", err)
	}
}

func TestWriteAndReadReqIFZDeterministic(t *testing.T) {
	t.Parallel()

	pkg := &reqif.Package{
		ReqIFName: "spec.reqif",
		Document: &reqif.Document{
			Header: reqif.Header{Identifier: "h1", Title: "Demo"},
		},
		Files: map[string][]byte{
			"files/diagram.png": {0x89, 'P', 'N', 'G', '\r', '\n', 0x1a, '\n'},
		},
	}

	b1, err := reqif.WriteReqIFZ(pkg, reqif.EncodeOptions{})
	if err != nil {
		t.Fatalf("WriteReqIFZ #1: %v", err)
	}
	b2, err := reqif.WriteReqIFZ(pkg, reqif.EncodeOptions{})
	if err != nil {
		t.Fatalf("WriteReqIFZ #2: %v", err)
	}
	if !bytes.Equal(b1, b2) {
		t.Fatalf("WriteReqIFZ output is not deterministic")
	}

	readBack, err := reqif.ReadPackage(b1, reqif.ReadPackageOptions{})
	if err != nil {
		t.Fatalf("ReadPackage: %v", err)
	}
	if readBack.ReqIFName != "spec.reqif" || len(readBack.Files["files/diagram.png"]) != 8 {
		t.Fatalf("unexpected unpacked package: %+v", readBack)
	}
}

func TestResolveMediaPathAndSanitizeMediaFilename(t *testing.T) {
	t.Parallel()

	safe, err := reqif.ResolveMediaPath("sub/doc.reqif", "files/img_01.png")
	if err != nil || safe != "sub/files/img_01.png" {
		t.Fatalf("ResolveMediaPath = (%q, %v), want sub/files/img_01.png", safe, err)
	}
	for _, bad := range []string{"../secret.png", "files/../../etc/passwd", "/abs/img.png", `files\..\bad.png`, "https://evil.example/a.png", "data:image/png;base64,AA=="} {
		if _, err := reqif.ResolveMediaPath("doc.reqif", bad); !errors.Is(err, reqif.ErrUnsafeMediaPath) {
			t.Errorf("ResolveMediaPath(%q) expected ErrUnsafeMediaPath, got %v", bad, err)
		}
	}
	gotName := reqif.SanitizeMediaFilename(`../../架构图 01 (final)!.PNG`, "img", ".png")
	if gotName == "" || gotName == ".." {
		t.Fatalf("unexpected sanitized filename: %q", gotName)
	}
	for _, r := range gotName {
		if !((r >= 'a' && r <= 'z') || (r >= 'A' && r <= 'Z') || (r >= '0' && r <= '9') || r == '.' || r == '_' || r == '-') {
			t.Fatalf("sanitized filename %q contains disallowed char %q", gotName, r)
		}
	}
}
