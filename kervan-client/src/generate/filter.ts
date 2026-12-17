/**
 * The `q` schema's keys (`^(\$(or|and)\.)?title\.\$like$`) → per field, each operator the client
 * may send and the type of one value.
 */

import { isObject, type Json, type JsonObject, key, quote, ts } from "./types.ts";

const PREFIX = "^(\\$(or|and)\\.)?";

const NAMES: Record<string, string> = {
  $gt: ">",
  $gte: ">=",
  $lt: "<",
  $lte: "<=",
  $like: "like",
  $notLike: "notLike",
  $iLike: "iLike",
  $notILike: "notILike",
  $in: "in",
  $notIn: "notIn",
  $between: "between",
  $notBetween: "notBetween",
};

/** `{ title: { "=": string; like: string; }; ... }`, or `{}` when the endpoint has no filter. */
export function filter(schema: Json | undefined, indent: number): string {
  const first = isObject(schema) && Array.isArray(schema["oneOf"]) ? schema["oneOf"][0] : undefined;
  const keys = isObject(first) ? first["patternProperties"] : undefined;
  if (!isObject(keys)) return "{}";
  const fields = new Map<string, [string, string][]>();
  for (const [pattern, value] of Object.entries(keys)) {
    const parsed = parse(pattern);
    if (parsed === undefined) continue;
    const [field, op] = parsed;
    const ops = fields.get(field) ?? [];
    fields.set(field, ops);
    ops.push(...operators(op, value, indent + 2));
  }
  if (fields.size === 0) return "{}";
  const pad = "  ".repeat(indent + 1);
  let out = "{\n";
  for (const [field, ops] of fields) {
    out += `${pad}${quote(field)}: { ${ops.map(([op, t]) => `${key(op)}: ${t};`).join(" ")} };\n`;
  }
  return out + "  ".repeat(indent) + "}";
}

/** `[field, suffix]` from a key pattern: `["author.name", "$like"]`, `["age", ""]`. */
export function parse(pattern: string): [string, string] | undefined {
  if (!pattern.startsWith(PREFIX) || !pattern.endsWith("$")) return undefined;
  const inner = pattern.slice(PREFIX.length, -1);
  let name = "";
  for (let i = 0; i < inner.length; i++) {
    if (inner[i] === "\\") {
      i++;
      if (i >= inner.length) return undefined;
    }
    name += inner[i];
  }
  const at = name.lastIndexOf(".$");
  return at === -1 ? [name, ""] : [name.slice(0, at), name.slice(at + 1)];
}

/**
 * The client's operator names for one suffix, with their value types. The empty suffix and
 * `$not` also carry the null checks when the schema allows `null`.
 */
function operators(suffix: string, value: Json, indent: number): [string, string][] {
  let one: string;
  let nullName: string;
  if (suffix === "") [one, nullName] = ["=", "null"];
  else if (suffix === "$not") [one, nullName] = ["<>", "notNull"];
  else {
    const name = NAMES[suffix];
    if (name === undefined) return [];
    // lists and pairs: the client takes the element type
    const list = ["in", "notIn", "between", "notBetween"].includes(name);
    const element = list ? (isObject(value) ? (value["items"] ?? null) : null) : value;
    return [[name, ts(withoutNull(element) ?? {}, indent)]];
  }
  const options: Json[] = isObject(value) && Array.isArray(value["anyOf"]) ? value["anyOf"] : [value];
  const isNull = (s: Json) => isObject(s) && s["type"] === "null" && Object.keys(s).length === 1;
  const rest = options.filter((s) => !isNull(s)).map(withoutNull).filter((s) => s !== undefined);
  const out: [string, string][] = [];
  if (rest.length > 0) out.push([one, ts(rest.length === 1 ? rest[0] : { anyOf: rest }, indent)]);
  if (options.some(isNull)) out.push([nullName, "null"]);
  return out;
}

/** The schema without `null` in its `type` list (a value the operator compares with). */
function withoutNull(schema: Json): Json | undefined {
  if (!isObject(schema) || !Array.isArray(schema["type"])) return schema;
  const types = schema["type"].filter((t) => t !== "null");
  if (types.length === 0) return undefined;
  return { ...schema, type: types.length === 1 ? (types[0] as Json) : types } as JsonObject;
}
