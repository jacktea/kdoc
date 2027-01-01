"""End-to-end RAG ingestion and structure-aware chunking example using kdoc-rs."""

from __future__ import annotations

import io
import zipfile

import kdoc_rs


def make_sample_docx() -> bytes:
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
            "<w:body>"
            "<w:p><w:r><w:t>DOCX 需求输入示例：支持离线多格式解析与溯源分块。</w:t></w:r></w:p>"
            "</w:body></w:document>",
        )
    return buf.getvalue()


SAMPLE_REQIF = (
    b'<?xml version="1.0" encoding="UTF-8"?>'
    b'<REQ-IF xmlns="http://www.omg.org/spec/ReqIF/20110401/reqif.xsd">'
    b'<THE-HEADER><REQ-IF-HEADER IDENTIFIER="hdr-demo"><REQ-IF-VERSION>1.0</REQ-IF-VERSION><TITLE>Demo</TITLE></REQ-IF-HEADER></THE-HEADER>'
    b'<CORE-CONTENT><REQ-IF-CONTENT>'
    b'<DATATYPES><DATATYPE-DEFINITION-STRING IDENTIFIER="dt-s" LONG-NAME="Str" MAX-LENGTH="255"/></DATATYPES>'
    b'<SPEC-TYPES><SPEC-OBJECT-TYPE IDENTIFIER="t-req" LONG-NAME="Requirement">'
    b'<SPEC-ATTRIBUTES><ATTRIBUTE-DEFINITION-STRING IDENTIFIER="a-name" LONG-NAME="ReqIF.Name">'
    b'<TYPE><DATATYPE-DEFINITION-STRING-REF>dt-s</DATATYPE-DEFINITION-STRING-REF></TYPE>'
    b'</ATTRIBUTE-DEFINITION-STRING></SPEC-ATTRIBUTES></SPEC-OBJECT-TYPE></SPEC-TYPES>'
    b'<SPEC-OBJECTS><SPEC-OBJECT IDENTIFIER="req-101"><TYPE><SPEC-OBJECT-TYPE-REF>t-req</SPEC-OBJECT-TYPE-REF></TYPE>'
    b'<VALUES><ATTRIBUTE-VALUE-STRING THE-VALUE="REQ-101: Offline Validation"><DEFINITION>'
    b'<ATTRIBUTE-DEFINITION-STRING-REF>a-name</ATTRIBUTE-DEFINITION-STRING-REF></DEFINITION>'
    b'</ATTRIBUTE-VALUE-STRING></VALUES></SPEC-OBJECT></SPEC-OBJECTS>'
    b'<SPECIFICATIONS/></REQ-IF-CONTENT></CORE-CONTENT></REQ-IF>'
)


def main() -> None:
    md_doc = kdoc_rs.parse_markdown(
        "# KDoc RAG 管道\n\n"
        "本示例演示使用 **kdoc-rs** Python wheel 解析 Markdown、DOCX 与 ReqIF。\n\n"
        "## 分块策略\n\n"
        "按语义块边界切分，完整保留 `block_ids` 与 `heading_path` 溯源锚点。\n",
        file_name="rag.md",
    )["document"]
    assert kdoc_rs.validate(md_doc)["verdict"] == "valid"

    index = kdoc_rs.extract_index(md_doc)
    chunks = kdoc_rs.chunk_document(
        md_doc,
        document_id="doc-rag-md",
        max_tokens=48,
        min_tokens=12,
        overlap_blocks=1,
    )
    print(f"[Markdown] headings={len(index['headings'])} chunks={len(chunks)}")
    for c in chunks:
        print(
            f"  chunk#{c['chunk_index']} tokens={c['token_count']} "
            f"path={c['heading_path']} blocks={c['block_ids']}"
        )

    docx_doc = kdoc_rs.parse_docx(make_sample_docx(), file_name="demo.docx")["body"]
    docx_chunks = kdoc_rs.chunk_document(docx_doc, document_id="doc-rag-docx", max_tokens=64)
    print(f"[DOCX] chunks={len(docx_chunks)} text={docx_chunks[0]['text']!r}")

    reqif = kdoc_rs.parse_reqif(SAMPLE_REQIF)
    print(f"[ReqIF] preset={reqif['preset']} objects={len(reqif['objects'])} title={reqif['objects'][0]['title']!r}")


if __name__ == "__main__":
    main()
