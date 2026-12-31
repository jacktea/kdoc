use std::collections::{HashMap, HashSet};

use regex::Regex;
use serde_json::Value;

use crate::error::{Issue, SchemaError};
use crate::json_util::{
    compile_json_schema_regex, escape_token, exceeds_max_length, exceeds_min_length, format_limit,
    json_canonical_key, json_equal, json_type_is, lookup_pointer,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NodeKind {
    Object,
    Ref,
    OneOf,
    True,
    False,
    Unsupported,
}

#[derive(Debug)]
struct CompiledRequired {
    name: String,
    msg: String,
}

#[derive(Debug)]
struct CompiledProp {
    name: String,
    escaped_token: String,
    node: NodeId,
}

#[derive(Debug)]
struct DiscConstEntry {
    value: Value,
    node: NodeId,
}

#[derive(Debug)]
struct CompiledNode {
    kind: NodeKind,

    unsupported_keyword: Option<String>,
    ref_target: Option<NodeId>,

    is_pure_one_of: bool,
    raw_branches: Vec<NodeId>,
    flat_branches: Vec<NodeId>,
    disc_key: Option<String>,
    disc_string_map: Option<HashMap<String, NodeId>>,
    disc_fallback: Vec<DiscConstEntry>,

    wanted_type: Option<String>,

    const_val: Option<Value>,

    enum_vals: Option<Vec<Value>>,
    enum_string_set: Option<HashSet<String>>,

    min_length: Option<(i64, String)>,
    max_length: Option<(i64, String)>,

    pattern: Option<CompiledPattern>,

    minimum: Option<(f64, String)>,
    maximum: Option<(f64, String)>,

    required: Vec<CompiledRequired>,
    props: Vec<CompiledProp>,
    prop_set: Option<HashSet<String>>,
    disallow_extra: bool,

    min_items: Option<(i64, String)>,
    max_items: Option<(i64, String)>,
    unique_items: bool,
    items: Option<NodeId>,
}

#[derive(Debug)]
enum CompiledPattern {
    Ok { regex: Regex, msg: String },
    Err(String),
}

impl CompiledNode {
    fn new(kind: NodeKind) -> Self {
        Self {
            kind,
            unsupported_keyword: None,
            ref_target: None,
            is_pure_one_of: false,
            raw_branches: Vec::new(),
            flat_branches: Vec::new(),
            disc_key: None,
            disc_string_map: None,
            disc_fallback: Vec::new(),
            wanted_type: None,
            const_val: None,
            enum_vals: None,
            enum_string_set: None,
            min_length: None,
            max_length: None,
            pattern: None,
            minimum: None,
            maximum: None,
            required: Vec::new(),
            props: Vec::new(),
            prop_set: None,
            disallow_extra: false,
            min_items: None,
            max_items: None,
            unique_items: false,
            items: None,
        }
    }
}

/// Arena-compiled representation of the closed JSON Schema keyword subset.
/// Matches `kdoc/kdoc.go` and `scripts/kdoc-validator.mjs` exactly.
#[derive(Debug)]
pub struct CompiledSchema {
    nodes: Vec<CompiledNode>,
    root: NodeId,
}

fn is_supported_keyword(keyword: &str) -> bool {
    matches!(
        keyword,
        "$schema"
            | "$id"
            | "$defs"
            | "$ref"
            | "title"
            | "description"
            | "oneOf"
            | "type"
            | "const"
            | "enum"
            | "pattern"
            | "minimum"
            | "maximum"
            | "minLength"
            | "maxLength"
            | "minItems"
            | "maxItems"
            | "uniqueItems"
            | "required"
            | "properties"
            | "items"
            | "additionalProperties"
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    root_idx: usize,
    pointer: String,
}

struct SchemaCompiler<'a> {
    roots: Vec<&'a Value>,
    ref_root_idx: HashMap<&'a str, usize>,
    nodes: Vec<CompiledNode>,
    cache: HashMap<CacheKey, NodeId>,
    node_locations: Vec<Option<(usize, String)>>,
    ref_keys: HashMap<NodeId, (usize, String)>,
    one_of_nodes: Vec<NodeId>,
    true_node: NodeId,
    false_node: NodeId,
    unsupported_node: NodeId,
}

impl<'a> SchemaCompiler<'a> {
    fn new(root: &'a Value, references: Option<&'a HashMap<String, Value>>) -> Self {
        let mut roots = vec![root];
        let mut ref_root_idx = HashMap::new();
        if let Some(refs) = references {
            let mut ids: Vec<&String> = refs.keys().collect();
            ids.sort();
            for id in ids {
                let idx = roots.len();
                roots.push(&refs[id]);
                ref_root_idx.insert(id.as_str(), idx);
            }
        }
        let mut nodes = Vec::new();
        let mut node_locations = Vec::new();
        let push_const = |nodes: &mut Vec<CompiledNode>,
                          locs: &mut Vec<Option<(usize, String)>>,
                          kind: NodeKind| {
            let id = NodeId(nodes.len());
            nodes.push(CompiledNode::new(kind));
            locs.push(None);
            id
        };
        let true_node = push_const(&mut nodes, &mut node_locations, NodeKind::True);
        let false_node = push_const(&mut nodes, &mut node_locations, NodeKind::False);
        let unsupported_node = push_const(&mut nodes, &mut node_locations, NodeKind::Unsupported);

        Self {
            roots,
            ref_root_idx,
            nodes,
            cache: HashMap::new(),
            node_locations,
            ref_keys: HashMap::new(),
            one_of_nodes: Vec::new(),
            true_node,
            false_node,
            unsupported_node,
        }
    }

    fn alloc_node(&mut self, location: (usize, String)) -> NodeId {
        let id = NodeId(self.nodes.len());
        self.nodes.push(CompiledNode::new(NodeKind::Object));
        self.node_locations.push(Some(location));
        id
    }

    fn resolve_ref(&self, owner_root: usize, reference: &str) -> Result<(usize, String), SchemaError> {
        let (resource, fragment) = match reference.split_once('#') {
            Some((r, f)) => (r, f),
            None => (reference, ""),
        };
        let target_root = if !resource.is_empty() {
            *self
                .ref_root_idx
                .get(resource)
                .ok_or_else(|| SchemaError::UnsupportedRef(reference.to_string()))?
        } else {
            owner_root
        };
        if !fragment.is_empty() && !fragment.starts_with('/') {
            return Err(SchemaError::UnsupportedRef(reference.to_string()));
        }
        if lookup_pointer(self.roots[target_root], fragment).is_none() {
            return Err(SchemaError::UnresolvableRef(reference.to_string()));
        }
        Ok((target_root, fragment.to_string()))
    }

    fn compile(&mut self, owner_root: usize, pointer: String) -> Result<NodeId, SchemaError> {
        let schema = lookup_pointer(self.roots[owner_root], &pointer)
            .ok_or_else(|| SchemaError::UnresolvableRef(pointer.clone()))?;
        match schema {
            Value::Bool(true) => Ok(self.true_node),
            Value::Bool(false) => Ok(self.false_node),
            Value::Object(map) => {
                let key = CacheKey {
                    root_idx: owner_root,
                    pointer: pointer.clone(),
                };
                if let Some(&cached) = self.cache.get(&key) {
                    return Ok(cached);
                }
                let node_id = self.alloc_node((owner_root, pointer.clone()));
                self.cache.insert(key, node_id);

                // serde_json::Map uses BTreeMap, so the first unsupported keyword is sorted min.
                if let Some(bad_kw) = map.keys().find(|k| !is_supported_keyword(k)) {
                    self.nodes[node_id.0].unsupported_keyword = Some(bad_kw.clone());
                    return Ok(node_id);
                }

                if let Some(reference) = map.get("$ref").and_then(Value::as_str) {
                    self.nodes[node_id.0].kind = NodeKind::Ref;
                    self.ref_keys
                        .insert(node_id, (owner_root, reference.to_string()));
                    let (target_root, target_ptr) = self.resolve_ref(owner_root, reference)?;
                    let target_id = self.compile(target_root, target_ptr)?;
                    self.nodes[node_id.0].ref_target = Some(target_id);
                    return Ok(node_id);
                }

                if let Some(branches) = map.get("oneOf").and_then(Value::as_array) {
                    let is_pure = map.len() == 1;
                    let mut raw_branches = Vec::with_capacity(branches.len());
                    for i in 0..branches.len() {
                        let branch_ptr = format!("{pointer}/oneOf/{i}");
                        raw_branches.push(self.compile(owner_root, branch_ptr)?);
                    }
                    let node = &mut self.nodes[node_id.0];
                    node.kind = NodeKind::OneOf;
                    node.is_pure_one_of = is_pure;
                    node.raw_branches = raw_branches;
                    self.one_of_nodes.push(node_id);
                    return Ok(node_id);
                }

                let mut props = Vec::new();
                if let Some(properties) = map.get("properties").and_then(Value::as_object) {
                    props.reserve(properties.len());
                    for name in properties.keys() {
                        let escaped = escape_token(name);
                        let prop_ptr = format!("{pointer}/properties/{escaped}");
                        let child_id = self.compile(owner_root, prop_ptr)?;
                        props.push(CompiledProp {
                            name: name.clone(),
                            escaped_token: escaped,
                            node: child_id,
                        });
                    }
                }

                let items_id = match map.get("items") {
                    Some(v) if !v.is_null() => {
                        let items_ptr = format!("{pointer}/items");
                        Some(self.compile(owner_root, items_ptr)?)
                    }
                    _ => None,
                };

                let node = &mut self.nodes[node_id.0];
                if let Some(wanted) = map.get("type").and_then(Value::as_str) {
                    node.wanted_type = Some(wanted.to_string());
                }
                if let Some(constant) = map.get("const") {
                    node.const_val = Some(constant.clone());
                }
                if let Some(allowed) = map.get("enum").and_then(Value::as_array) {
                    if !allowed.is_empty() && allowed.iter().all(Value::is_string) {
                        let mut set = HashSet::with_capacity(allowed.len());
                        for item in allowed {
                            if let Some(s) = item.as_str() {
                                set.insert(s.to_string());
                            }
                        }
                        node.enum_string_set = Some(set);
                    }
                    node.enum_vals = Some(allowed.clone());
                }
                if let Some(min_len) = map.get("minLength").and_then(Value::as_f64) {
                    node.min_length = Some((
                        min_len.trunc() as i64,
                        format!("must have at least {} characters", format_limit(min_len)),
                    ));
                }
                if let Some(max_len) = map.get("maxLength").and_then(Value::as_f64) {
                    node.max_length = Some((
                        max_len.trunc() as i64,
                        format!("must have at most {} characters", format_limit(max_len)),
                    ));
                }
                if let Some(pattern) = map.get("pattern").and_then(Value::as_str) {
                    node.pattern = Some(match compile_json_schema_regex(pattern) {
                        Ok(regex) => CompiledPattern::Ok {
                            regex,
                            msg: format!("must match pattern '{pattern}'"),
                        },
                        Err(err) => {
                            CompiledPattern::Err(format!("schema pattern failed to compile: {err}"))
                        }
                    });
                }
                if let Some(minimum) = map.get("minimum").and_then(Value::as_f64) {
                    node.minimum = Some((minimum, format!("must be >= {}", format_limit(minimum))));
                }
                if let Some(maximum) = map.get("maximum").and_then(Value::as_f64) {
                    node.maximum = Some((maximum, format!("must be <= {}", format_limit(maximum))));
                }
                if let Some(req) = map.get("required").and_then(Value::as_array) {
                    for item in req {
                        if let Some(name) = item.as_str() {
                            node.required.push(CompiledRequired {
                                name: name.to_string(),
                                msg: format!("must have required property '{name}'"),
                            });
                        }
                    }
                }
                if !props.is_empty() {
                    node.props = props;
                }
                if map.get("additionalProperties").and_then(Value::as_bool) == Some(false) {
                    node.disallow_extra = true;
                    if !node.props.is_empty() {
                        let mut set = HashSet::with_capacity(node.props.len());
                        for p in &node.props {
                            set.insert(p.name.clone());
                        }
                        node.prop_set = Some(set);
                    }
                }
                if let Some(min_items) = map.get("minItems").and_then(Value::as_f64) {
                    node.min_items = Some((
                        min_items.trunc() as i64,
                        format!("must have at least {} items", format_limit(min_items)),
                    ));
                }
                if let Some(max_items) = map.get("maxItems").and_then(Value::as_f64) {
                    node.max_items = Some((
                        max_items.trunc() as i64,
                        format!("must have at most {} items", format_limit(max_items)),
                    ));
                }
                if map.get("uniqueItems").and_then(Value::as_bool) == Some(true) {
                    node.unique_items = true;
                }
                node.items = items_id;
                Ok(node_id)
            }
            _ => Ok(self.unsupported_node),
        }
    }

    fn finalize_one_ofs(&mut self) {
        let one_of_ids = std::mem::take(&mut self.one_of_nodes);
        for &id in &one_of_ids {
            let raw = self.nodes[id.0].raw_branches.clone();
            let mut seen = HashSet::new();
            let flat = self.flatten_one_of(&raw, &mut seen);
            self.build_discriminator(id, &flat);
            self.nodes[id.0].flat_branches = flat;
        }
        for id in one_of_ids {
            self.nodes[id.0].raw_branches.clear();
        }
    }

    fn flatten_one_of(
        &self,
        branches: &[NodeId],
        seen: &mut HashSet<(usize, String)>,
    ) -> Vec<NodeId> {
        let mut flat = Vec::with_capacity(branches.len());
        for &branch in branches {
            let mut resolved = branch;
            let mut added_key = None;
            let bnode = &self.nodes[branch.0];
            if bnode.kind == NodeKind::Ref && bnode.unsupported_keyword.is_none() {
                if let Some(key) = self.ref_keys.get(&branch) {
                    if seen.contains(key) {
                        continue;
                    }
                    seen.insert(key.clone());
                    added_key = Some(key.clone());
                    if let Some(target) = bnode.ref_target {
                        resolved = target;
                    }
                }
            }
            let rnode = &self.nodes[resolved.0];
            if rnode.is_pure_one_of && rnode.kind == NodeKind::OneOf {
                let nested = self.flatten_one_of(&rnode.raw_branches, seen);
                flat.extend(nested);
            } else {
                flat.push(resolved);
            }
            if let Some(key) = added_key {
                seen.remove(&key);
            }
        }
        flat
    }

    fn build_discriminator(&mut self, node_id: NodeId, branches: &[NodeId]) {
        if branches.is_empty() {
            return;
        }
        let mut key: Option<&'static str> = None;
        let mut all_strings = true;
        let mut seen_consts: Vec<Value> = Vec::with_capacity(branches.len());
        let mut entries: Vec<DiscConstEntry> = Vec::with_capacity(branches.len());

        for &branch in branches {
            let Some((root_idx, ref ptr)) = self.node_locations[branch.0] else {
                return;
            };
            let Some(Value::Object(obj)) = lookup_pointer(self.roots[root_idx], ptr) else {
                return;
            };
            let Some(Value::Object(properties)) = obj.get("properties") else {
                return;
            };
            let branch_key = if properties
                .get("type")
                .and_then(Value::as_object)
                .is_some_and(|s| s.contains_key("const"))
            {
                "type"
            } else if properties
                .get("provider")
                .and_then(Value::as_object)
                .is_some_and(|s| s.contains_key("const"))
            {
                "provider"
            } else {
                return;
            };
            if key.is_some_and(|k| k != branch_key) {
                return;
            }
            let constant = properties[branch_key]["const"].clone();
            if seen_consts.iter().any(|prev| json_equal(prev, &constant)) {
                return;
            }
            if !constant.is_string() {
                all_strings = false;
            }
            seen_consts.push(constant.clone());
            entries.push(DiscConstEntry {
                value: constant,
                node: branch,
            });
            key = Some(branch_key);
        }

        let Some(disc_key) = key else {
            return;
        };
        let node = &mut self.nodes[node_id.0];
        node.disc_key = Some(disc_key.to_string());
        if all_strings {
            let mut map = HashMap::with_capacity(entries.len());
            for e in entries {
                if let Value::String(s) = e.value {
                    map.insert(s, e.node);
                }
            }
            node.disc_string_map = Some(map);
        } else {
            node.disc_fallback = entries;
        }
    }
}

impl CompiledSchema {
    pub fn compile(
        schema: &Value,
        references: Option<&HashMap<String, Value>>,
    ) -> Result<Self, SchemaError> {
        let mut compiler = SchemaCompiler::new(schema, references);
        let root = compiler.compile(0, String::new())?;
        compiler.finalize_one_ofs();
        Ok(Self {
            nodes: compiler.nodes,
            root,
        })
    }

    pub fn validate(&self, value: &Value) -> Vec<Issue> {
        let mut path = PathStack::new();
        let mut issues = Vec::new();
        self.validate_node(self.root, value, &mut path, Some(&mut issues), None);
        issues
    }

    fn validate_node(
        &self,
        node_id: NodeId,
        value: &Value,
        path: &mut PathStack,
        mut issues: Option<&mut Vec<Issue>>,
        mut stop_on_first: Option<&mut bool>,
    ) {
        let n = &self.nodes[node_id.0];
        if let Some(ref bad_kw) = n.unsupported_keyword {
            emit_issue(
                &mut issues,
                &mut stop_on_first,
                path,
                "schema",
                format!("unsupported schema keyword '{bad_kw}'"),
            );
            return;
        }
        match n.kind {
            NodeKind::True => return,
            NodeKind::False => {
                emit_issue(
                    &mut issues,
                    &mut stop_on_first,
                    path,
                    "schema",
                    "boolean schema is false",
                );
                return;
            }
            NodeKind::Unsupported => {
                emit_issue(
                    &mut issues,
                    &mut stop_on_first,
                    path,
                    "schema",
                    "unsupported schema kind",
                );
                return;
            }
            NodeKind::Ref => {
                if let Some(target) = n.ref_target {
                    self.validate_node(target, value, path, issues, stop_on_first);
                }
                return;
            }
            NodeKind::OneOf => {
                self.validate_one_of(n, value, path, issues, stop_on_first);
                return;
            }
            NodeKind::Object => {}
        }

        let start_len = issues.as_ref().map_or(0, |v| v.len());

        if let Some(ref wanted) = n.wanted_type {
            if !json_type_is(value, wanted)
                && emit_issue(
                    &mut issues,
                    &mut stop_on_first,
                    path,
                    "schema",
                    format!("must be {wanted}"),
                )
            {
                return;
            }
        }
        if let Some(ref expected) = n.const_val {
            if !json_equal(value, expected)
                && emit_issue(
                    &mut issues,
                    &mut stop_on_first,
                    path,
                    "schema",
                    "must be equal to constant",
                )
            {
                return;
            }
        }
        if let Some(ref allowed) = n.enum_vals {
            let matched = if let Some(ref set) = n.enum_string_set {
                value.as_str().is_some_and(|s| set.contains(s))
            } else {
                allowed.iter().any(|item| json_equal(item, value))
            };
            if !matched
                && emit_issue(
                    &mut issues,
                    &mut stop_on_first,
                    path,
                    "schema",
                    "must be one of the allowed values",
                )
            {
                return;
            }
        }
        if let Some(text) = value.as_str() {
            if let Some((min_len, ref msg)) = n.min_length {
                if exceeds_min_length(text, min_len)
                    && emit_issue(&mut issues, &mut stop_on_first, path, "schema", msg.clone())
                {
                    return;
                }
            }
            if let Some((max_len, ref msg)) = n.max_length {
                if exceeds_max_length(text, max_len)
                    && emit_issue(&mut issues, &mut stop_on_first, path, "schema", msg.clone())
                {
                    return;
                }
            }
            if let Some(ref pat) = n.pattern {
                match pat {
                    CompiledPattern::Err(err_msg) => {
                        if let Some(stop) = stop_on_first.as_deref_mut() {
                            *stop = true;
                            return;
                        }
                        if let Some(list) = issues.as_deref_mut() {
                            list.truncate(start_len);
                            list.push(Issue::new(path.render(), "schema", err_msg.clone()));
                        }
                        return;
                    }
                    CompiledPattern::Ok { regex, msg } => {
                        if !regex.is_match(text)
                            && emit_issue(
                                &mut issues,
                                &mut stop_on_first,
                                path,
                                "schema",
                                msg.clone(),
                            )
                        {
                            return;
                        }
                    }
                }
            }
        }
        if let Some(num) = value.as_f64() {
            if let Some((min_val, ref msg)) = n.minimum {
                if num < min_val
                    && emit_issue(&mut issues, &mut stop_on_first, path, "schema", msg.clone())
                {
                    return;
                }
            }
            if let Some((max_val, ref msg)) = n.maximum {
                if num > max_val
                    && emit_issue(&mut issues, &mut stop_on_first, path, "schema", msg.clone())
                {
                    return;
                }
            }
        }
        if let Some(obj) = value.as_object() {
            for req in &n.required {
                if !obj.contains_key(&req.name)
                    && emit_issue(
                        &mut issues,
                        &mut stop_on_first,
                        path,
                        "schema",
                        req.msg.clone(),
                    )
                {
                    return;
                }
            }
            let mut present_count = 0usize;
            for prop in &n.props {
                if let Some(child) = obj.get(&prop.name) {
                    present_count += 1;
                    path.push(&prop.escaped_token);
                    self.validate_node(
                        prop.node,
                        child,
                        path,
                        issues.as_deref_mut(),
                        stop_on_first.as_deref_mut(),
                    );
                    path.pop();
                    if stop_on_first.as_deref().copied().unwrap_or(false) {
                        return;
                    }
                }
            }
            if n.disallow_extra && present_count < obj.len() {
                if let Some(stop) = stop_on_first.as_deref_mut() {
                    *stop = true;
                    return;
                }
                if let Some(list) = issues.as_deref_mut() {
                    // serde_json::Map iterates keys in sorted BTreeMap order.
                    for name in obj.keys() {
                        let declared = n.prop_set.as_ref().is_some_and(|set| set.contains(name));
                        if !declared {
                            let escaped = escape_token(name);
                            path.push(&escaped);
                            list.push(Issue::new(path.render(), "schema", "unexpected property"));
                            path.pop();
                        }
                    }
                }
            }
        }
        if let Some(arr) = value.as_array() {
            if let Some((min_items, ref msg)) = n.min_items {
                if (arr.len() as i64) < min_items
                    && emit_issue(&mut issues, &mut stop_on_first, path, "schema", msg.clone())
                {
                    return;
                }
            }
            if let Some((max_items, ref msg)) = n.max_items {
                if (arr.len() as i64) > max_items
                    && emit_issue(&mut issues, &mut stop_on_first, path, "schema", msg.clone())
                {
                    return;
                }
            }
            if n.unique_items
                && has_duplicate_items(arr)
                && emit_issue(
                    &mut issues,
                    &mut stop_on_first,
                    path,
                    "schema",
                    "must have unique items",
                )
            {
                return;
            }
            if let Some(items_id) = n.items {
                let mut num_buf = [0u8; 20];
                for (index, element) in arr.iter().enumerate() {
                    let token = format_usize(index, &mut num_buf);
                    path.push(token);
                    self.validate_node(
                        items_id,
                        element,
                        path,
                        issues.as_deref_mut(),
                        stop_on_first.as_deref_mut(),
                    );
                    path.pop();
                    if stop_on_first.as_deref().copied().unwrap_or(false) {
                        return;
                    }
                }
            }
        }
    }

    fn validate_one_of(
        &self,
        n: &CompiledNode,
        value: &Value,
        path: &mut PathStack,
        mut issues: Option<&mut Vec<Issue>>,
        mut stop_on_first: Option<&mut bool>,
    ) {
        if let Some(ref disc_key) = n.disc_key {
            let discriminator = value.as_object().and_then(|obj| obj.get(disc_key));
            if let Some(ref map) = n.disc_string_map {
                if let Some(disc_str) = discriminator.and_then(Value::as_str) {
                    if let Some(&branch) = map.get(disc_str) {
                        self.validate_node(branch, value, path, issues, stop_on_first);
                        return;
                    }
                    emit_issue(
                        &mut issues,
                        &mut stop_on_first,
                        path,
                        "schema",
                        format!("no allowed node schema matches {disc_key} '{disc_str}'"),
                    );
                    return;
                }
                emit_issue(
                    &mut issues,
                    &mut stop_on_first,
                    path,
                    "schema",
                    "must match one allowed node schema",
                );
                return;
            }
            let disc_val = discriminator.unwrap_or(&Value::Null);
            let mut matched: Option<usize> = None;
            let mut ambiguous = false;
            for (i, entry) in n.disc_fallback.iter().enumerate() {
                if json_equal(&entry.value, disc_val) {
                    if matched.is_some() {
                        ambiguous = true;
                    }
                    matched = Some(i);
                }
            }
            let Some(idx) = matched else {
                if let Some(text) = discriminator.and_then(Value::as_str) {
                    emit_issue(
                        &mut issues,
                        &mut stop_on_first,
                        path,
                        "schema",
                        format!("no allowed node schema matches {disc_key} '{text}'"),
                    );
                    return;
                }
                emit_issue(
                    &mut issues,
                    &mut stop_on_first,
                    path,
                    "schema",
                    "must match one allowed node schema",
                );
                return;
            };
            if ambiguous {
                emit_issue(
                    &mut issues,
                    &mut stop_on_first,
                    path,
                    "schema",
                    "must match one allowed node schema",
                );
                return;
            }
            self.validate_node(
                n.disc_fallback[idx].node,
                value,
                path,
                issues,
                stop_on_first,
            );
            return;
        }

        let mut passed = 0usize;
        for &branch in &n.flat_branches {
            let mut failed = false;
            self.validate_node(branch, value, path, None, Some(&mut failed));
            if !failed {
                passed += 1;
                if passed > 1 {
                    break;
                }
            }
        }
        if passed == 1 {
            return;
        }
        if passed > 1 {
            emit_issue(
                &mut issues,
                &mut stop_on_first,
                path,
                "schema",
                "must match exactly one allowed schema",
            );
            return;
        }
        emit_issue(
            &mut issues,
            &mut stop_on_first,
            path,
            "schema",
            "must match one allowed node schema",
        );
    }
}

fn emit_issue(
    issues: &mut Option<&mut Vec<Issue>>,
    stop_on_first: &mut Option<&mut bool>,
    path: &PathStack,
    code: &str,
    message: impl Into<String>,
) -> bool {
    if let Some(stop) = stop_on_first.as_deref_mut() {
        *stop = true;
        return true;
    }
    if let Some(list) = issues.as_deref_mut() {
        list.push(Issue::new(path.render(), code, message));
    }
    false
}

fn has_duplicate_items(array: &[Value]) -> bool {
    if array.len() <= 1 {
        return false;
    }
    if array.iter().all(Value::is_string) {
        if array.len() <= 16 {
            for i in 0..array.len() {
                let si = array[i].as_str().unwrap_or_default();
                for item in &array[i + 1..] {
                    if si == item.as_str().unwrap_or_default() {
                        return true;
                    }
                }
            }
            return false;
        }
        let mut seen = HashSet::with_capacity(array.len());
        for item in array {
            if let Some(s) = item.as_str() {
                if !seen.insert(s) {
                    return true;
                }
            }
        }
        return false;
    }
    let mut seen = HashSet::with_capacity(array.len());
    for item in array {
        if !seen.insert(json_canonical_key(item)) {
            return true;
        }
    }
    false
}

/// Zero-allocation-per-push JSON Pointer buffer storing full `/seg1/seg2` string.
struct PathStack {
    buf: String,
    lens: Vec<usize>,
}

impl PathStack {
    fn new() -> Self {
        Self {
            buf: String::with_capacity(64),
            lens: Vec::with_capacity(16),
        }
    }

    fn push(&mut self, seg: &str) {
        self.lens.push(self.buf.len());
        self.buf.push('/');
        self.buf.push_str(seg);
    }

    fn pop(&mut self) {
        if let Some(prev) = self.lens.pop() {
            self.buf.truncate(prev);
        }
    }

    fn render(&self) -> String {
        self.buf.clone()
    }
}

fn format_usize(mut n: usize, buf: &mut [u8; 20]) -> &str {
    if n == 0 {
        return "0";
    }
    let mut pos = buf.len();
    while n > 0 {
        pos -= 1;
        buf[pos] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    // Safe because only ASCII digits were written.
    std::str::from_utf8(&buf[pos..]).unwrap_or("0")
}
