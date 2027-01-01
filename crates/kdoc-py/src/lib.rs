//! PyO3 Python extension module `kdoc_rs._kdoc`.

mod convert;

use std::collections::HashMap;

use kdoc_core::{
    BlockPatchOp, ChunkOptions, ExtractOptions, Migrator, ValidationResult, Validator, Verdict,
    apply_block_ops as core_apply_block_ops, chunk_document as core_chunk_document,
    estimate_tokens as core_estimate_tokens, extract_index_with_options,
};
use kdoc_docx::parse::{ParseOptions as DocxParseOptions, parse_docx as core_parse_docx};
use kdoc_markdown::{
    ParseOptions as MdParseOptions, RenderOptions as MdRenderOptions, parse_blocks, parse_markdown,
    render_kdoc,
};
use kdoc_pkg::open_archive_bytes;
use kdoc_reqif::mapping::{MapOptions, map_document_with_options, omg_standard_profile};
use kdoc_reqif::package_zip::{ReadPackageOptions, read_package};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use serde_json::json;

use convert::{json_to_py, parse_doc_arg};

#[pyfunction]
#[pyo3(signature = (doc, mode = "formal"))]
fn validate(py: Python<'_>, doc: &Bound<'_, PyAny>, mode: &str) -> PyResult<PyObject> {
    let val = parse_doc_arg(doc)?;
    let v = Validator::formal();
    let res = match mode.trim().to_ascii_lowercase().as_str() {
        "formal" | "authoring" => v.validate(&val),
        "integrity" | "storage" => v.validate_integrity(&val),
        "structural" => {
            let issues = v.validate_structure(&val);
            let verdict = if issues.is_empty() {
                Verdict::Valid
            } else {
                Verdict::Invalid
            };
            ValidationResult { verdict, issues }
        }
        other => {
            return Err(PyValueError::new_err(format!(
                "unknown validation mode {other:?}; expected 'formal'/'authoring', 'integrity', or 'structural'"
            )));
        }
    };
    let out = serde_json::to_value(res).map_err(|e| PyValueError::new_err(e.to_string()))?;
    json_to_py(py, &out)
}

#[pyfunction]
fn migrate(py: Python<'_>, doc: &Bound<'_, PyAny>) -> PyResult<PyObject> {
    let val = parse_doc_arg(doc)?;
    let res = Migrator::formal().migrate(&val);
    let out = serde_json::to_value(res).map_err(|e| PyValueError::new_err(e.to_string()))?;
    json_to_py(py, &out)
}

#[pyfunction]
fn apply_block_ops(
    py: Python<'_>,
    doc: &Bound<'_, PyAny>,
    ops: &Bound<'_, PyAny>,
) -> PyResult<PyObject> {
    let doc_val = parse_doc_arg(doc)?;
    let ops_val = parse_doc_arg(ops)?;
    let parsed_ops: Vec<BlockPatchOp> = serde_json::from_value(ops_val)
        .map_err(|e| PyValueError::new_err(format!("invalid block ops: {e}")))?;
    let res = core_apply_block_ops(
        &doc_val,
        &parsed_ops,
        Some(|md: &str| parse_blocks(md).map_err(|e| e.to_string())),
    )
    .map_err(|e| PyValueError::new_err(e.to_string()))?;
    let out = serde_json::to_value(res).map_err(|e| PyValueError::new_err(e.to_string()))?;
    json_to_py(py, &out)
}

#[pyfunction]
#[pyo3(signature = (markdown, file_name = None))]
fn parse_markdown_doc(
    py: Python<'_>,
    markdown: &str,
    file_name: Option<&str>,
) -> PyResult<PyObject> {
    let opts = MdParseOptions {
        file_name: file_name.unwrap_or("").to_string(),
        ..Default::default()
    };
    let parsed = parse_markdown(markdown.as_bytes(), &opts)
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
    let out = json!({
        "suggestedTitle": parsed.suggested_title,
        "explicitTitle": parsed.explicit_title,
        "document": parsed.document,
        "warnings": parsed.warnings,
        "sourceSha256": parsed.source_sha256,
        "byteSize": parsed.byte_size,
    });
    json_to_py(py, &out)
}

#[pyfunction]
fn render_markdown(doc: &Bound<'_, PyAny>) -> PyResult<String> {
    let val = parse_doc_arg(doc)?;
    render_kdoc(&val, &MdRenderOptions::default()).map_err(|e| PyValueError::new_err(e.to_string()))
}

#[pyfunction]
#[pyo3(signature = (docx_bytes, file_name = None))]
fn parse_docx(py: Python<'_>, docx_bytes: &[u8], file_name: Option<&str>) -> PyResult<PyObject> {
    let opts = DocxParseOptions {
        file_name: file_name.unwrap_or("").to_string(),
        ..Default::default()
    };
    let parsed = core_parse_docx(docx_bytes, &opts)
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
    let out = json!({
        "suggestedTitle": parsed.suggested_title,
        "body": parsed.body,
        "images": parsed.images,
        "warnings": parsed.warnings,
        "sourceSha256": parsed.source_sha256,
        "byteSize": parsed.byte_size,
    });
    json_to_py(py, &out)
}

#[pyfunction]
fn parse_reqif(py: Python<'_>, reqif_bytes: &[u8]) -> PyResult<PyObject> {
    let pkg = read_package(reqif_bytes, ReadPackageOptions::default())
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
    let profile = omg_standard_profile();
    let mapped = map_document_with_options(
        &pkg.document,
        &profile,
        MapOptions {
            package_files: Some(&pkg.files),
            ..Default::default()
        },
    )
    .map_err(|e| PyValueError::new_err(e.to_string()))?;

    let objects: Vec<serde_json::Value> = mapped
        .objects
        .iter()
        .map(|o| {
            json!({
                "id": o.id,
                "typeId": o.type_id,
                "typeName": o.type_name,
                "roleKind": o.role_kind,
                "foreignKey": o.foreign_key,
                "title": o.title,
                "body": o.body_kdoc,
                "attributes": o.attributes,
            })
        })
        .collect();
    let specifications: Vec<serde_json::Value> = mapped
        .specifications
        .iter()
        .map(|s| {
            json!({
                "id": s.id,
                "longName": s.long_name,
                "typeId": s.type_id,
                "childrenCount": s.children.len(),
            })
        })
        .collect();
    let out = json!({
        "preset": format!("{:?}", mapped.preset),
        "reqifName": pkg.reqif_name,
        "specifications": specifications,
        "objects": objects,
        "relationCount": mapped.relations.len(),
        "warnings": mapped.warnings,
    });
    json_to_py(py, &out)
}

#[pyfunction]
fn inspect_dfpkg(py: Python<'_>, dfpkg_bytes: &[u8]) -> PyResult<PyObject> {
    let arch = open_archive_bytes(dfpkg_bytes.to_vec(), None)
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
    let out = json!({
        "manifest": arch.manifest,
        "space": arch.space,
        "documentCount": arch.documents.len(),
        "documents": arch.documents,
        "assets": arch.assets,
    });
    json_to_py(py, &out)
}

#[pyfunction]
#[pyo3(signature = (doc, drawing_texts = None))]
fn extract_index(
    py: Python<'_>,
    doc: &Bound<'_, PyAny>,
    drawing_texts: Option<HashMap<String, String>>,
) -> PyResult<PyObject> {
    let val = parse_doc_arg(doc)?;
    let idx = extract_index_with_options(&val, &ExtractOptions { drawing_texts });
    let out = serde_json::to_value(idx).map_err(|e| PyValueError::new_err(e.to_string()))?;
    json_to_py(py, &out)
}

#[pyfunction]
#[pyo3(signature = (
    doc,
    document_id = "",
    max_tokens = 512,
    min_tokens = 0,
    overlap_blocks = 0,
    drawing_texts = None,
    token_counter = None,
))]
#[allow(clippy::too_many_arguments)]
fn chunk_document(
    py: Python<'_>,
    doc: &Bound<'_, PyAny>,
    document_id: &str,
    max_tokens: usize,
    min_tokens: usize,
    overlap_blocks: usize,
    drawing_texts: Option<HashMap<String, String>>,
    token_counter: Option<PyObject>,
) -> PyResult<PyObject> {
    let val = parse_doc_arg(doc)?;
    let counter_error = std::cell::RefCell::new(None::<PyErr>);

    let counter_fn = |text: &str| -> isize {
        if let Some(ref cb) = token_counter {
            match cb.bind(py).call1((text,)) {
                Ok(res) => match res.extract::<isize>() {
                    Ok(n) => n,
                    Err(e) => {
                        *counter_error.borrow_mut() = Some(e);
                        0
                    }
                },
                Err(e) => {
                    *counter_error.borrow_mut() = Some(e);
                    0
                }
            }
        } else {
            core_estimate_tokens(text) as isize
        }
    };

    let chunks = core_chunk_document(
        &val,
        &ChunkOptions {
            document_id: document_id.to_string(),
            max_tokens,
            min_tokens,
            overlap_blocks,
            drawing_texts,
            token_counter: if token_counter.is_some() {
                Some(&counter_fn)
            } else {
                None
            },
        },
    );
    if let Some(err) = counter_error.into_inner() {
        return Err(err);
    }
    let out = serde_json::to_value(chunks).map_err(|e| PyValueError::new_err(e.to_string()))?;
    json_to_py(py, &out)
}

#[pyfunction]
fn estimate_tokens(text: &str) -> usize {
    core_estimate_tokens(text)
}

#[pymodule]
fn _kdoc(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(validate, m)?)?;
    m.add_function(wrap_pyfunction!(migrate, m)?)?;
    m.add_function(wrap_pyfunction!(apply_block_ops, m)?)?;
    m.add_function(wrap_pyfunction!(parse_markdown_doc, m)?)?;
    m.add_function(wrap_pyfunction!(render_markdown, m)?)?;
    m.add_function(wrap_pyfunction!(parse_docx, m)?)?;
    m.add_function(wrap_pyfunction!(parse_reqif, m)?)?;
    m.add_function(wrap_pyfunction!(inspect_dfpkg, m)?)?;
    m.add_function(wrap_pyfunction!(extract_index, m)?)?;
    m.add_function(wrap_pyfunction!(chunk_document, m)?)?;
    m.add_function(wrap_pyfunction!(estimate_tokens, m)?)?;
    Ok(())
}
