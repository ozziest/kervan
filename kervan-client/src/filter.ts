/**
 * The `?q=` filter: a tree of conditions, written to the JSON the server reads.
 *
 * Kervan's rule: on one level every condition joins the same way, all AND or all OR. `a AND b OR
 * c` is refused (the server answers `filter.ambiguous`), so the client refuses it too, when the
 * condition is added. Write a group instead: `where(a).where(q => q.where(b).orWhere(c))`.
 */

import { KervanQueryError } from "./errors.ts";
import type { FilterKey } from "./spec.ts";

/** The server's limits (`query::filter_parse`). */
export const MAX_DEPTH = 6;
export const MAX_CONDITIONS = 40;
export const MAX_IN_VALUES = 100;

export type Join = "and" | "or";

export interface Condition {
  readonly kind: "condition";
  readonly join: Join;
  readonly field: string;
  readonly op: FilterKey;
  readonly value: unknown;
}

export interface Group {
  readonly kind: "group";
  readonly join: Join;
  readonly items: readonly Node[];
}

export type Node = Condition | Group;

const SUFFIX: Record<FilterKey, string> = {
  "=": "",
  "<>": ".$not",
  ">": ".$gt",
  ">=": ".$gte",
  "<": ".$lt",
  "<=": ".$lte",
  like: ".$like",
  notLike: ".$notLike",
  iLike: ".$iLike",
  notILike: ".$notILike",
  in: ".$in",
  notIn: ".$notIn",
  between: ".$between",
  notBetween: ".$notBetween",
  null: "",
  notNull: ".$not",
};

/** `level` with `node` added; throws when the node would mix AND and OR on the level. */
export function add(level: readonly Node[], node: Node): readonly Node[] {
  const second = level[1];
  if (second !== undefined && second.join !== node.join) {
    throw new KervanQueryError(
      "filter.ambiguous",
      `AND and OR are mixed on one level of the filter (this ${node.join === "or" ? "orWhere" : "where"} follows a ${second.join === "or" ? "orWhere" : "where"}). Put the conditions that belong together in a group: .where(q => q.where(..).orWhere(..)).`,
    );
  }
  return [...level, node];
}

/** A condition, its value checked the way the server checks it. */
export function condition(join: Join, field: string, op: FilterKey, value: unknown): Condition {
  if (typeof field !== "string" || field.length === 0) {
    throw new KervanQueryError("filter.field_name", "A filter needs a field name.");
  }
  if (!(op in SUFFIX)) {
    throw new KervanQueryError("filter.unknown_operator", `Unknown filter operator \`${String(op)}\`.`);
  }
  if (op === "null" || op === "notNull") {
    return { kind: "condition", join, field, op, value: null };
  }
  if (value === undefined) {
    throw new KervanQueryError("filter.value", `The filter on ${field} has no value (use whereNull for IS NULL).`);
  }
  if (value === null && op !== "=" && op !== "<>") {
    throw new KervanQueryError("filter.null_operator", "null is only allowed with = and <>.");
  }
  if (op === "in" || op === "notIn") {
    if (!Array.isArray(value) || value.length === 0 || value.length > MAX_IN_VALUES) {
      throw new KervanQueryError("filter.in_values", `${field} needs a list of 1 to ${MAX_IN_VALUES} values.`);
    }
  }
  if ((op === "between" || op === "notBetween") && !(Array.isArray(value) && value.length === 2)) {
    throw new KervanQueryError("filter.between_values", `${field} needs exactly two values: [from, to].`);
  }
  if ((op === "like" || op === "notLike" || op === "iLike" || op === "notILike") && typeof value !== "string") {
    throw new KervanQueryError("filter.like_text", `${field} needs a text value.`);
  }
  return { kind: "condition", join, field, op: value === null ? (op === "=" ? "null" : "notNull") : op, value };
}

/** A group of `items`, joined to what comes before it by `join`. One item needs no group. */
export function group(join: Join, items: readonly Node[]): Node {
  const [only] = items;
  if (only === undefined) {
    throw new KervanQueryError("filter.empty_group", "A filter group is empty: the function added no condition.");
  }
  if (items.length === 1) {
    return { ...only, join };
  }
  return { kind: "group", join, items };
}

type Json = null | boolean | number | string | Json[] | { [key: string]: Json };

/** The JSON for `?q=`, or `undefined` when there are no conditions. */
export function toJson(level: readonly Node[]): Json | undefined {
  if (level.length === 0) {
    return undefined;
  }
  const json = write(level, undefined);
  check(json);
  return json;
}

/**
 * One level. Its first key carries `first` (how the level joins the one before it); the other
 * keys carry their own join (`$or.`, or nothing for AND). Conditions with distinct keys make an
 * object, anything else an array of groups.
 */
function write(items: readonly Node[], first: Join | undefined): Json {
  const prefixOf = (node: Node, index: number): string => {
    const join = index === 0 ? first : node.join;
    if (join === undefined || (index > 0 && join === "and")) {
      return "";
    }
    return `$${join}.`;
  };
  const keys = items.map((node, index) =>
    node.kind === "condition" ? prefixOf(node, index) + node.field + SUFFIX[node.op] : undefined,
  );
  const plain = keys.every((k) => k !== undefined) && new Set(keys).size === keys.length;
  if (plain) {
    const out: { [key: string]: Json } = {};
    items.forEach((node, index) => {
      out[keys[index] as string] = (node as Condition).value as Json;
    });
    return out;
  }
  return items.map((node, index) => {
    const join = index === 0 ? first : node.join;
    if (node.kind === "group") {
      return write(node.items, join);
    }
    const prefix = join === undefined || (index > 0 && join === "and") ? "" : `$${join}.`;
    return { [prefix + node.field + SUFFIX[node.op]]: node.value as Json };
  });
}

/** The depth and size limits, counted as the server counts them. */
function check(json: Json): void {
  let conditions = 0;
  const walk = (node: Json, depth: number): void => {
    if (depth > MAX_DEPTH) {
      throw new KervanQueryError(
        "filter.too_deep",
        `The filter is nested too deeply (more than ${MAX_DEPTH} levels).`,
      );
    }
    if (Array.isArray(node)) {
      for (const child of node) walk(child, depth + 1);
      return;
    }
    conditions += Object.keys(node as object).length;
    if (conditions > MAX_CONDITIONS) {
      throw new KervanQueryError(
        "filter.too_many",
        `The filter has too many conditions (more than ${MAX_CONDITIONS}).`,
      );
    }
  };
  walk(json, 1);
}
