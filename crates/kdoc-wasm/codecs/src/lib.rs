//! Split WebAssembly bundle `kdoc-codecs-wasm` for offline `.dfpkg`, DOCX,
//! Word Round-Trip Diff (for `<kdoc-diff>`), EPUB, ReqIF, Confluence, Notion,
//! and OpenAPI workflows.
//!
//! Strictly excludes `resvg`, `usvg`, `image`, and `typst`: SVG rasterization
//! and image decoding delegate to the browser host via `CachedHostRasterizer`.

pub mod b64;
pub mod core_api;
pub mod rasterizer;

#[cfg(target_arch = "wasm32")]
mod wasm_exports {
    use wasm_bindgen::prelude::*;

    use crate::core_api;

    fn to_js_err(msg: String) -> JsValue {
        JsError::new(&msg).into()
    }

    #[wasm_bindgen(js_name = packDfpkg)]
    pub fn pack_dfpkg(input_json: &str) -> Result<Vec<u8>, JsValue> {
        core_api::pack_dfpkg_inner(input_json).map_err(to_js_err)
    }

    #[wasm_bindgen(js_name = inspectDfpkg)]
    pub fn inspect_dfpkg(dfpkg_bytes: &[u8]) -> Result<String, JsValue> {
        let res = core_api::inspect_dfpkg_inner(dfpkg_bytes).map_err(to_js_err)?;
        serde_json::to_string(&res).map_err(|e| to_js_err(e.to_string()))
    }

    #[wasm_bindgen(js_name = collectPayloadRasterTasks)]
    pub fn collect_payload_raster_tasks(payload_json: &str) -> Result<String, JsValue> {
        let tasks = core_api::collect_payload_raster_tasks_inner(payload_json).map_err(to_js_err)?;
        serde_json::to_string(&tasks).map_err(|e| to_js_err(e.to_string()))
    }

    #[wasm_bindgen(js_name = exportDocx)]
    pub fn export_docx(
        payload_json: &str,
        raster_entries_json: Option<String>,
    ) -> Result<Vec<u8>, JsValue> {
        core_api::export_docx_inner(payload_json, raster_entries_json.as_deref())
            .map_err(to_js_err)
    }

    #[wasm_bindgen(js_name = collectDocxMediaTasks)]
    pub fn collect_docx_media_tasks(docx_bytes: &[u8]) -> Result<String, JsValue> {
        let tasks = core_api::collect_docx_media_tasks_inner(docx_bytes).map_err(to_js_err)?;
        serde_json::to_string(&tasks).map_err(|e| to_js_err(e.to_string()))
    }

    #[wasm_bindgen(js_name = parseDocx)]
    pub fn parse_docx(docx_bytes: &[u8]) -> Result<String, JsValue> {
        let val = core_api::parse_docx_inner(docx_bytes).map_err(to_js_err)?;
        serde_json::to_string(&val).map_err(|e| to_js_err(e.to_string()))
    }

    #[wasm_bindgen(js_name = exportDocxRoundtrip)]
    pub fn export_docx_roundtrip(
        req_json: &str,
        raster_entries_json: Option<String>,
    ) -> Result<String, JsValue> {
        let (docx_bytes, snapshot, filename) =
            core_api::export_docx_roundtrip_inner(req_json, raster_entries_json.as_deref())
                .map_err(to_js_err)?;
        let out = serde_json::json!({
            "docxBase64": crate::b64::encode(&docx_bytes),
            "snapshot": snapshot,
            "filename": filename,
        });
        serde_json::to_string(&out).map_err(|e| to_js_err(e.to_string()))
    }

    #[wasm_bindgen(js_name = analyzeDocxRoundtrip)]
    pub fn analyze_docx_roundtrip(docx_bytes: &[u8], opts_json: &str) -> Result<String, JsValue> {
        let val = core_api::analyze_docx_roundtrip_inner(docx_bytes, opts_json).map_err(to_js_err)?;
        serde_json::to_string(&val).map_err(|e| to_js_err(e.to_string()))
    }

    #[wasm_bindgen(js_name = applyDocxRoundtripDecisions)]
    pub fn apply_docx_roundtrip_decisions(input_json: &str) -> Result<String, JsValue> {
        let val = core_api::apply_docx_roundtrip_decisions_inner(input_json).map_err(to_js_err)?;
        serde_json::to_string(&val).map_err(|e| to_js_err(e.to_string()))
    }

    #[wasm_bindgen(js_name = exportEpub)]
    pub fn export_epub(payload_json: &str) -> Result<Vec<u8>, JsValue> {
        core_api::export_epub_inner(payload_json).map_err(to_js_err)
    }

    #[wasm_bindgen(js_name = collectReqifMediaTasks)]
    pub fn collect_reqif_media_tasks(reqif_bytes: &[u8]) -> Result<String, JsValue> {
        let tasks = core_api::collect_reqif_media_tasks_inner(reqif_bytes).map_err(to_js_err)?;
        serde_json::to_string(&tasks).map_err(|e| to_js_err(e.to_string()))
    }

    #[wasm_bindgen(js_name = importReqif)]
    pub fn import_reqif(
        reqif_bytes: &[u8],
        raster_entries_json: Option<String>,
    ) -> Result<String, JsValue> {
        let val = core_api::import_reqif_inner(reqif_bytes, raster_entries_json.as_deref())
            .map_err(to_js_err)?;
        serde_json::to_string(&val).map_err(|e| to_js_err(e.to_string()))
    }

    #[wasm_bindgen(js_name = importConfluence)]
    pub fn import_confluence(xhtml_bytes: &[u8], file_name: &str) -> Result<String, JsValue> {
        let val = core_api::import_confluence_inner(xhtml_bytes, file_name).map_err(to_js_err)?;
        serde_json::to_string(&val).map_err(|e| to_js_err(e.to_string()))
    }

    #[wasm_bindgen(js_name = importNotionMarkdown)]
    pub fn import_notion_markdown(md_bytes: &[u8], file_name: &str) -> Result<String, JsValue> {
        let val =
            core_api::import_notion_markdown_inner(md_bytes, file_name).map_err(to_js_err)?;
        serde_json::to_string(&val).map_err(|e| to_js_err(e.to_string()))
    }

    #[wasm_bindgen(js_name = importNotionArchive)]
    pub fn import_notion_archive(zip_bytes: &[u8]) -> Result<String, JsValue> {
        let val = core_api::import_notion_archive_inner(zip_bytes).map_err(to_js_err)?;
        serde_json::to_string(&val).map_err(|e| to_js_err(e.to_string()))
    }

    #[wasm_bindgen(js_name = importOpenApi)]
    pub fn import_openapi(spec_bytes: &[u8], title: &str) -> Result<String, JsValue> {
        let val = core_api::import_openapi_inner(spec_bytes, title).map_err(to_js_err)?;
        serde_json::to_string(&val).map_err(|e| to_js_err(e.to_string()))
    }
}
