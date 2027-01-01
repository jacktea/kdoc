import hashlib
import io
import json
from pathlib import Path
import unittest
import zipfile

import kdoc_rs


REPO_ROOT = Path(__file__).resolve().parents[3]


class TestKdocRs(unittest.TestCase):
    def test_validate_migrate_and_markdown_roundtrip(self) -> None:
        md = "# 架构概述\n\n第一段包含 **粗体** 文本。\n\n## API 设计\n\n支持离线解析与分块。\n"
        parsed = kdoc_rs.parse_markdown(md, file_name="arch.md")
        doc = parsed["document"]
        self.assertEqual(kdoc_rs.validate(doc)["verdict"], "valid")
        self.assertEqual(kdoc_rs.validate(doc, mode="authoring")["verdict"], "valid")
        self.assertEqual(kdoc_rs.validate(json.dumps(doc), mode="integrity")["verdict"], "valid")
        with self.assertRaises(ValueError):
            kdoc_rs.validate(doc, mode="storage")

        rendered = kdoc_rs.render_markdown(doc)
        self.assertIn("架构概述", rendered)

        mig = kdoc_rs.migrate(doc)
        self.assertIn(mig["status"], ("current", "migrated", "unchanged"))

        bad_doc = {"schema": "kdoc", "version": 1, "type": "document", "content": [{"type": "bogus"}]}
        self.assertEqual(kdoc_rs.validate(bad_doc)["verdict"], "invalid")

    def test_apply_block_ops_with_markdown(self) -> None:
        parsed = kdoc_rs.parse_markdown("# Title\n\nIntro paragraph.")
        doc = parsed["document"]
        intro_id = doc["content"][1]["id"]
        patched = kdoc_rs.apply_block_ops(
            doc,
            [
                {
                    "op": "insert_after",
                    "target_block_id": intro_id,
                    "markdown": "Appended via **kdoc_rs**.",
                }
            ],
        )
        self.assertEqual(kdoc_rs.validate(patched["doc"])["verdict"], "valid")
        self.assertEqual(len(patched["doc"]["content"]), 3)

    def test_parse_docx_and_reqif(self) -> None:
        docx_path = REPO_ROOT / "transfer/docxroundtrip/testdata/minimal.docx"
        if not docx_path.exists():
            # Build a minimal valid OOXML .docx in memory.
            buf = io.BytesIO()
            with zipfile.ZipFile(buf, "w") as zf:
                zf.writestr(
                    "[Content_Types].xml",
                    '<?xml version="1.0" encoding="UTF-8"?>'
                    '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
                    '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
                    '<Default Extension="xml" ContentType="application/xml"/>'
                    '<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'
                    "</Types>",
                )
                zf.writestr(
                    "_rels/.rels",
                    '<?xml version="1.0" encoding="UTF-8"?>'
                    '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
                    '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>'
                    "</Relationships>",
                )
                zf.writestr(
                    "word/document.xml",
                    '<?xml version="1.0" encoding="UTF-8"?>'
                    '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                    "<w:body><w:p><w:r><w:t>Hello from Python DOCX</w:t></w:r></w:p></w:body>"
                    "</w:document>",
                )
            docx_bytes = buf.getvalue()
        else:
            docx_bytes = docx_path.read_bytes()

        parsed_docx = kdoc_rs.parse_docx(docx_bytes, file_name="sample.docx")
        self.assertEqual(kdoc_rs.validate(parsed_docx["body"])["verdict"], "valid")

        reqif_xml = (
            b'<?xml version="1.0" encoding="UTF-8"?>'
            b'<REQ-IF xmlns="http://www.omg.org/spec/ReqIF/20110401/reqif.xsd">'
            b'<THE-HEADER><REQ-IF-HEADER IDENTIFIER="h1"><REQ-IF-VERSION>1.0</REQ-IF-VERSION><TITLE>T</TITLE></REQ-IF-HEADER></THE-HEADER>'
            b'<CORE-CONTENT><REQ-IF-CONTENT>'
            b'<DATATYPES><DATATYPE-DEFINITION-STRING IDENTIFIER="dt-s" LONG-NAME="Str" MAX-LENGTH="255"/></DATATYPES>'
            b'<SPEC-TYPES><SPEC-OBJECT-TYPE IDENTIFIER="t-req" LONG-NAME="Requirement">'
            b'<SPEC-ATTRIBUTES><ATTRIBUTE-DEFINITION-STRING IDENTIFIER="a-name" LONG-NAME="ReqIF.Name">'
            b'<TYPE><DATATYPE-DEFINITION-STRING-REF>dt-s</DATATYPE-DEFINITION-STRING-REF></TYPE>'
            b'</ATTRIBUTE-DEFINITION-STRING></SPEC-ATTRIBUTES></SPEC-OBJECT-TYPE></SPEC-TYPES>'
            b'<SPEC-OBJECTS><SPEC-OBJECT IDENTIFIER="obj-1"><TYPE><SPEC-OBJECT-TYPE-REF>t-req</SPEC-OBJECT-TYPE-REF></TYPE>'
            b'<VALUES><ATTRIBUTE-VALUE-STRING THE-VALUE="SYS-REQ-1"><DEFINITION>'
            b'<ATTRIBUTE-DEFINITION-STRING-REF>a-name</ATTRIBUTE-DEFINITION-STRING-REF></DEFINITION>'
            b'</ATTRIBUTE-VALUE-STRING></VALUES></SPEC-OBJECT></SPEC-OBJECTS>'
            b'<SPECIFICATIONS/></REQ-IF-CONTENT></CORE-CONTENT></REQ-IF>'
        )
        parsed_reqif = kdoc_rs.parse_reqif(reqif_xml)
        self.assertEqual(len(parsed_reqif["objects"]), 1)

    def test_extract_index_and_rag_chunking_with_custom_counter(self) -> None:
        fixture = json.loads(
            (REPO_ROOT / "schema/kdoc/fixtures/rich-document.json").read_text(encoding="utf-8")
        )
        idx = kdoc_rs.extract_index(fixture)
        self.assertTrue(idx["plain_text"])
        self.assertTrue(idx["blocks"])

        default_chunks = kdoc_rs.chunk_document(
            fixture,
            document_id="doc-rich",
            max_tokens=80,
            min_tokens=16,
            overlap_blocks=1,
        )
        self.assertGreater(len(default_chunks), 0)
        self.assertTrue(all(c["block_ids"] for c in default_chunks))
        self.assertGreater(kdoc_rs.estimate_tokens("中文 token 估算"), 0)

        calls = 0

        def custom_counter(text: str) -> int:
            nonlocal calls
            calls += 1
            return max(1, len(text.split()))

        custom_chunks = kdoc_rs.chunk_document(
            fixture,
            document_id="doc-rich",
            max_tokens=40,
            token_counter=custom_counter,
        )
        self.assertGreater(calls, 0)
        self.assertGreater(len(custom_chunks), 0)

    def test_inspect_dfpkg(self) -> None:
        doc = kdoc_rs.parse_markdown("# Package Doc\n\nInside a dfpkg archive.")["document"]
        doc_meta_bytes = json.dumps({"originalId": "doc-1"}).encode("utf-8")
        variant_bytes = json.dumps(
            {
                "locale": "zh-CN",
                "title": "Package Doc",
                "audience": "Internal",
                "sourceState": "working_copy",
                "body": doc,
            }
        ).encode("utf-8")
        doc_meta_path = "documents/doc-1/document.json"
        variant_path = "documents/doc-1/variants/zh-CN.json"
        entries = [
            (doc_meta_path, doc_meta_bytes),
            (variant_path, variant_bytes),
            ("resources/assets.json", b"[]"),
            ("resources/drawings.json", b"[]"),
            ("resources/snippets.json", b"[]"),
        ]
        files = [
            {
                "path": path,
                "sha256": hashlib.sha256(data).hexdigest(),
                "bytes": len(data),
            }
            for path, data in entries
        ]
        manifest = {
            "format": "docfabric.package",
            "formatVersion": 1,
            "kind": "document",
            "scope": "document",
            "kdocSchemaVersion": 1,
            "exportedAt": "2026-01-01T00:00:00Z",
            "contentMode": "working_copy",
            "locales": ["zh-CN"],
            "source": {},
            "stats": {
                "documentCount": 1,
                "variantCount": 1,
                "folderCount": 0,
                "assetCount": 0,
                "drawingCount": 0,
                "snippetCount": 0,
                "blobCount": 0,
                "skippedUnapprovedCount": 0,
            },
            "files": files,
        }
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
            zf.writestr("manifest.json", json.dumps(manifest).encode("utf-8"))
            for path, data in entries:
                zf.writestr(path, data)

        inspected = kdoc_rs.inspect_dfpkg(buf.getvalue())
        self.assertEqual(inspected["documentCount"], 1)
        self.assertEqual(inspected["documents"][0]["document"]["originalId"], "doc-1")
        self.assertEqual(inspected["documents"][0]["variants"][0]["title"], "Package Doc")


if __name__ == "__main__":
    unittest.main()
