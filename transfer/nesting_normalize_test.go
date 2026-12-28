package transfer_test

import (
	"testing"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/nestedfixture"
)

func TestSharedNestedMatrixFixturesValidate(t *testing.T) {
	t.Parallel()

	for name, body := range map[string]map[string]any{
		"MatrixDocumentBody":      nestedfixture.MatrixDocumentBody(),
		"LongPaginatedNestedBody": nestedfixture.LongPaginatedNestedBody(25),
	} {
		verdict, issues := kdoc.NewFormal().Validate(body)
		if verdict != kdoc.VerdictValid {
			t.Fatalf("%s failed kdoc.Validate: %+v", name, issues)
		}
	}
}

func TestNormalizeKDocNestingFlattensIllegalStructuresPreservingContent(t *testing.T) {
	t.Parallel()

	illegal := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			// 1. table -> tableCell -> table (R1 nested_table)
			map[string]any{
				"type": "table",
				"id":   "outer-tbl",
				"content": []any{
					map[string]any{
						"type": "tableRow",
						"id":   "outer-r1",
						"content": []any{
							map[string]any{
								"type": "tableCell",
								"id":   "outer-c1",
								"content": []any{
									map[string]any{
										"type": "table",
										"id":   "inner-tbl",
										"content": []any{
											map[string]any{
												"type": "tableRow",
												"id":   "inner-r1",
												"content": []any{
													map[string]any{
														"type": "tableCell",
														"id":   "inner-c1",
														"content": []any{
															map[string]any{
																"type":    "paragraph",
																"id":      "inner-p1",
																"content": []any{map[string]any{"type": "text", "text": "Preserved nested cell text"}},
															},
														},
													},
													map[string]any{
														"type": "tableCell",
														"id":   "inner-c2",
														"content": []any{
															map[string]any{
																"type":  "image",
																"id":    "inner-img",
																"attrs": map[string]any{"assetId": "ast-preserved", "altText": "Inner Img"},
															},
														},
													},
												},
											},
										},
									},
								},
							},
						},
					},
				},
			},
			// 2. tabs -> tab -> tabs (R2 nested_tabs)
			map[string]any{
				"type": "tabs",
				"id":   "outer-tabs",
				"content": []any{
					map[string]any{
						"type":  "tab",
						"id":    "outer-tab1",
						"attrs": map[string]any{"label": "Outer Tab"},
						"content": []any{
							map[string]any{
								"type": "tabs",
								"id":   "inner-tabs",
								"content": []any{
									map[string]any{
										"type":  "tab",
										"id":    "inner-tab1",
										"attrs": map[string]any{"label": "Inner Tab"},
										"content": []any{
											map[string]any{
												"type":    "paragraph",
												"id":      "inner-tab-p",
												"content": []any{map[string]any{"type": "text", "text": "Inner tab body"}},
											},
										},
									},
								},
							},
						},
					},
				},
			},
			// 3. details(1) -> callout(2) -> blockquote(3) -> callout(4) (R3 depth > 3)
			map[string]any{
				"type":  "details",
				"id":    "d4-details",
				"attrs": map[string]any{"summary": "Outer"},
				"content": []any{
					map[string]any{
						"type":  "callout",
						"id":    "d4-co1",
						"attrs": map[string]any{"kind": "info"},
						"content": []any{
							map[string]any{
								"type": "blockquote",
								"id":   "d4-bq",
								"content": []any{
									map[string]any{
										"type":  "callout",
										"id":    "d4-co2",
										"attrs": map[string]any{"kind": "tip"},
										"content": []any{
											map[string]any{
												"type":    "paragraph",
												"id":      "d4-leaf-p",
												"content": []any{map[string]any{"type": "text", "text": "Depth 4 surviving text"}},
											},
										},
									},
								},
							},
						},
					},
				},
			},
		},
	}

	// Verify it fails validation before normalization.
	if verdict, _ := kdoc.NewFormal().Validate(illegal); verdict == kdoc.VerdictValid {
		t.Fatalf("expected illegal nested document to fail kdoc.Validate before normalization")
	}

	stats := transfer.NormalizeKDocNesting(illegal, transfer.NewBlockIDAllocator())
	if stats.FlattenedNestedTables != 1 || stats.FlattenedNestedTabs != 1 || stats.FlattenedOverDepth != 1 {
		t.Fatalf("unexpected normalize stats: %+v", stats)
	}
	if err := transfer.ValidateKDocBody(illegal); err != nil {
		t.Fatalf("expected normalized document to pass ValidateKDocBody, got %v", err)
	}
}

func TestNormalizeKDocNestingHandlesColumnsConstraintsAndNesting(t *testing.T) {
	col := func(id string, blocks ...any) map[string]any {
		return map[string]any{
			"type":    "column",
			"id":      id,
			"attrs":   map[string]any{"width": float64(50)},
			"content": blocks,
		}
	}
	para := func(id, text string) map[string]any {
		return map[string]any{
			"type": "paragraph",
			"id":   id,
			"content": []any{
				map[string]any{"type": "text", "text": text},
			},
		}
	}

	doc := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			// 1. Legal columns containing nested columns (must flatten inner columns) and a table (allowed).
			map[string]any{
				"type":  "columns",
				"id":    "cols-outer",
				"attrs": map[string]any{"gap": float64(16)},
				"content": []any{
					col("col-a", map[string]any{
						"type": "columns",
						"id":   "cols-inner",
						"content": []any{
							col("col-a1", para("p-a1", "Inner col 1")),
							col("col-a2", para("p-a2", "Inner col 2")),
						},
					}),
					col("col-b", para("p-b", "Outer col B")),
				},
			},
			// 2. Columns inside a table cell (must flatten).
			map[string]any{
				"type": "table",
				"id":   "tbl-with-cols",
				"content": []any{
					map[string]any{
						"type": "tableRow",
						"id":   "tbl-row",
						"content": []any{
							map[string]any{
								"type": "tableCell",
								"id":   "tbl-cell",
								"content": []any{
									map[string]any{
										"type": "columns",
										"id":   "cols-in-tbl",
										"content": []any{
											col("ct1", para("p-ct1", "In cell col 1")),
											col("ct2", para("p-ct2", "In cell col 2")),
										},
									},
								},
							},
						},
					},
				},
			},
			// 3. Single-column container unwraps; >6 columns folds into 6th.
			map[string]any{
				"type": "columns",
				"id":   "cols-single",
				"content": []any{
					col("cs1", para("p-cs1", "Single col paragraph")),
				},
			},
			map[string]any{
				"type": "columns",
				"id":   "cols-seven",
				"content": []any{
					col("c1", para("pc1", "C1")),
					col("c2", para("pc2", "C2")),
					col("c3", para("pc3", "C3")),
					col("c4", para("pc4", "C4")),
					col("c5", para("pc5", "C5")),
					col("c6", para("pc6", "C6")),
					col("c7", para("pc7", "C7")),
				},
			},
		},
	}

	stats := transfer.NormalizeKDocNesting(doc, transfer.NewBlockIDAllocator())
	if stats.FlattenedNestedColumns != 1 || stats.FlattenedColumnsInTable != 1 {
		t.Fatalf("expected 1 nested columns and 1 columns-in-table flattened, got %+v", stats)
	}
	if err := transfer.ValidateKDocBody(doc); err != nil {
		t.Fatalf("expected normalized columns document to pass ValidateKDocBody, got %v", err)
	}

	content := doc["content"].([]any)
	// Expected: cols-outer, tbl-with-cols, p-cs1 (unwrapped single col), cols-seven (clamped to 6)
	if len(content) != 4 {
		t.Fatalf("expected 4 top-level blocks after single-column unwrap, got %d", len(content))
	}
	seven := content[3].(map[string]any)
	sevenCols := seven["content"].([]any)
	if len(sevenCols) != 6 {
		t.Fatalf("expected >6 columns folded to 6, got %d", len(sevenCols))
	}
	sixthBlocks := sevenCols[5].(map[string]any)["content"].([]any)
	if len(sixthBlocks) != 2 {
		t.Fatalf("expected 6th column to hold folded 7th column block, got %d blocks", len(sixthBlocks))
	}
}

func TestNormalizeKDocNestingHandlesSectionsAndDepthExemption(t *testing.T) {
	t.Parallel()

	para := func(id, text string) map[string]any {
		return map[string]any{
			"type": "paragraph",
			"id":   id,
			"content": []any{
				map[string]any{"type": "text", "text": text},
			},
		}
	}

	doc := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			// 1. Top-level section containing a legal depth-3 chain (section must NOT count toward depth).
			map[string]any{
				"type": "section",
				"id":   "sec-legal-d3",
				"content": []any{
					map[string]any{
						"type":  "details",
						"id":    "sd1",
						"attrs": map[string]any{"summary": "S"},
						"content": []any{
							map[string]any{
								"type":  "callout",
								"id":    "sc2",
								"attrs": map[string]any{"kind": "info"},
								"content": []any{
									map[string]any{
										"type":    "blockquote",
										"id":      "sb3",
										"content": []any{para("sp-ok", "Depth 3 inside section stays valid")},
									},
								},
							},
						},
					},
				},
			},
			// 2. Top-level section containing nested section, nested table, and empty section cleanup.
			map[string]any{
				"type": "section",
				"id":   "sec-nested",
				"content": []any{
					map[string]any{
						"type":    "section",
						"id":      "sec-inner",
						"content": []any{para("sp-inner", "Unwrapped from nested section")},
					},
					map[string]any{
						"type": "table",
						"id":   "sec-outer-tbl",
						"content": []any{
							map[string]any{
								"type": "tableRow",
								"id":   "sec-outer-tr",
								"content": []any{
									map[string]any{
										"type": "tableCell",
										"id":   "sec-outer-tc",
										"content": []any{
											map[string]any{
												"type": "table",
												"id":   "sec-inner-tbl",
												"content": []any{
													map[string]any{
														"type": "tableRow",
														"id":   "sec-inner-tr",
														"content": []any{
															map[string]any{
																"type":    "tableCell",
																"id":      "sec-inner-tc",
																"content": []any{para("sp-tbl", "Flattened inside section")},
															},
														},
													},
												},
											},
										},
									},
								},
							},
						},
					},
				},
			},
			// 3. Callout containing an illegal nested section.
			map[string]any{
				"type":  "callout",
				"id":    "co-with-sec",
				"attrs": map[string]any{"kind": "tip"},
				"content": []any{
					map[string]any{
						"type":    "section",
						"id":      "sec-in-co",
						"content": []any{para("sp-co", "Unwrapped from callout")},
					},
				},
			},
			// 4. Empty top-level section receives a fallback empty paragraph.
			map[string]any{
				"type":    "section",
				"id":      "sec-empty",
				"content": []any{},
			},
		},
	}

	stats := transfer.NormalizeKDocNesting(doc, transfer.NewBlockIDAllocator())
	if stats.FlattenedOverDepth != 0 {
		t.Fatalf("section must not increment structural depth, got FlattenedOverDepth=%d", stats.FlattenedOverDepth)
	}
	if stats.FlattenedNestedTables != 1 {
		t.Fatalf("expected nested table inside section flattened, got %+v", stats)
	}
	if err := transfer.ValidateKDocBody(doc); err != nil {
		t.Fatalf("expected normalized section document to pass ValidateKDocBody, got %v", err)
	}
	emptySec := doc["content"].([]any)[3].(map[string]any)
	if len(emptySec["content"].([]any)) != 1 {
		t.Fatalf("expected empty section to receive 1 fallback paragraph, got %+v", emptySec["content"])
	}
}
