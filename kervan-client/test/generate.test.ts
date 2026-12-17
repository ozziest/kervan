/**
 * The type generator. `golden/api.ts` is what it writes from the golden app's OpenAPI document
 * (`golden/openapi.json`, itself a snapshot the golden tests keep current), and
 * `types.check.ts` type-checks the client against it.
 *
 * After an intended change: `KERVAN_UPDATE_SNAPSHOT=1 npm test`, then review the diff of
 * `golden/api.ts`.
 */

import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { main, parseArgs } from "../src/generate/command.ts";
import { parse, filter } from "../src/generate/filter.ts";
import { generate } from "../src/generate/index.ts";
import { ts } from "../src/generate/types.ts";

const golden = new URL("../../golden/", import.meta.url);
const document = readFileSync(new URL("openapi.json", golden), "utf8");

test("the golden types match the snapshot", () => {
  const types = generate(JSON.parse(document));
  const snapshot = new URL("api.ts", golden);
  if (process.env["KERVAN_UPDATE_SNAPSHOT"] === "1") writeFileSync(snapshot, types);
  assert.equal(types, readFileSync(snapshot, "utf8"), "golden/api.ts changed; see the comment at the top of this file");
});

test("schemas become types", () => {
  assert.equal(ts({ type: ["integer", "null"], format: "int32" }, 0), "number | null");
  assert.equal(ts({ $ref: "#/components/schemas/users.partial" }, 0), 'Schemas["users.partial"]');
  assert.equal(ts({ enum: ["a", "b"] }, 0), '"a" | "b"');
  assert.equal(ts({ type: "array", items: { type: ["string", "null"] } }, 0), "(string | null)[]");
  assert.equal(ts({ anyOf: [{ $ref: "#/components/schemas/u" }, { type: "null" }] }, 0), 'Schemas["u"] | null');
  assert.equal(ts({ type: "object" }, 0), "{ [key: string]: unknown }");
  assert.equal(ts({}, 0), "unknown");
  const object = {
    type: "object",
    properties: { id: { type: "integer" }, "display name": { type: "string", description: "Added by a */ map." } },
    required: ["id"],
  };
  assert.equal(ts(object, 1), '{\n    id: number;\n    /** Added by a * / map. */\n    "display name"?: string;\n  }');
  const all = { allOf: [{ $ref: "#/components/schemas/r" }, { type: "object", properties: { x: { type: "boolean" } }, required: ["x"] }] };
  assert.equal(ts(all, 0), 'Schemas["r"] & {\n  x: boolean;\n}');
});

test("filter keys become operators", () => {
  assert.deepEqual(parse("^(\\$(or|and)\\.)?author\\.name\\.\\$like$"), ["author.name", "$like"]);
  assert.deepEqual(parse("^(\\$(or|and)\\.)?age$"), ["age", ""]);
  const schema = {
    oneOf: [
      {
        patternProperties: {
          "^(\\$(or|and)\\.)?age$": { anyOf: [{ type: "integer" }, { type: "null" }] },
          "^(\\$(or|and)\\.)?age\\.\\$in$": { type: "array", items: { type: "integer" } },
          "^(\\$(or|and)\\.)?age\\.\\$not$": { type: "null" },
          "^(\\$(or|and)\\.)?title\\.\\$iLike$": { type: "string" },
        },
      },
    ],
  };
  assert.equal(
    filter(schema, 0),
    '{\n  "age": { "=": number; null: null; in: number; notNull: null; };\n  "title": { iLike: string; };\n}',
  );
  assert.equal(filter(undefined, 0), "{}");
});

test("a document that is not OpenAPI is refused", () => {
  assert.throws(() => generate({ hello: "world" }), /not an OpenAPI document/);
});

test("the command's arguments", () => {
  assert.deepEqual(parseArgs(["generate", "--file", "a.json", "--out", "api.ts"]), {
    file: "a.json",
    out: "api.ts",
    headers: [],
  });
  assert.deepEqual(parseArgs(["generate", "--url", "http://x/o.json", "--header", "Authorization: Bearer a:b"]), {
    url: "http://x/o.json",
    headers: [["Authorization", "Bearer a:b"]],
  });
  assert.throws(() => parseArgs([]), /usage/);
  assert.throws(() => parseArgs(["generate"]), /either --url or --file/);
  assert.throws(() => parseArgs(["generate", "--url", "u", "--file", "f"]), /either --url or --file/);
  assert.throws(() => parseArgs(["generate", "--file", "f", "--header", "A: b"]), /--url only/);
  assert.throws(() => parseArgs(["generate", "--url"]), /needs a value/);
  assert.throws(() => parseArgs(["generate", "--url", "u", "--header", "nocolon"]), /--header expects/);
  assert.throws(() => parseArgs(["generate", "--url", "u", "--x", "y"]), /unknown argument/);
});

test("the command reads a URL with its headers and writes the file", async () => {
  const seen: (string | undefined)[] = [];
  const server = createServer((request, response) => {
    seen.push(request.headers.authorization);
    if (request.headers.authorization !== "Bearer t") {
      response.writeHead(401).end();
      return;
    }
    response.writeHead(200, { "content-type": "application/json" }).end(document);
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  try {
    const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}/api/openapi.json`;
    const out = join(mkdtempSync(join(tmpdir(), "kervan-client-")), "api.ts");
    await main(["generate", "--url", url, "--header", "Authorization: Bearer t", "--out", out]);
    assert.equal(readFileSync(out, "utf8"), generate(JSON.parse(document)));
    await assert.rejects(main(["generate", "--url", url]), /answered 401/);
    assert.deepEqual(seen, ["Bearer t", undefined]);
  } finally {
    server.close();
  }
});
