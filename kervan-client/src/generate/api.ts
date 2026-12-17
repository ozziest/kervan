/**
 * The document's operations → one entry per resource (`users`, `users.posts`) with the spec of
 * each built-in endpoint. Custom routes are left out: the client reaches them with `request`.
 */

import { filter } from "./filter.ts";
import { isObject, type Json, type JsonObject, key, quote, ts, union } from "./types.ts";

const ENDPOINTS: Record<string, string> = {
  paginate: "paginate",
  cursor_paginate: "cursor",
  search: "search",
  list_all: "all",
  show: "show",
  insert: "insert",
  upsert: "upsert",
  update: "update",
  patch: "patch",
  delete: "delete",
  force_delete: "forceDelete",
  bulk_insert: "bulkInsert",
  bulk_patch: "bulkPatch",
  bulk_delete: "bulkDelete",
  bulk_force_delete: "bulkForceDelete",
  patch_where: "patchWhere",
  delete_where: "deleteWhere",
};

interface Resource {
  name: string;
  id?: string;
  endpoints: [string, string][];
}

/** `export type Api = { .. };` */
export function api(doc: JsonObject): string {
  const resources: Resource[] = [];
  const paths = isObject(doc["paths"]) ? doc["paths"] : {};
  for (const [path, item] of Object.entries(paths)) {
    if (!isObject(item)) continue;
    for (const operation of Object.values(item)) {
      if (!isObject(operation)) continue;
      const id = operation["operationId"];
      if (typeof id !== "string") continue;
      const dot = id.lastIndexOf(".");
      if (dot === -1) continue;
      const name = id.slice(0, dot);
      const endpoint = ENDPOINTS[id.slice(dot + 1)];
      if (endpoint === undefined || name.startsWith("-")) continue;
      let resource = resources.find((r) => r.name === name);
      if (resource === undefined) {
        resource = { name, endpoints: [] };
        resources.push(resource);
      }
      if (resource.endpoints.some(([e]) => e === endpoint)) continue;
      if (resource.id === undefined) {
        const itemId = itemIdType(path, operation, endpoint);
        if (itemId !== undefined) resource.id = itemId;
      }
      resource.endpoints.push([endpoint, spec(doc, operation, endpoint)]);
    }
  }
  let out = "export type Api = {\n";
  for (const resource of resources) {
    out += `  ${quote(resource.name)}: {\n`;
    if (resource.id !== undefined) out += `    id: ${resource.id};\n`;
    for (const [endpoint, s] of resource.endpoints) out += `    ${key(endpoint)}: ${s};\n`;
    out += "  };\n";
  }
  return out + "};\n";
}

/** The item parameter's type: the last `{param}` of an item route. */
function itemIdType(path: string, operation: JsonObject, endpoint: string): string | undefined {
  if (!["show", "update", "patch", "delete", "forceDelete"].includes(endpoint)) return undefined;
  const names = path
    .split("/")
    .filter((s) => s.startsWith("{") && s.endsWith("}"))
    .map((s) => s.slice(1, -1));
  const name = names.at(-1);
  if (name === undefined) return undefined;
  const param = parameters(operation).find((p) => p["in"] === "path" && p["name"] === name);
  return param !== undefined && param["schema"] !== undefined ? ts(param["schema"], 2) : undefined;
}

function spec(doc: JsonObject, operation: JsonObject, endpoint: string): string {
  if (endpoint === "delete" || endpoint === "forceDelete" || endpoint === "bulkDelete" || endpoint === "bulkForceDelete")
    return "true";
  if (endpoint === "bulkInsert" || endpoint === "bulkPatch") return bulk(doc, operation, endpoint);
  if (endpoint === "deleteWhere") return `{\n      filter: ${qFilter(doc, operation)};\n    }`;
  if (endpoint === "patchWhere") return patchWhere(doc, operation);
  if (["paginate", "cursor", "search", "all", "show"].includes(endpoint)) return read(doc, operation, endpoint);
  return write(operation, endpoint);
}

function read(doc: JsonObject, operation: JsonObject, endpoint: string): string {
  const body = response(operation, "200");
  let row: Json | undefined;
  if (endpoint === "paginate" || endpoint === "cursor" || endpoint === "search") row = at(body, "properties", "data", "items");
  else if (endpoint === "all") row = at(body, "items");
  else row = body;
  const param = (name: string) => parameters(operation).find((p) => p["name"] === name);
  const names = (name: string, strip: boolean): string => {
    const schema = param(name)?.["schema"];
    if (!isObject(schema)) return "never";
    if (schema["type"] === "string") return "string"; // `with` with fields and children: a pattern
    const values = at(schema, "items", "enum");
    const list = Array.isArray(values) ? values : [];
    return union(
      list
        .filter((v): v is string => typeof v === "string" && v !== "*")
        .map((v) => (strip ? v.replace(/^[-+]+/, "") : v))
        .map(quote),
    );
  };
  return (
    `{\n      row: ${row === undefined ? "unknown" : ts(row, 3)};\n` +
    `      fields: ${names("fields", false)};\n` +
    `      sort: ${names("sort", true)};\n` +
    `      with: ${names("with", false)};\n` +
    `      filter: ${qFilter(doc, operation)};\n` +
    `      trashed: ${param("trashed") !== undefined};\n    }`
  );
}

function write(operation: JsonObject, endpoint: string): string {
  const body = at(operation, "requestBody", "content", "application/json", "schema");
  const row = response(operation, endpoint === "insert" ? "201" : "200");
  return (
    `{\n      body: ${body === undefined ? "{}" : ts(body, 3)};\n` +
    `      row: ${row === undefined ? "unknown" : ts(row, 3)};\n    }`
  );
}

/** bulk_insert: one item and the row; bulk_patch: `set` and the row. */
function bulk(doc: JsonObject, operation: JsonObject, endpoint: string): string {
  const body = resolve(doc, at(operation, "requestBody", "content", "application/json", "schema"));
  const item = endpoint === "bulkInsert" ? at(body, "properties", "items", "items") : at(body, "properties", "set");
  const result = resolve(doc, response(operation, endpoint === "bulkInsert" ? "201" : "200"));
  const row = at(result, "properties", "data", "items");
  return (
    `{\n      body: ${item === undefined ? "{}" : ts(item, 3)};\n` +
    `      row: ${row === undefined ? "unknown" : ts(row, 3)};\n    }`
  );
}

/** The filter type of the operation's `q` parameter (`never` when it has none). */
function qFilter(doc: JsonObject, operation: JsonObject): string {
  const q = parameters(operation).find((p) => p["name"] === "q");
  return filter(resolve(doc, at(q, "content", "application/json", "schema")), 3);
}

/** patch_where: the body is what is written, the answer `{ data: [row] }`. */
function patchWhere(doc: JsonObject, operation: JsonObject): string {
  const body = at(operation, "requestBody", "content", "application/json", "schema");
  const row = at(resolve(doc, response(operation, "200")), "properties", "data", "items");
  return (
    `{\n      body: ${body === undefined ? "{}" : ts(body, 3)};\n` +
    `      row: ${row === undefined ? "unknown" : ts(row, 3)};\n` +
    `      filter: ${qFilter(doc, operation)};\n    }`
  );
}

/** `schema`, or the component its `$ref` names. */
function resolve(doc: JsonObject, schema: Json | undefined): Json | undefined {
  const reference = isObject(schema) ? schema["$ref"] : undefined;
  const prefix = "#/components/schemas/";
  if (typeof reference !== "string" || !reference.startsWith(prefix)) return schema;
  return at(doc, "components", "schemas", reference.slice(prefix.length));
}

function response(operation: JsonObject, status: string): Json | undefined {
  return at(operation, "responses", status, "content", "application/json", "schema");
}

function parameters(operation: JsonObject): JsonObject[] {
  const list = operation["parameters"];
  return Array.isArray(list) ? list.filter(isObject) : [];
}

/** The value at `keys` inside `value`, if every step is an object. */
function at(value: Json | undefined, ...keys: string[]): Json | undefined {
  let current = value;
  for (const k of keys) {
    if (!isObject(current) || !Object.hasOwn(current, k)) return undefined;
    current = current[k];
  }
  return current;
}
