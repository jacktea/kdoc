use kdoc_importers::openapi::{
    GenerateOptions, OpenApiError, ParseOptions, Registry, generate_kdoc, parse,
};
use kdoc_transfer::{DocumentContent, build_single_document_bundle, validate_kdoc_body};

const ORDERS_YAML: &[u8] = br##"
openapi: 3.0.3
info:
  title: Orders API
  version: "1.2.0"
  description: Order management endpoints.
servers:
  - url: https://api.example.com/v1
components:
  parameters:
    OrderID:
      name: orderId
      in: path
      required: true
      description: Order identifier
      schema:
        type: string
paths:
  /orders/{orderId}:
    get:
      operationId: getOrder
      summary: Fetch one order
      description: Returns full order details.
      deprecated: true
      tags: [orders]
      parameters:
        - $ref: "#/components/parameters/OrderID"
      responses:
        200:
          description: OK
"##;

#[test]
fn parse_yaml_resolve_across_codecs_and_generate_kdoc() {
    let spec = parse(ORDERS_YAML, &ParseOptions::default()).expect("parse yaml");
    assert_eq!(spec.title, "Orders API");
    assert_eq!(spec.operations.len(), 1);
    assert!(spec.operations[0].deprecated);
    assert_eq!(spec.operations[0].parameters[0].name, "orderId");
    assert_eq!(spec.operations[0].responses[0].status, "200");

    let kdoc = generate_kdoc(
        &spec,
        &GenerateOptions {
            api_definition_id: "orders-api".to_string(),
        },
    )
    .expect("generate kdoc");
    assert!(validate_kdoc_body(&kdoc).is_ok());

    let mut reg = Registry::new();
    reg.register("orders-api", spec);
    let resolver = reg.as_resolver(None);

    let doc_content = DocumentContent {
        document_id: "doc-orders".to_string(),
        locale: "en-US".to_string(),
        title: "Orders Reference".to_string(),
        slug: "orders-reference".to_string(),
        revision: Some(1),
        body: kdoc,
    };

    // Downstream Markdown, Typst, DOCX, and EPUB exporters all resolve apiRef metadata.
    let mut bundle = build_single_document_bundle(&doc_content, &resolver).expect("bundle");
    let md = kdoc_markdown::render_document(&mut bundle, 0, &kdoc_markdown::RenderOptions::default());
    assert!(md.contains("Fetch one order"));
    assert!(md.contains("GET /orders/{orderId}"));

    let mut typ_opts = kdoc_typst::Options {
        single_document: true,
        ..Default::default()
    };
    let typ = kdoc_typst::generate(&mut bundle, &mut typ_opts).unwrap();
    assert!(typ.combined_typst().contains("Fetch one order"));

    let docx = kdoc_docx::export_single_document(&mut bundle, &kdoc_docx::RenderOptions::default())
        .unwrap();
    assert!(!docx.data.is_empty());

    let epub = kdoc_epub::export_single_document(
        &doc_content,
        &resolver,
        kdoc_epub::Options::default(),
    )
    .unwrap();
    assert!(!epub.data.is_empty());
}

#[test]
fn openapi_security_and_cycle_guards() {
    let remote_ref = br#"{"openapi":"3.0.3","info":{"title":"X"},"paths":{"/a":{"$ref":"https://evil.example/a.json"}}}"#;
    assert!(matches!(
        parse(remote_ref, &ParseOptions::default()),
        Err(OpenApiError::InvalidSpec(_))
    ));

    let cycle = br##"{"openapi":"3.0.3","info":{"title":"X"},"components":{"parameters":{"A":{"$ref":"#/components/parameters/B"},"B":{"$ref":"#/components/parameters/A"}}},"paths":{"/a":{"parameters":[{"$ref":"#/components/parameters/A"}],"get":{"responses":{"200":{"description":"ok"}}}}}}"##;
    assert!(matches!(
        parse(cycle, &ParseOptions::default()),
        Err(OpenApiError::InvalidSpec(_))
    ));

    let swagger2 = br#"{"swagger":"2.0","info":{"title":"Legacy"},"paths":{}}"#;
    assert!(matches!(
        parse(swagger2, &ParseOptions::default()),
        Err(OpenApiError::InvalidSpec(_))
    ));

    let spec = parse(ORDERS_YAML, &ParseOptions::default()).unwrap();
    assert!(matches!(
        generate_kdoc(
            &spec,
            &GenerateOptions {
                api_definition_id: "bad id!".to_string(),
            }
        ),
        Err(OpenApiError::InvalidSpec(_))
    ));
}
