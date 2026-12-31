//! Bounded in-memory container normalization mirroring `transfer/typst/generator.go`.
//! Preserves 1-column `columns` containers without unwrapping.

use kdoc_core::{MAX_STRUCTURAL_NESTING_DEPTH, is_structural_container};
use kdoc_transfer::{ResolvedBlock, ResolvedInline, ResolvedMark};

const MAX_EXPORT_LIST_DEPTH: usize = 8;

/// Performs bounded in-memory container flattening on over-deep or illegally
/// nested containers (including expanded `snippetRef` / `documentRef` subtrees).
pub fn normalize_resolved_blocks_for_export(blocks: &[ResolvedBlock]) -> Vec<ResolvedBlock> {
    normalize_list(blocks, false, false, false, 0, 0)
}

fn normalize_list(
    blocks: &[ResolvedBlock],
    in_table: bool,
    in_tabs: bool,
    in_columns: bool,
    struct_depth: usize,
    list_depth: usize,
) -> Vec<ResolvedBlock> {
    if blocks.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(blocks.len());
    for blk in blocks {
        if blk.block_type == "column" {
            out.extend(normalize_list(
                &blk.content,
                in_table,
                in_tabs,
                in_columns,
                struct_depth,
                list_depth,
            ));
            continue;
        }
        let is_structural = is_structural_container(&blk.block_type);
        let is_nested_table = blk.block_type == "table" && in_table;
        let is_nested_tabs = blk.block_type == "tabs" && in_tabs;
        let is_nested_columns = blk.block_type == "columns" && in_columns;
        let is_columns_in_table = blk.block_type == "columns" && in_table;
        let is_over_depth = is_structural && struct_depth + 1 > MAX_STRUCTURAL_NESTING_DEPTH;

        if is_nested_table || is_nested_tabs || is_nested_columns || is_columns_in_table || is_over_depth {
            let flattened = flatten_structural_block(blk);
            out.extend(normalize_list(
                &flattened,
                in_table,
                in_tabs,
                in_columns,
                struct_depth,
                list_depth,
            ));
            continue;
        }

        let next_in_table = in_table || blk.block_type == "table";
        let next_in_tabs = in_tabs || blk.block_type == "tabs";
        let next_in_columns = in_columns || blk.block_type == "columns";
        let next_struct_depth = if is_structural {
            struct_depth + 1
        } else {
            struct_depth
        };

        let mut copied = blk.clone();
        match blk.block_type.as_str() {
            "table" => {
                copied.content = blk
                    .content
                    .iter()
                    .map(|row| {
                        let mut rc = row.clone();
                        rc.content = row
                            .content
                            .iter()
                            .map(|cell| {
                                let mut cc = cell.clone();
                                cc.content = normalize_list(
                                    &cell.content,
                                    true,
                                    next_in_tabs,
                                    next_in_columns,
                                    next_struct_depth,
                                    list_depth,
                                );
                                cc
                            })
                            .collect();
                        rc
                    })
                    .collect();
            }
            "tabs" => {
                copied.content = blk
                    .content
                    .iter()
                    .map(|tab| {
                        let mut tc = tab.clone();
                        tc.content = normalize_list(
                            &tab.content,
                            next_in_table,
                            true,
                            next_in_columns,
                            next_struct_depth,
                            list_depth,
                        );
                        tc
                    })
                    .collect();
            }
            "columns" => {
                let mut valid_cols: Vec<ResolvedBlock> = blk
                    .content
                    .iter()
                    .filter(|c| c.block_type == "column")
                    .map(|col| {
                        let mut cc = col.clone();
                        cc.content = normalize_list(
                            &col.content,
                            next_in_table,
                            next_in_tabs,
                            true,
                            next_struct_depth,
                            list_depth,
                        );
                        cc
                    })
                    .collect();
                if valid_cols.is_empty() {
                    continue;
                }
                if valid_cols.len() > 6 {
                    let extras: Vec<ResolvedBlock> = valid_cols
                        .drain(6..)
                        .flat_map(|c| c.content)
                        .collect();
                    valid_cols[5].content.extend(extras);
                }
                copied.content = valid_cols;
            }
            "steps" => {
                copied.content = blk
                    .content
                    .iter()
                    .map(|step| {
                        let mut sc = step.clone();
                        sc.content = normalize_list(
                            &step.content,
                            next_in_table,
                            next_in_tabs,
                            next_in_columns,
                            next_struct_depth,
                            list_depth,
                        );
                        sc
                    })
                    .collect();
            }
            "bulletList" | "orderedList" | "taskList" => {
                if list_depth >= MAX_EXPORT_LIST_DEPTH {
                    let flattened: Vec<ResolvedBlock> = blk
                        .content
                        .iter()
                        .flat_map(|item| item.content.iter().cloned())
                        .collect();
                    out.extend(normalize_list(
                        &flattened,
                        in_table,
                        in_tabs,
                        in_columns,
                        struct_depth,
                        list_depth,
                    ));
                    continue;
                }
                copied.content = blk
                    .content
                    .iter()
                    .map(|item| {
                        let mut ic = item.clone();
                        ic.content = normalize_list(
                            &item.content,
                            next_in_table,
                            next_in_tabs,
                            next_in_columns,
                            next_struct_depth,
                            list_depth + 1,
                        );
                        ic
                    })
                    .collect();
            }
            "details" | "callout" | "blockquote" => {
                copied.content = normalize_list(
                    &blk.content,
                    next_in_table,
                    next_in_tabs,
                    next_in_columns,
                    next_struct_depth,
                    list_depth,
                );
            }
            "snippetRef" => {
                if !blk.unavailable && !blk.snippet_blocks.is_empty() {
                    copied.snippet_blocks = normalize_list(
                        &blk.snippet_blocks,
                        in_table,
                        in_tabs,
                        in_columns,
                        struct_depth,
                        list_depth,
                    );
                }
            }
            "documentRef" => {
                if !blk.unavailable && !blk.document_ref_blocks.is_empty() {
                    let ref_depth = if struct_depth >= MAX_STRUCTURAL_NESTING_DEPTH {
                        struct_depth
                    } else {
                        struct_depth + 1
                    };
                    copied.document_ref_blocks = normalize_list(
                        &blk.document_ref_blocks,
                        in_table,
                        in_tabs,
                        in_columns,
                        ref_depth,
                        list_depth,
                    );
                }
            }
            _ => {
                if !blk.content.is_empty() {
                    copied.content = normalize_list(
                        &blk.content,
                        next_in_table,
                        next_in_tabs,
                        next_in_columns,
                        next_struct_depth,
                        list_depth,
                    );
                }
            }
        }
        out.push(copied);
    }
    out
}

fn flatten_structural_block(blk: &ResolvedBlock) -> Vec<ResolvedBlock> {
    let mut collected = Vec::new();
    let append_non_empty = |blocks: &[ResolvedBlock], out: &mut Vec<ResolvedBlock>| {
        for b in blocks {
            if b.block_type == "paragraph" && b.inlines.is_empty() {
                continue;
            }
            out.push(b.clone());
        }
    };

    match blk.block_type.as_str() {
        "table" => {
            for row in &blk.content {
                for cell in &row.content {
                    append_non_empty(&cell.content, &mut collected);
                }
            }
        }
        "tabs" => {
            for tab in &blk.content {
                if let Some(label) = tab
                    .attrs
                    .get("label")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != "Tab")
                {
                    collected.push(resolved_bold_paragraph(label));
                }
                collected.extend(tab.content.iter().cloned());
            }
        }
        "steps" => {
            for step in &blk.content {
                collected.extend(step.content.iter().cloned());
            }
        }
        "details" => {
            if let Some(summary) = blk
                .attrs
                .get("summary")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                collected.push(resolved_bold_paragraph(summary));
            }
            collected.extend(blk.content.iter().cloned());
        }
        "columns" => {
            for col in &blk.content {
                if col.block_type == "column" {
                    append_non_empty(&col.content, &mut collected);
                }
            }
        }
        _ => {
            collected.extend(blk.content.iter().cloned());
        }
    }
    collected
}

fn resolved_bold_paragraph(text: &str) -> ResolvedBlock {
    ResolvedBlock {
        block_type: "paragraph".to_string(),
        inlines: vec![ResolvedInline {
            inline_type: "text".to_string(),
            text: text.to_string(),
            marks: vec![ResolvedMark {
                mark_type: "bold".to_string(),
                attrs: serde_json::Map::new(),
            }],
            ..ResolvedInline::default()
        }],
        ..ResolvedBlock::default()
    }
}
