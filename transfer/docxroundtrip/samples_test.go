package docxroundtrip_test

import (
	"bytes"
	"context"
	_ "embed"
	"image"
	"image/color"
	"image/png"

	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/docxroundtrip"
)

//go:embed testdata/sample-asset.png
var sampleAssetPNG []byte

func boolPtr(v bool) *bool { return &v }

// buildStandardSampleRequest constructs a deterministic specification export request
// covering Heading (numbered + restarted), Information, Requirement (rich text, table,
// list, Chinese codeBlock, PNG+caption, SVG rasterization, degraded callout), nested
// child requirement, read-only requirement, TestCase, and Risk for multi-client testing.
// Kept strictly in _test.go so domain-specific keys never pollute the public pkg API.
func buildStandardSampleRequest(mode docxroundtrip.ExportMode) docxroundtrip.ExportRequest {
	if mode == "" {
		mode = docxroundtrip.ExportModeCollaboration
	}
	pngBytes := append([]byte(nil), sampleAssetPNG...)
	svgBytes := []byte(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 60"><rect width="120" height="60" rx="8" fill="#1D4ED8"/><circle cx="30" cy="30" r="14" fill="#F8FAFC"/><rect x="56" y="20" width="48" height="20" rx="4" fill="#93C5FD"/></svg>`)

	exportID := "sample-collab-001"
	if mode == docxroundtrip.ExportModeReview {
		exportID = "sample-review-001"
	}

	doc := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type": "section", "id": "sec-h1",
				"content": []any{
					map[string]any{
						"type": "heading", "id": "blk-h1",
						"attrs":   map[string]any{"level": float64(1), "numbering": true},
						"content": []any{map[string]any{"type": "text", "text": "系统总体要求"}},
					},
				},
			},
			map[string]any{
				"type": "section", "id": "sec-info-1",
				"content": []any{
					map[string]any{
						"type": "paragraph", "id": "blk-info-p1",
						"content": []any{map[string]any{"type": "text", "text": "本说明段用于介绍供电与散热指标的适用范围，无需求编号且不计入覆盖率。"}},
					},
				},
			},
			map[string]any{
				"type": "section", "id": "sec-req-1",
				"content": []any{
					map[string]any{
						"type": "paragraph", "id": "blk-req1-p1",
						"content": []any{
							map[string]any{"type": "text", "text": "系统应在全工况下提供稳定的 "},
							map[string]any{"type": "text", "text": "12V DC", "marks": []any{map[string]any{"type": "bold"}}},
							map[string]any{"type": "text", "text": " 供电输出。"},
						},
					},
					map[string]any{
						"type": "bulletList", "id": "blk-req1-ul",
						"content": []any{
							map[string]any{
								"type": "listItem", "id": "blk-req1-li1",
								"content": []any{
									map[string]any{"type": "paragraph", "id": "blk-req1-lip1", "content": []any{map[string]any{"type": "text", "text": "额定电流 >= 5A"}}},
								},
							},
							map[string]any{
								"type": "listItem", "id": "blk-req1-li2",
								"content": []any{
									map[string]any{"type": "paragraph", "id": "blk-req1-lip2", "content": []any{map[string]any{"type": "text", "text": "过压保护响应 <= 10ms"}}},
								},
							},
						},
					},
					map[string]any{
						"type": "table", "id": "blk-req1-tbl",
						"content": []any{
							map[string]any{
								"type": "tableRow", "id": "blk-req1-tr1",
								"content": []any{
									map[string]any{"type": "tableHeader", "id": "blk-req1-th1", "content": []any{map[string]any{"type": "paragraph", "id": "blk-req1-thp1", "content": []any{map[string]any{"type": "text", "text": "参数"}}}}},
									map[string]any{"type": "tableHeader", "id": "blk-req1-th2", "content": []any{map[string]any{"type": "paragraph", "id": "blk-req1-thp2", "content": []any{map[string]any{"type": "text", "text": "要求"}}}}},
								},
							},
							map[string]any{
								"type": "tableRow", "id": "blk-req1-tr2",
								"content": []any{
									map[string]any{"type": "tableCell", "id": "blk-req1-td1", "content": []any{map[string]any{"type": "paragraph", "id": "blk-req1-tdp1", "content": []any{map[string]any{"type": "text", "text": "电压精度"}}}}},
									map[string]any{"type": "tableCell", "id": "blk-req1-td2", "content": []any{map[string]any{"type": "paragraph", "id": "blk-req1-tdp2", "content": []any{map[string]any{"type": "text", "text": "±2%"}}}}},
								},
							},
						},
					},
					map[string]any{
						"type": "codeBlock", "id": "blk-req1-cb",
						"attrs":   map[string]any{"language": "go", "title": "电压校验示例"},
						"content": []any{map[string]any{"type": "text", "text": "// 检查输入电压是否处于安全区间\nif voltage < 11.76 || voltage > 12.24 {\n    return ErrOutOfRange\n}"}},
					},
					map[string]any{
						"type": "image", "id": "blk-req1-img-png",
						"attrs": map[string]any{"assetId": "sample-asset-png", "altText": "电源模块拓扑图"},
					},
					map[string]any{
						"type": "image", "id": "blk-req1-img-svg",
						"attrs": map[string]any{"assetId": "sample-asset-svg", "altText": "保护逻辑矢量图"},
					},
					map[string]any{
						"type": "callout", "id": "blk-req1-callout",
						"attrs": map[string]any{"kind": "warning"},
						"content": []any{
							map[string]any{"type": "paragraph", "id": "blk-req1-co-p1", "content": []any{map[string]any{"type": "text", "text": "该提示块为非白名单扩展块，导出时记入 degradedBlockIds。"}}},
						},
					},
				},
			},
			map[string]any{
				"type": "section", "id": "sec-req-1-1",
				"content": []any{
					map[string]any{
						"type": "paragraph", "id": "blk-req11-p1",
						"content": []any{map[string]any{"type": "text", "text": "满载纹波峰峰值应小于 50mV，并支持反接保护。"}},
					},
				},
			},
			map[string]any{
				"type": "section", "id": "sec-req-ro",
				"content": []any{
					map[string]any{
						"type": "paragraph", "id": "blk-reqro-p1",
						"content": []any{map[string]any{"type": "text", "text": "该条款已获批准基线冻结，仅供查阅或添加批注。"}},
					},
				},
			},
			map[string]any{
				"type": "section", "id": "sec-h2",
				"content": []any{
					map[string]any{
						"type": "heading", "id": "blk-h2",
						"attrs":   map[string]any{"level": float64(2), "numbering": true, "numberingStart": float64(5)},
						"content": []any{map[string]any{"type": "text", "text": "验证与风险"}},
					},
				},
			},
			map[string]any{
				"type": "section", "id": "sec-tc-1",
				"content": []any{
					map[string]any{
						"type": "paragraph", "id": "blk-tc1-p1",
						"content": []any{map[string]any{"type": "text", "text": "在 5A 恒流负载下连续运行 4 小时，确认电压稳定在 11.76V～12.24V。"}},
					},
				},
			},
			map[string]any{
				"type": "section", "id": "sec-risk-1",
				"content": []any{
					map[string]any{
						"type": "paragraph", "id": "blk-risk1-p1",
						"content": []any{map[string]any{"type": "text", "text": "高温密闭环境下风扇堵转可能导致电源热保护关断。"}},
					},
				},
			},
		},
	}

	sectionMeta := map[string]docxroundtrip.SectionMeta{
		"sec-h1":      {SectionID: "sec-h1", ObjectID: "obj-h1", RoleKind: docxroundtrip.RoleHeading, SourceSpecID: "spec-srs-001", HierarchyDepth: 1, Title: "系统总体要求"},
		"sec-info-1":  {SectionID: "sec-info-1", ObjectID: "obj-info-1", RoleKind: docxroundtrip.RoleInformation, SourceSpecID: "spec-srs-001"},
		"sec-req-1":   {SectionID: "sec-req-1", ObjectID: "obj-req-1", RoleKind: docxroundtrip.RoleRequirement, SourceSpecID: "spec-srs-001", ReqNestingLevel: 0, ForeignKey: "SYS-001", Title: "供电电压要求"},
		"sec-req-1-1": {SectionID: "sec-req-1-1", ObjectID: "obj-req-1-1", RoleKind: docxroundtrip.RoleRequirement, SourceSpecID: "spec-srs-001", ReqNestingLevel: 1, ForeignKey: "SYS-001-1", Title: "纹波与反接保护"},
		"sec-req-ro":  {SectionID: "sec-req-ro", ObjectID: "obj-req-ro", RoleKind: docxroundtrip.RoleRequirement, SourceSpecID: "spec-srs-001", ReqNestingLevel: 0, ForeignKey: "SYS-002", Title: "安全合规约束", ReadOnly: true},
		"sec-h2":      {SectionID: "sec-h2", ObjectID: "obj-h2", RoleKind: docxroundtrip.RoleHeading, SourceSpecID: "spec-srs-001", HierarchyDepth: 2, Title: "验证与风险"},
		"sec-tc-1":    {SectionID: "sec-tc-1", ObjectID: "obj-tc-1", RoleKind: docxroundtrip.RoleTestCase, SourceSpecID: "spec-srs-001", ReqNestingLevel: 0, ForeignKey: "TC-001", Title: "满载供电验证"},
		"sec-risk-1":  {SectionID: "sec-risk-1", ObjectID: "obj-risk-1", RoleKind: docxroundtrip.RoleRisk, SourceSpecID: "spec-srs-001", ReqNestingLevel: 0, ForeignKey: "RSK-001", Title: "散热失效风险"},
	}

	resolver := transfer.FuncResolver{
		Asset: func(_ context.Context, assetID string) (*transfer.ExportAsset, error) {
			switch assetID {
			case "sample-asset-png":
				return &transfer.ExportAsset{
					AssetID: assetID, Filename: "power-topology.png", MediaType: "image/png",
					ByteSize: int64(len(pngBytes)), Data: pngBytes,
				}, nil
			case "sample-asset-svg":
				return &transfer.ExportAsset{
					AssetID: assetID, Filename: "protection-logic.svg", MediaType: "image/svg+xml",
					ByteSize: int64(len(svgBytes)), Data: svgBytes,
				}, nil
			default:
				return nil, transfer.ErrEmptyScope
			}
		},
	}

	return docxroundtrip.ExportRequest{
		ExportID:          exportID,
		Mode:              mode,
		ScopeType:         docxroundtrip.ScopeTypeSpecification,
		ScopeID:           "spec-srs-001",
		Title:             "系统需求规格样本（SRS）",
		Locale:            "zh-CN",
		BaseRevision:      12,
		CreatedAt:         "2026-01-01T00:00:00Z",
		CreatedBy:         "docfabric-sample-generator",
		Document:          doc,
		SectionMeta:       sectionMeta,
		Resolver:          resolver,
		EmbedCoreFallback: boolPtr(true),
	}
}

func makeSamplePNG(w, h int) []byte {
	img := image.NewRGBA(image.Rect(0, 0, w, h))
	for y := 0; y < h; y++ {
		for x := 0; x < w; x++ {
			c := color.RGBA{R: uint8(30 + x*180/w), G: uint8(100 + y*120/h), B: 235, A: 255}
			if x > w/4 && x < 3*w/4 && y > h/4 && y < 3*h/4 {
				c = color.RGBA{R: 16, G: 185, B: 129, A: 255}
			}
			img.Set(x, y, c)
		}
	}
	var buf bytes.Buffer
	_ = png.Encode(&buf, img)
	return buf.Bytes()
}
