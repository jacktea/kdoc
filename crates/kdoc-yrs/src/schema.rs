//! Closed KDoc V1 <-> Y.XmlFragment node, mark, and container invariants.
//! Mirrors `packages/kdoc-tiptap/src/generated/nodes.ts` and
//! `packages/kdoc-collab/src/invariantGuard.ts`.

/// Default Yjs root `XmlFragment` name used by `@jacktea/kdoc-collab`.
pub const DEFAULT_FRAGMENT_NAME: &str = "kdoc";

/// Structural metadata for one KDoc node type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeSpec {
    pub block: bool,
    pub content: bool,
    pub empty_content: bool,
    pub attrs: bool,
    pub attrs_required: bool,
    pub is_textblock: bool,
}

/// Looks up the closed KDoc V1 schema specification for a KDoc node type name.
pub fn node_spec(kdoc_type: &str) -> Option<NodeSpec> {
    let spec = match kdoc_type {
        "section" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: false,
            attrs_required: false,
            is_textblock: false,
        },
        "heading" => NodeSpec {
            block: true,
            content: true,
            empty_content: true,
            attrs: true,
            attrs_required: true,
            is_textblock: true,
        },
        "paragraph" => NodeSpec {
            block: true,
            content: true,
            empty_content: true,
            attrs: true,
            attrs_required: false,
            is_textblock: true,
        },
        "blockquote" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: false,
            attrs_required: false,
            is_textblock: false,
        },
        "codeBlock" => NodeSpec {
            block: true,
            content: true,
            empty_content: true,
            attrs: true,
            attrs_required: true,
            is_textblock: true,
        },
        "divider" => NodeSpec {
            block: true,
            content: false,
            empty_content: false,
            attrs: false,
            attrs_required: false,
            is_textblock: false,
        },
        "bulletList" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: false,
            attrs_required: false,
            is_textblock: false,
        },
        "orderedList" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        "listItem" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: false,
            attrs_required: false,
            is_textblock: false,
        },
        "taskList" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: false,
            attrs_required: false,
            is_textblock: false,
        },
        "taskItem" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        "image" => NodeSpec {
            block: true,
            content: false,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        "attachment" => NodeSpec {
            block: true,
            content: false,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        "table" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: true,
            attrs_required: false,
            is_textblock: false,
        },
        "tableRow" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: false,
            attrs_required: false,
            is_textblock: false,
        },
        "tableCell" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: true,
            attrs_required: false,
            is_textblock: false,
        },
        "tableHeader" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: true,
            attrs_required: false,
            is_textblock: false,
        },
        "callout" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        "steps" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: false,
            attrs_required: false,
            is_textblock: false,
        },
        "step" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: false,
            attrs_required: false,
            is_textblock: false,
        },
        "tabs" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: false,
            attrs_required: false,
            is_textblock: false,
        },
        "tab" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        "details" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        "columns" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: true,
            attrs_required: false,
            is_textblock: false,
        },
        "column" => NodeSpec {
            block: true,
            content: true,
            empty_content: false,
            attrs: true,
            attrs_required: false,
            is_textblock: false,
        },
        "snippetRef" => NodeSpec {
            block: true,
            content: false,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        "documentRef" => NodeSpec {
            block: true,
            content: false,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        "documentInclude" => NodeSpec {
            block: true,
            content: false,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        "apiRef" => NodeSpec {
            block: true,
            content: false,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        "embed" => NodeSpec {
            block: true,
            content: false,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        "mathBlock" => NodeSpec {
            block: true,
            content: false,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        "mermaidBlock" => NodeSpec {
            block: true,
            content: false,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        "drawingBlock" => NodeSpec {
            block: true,
            content: false,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        "text" => NodeSpec {
            block: false,
            content: false,
            empty_content: false,
            attrs: false,
            attrs_required: false,
            is_textblock: false,
        },
        "hardBreak" => NodeSpec {
            block: false,
            content: false,
            empty_content: false,
            attrs: false,
            attrs_required: false,
            is_textblock: false,
        },
        "mention" => NodeSpec {
            block: false,
            content: false,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        "inlineMath" => NodeSpec {
            block: false,
            content: false,
            empty_content: false,
            attrs: true,
            attrs_required: true,
            is_textblock: false,
        },
        _ => return None,
    };
    Some(spec)
}

/// Converts a KDoc V1 node type to its Y.XmlElement tag name (`divider` -> `horizontalRule`).
pub fn kdoc_type_to_yxml_tag(kdoc_type: &str) -> &str {
    if kdoc_type == "divider" {
        "horizontalRule"
    } else {
        kdoc_type
    }
}

/// Converts a Y.XmlElement tag name to its KDoc V1 node type (`horizontalRule` -> `divider`).
/// Rejects raw `"divider"` to match `tiptapToKdoc`.
pub fn yxml_tag_to_kdoc_type(tag: &str) -> Option<&str> {
    if tag == "divider" {
        return None;
    }
    let kdoc_type = if tag == "horizontalRule" {
        "divider"
    } else {
        tag
    };
    node_spec(kdoc_type).map(|_| kdoc_type)
}

/// Reports whether `mark_type` is one of the 7 attr-less closed KDoc marks.
pub fn is_attrless_mark(mark_type: &str) -> bool {
    matches!(
        mark_type,
        "bold" | "italic" | "underline" | "strike" | "code" | "sub" | "sup"
    )
}

/// Reports whether `mark_type` belongs to the closed 11-mark KDoc V1 set.
pub fn is_known_mark(mark_type: &str) -> bool {
    is_attrless_mark(mark_type)
        || matches!(mark_type, "highlight" | "link" | "documentLink" | "textStyle")
}

/// Reports whether `node_type` is an inline atom stored as a sibling `Y.XmlElement`
/// directly inside a textblock (`hardBreak`, `mention`, `inlineMath`).
pub fn is_inline_atom(node_type: &str) -> bool {
    matches!(node_type, "hardBreak" | "mention" | "inlineMath")
}

/// Containers that MUST always contain at least one child block (`NON_EMPTY_CONTAINER_PARENTS`).
pub fn is_non_empty_container(node_type: &str) -> bool {
    matches!(
        node_type,
        "doc"
            | "section"
            | "details"
            | "tab"
            | "column"
            | "callout"
            | "step"
            | "tableCell"
            | "tableHeader"
            | "blockquote"
            | "listItem"
            | "taskItem"
    )
}

/// Structural containers counted toward `MAX_STRUCTURAL_NESTING_DEPTH` (lists excluded).
pub fn is_structural_container(node_type: &str) -> bool {
    kdoc_core::is_structural_container(node_type)
}

/// Wrapper container types recognized during invariant self-healing (`WRAPPER_CONTAINER_TYPES`).
pub fn is_wrapper_container(node_type: &str) -> bool {
    matches!(
        node_type,
        "table"
            | "tableRow"
            | "tableCell"
            | "tableHeader"
            | "tabs"
            | "tab"
            | "columns"
            | "column"
            | "steps"
            | "step"
            | "details"
            | "callout"
            | "blockquote"
            | "section"
            | "bulletList"
            | "orderedList"
            | "taskList"
            | "listItem"
            | "taskItem"
    )
}

/// Intermediate container item types unwrapped when flattening an illegal container.
pub fn is_container_item(node_type: &str) -> bool {
    matches!(
        node_type,
        "tableRow"
            | "tableCell"
            | "tableHeader"
            | "tab"
            | "step"
            | "column"
            | "listItem"
            | "taskItem"
    )
}

/// Validates KDoc Block ID syntax `^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$`.
pub fn is_valid_block_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 {
        return false;
    }
    if !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
}

/// Strips `y-prosemirror`'s overlapping-mark hash suffix (`--[A-Za-z0-9+/=]{8}$`).
pub fn strip_mark_hash_suffix(raw_key: &str) -> &str {
    if raw_key.len() > 10 {
        let suffix_start = raw_key.len() - 10;
        let bytes = raw_key.as_bytes();
        if bytes[suffix_start] == b'-'
            && bytes[suffix_start + 1] == b'-'
            && bytes[suffix_start + 2..]
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(*b, b'+' | b'/' | b'='))
        {
            return &raw_key[..suffix_start];
        }
    }
    raw_key
}
