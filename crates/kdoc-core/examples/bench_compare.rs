use std::fs;
use std::hint::black_box;
use std::path::Path;
use std::time::Instant;

use serde_json::{Value, json};

use kdoc_core::{
    BlockPatchOp, BlockPatchOpType, ChunkOptions, MigrationStatus, Migrator, Validator, Verdict,
    apply_block_ops_without_markdown, chunk_document, extract_index,
};

fn rewrite_block_ids(v: &mut Value, prefix: &str, seq: &mut usize) {
    match v {
        Value::Object(map) => {
            if let Some(id) = map.get("id").and_then(Value::as_str) {
                if !id.is_empty() {
                    *seq += 1;
                    map.insert("id".to_string(), Value::String(format!("{prefix}_{seq}")));
                }
            }
            if let Some(content) = map.get_mut("content").and_then(Value::as_array_mut) {
                for child in content {
                    rewrite_block_ids(child, prefix, seq);
                }
            }
        }
        Value::Array(arr) => {
            for child in arr {
                rewrite_block_ids(child, prefix, seq);
            }
        }
        _ => {}
    }
}

fn build_scaled_rich_doc(repeats: usize) -> (Value, Vec<String>) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../schema/kdoc/fixtures/rich-document.json");
    let base: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let base_content = base["content"].as_array().unwrap();
    let mut content = Vec::with_capacity(base_content.len() * repeats);
    let mut top_ids = Vec::with_capacity(base_content.len() * repeats);
    let mut seq = 0usize;
    for r in 0..repeats {
        let prefix = format!("r{r}");
        for blk in base_content {
            let mut cloned = blk.clone();
            rewrite_block_ids(&mut cloned, &prefix, &mut seq);
            if let Some(id) = cloned.get("id").and_then(Value::as_str) {
                if !id.is_empty() {
                    top_ids.push(id.to_string());
                }
            }
            content.push(cloned);
        }
    }
    (
        json!({
            "schema": "kdoc",
            "version": 1,
            "type": "document",
            "content": content
        }),
        top_ids,
    )
}

fn bench<F: FnMut()>(name: &str, warmup: usize, iters: usize, mut f: F) {
    for _ in 0..warmup {
        f();
    }
    let start = Instant::now();
    for _ in 0..iters {
        f();
    }
    let elapsed = start.elapsed();
    let ns_per_op = elapsed.as_nanos() as f64 / iters as f64;
    let us_per_op = ns_per_op / 1000.0;
    println!("{name:<30} {iters:>6} iters   {us_per_op:>9.2} us/op   ({ns_per_op:>10.0} ns/op)");
}

fn main() {
    let validator = Validator::formal();
    let migrator = Migrator::formal();
    let (valid_large, _) = build_scaled_rich_doc(16);
    let (valid_medium, top_ids) = build_scaled_rich_doc(4);

    assert_eq!(validator.validate(&valid_large).verdict, Verdict::Valid);
    assert_eq!(migrator.migrate(&valid_medium).status, MigrationStatus::Current);

    let ops = vec![
        BlockPatchOp {
            op: BlockPatchOpType::InsertAfter,
            target_block_id: top_ids[1].clone(),
            after_block_id: String::new(),
            markdown: String::new(),
            blocks: vec![json!({
                "type": "paragraph",
                "content": [{ "type": "text", "text": "Inserted benchmark paragraph." }]
            })],
        },
        BlockPatchOp {
            op: BlockPatchOpType::Replace,
            target_block_id: top_ids[2].clone(),
            after_block_id: String::new(),
            markdown: String::new(),
            blocks: vec![json!({
                "type": "paragraph",
                "content": [{ "type": "text", "text": "Replaced benchmark paragraph." }]
            })],
        },
        BlockPatchOp {
            op: BlockPatchOpType::Move,
            target_block_id: top_ids[4].clone(),
            after_block_id: top_ids[0].clone(),
            markdown: String::new(),
            blocks: Vec::new(),
        },
        BlockPatchOp {
            op: BlockPatchOpType::Delete,
            target_block_id: top_ids[top_ids.len() - 1].clone(),
            after_block_id: String::new(),
            markdown: String::new(),
            blocks: Vec::new(),
        },
    ];
    assert!(apply_block_ops_without_markdown(&valid_medium, &ops).is_ok());

    let chunk_opts = ChunkOptions {
        max_tokens: 512,
        ..ChunkOptions::default()
    };

    bench("Validate/ValidLarge (16x)", 50, 1000, || {
        let res = validator.validate(black_box(&valid_large));
        black_box(res.verdict);
    });
    bench("ValidateIntegrity/Large (16x)", 50, 1000, || {
        let res = validator.validate_integrity(black_box(&valid_large));
        black_box(res.verdict);
    });
    bench("Migrate/Medium (4x)", 50, 1000, || {
        let res = migrator.migrate(black_box(&valid_medium));
        black_box(res.status);
    });
    bench("ApplyBlockOps/Medium (4x)", 50, 1000, || {
        let res = apply_block_ops_without_markdown(black_box(&valid_medium), black_box(&ops));
        black_box(res.is_ok());
    });
    bench("ExtractIndex/Large (16x)", 50, 1000, || {
        let idx = extract_index(black_box(&valid_large));
        black_box(idx.blocks.len());
    });
    bench("ChunkDocument/Large (16x)", 20, 500, || {
        let chunks = chunk_document(black_box(&valid_large), black_box(&chunk_opts));
        black_box(chunks.len());
    });
}
