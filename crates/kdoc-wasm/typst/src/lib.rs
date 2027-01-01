//! Split WebAssembly bundle `kdoc-typst-wasm` embedding Typst 0.15.1 + native
//! Rust MiTeX with zero bundled CJK fonts (fonts are fetched on demand by the
//! host and cached in `CacheStorage` / `OPFS`).

pub mod core_api;

#[cfg(target_arch = "wasm32")]
mod wasm_exports {
    use js_sys::{Object, Reflect, Uint8Array};
    use wasm_bindgen::prelude::*;

    use crate::core_api::TypstEngineCore;

    fn to_js_err(msg: String) -> JsValue {
        JsError::new(&msg).into()
    }

    fn build_result_object(pdf: &[u8], meta_json: &str) -> Result<JsValue, JsValue> {
        let obj = Object::new();
        let pdf_arr = Uint8Array::from(pdf);
        Reflect::set(&obj, &JsValue::from_str("pdf"), &pdf_arr)?;
        Reflect::set(&obj, &JsValue::from_str("metaJson"), &JsValue::from_str(meta_json))?;
        Ok(obj.into())
    }

    #[wasm_bindgen]
    pub struct TypstPdfEngine {
        inner: TypstEngineCore,
    }

    impl Default for TypstPdfEngine {
        fn default() -> Self {
            Self::new()
        }
    }

    #[wasm_bindgen]
    impl TypstPdfEngine {
        #[wasm_bindgen(constructor)]
        pub fn new() -> Self {
            Self {
                inner: TypstEngineCore::new(),
            }
        }

        #[wasm_bindgen(js_name = registerFont)]
        pub fn register_font(&mut self, font_bytes: &[u8]) -> usize {
            self.inner.register_font(font_bytes.to_vec())
        }

        #[wasm_bindgen(js_name = clearFonts)]
        pub fn clear_fonts(&mut self) {
            self.inner.clear_fonts();
        }

        #[wasm_bindgen(js_name = fontCount)]
        pub fn font_count(&self) -> usize {
            self.inner.font_count()
        }

        #[wasm_bindgen(js_name = loadedFontFamilies)]
        pub fn loaded_font_families(&self) -> Result<String, JsValue> {
            serde_json::to_string(&self.inner.loaded_font_families())
                .map_err(|e| to_js_err(e.to_string()))
        }

        #[wasm_bindgen(js_name = compileKdocToPdf)]
        pub fn compile_kdoc_to_pdf(
            &self,
            input_json: &str,
            options_json: Option<String>,
        ) -> Result<JsValue, JsValue> {
            let (pdf, meta) = self
                .inner
                .compile_kdoc_to_pdf(input_json, options_json.as_deref())
                .map_err(to_js_err)?;
            let meta_json =
                serde_json::to_string(&meta).map_err(|e| to_js_err(e.to_string()))?;
            build_result_object(&pdf, &meta_json)
        }

        #[wasm_bindgen(js_name = compileTypstSourceToPdf)]
        pub fn compile_typst_source_to_pdf(
            &self,
            main_typst: &str,
            extra_files_json: Option<String>,
            options_json: Option<String>,
        ) -> Result<JsValue, JsValue> {
            let (pdf, meta) = self
                .inner
                .compile_typst_source_to_pdf(
                    main_typst,
                    extra_files_json.as_deref(),
                    options_json.as_deref(),
                )
                .map_err(to_js_err)?;
            let meta_json =
                serde_json::to_string(&meta).map_err(|e| to_js_err(e.to_string()))?;
            build_result_object(&pdf, &meta_json)
        }
    }
}
