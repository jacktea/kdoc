import { test } from "node:test";
import assert from "node:assert/strict";
import {
  createOpenApiRefResolver,
  parseOpenApiSpec,
  renderKdocHtml,
} from "../src/index.ts";
import type { KDocDocument } from "../src/types.ts";

const yamlSpec = `
openapi: "3.0.3"
info:
  title: Users API
  version: "2.1.0"
components:
  parameters:
    UserId:
      name: userId
      in: path
      required: true
      schema:
        type: string
      description: User ID
paths:
  /users/{userId}:
    delete:
      operationId: deleteUser
      summary: "<script>Remove</script> user"
      deprecated: true
      parameters:
        - $ref: "#/components/parameters/UserId"
      responses:
        "204":
          description: Deleted
`;

test("parses YAML OpenAPI specs, resolves local $ref, and renders rich apiRef cards safely", () => {
  const spec = parseOpenApiSpec(yamlSpec);
  assert.equal(spec.title, "Users API");
  assert.equal(spec.operations.length, 1);
  assert.equal(spec.operations[0]?.deprecated, true);
  assert.equal(spec.operations[0]?.parameters?.[0]?.name, "userId");

  const resolveApi = createOpenApiRefResolver({ users_api: spec });
  const doc: KDocDocument = {
    schema: "kdoc",
    version: 1,
    type: "document",
    content: [
      {
        type: "apiRef",
        id: "api-1",
        attrs: { apiDefinitionId: "users_api", operationId: "deleteUser" },
      },
      {
        type: "apiRef",
        id: "api-spec",
        attrs: { apiDefinitionId: "users_api" },
      },
    ],
  };

  const html = renderKdocHtml(doc.content, {
    redactApiDefinitionId: true,
    context: {
      resolveApiRef: (_blockId, attrs) =>
        resolveApi(
          String(attrs.apiDefinitionId ?? ""),
          typeof attrs.operationId === "string" ? attrs.operationId : undefined,
        ),
    },
  });

  assert.ok(html.includes('data-api-method="DELETE"'));
  assert.ok(html.includes("kdoc-api-deprecated"));
  assert.ok(html.includes("userId"));
  assert.ok(html.includes("204 Deleted"));
  assert.ok(!html.includes("<script>Remove</script>"));
  assert.ok(html.includes("&lt;script&gt;Remove&lt;/script&gt;"));
  assert.ok(!html.includes('data-api-definition-id="users_api"'));
});

test("rejects remote $ref, cyclic $ref, and unsupported OpenAPI versions", () => {
  assert.throws(
    () =>
      parseOpenApiSpec({
        openapi: "3.1.0",
        info: { title: "Bad" },
        paths: {
          "/a": {
            get: { parameters: [{ $ref: "https://evil.example/spec.yaml" }] },
          },
        },
      }),
    /forbidden/,
  );

  assert.throws(
    () =>
      parseOpenApiSpec({
        openapi: "3.0.0",
        info: { title: "Loop" },
        components: {
          parameters: {
            A: { $ref: "#/components/parameters/B" },
            B: { $ref: "#/components/parameters/A" },
          },
        },
        paths: {
          "/a": {
            get: { parameters: [{ $ref: "#/components/parameters/A" }] },
          },
        },
      }),
    /Cyclic/,
  );

  assert.throws(
    () => parseOpenApiSpec({ swagger: "2.0", info: { title: "Legacy" } }),
    /Unsupported/,
  );

  assert.throws(
    () => parseOpenApiSpec(" ".repeat(16 * 1024 * 1024 + 1)),
    /exceeds max size/,
  );
});
