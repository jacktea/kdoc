use std::collections::{HashMap, HashSet};

use kdoc_core::{Validator, Verdict, inspect_document_links};
use kdoc_pkg::{
    DrawingRef, ErrorCode, RemapOptions, SlugRegistry, SnippetRef, SpaceMetadata,
    disambiguate_slug, inspect_references, remap_kdoc_body, remap_space_cover_asset,
};
use kdoc_transfer::ImportWarningCode;
use serde_json::json;

#[test]
fn inspect_references_and_in_package_remap() {
    let body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "paragraph",
                "id": "p_1",
                "content": [
                    {
                        "type": "text",
                        "text": "See ",
                        "marks": [
                            { "type": "bold" },
                            {
                                "type": "documentLink",
                                "attrs": { "occurrenceId": "occ_1", "documentId": "old_doc", "blockId": "blk_9" }
                            }
                        ]
                    },
                    {
                        "type": "text",
                        "text": "spec",
                        "marks": [
                            {
                                "type": "documentLink",
                                "attrs": { "occurrenceId": "occ_1", "documentId": "old_doc", "blockId": "blk_9" }
                            }
                        ]
                    },
                    { "type": "mention", "attrs": { "userId": "u_old" } }
                ]
            },
            { "type": "image", "id": "img_1", "attrs": { "assetId": "ast_old" } },
            { "type": "drawingBlock", "id": "drw_b", "attrs": { "drawingId": "drw_old", "version": 2 } },
            { "type": "snippetRef", "id": "sn_b", "attrs": { "snippetId": "sn_old", "revision": 3 } },
            { "type": "documentRef", "id": "dr_b", "attrs": { "documentId": "old_doc", "blockId": "blk_9" } },
            { "type": "apiRef", "id": "api_b", "attrs": { "apiDefinitionId": "api_1", "operationId": "getItems" } }
        ]
    });
    let orig = body.clone();
    let refs = inspect_references(&body);
    assert_eq!(refs.asset_ids, vec!["ast_old"]);
    assert_eq!(
        refs.drawings,
        vec![DrawingRef {
            drawing_id: "drw_old".to_string(),
            version: 2
        }]
    );
    assert_eq!(
        refs.snippets,
        vec![SnippetRef {
            snippet_id: "sn_old".to_string(),
            revision: 3
        }]
    );
    assert_eq!(refs.document_link_doc_ids, vec!["old_doc"]);
    assert_eq!(refs.document_ref_doc_ids, vec!["old_doc"]);
    assert_eq!(refs.api_definition_ids, vec!["api_1"]);
    assert_eq!(refs.mention_user_ids, vec!["u_old"]);

    let opts = RemapOptions {
        document_id_map: HashMap::from([("old_doc".to_string(), "new_doc".to_string())]),
        asset_id_map: HashMap::from([("ast_old".to_string(), "ast_new".to_string())]),
        drawing_map: HashMap::from([(
            DrawingRef {
                drawing_id: "drw_old".to_string(),
                version: 2,
            },
            DrawingRef {
                drawing_id: "drw_new".to_string(),
                version: 5,
            },
        )]),
        snippet_map: HashMap::from([(
            SnippetRef {
                snippet_id: "sn_old".to_string(),
                revision: 3,
            },
            SnippetRef {
                snippet_id: "sn_new".to_string(),
                revision: 7,
            },
        )]),
        ..Default::default()
    };

    let (remapped, res) = remap_kdoc_body(&body, &opts).expect("remap ok");
    assert_eq!(body, orig, "input body must never be mutated");
    assert!(res.warnings.is_empty());
    let (links, link_issues) = inspect_document_links(&remapped);
    assert!(link_issues.is_empty(), "{link_issues:?}");
    assert_eq!(links["occ_1"].document_id, "new_doc");
    assert_eq!(links["occ_1"].block_id, "blk_9");
    assert_eq!(remapped["content"][1]["attrs"]["assetId"], "ast_new");
    assert_eq!(remapped["content"][2]["attrs"]["drawingId"], "drw_new");
    assert_eq!(remapped["content"][2]["attrs"]["version"], 5);
    assert_eq!(remapped["content"][3]["attrs"]["snippetId"], "sn_new");
    assert_eq!(remapped["content"][3]["attrs"]["revision"], 7);
    assert_eq!(remapped["content"][2]["attrs"]["version"].to_string(), "5");
    assert_eq!(remapped["content"][3]["attrs"]["revision"].to_string(), "7");
    assert_eq!(remapped["content"][4]["attrs"]["documentId"], "new_doc");

    let mut sp = SpaceMetadata {
        original_id: "spc".to_string(),
        name: "S".to_string(),
        slug: "s".to_string(),
        description: String::new(),
        default_audience: "Internal".to_string(),
        default_locale: None,
        cover_image_asset_id: Some("ast_old".to_string()),
        owner_user_id: None,
        owner_team_id: None,
    };
    remap_space_cover_asset(&mut sp, &opts.asset_id_map);
    assert_eq!(sp.cover_image_asset_id.as_deref(), Some("ast_new"));
}

#[test]
fn dangling_links_flattened_and_unresolved_refs_warned() {
    let body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "paragraph",
                "id": "p_1",
                "content": [
                    {
                        "type": "text",
                        "text": "Dead1",
                        "marks": [
                            { "type": "bold" },
                            { "type": "documentLink", "attrs": { "occurrenceId": "occ_dead", "documentId": "doc_dead" } }
                        ]
                    },
                    {
                        "type": "text",
                        "text": "Dead2",
                        "marks": [
                            { "type": "documentLink", "attrs": { "occurrenceId": "occ_dead", "documentId": "doc_dead" } }
                        ]
                    },
                    {
                        "type": "text",
                        "text": "Keep",
                        "marks": [
                            { "type": "documentLink", "attrs": { "occurrenceId": "occ_ok", "documentId": "doc_ext_ok" } }
                        ]
                    },
                    { "type": "mention", "attrs": { "userId": "u_missing" } }
                ]
            },
            { "type": "documentRef", "id": "dr_x", "attrs": { "documentId": "doc_missing", "blockId": "b_1" } },
            { "type": "apiRef", "id": "api_x", "attrs": { "apiDefinitionId": "api_missing", "operationId": "createA" } }
        ]
    });
    let opts = RemapOptions {
        readable_external_doc_ids: HashSet::from(["doc_ext_ok".to_string()]),
        known_api_definition_ids: Some(HashSet::new()),
        known_user_ids: Some(HashSet::new()),
        ..Default::default()
    };
    let (out, res) = remap_kdoc_body(&body, &opts).unwrap();
    assert_eq!(res.flattened_links, 1, "deduped by occurrenceId");
    assert_eq!(out["content"][0]["content"][0]["marks"].as_array().unwrap().len(), 1);
    assert_eq!(out["content"][0]["content"][0]["marks"][0]["type"], "bold");
    assert!(out["content"][0]["content"][1].get("marks").is_none(), "empty marks key deleted");
    assert_eq!(
        out["content"][0]["content"][2]["marks"][0]["attrs"]["documentId"],
        "doc_ext_ok"
    );
    let codes: Vec<_> = res.warnings.iter().map(|w| w.code).collect();
    assert!(codes.contains(&ImportWarningCode::DanglingDocumentLinkFlattened));
    assert!(codes.contains(&ImportWarningCode::UnresolvedMention));
    assert!(codes.contains(&ImportWarningCode::UnresolvedDocumentRef));
    assert!(codes.contains(&ImportWarningCode::UnresolvedApiRef));
    assert_eq!(Validator::formal().validate(&out).verdict, Verdict::Valid);
}

#[test]
fn snippet_expansion_uniqueness_nesting_heal_empty_container_and_cycles() {
    let sn_ref = SnippetRef {
        snippet_id: "sn_tbl".to_string(),
        revision: 1,
    };
    let sn_empty = SnippetRef {
        snippet_id: "sn_empty".to_string(),
        revision: 1,
    };
    let sn_body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "table",
                "id": "sn_t",
                "content": [{
                    "type": "tableRow",
                    "id": "sn_tr",
                    "content": [{
                        "type": "tableCell",
                        "id": "sn_tc",
                        "content": [{
                            "type": "paragraph",
                            "id": "sn_p",
                            "content": [{
                                "type": "text",
                                "text": "Link",
                                "marks": [{
                                    "type": "documentLink",
                                    "attrs": { "occurrenceId": "occ_sn", "documentId": "doc_old", "blockId": "b_x" }
                                }]
                            }]
                        }]
                    }]
                }]
            }
        ]
    });
    let body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "snippetRef", "id": "r1", "attrs": { "snippetId": "sn_tbl", "revision": 1 } },
            { "type": "snippetRef", "id": "r2", "attrs": { "snippetId": "sn_tbl", "revision": 1 } },
            {
                "type": "table",
                "id": "host_t",
                "content": [{
                    "type": "tableRow",
                    "id": "host_tr",
                    "content": [{
                        "type": "tableCell",
                        "id": "host_tc",
                        "content": [
                            { "type": "snippetRef", "id": "r3", "attrs": { "snippetId": "sn_tbl", "revision": 1 } }
                        ]
                    }]
                }]
            },
            {
                "type": "callout",
                "id": "co_1",
                "attrs": { "kind": "info" },
                "content": [
                    { "type": "snippetRef", "id": "r4", "attrs": { "snippetId": "sn_empty", "revision": 1 } }
                ]
            }
        ]
    });

    // expand_snippets = false -> deduplicated unresolved_snippets.
    let (_, unres) = remap_kdoc_body(&body, &RemapOptions::default()).unwrap();
    assert_eq!(unres.unresolved_snippets.len(), 2);
    assert!(unres.expanded_snippets.is_empty());

    // expand_snippets = true -> 4 expansions, unique IDs, flattened table-in-table, synthesized empty paragraph.
    let opts = RemapOptions {
        document_id_map: HashMap::from([("doc_old".to_string(), "doc_new".to_string())]),
        expand_snippets: true,
        snippet_bodies: HashMap::from([
            (sn_ref.clone(), sn_body),
            (
                sn_empty,
                json!({ "schema": "kdoc", "version": 1, "type": "document", "content": [] }),
            ),
        ]),
        ..Default::default()
    };
    let (expanded, res) = remap_kdoc_body(&body, &opts).unwrap();
    assert_eq!(res.expanded_snippets.len(), 4);
    let val = Validator::formal().validate(&expanded);
    assert_eq!(val.verdict, Verdict::Valid, "{:?}", val.issues);
    assert!(!expanded["content"][3]["content"].as_array().unwrap().is_empty());

    // Cyclic snippetRef rejected.
    let cyc_ref = SnippetRef {
        snippet_id: "sn_cyc".to_string(),
        revision: 1,
    };
    let cyc_body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [{ "type": "snippetRef", "id": "c1", "attrs": { "snippetId": "sn_cyc", "revision": 1 } }]
    });
    let cyc_opts = RemapOptions {
        expand_snippets: true,
        snippet_bodies: HashMap::from([(cyc_ref, cyc_body.clone())]),
        ..Default::default()
    };
    let cyc_err = remap_kdoc_body(&cyc_body, &cyc_opts).unwrap_err();
    assert_eq!(cyc_err.code, ErrorCode::ValidationFailed);
    assert!(cyc_err.message.contains("cyclic"));

    // Depth > 5 rejected.
    let mut depth_bodies = HashMap::new();
    for i in 1..=6 {
        let content = if i == 6 {
            vec![json!({ "type": "paragraph", "id": "leaf", "content": [] })]
        } else {
            vec![json!({
                "type": "snippetRef",
                "id": format!("sr_{i}"),
                "attrs": { "snippetId": format!("sn_{}", i + 1), "revision": 1 }
            })]
        };
        depth_bodies.insert(
            SnippetRef {
                snippet_id: format!("sn_{i}"),
                revision: 1,
            },
            json!({ "schema": "kdoc", "version": 1, "type": "document", "content": content }),
        );
    }
    let root_deep = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [{ "type": "snippetRef", "id": "root", "attrs": { "snippetId": "sn_1", "revision": 1 } }]
    });
    let depth_err = remap_kdoc_body(
        &root_deep,
        &RemapOptions {
            expand_snippets: true,
            snippet_bodies: depth_bodies,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert_eq!(depth_err.code, ErrorCode::ValidationFailed);
    assert!(depth_err.message.contains("depth exceeds 5"));
}

#[test]
fn slug_disambiguation_and_registry() {
    let mut reg = SlugRegistry::new();
    reg.seed("parent_1", "guide-2");
    assert_eq!(reg.reserve("parent_1", "guide"), ("guide".to_string(), false));
    assert_eq!(reg.reserve("parent_1", "guide"), ("guide-3".to_string(), true));
    assert_eq!(reg.reserve("parent_2", "guide"), ("guide".to_string(), false));

    let long_base = "a".repeat(64);
    let mut taken = HashSet::new();
    taken.insert(long_base.clone());
    let (res, dis) = disambiguate_slug(&long_base, Some(&taken));
    assert!(dis);
    assert!(res.len() <= 64);
    assert!(res.ends_with("-2"));
    assert_eq!(disambiguate_slug("---", None), ("item".to_string(), false));
}
