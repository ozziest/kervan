/** JSON Schema (as a Kervan OpenAPI document writes it) → a TypeScript type. */

export type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
export type JsonObject = { [key: string]: Json };

export function isObject(value: unknown): value is JsonObject {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** The TypeScript type of `schema`. `indent` is the depth of the line the type starts on. */
export function ts(schema: Json | undefined, indent: number): string {
  if (!isObject(schema)) return "unknown";
  const reference = schema["$ref"];
  if (typeof reference === "string") {
    const prefix = "#/components/schemas/";
    return reference.startsWith(prefix) ? `Schemas[${quote(reference.slice(prefix.length))}]` : "unknown";
  }
  if ("const" in schema) return literal(schema["const"]) ?? "unknown";
  const values = schema["enum"];
  if (Array.isArray(values)) {
    const literals = values.map(literal).filter((l): l is string => l !== undefined);
    return literals.length === 0 ? "never" : union(literals);
  }
  for (const key of ["anyOf", "oneOf"]) {
    const list = schema[key];
    if (Array.isArray(list)) return union(list.map((s) => ts(s, indent)));
  }
  const all = schema["allOf"];
  if (Array.isArray(all)) return all.map((s) => wrap(ts(s, indent))).join(" & ");
  const type = schema["type"];
  let types: string[];
  if (typeof type === "string") types = [type];
  else if (Array.isArray(type)) types = type.filter((t): t is string => typeof t === "string");
  else if (schema["properties"] !== undefined) types = ["object"];
  else return "unknown";
  return union(types.map((t) => ofType(t, schema, indent)));
}

function ofType(type: string, schema: JsonObject, indent: number): string {
  switch (type) {
    case "string":
      return "string";
    case "integer":
    case "number":
      return "number";
    case "boolean":
      return "boolean";
    case "null":
      return "null";
    case "array":
      return array(schema, indent);
    case "object":
      return object(schema, indent);
    default:
      return "unknown";
  }
}

function array(schema: JsonObject, indent: number): string {
  const prefix = schema["prefixItems"];
  if (Array.isArray(prefix)) return `[${prefix.map((s) => ts(s, indent)).join(", ")}]`;
  const items = schema["items"];
  return items === undefined ? "unknown[]" : `${wrap(ts(items, indent))}[]`;
}

function object(schema: JsonObject, indent: number): string {
  const properties = schema["properties"];
  if (!isObject(properties)) {
    const inner = schema["additionalProperties"];
    return isObject(inner) ? `{ [key: string]: ${ts(inner, indent)} }` : "{ [key: string]: unknown }";
  }
  const names = Object.keys(properties);
  if (names.length === 0) return "{}";
  const required = schema["required"];
  const needed = Array.isArray(required) ? required.filter((r) => typeof r === "string") : [];
  const pad = "  ".repeat(indent + 1);
  let out = "{\n";
  for (const name of names) {
    const property = properties[name];
    const description = isObject(property) ? property["description"] : undefined;
    if (typeof description === "string") out += `${pad}/** ${comment(description)} */\n`;
    const optional = needed.includes(name) ? "" : "?";
    out += `${pad}${key(name)}${optional}: ${ts(property, indent + 1)};\n`;
  }
  return out + "  ".repeat(indent) + "}";
}

/** `"a" | "b"`, each part once. */
export function union(parts: string[]): string {
  const seen = [...new Set(parts)];
  return seen.length === 0 ? "never" : seen.join(" | ");
}

/** Parentheses around a union inside `[]` or `&`. */
function wrap(type: string): string {
  return type.includes(" | ") && !type.startsWith("{") ? `(${type})` : type;
}

function literal(value: Json | undefined): string | undefined {
  if (value === null || ["string", "number", "boolean"].includes(typeof value)) return JSON.stringify(value);
  return undefined;
}

/** A string literal (JSON quoting is valid TypeScript). */
export function quote(text: string): string {
  return JSON.stringify(text);
}

/** A property name: bare when it is an identifier, quoted otherwise. */
export function key(name: string): string {
  return /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(name) ? name : quote(name);
}

/** One line, without a comment terminator. */
export function comment(text: string): string {
  return text.replaceAll("*/", "* /").replaceAll("\n", " ");
}
