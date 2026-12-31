//! Deterministic container-flattening normalization mirroring
//! `transfer/nesting_normalize.go` (no table-in-table, tabs-in-tabs,
//! columns-in-columns, columns-in-table, structural depth <= 3, and 2..=6 columns).

use serde_json::{Map, Value};

use kdoc_core::MAX_STRUCTURAL_NESTING_DEPTH;

use crate::types::BlockIdAllocator;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Section,
    Column,
    Table,
    Tabs,
    Columns,
    Steps,
    List,
    Container,
    Other,
}

impl BlockKind {
    fn from_type(node_type: &str) -> Self {
        match node_type {
            "section" => Self::Section,
            "column" => Self::Column,
            "table" => Self::Table,
            "tabs" => Self::Tabs,
            "columns" => Self::Columns,
            "steps" => Self::Steps,
            "bulletList" | "orderedList" | "taskList" => Self::List,
            "details" | "callout" | "blockquote" => Self::Container,
            _ => Self::Other,
        }
    }

    fn is_structural(self) -> bool {
        matches!(
            self,
            Self::Table | Self::Tabs | Self::Columns | Self::Steps | Self::Container
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NestingNormalizeStats {
    pub flattened_nested_tables: usize,
    pub flattened_nested_tabs: usize,
    pub flattened_nested_columns: usize,
    pub flattened_columns_in_table: usize,
    pub flattened_over_depth: usize,
}

/// Enforces KDoc nesting rules in-place on an imported document body.
pub fn normalize_kdoc_nesting(
    body: &mut Value,
    ids: &mut BlockIdAllocator,
) -> NestingNormalizeStats {
    let mut stats = NestingNormalizeStats::default();
    let Some(map) = body.as_object_mut() else {
        return stats;
    };
    let Some(raw_content) = map.get_mut("content").and_then(Value::as_array_mut) else {
        return stats;
    };
    let taken = std::mem::take(raw_content);
    *raw_content = normalize_block_list(taken, true, false, false, false, 0, ids, &mut stats);
    stats
}

#[allow(clippy::too_many_arguments)]
fn normalize_block_list(
    blocks: Vec<Value>,
    top_level: bool,
    in_table: bool,
    in_tabs: bool,
    in_columns: bool,
    depth: usize,
    ids: &mut BlockIdAllocator,
    stats: &mut NestingNormalizeStats,
) -> Vec<Value> {
    let mut out = Vec::with_capacity(blocks.len());
    for mut blk in blocks {
        let Some(blk_map) = blk.as_object_mut() else {
            continue;
        };
        let kind = blk_map
            .get("type")
            .and_then(Value::as_str)
            .map_or(BlockKind::Other, BlockKind::from_type);

        if kind == BlockKind::Column {
            let inner = take_content_array(blk_map);
            out.extend(normalize_block_list(
                inner, false, in_table, in_tabs, in_columns, depth, ids, stats,
            ));
            continue;
        }
        if kind == BlockKind::Section && !top_level {
            let inner = take_content_array(blk_map);
            out.extend(normalize_block_list(
                inner, false, in_table, in_tabs, in_columns, depth, ids, stats,
            ));
            continue;
        }

        let is_structural = kind.is_structural();
        let is_nested_table = kind == BlockKind::Table && in_table;
        let is_nested_tabs = kind == BlockKind::Tabs && in_tabs;
        let is_nested_columns = kind == BlockKind::Columns && in_columns;
        let is_columns_in_table = kind == BlockKind::Columns && in_table;
        let is_over_depth = is_structural && (depth + 1 > MAX_STRUCTURAL_NESTING_DEPTH);

        if is_nested_table
            || is_nested_tabs
            || is_nested_columns
            || is_columns_in_table
            || is_over_depth
        {
            if is_nested_table {
                stats.flattened_nested_tables += 1;
            } else if is_nested_tabs {
                stats.flattened_nested_tabs += 1;
            } else if is_nested_columns {
                stats.flattened_nested_columns += 1;
            } else if is_columns_in_table {
                stats.flattened_columns_in_table += 1;
            } else {
                stats.flattened_over_depth += 1;
            }
            let flattened = flatten_structural_block(blk, ids);
            out.extend(normalize_block_list(
                flattened, false, in_table, in_tabs, in_columns, depth, ids, stats,
            ));
            continue;
        }

        let next_in_table = in_table || kind == BlockKind::Table;
        let next_in_tabs = in_tabs || kind == BlockKind::Tabs;
        let next_in_columns = in_columns || kind == BlockKind::Columns;
        let next_depth = if is_structural { depth + 1 } else { depth };

        match kind {
            BlockKind::Section => {
                let inner = take_content_array(blk_map);
                let normalized = normalize_block_list(
                    inner, false, in_table, in_tabs, in_columns, depth, ids, stats,
                );
                blk_map.insert(
                    "content".to_string(),
                    Value::Array(ensure_min_one_block(normalized, ids)),
                );
            }
            BlockKind::Table => {
                if let Some(rows) = blk_map.get_mut("content").and_then(Value::as_array_mut) {
                    for row in rows {
                        let Some(row_map) = row.as_object_mut() else {
                            continue;
                        };
                        if let Some(cells) =
                            row_map.get_mut("content").and_then(Value::as_array_mut)
                        {
                            for cell in cells {
                                let Some(cell_map) = cell.as_object_mut() else {
                                    continue;
                                };
                                let cell_blocks = take_content_array(cell_map);
                                let normalized = normalize_block_list(
                                    cell_blocks,
                                    false,
                                    true,
                                    next_in_tabs,
                                    next_in_columns,
                                    next_depth,
                                    ids,
                                    stats,
                                );
                                cell_map.insert(
                                    "content".to_string(),
                                    Value::Array(ensure_min_one_block(normalized, ids)),
                                );
                            }
                        }
                    }
                }
            }
            BlockKind::Tabs => {
                if let Some(tabs) = blk_map.get_mut("content").and_then(Value::as_array_mut) {
                    for tab in tabs {
                        let Some(tab_map) = tab.as_object_mut() else {
                            continue;
                        };
                        let tab_blocks = take_content_array(tab_map);
                        let normalized = normalize_block_list(
                            tab_blocks,
                            false,
                            next_in_table,
                            true,
                            next_in_columns,
                            next_depth,
                            ids,
                            stats,
                        );
                        tab_map.insert(
                            "content".to_string(),
                            Value::Array(ensure_min_one_block(normalized, ids)),
                        );
                    }
                }
            }
            BlockKind::Columns => {
                let raw_cols = take_content_array(blk_map);
                let mut valid_cols = Vec::with_capacity(raw_cols.len());
                for mut col in raw_cols {
                    let Some(col_map) = col.as_object_mut() else {
                        continue;
                    };
                    if col_map.get("type").and_then(Value::as_str) != Some("column") {
                        continue;
                    }
                    let col_blocks = take_content_array(col_map);
                    let normalized = normalize_block_list(
                        col_blocks,
                        false,
                        next_in_table,
                        next_in_tabs,
                        true,
                        next_depth,
                        ids,
                        stats,
                    );
                    col_map.insert(
                        "content".to_string(),
                        Value::Array(ensure_min_one_block(normalized, ids)),
                    );
                    valid_cols.push(col);
                }
                if valid_cols.is_empty() {
                    continue;
                }
                if valid_cols.len() < 2 {
                    if let Some(col_map) = valid_cols[0].as_object_mut() {
                        out.extend(take_content_array(col_map));
                    }
                    continue;
                }
                if valid_cols.len() > 6 {
                    let extras = valid_cols.split_off(6);
                    if let Some(sixth_map) = valid_cols[5].as_object_mut() {
                        let mut sixth_content = take_content_array(sixth_map);
                        for mut extra in extras {
                            if let Some(extra_map) = extra.as_object_mut() {
                                sixth_content.extend(take_content_array(extra_map));
                            }
                        }
                        sixth_map.insert(
                            "content".to_string(),
                            Value::Array(ensure_min_one_block(sixth_content, ids)),
                        );
                    }
                }
                blk_map.insert("content".to_string(), Value::Array(valid_cols));
            }
            BlockKind::Steps => {
                if let Some(steps) = blk_map.get_mut("content").and_then(Value::as_array_mut) {
                    for step in steps {
                        let Some(step_map) = step.as_object_mut() else {
                            continue;
                        };
                        let step_blocks = take_content_array(step_map);
                        let normalized = normalize_block_list(
                            step_blocks,
                            false,
                            next_in_table,
                            next_in_tabs,
                            next_in_columns,
                            next_depth,
                            ids,
                            stats,
                        );
                        step_map.insert(
                            "content".to_string(),
                            Value::Array(ensure_min_one_block(normalized, ids)),
                        );
                    }
                }
            }
            BlockKind::List => {
                if let Some(items) = blk_map.get_mut("content").and_then(Value::as_array_mut) {
                    for item in items {
                        let Some(item_map) = item.as_object_mut() else {
                            continue;
                        };
                        let item_blocks = take_content_array(item_map);
                        // Lists do not increment structural container depth.
                        let normalized = normalize_block_list(
                            item_blocks,
                            false,
                            next_in_table,
                            next_in_tabs,
                            next_in_columns,
                            depth,
                            ids,
                            stats,
                        );
                        item_map.insert(
                            "content".to_string(),
                            Value::Array(ensure_min_one_block(normalized, ids)),
                        );
                    }
                }
            }
            BlockKind::Container => {
                let inner = take_content_array(blk_map);
                let normalized = normalize_block_list(
                    inner,
                    false,
                    next_in_table,
                    next_in_tabs,
                    next_in_columns,
                    next_depth,
                    ids,
                    stats,
                );
                blk_map.insert(
                    "content".to_string(),
                    Value::Array(ensure_min_one_block(normalized, ids)),
                );
            }
            BlockKind::Other | BlockKind::Column => {}
        }

        out.push(blk);
    }
    out
}

fn flatten_structural_block(mut blk: Value, ids: &mut BlockIdAllocator) -> Vec<Value> {
    let Some(blk_map) = blk.as_object_mut() else {
        return Vec::new();
    };
    let blk_type = blk_map
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut collected = Vec::new();

    match blk_type.as_str() {
        "table" => {
            for mut row in take_content_array(blk_map) {
                let Some(row_map) = row.as_object_mut() else {
                    continue;
                };
                for mut cell in take_content_array(row_map) {
                    let Some(cell_map) = cell.as_object_mut() else {
                        continue;
                    };
                    for cb in take_content_array(cell_map) {
                        if is_empty_paragraph_block(&cb) {
                            continue;
                        }
                        collected.push(cb);
                    }
                }
            }
        }
        "tabs" => {
            for mut tab in take_content_array(blk_map) {
                let Some(tab_map) = tab.as_object_mut() else {
                    continue;
                };
                if let Some(label) = tab_map
                    .get("attrs")
                    .and_then(Value::as_object)
                    .and_then(|a| a.get("label"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|l| !l.is_empty() && *l != "Tab")
                {
                    collected.push(bold_text_paragraph(label, ids));
                }
                collected.extend(take_content_array(tab_map));
            }
        }
        "steps" => {
            for mut step in take_content_array(blk_map) {
                let Some(step_map) = step.as_object_mut() else {
                    continue;
                };
                collected.extend(take_content_array(step_map));
            }
        }
        "details" => {
            if let Some(summary) = blk_map
                .get("attrs")
                .and_then(Value::as_object)
                .and_then(|a| a.get("summary"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                collected.push(bold_text_paragraph(summary, ids));
            }
            collected.extend(take_content_array(blk_map));
        }
        "columns" => {
            for mut col in take_content_array(blk_map) {
                let Some(col_map) = col.as_object_mut() else {
                    continue;
                };
                for cb in take_content_array(col_map) {
                    if is_empty_paragraph_block(&cb) {
                        continue;
                    }
                    collected.push(cb);
                }
            }
        }
        "column" => {
            collected.extend(take_content_array(blk_map));
        }
        _ => {
            collected.extend(take_content_array(blk_map));
        }
    }

    collected
}

fn take_content_array(map: &mut Map<String, Value>) -> Vec<Value> {
    match map.get_mut("content").and_then(Value::as_array_mut) {
        Some(arr) => std::mem::take(arr),
        None => Vec::new(),
    }
}

fn bold_text_paragraph(text: &str, ids: &mut BlockIdAllocator) -> Value {
    let mut bold = Map::new();
    bold.insert("type".to_string(), Value::String("bold".to_string()));
    let mut text_node = Map::new();
    text_node.insert("type".to_string(), Value::String("text".to_string()));
    text_node.insert("text".to_string(), Value::String(text.to_string()));
    text_node.insert("marks".to_string(), Value::Array(vec![Value::Object(bold)]));
    let mut para = Map::new();
    para.insert("type".to_string(), Value::String("paragraph".to_string()));
    para.insert("id".to_string(), Value::String(ids.next_block_id()));
    para.insert(
        "content".to_string(),
        Value::Array(vec![Value::Object(text_node)]),
    );
    Value::Object(para)
}

fn is_empty_paragraph_block(blk: &Value) -> bool {
    let Some(map) = blk.as_object() else {
        return false;
    };
    if map.get("type").and_then(Value::as_str) != Some("paragraph") {
        return false;
    }
    map.get("content")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty)
}

fn ensure_min_one_block(blocks: Vec<Value>, ids: &mut BlockIdAllocator) -> Vec<Value> {
    if !blocks.is_empty() {
        return blocks;
    }
    let mut para = Map::new();
    para.insert("type".to_string(), Value::String("paragraph".to_string()));
    para.insert("id".to_string(), Value::String(ids.next_block_id()));
    para.insert("content".to_string(), Value::Array(Vec::new()));
    vec![Value::Object(para)]
}

/// Ensures any explicit `null` content/marks arrays are normalized to `[]`.
pub fn normalize_kdoc_arrays(body: &mut Value) {
    match body {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                if matches!(key.as_str(), "content" | "marks") && child.is_null() {
                    *child = Value::Array(Vec::new());
                } else {
                    normalize_kdoc_arrays(child);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                normalize_kdoc_arrays(item);
            }
        }
        _ => {}
    }
}
