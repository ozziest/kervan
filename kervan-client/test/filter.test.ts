import assert from "node:assert/strict";
import { test } from "node:test";

import { createClient, type AnyFilter, KervanQueryError, type Where } from "../src/index.ts";
import { MAX_CONDITIONS } from "../src/filter.ts";

const posts = createClient({ baseURL: "http://x/api" }).resource("posts");
const q = (query: { params(): URLSearchParams }) => {
  const raw = query.params().get("q");
  return raw === null ? undefined : JSON.parse(raw);
};

test("conditions on one level make an object, joined with AND", () => {
  assert.deepEqual(q(posts.paginate().where("title", "a").where("user_id", ">", 3)), {
    title: "a",
    "user_id.$gt": 3,
  });
});

test("orWhere uses the $or. prefix after the first key", () => {
  assert.deepEqual(q(posts.paginate().where("a", 1).orWhere("b", 2).orWhere("c", "<>", 3)), {
    a: 1,
    "$or.b": 2,
    "$or.c.$not": 3,
  });
});

test("a group is an array; its first key carries how it joins", () => {
  const query = posts
    .paginate()
    .where("a", 1)
    .where((g) => g.where("b", 2).orWhere("c", 3));
  assert.deepEqual(q(query), [{ a: 1 }, { "$and.b": 2, "$or.c": 3 }]);
  const or = posts
    .paginate()
    .where("a", 1)
    .orWhere((g) => g.where("b", 2).where("c", 3));
  assert.deepEqual(q(or), [{ a: 1 }, { "$or.b": 2, c: 3 }]);
});

test("nested groups put the join on their first condition", () => {
  const query = posts
    .paginate()
    .where("a", 1)
    .orWhere((g) => g.where((h) => h.where("b", 2).orWhere("c", 3)).where("d", 4));
  assert.deepEqual(q(query), [{ a: 1 }, [{ "$or.b": 2, "$or.c": 3 }, { d: 4 }]]);
});

test("a group with one condition is that condition", () => {
  assert.deepEqual(q(posts.paginate().where("a", 1).orWhere((g) => g.where("b", 2))), { a: 1, "$or.b": 2 });
});

test("the same key twice moves to an array", () => {
  assert.deepEqual(q(posts.paginate().where("a", ">", 1).where("a", ">", 2)), [{ "a.$gt": 1 }, { "a.$gt": 2 }]);
});

test("every operator has the server's suffix", () => {
  const query = posts
    .paginate()
    .whereNot("a", 1)
    .whereLike("b", "*x*")
    .whereNotLike("c", "y*")
    .whereILike("d", "*z")
    .whereNotILike("e", "w")
    .whereIn("f", [1, 2])
    .whereNotIn("g", [3])
    .whereBetween("h", 1, 9)
    .whereNotBetween("i", "a", "b")
    .whereNull("j")
    .whereNotNull("k")
    .where("l", ">=", 1)
    .where("m", "<", 2)
    .where("n", "<=", 3);
  assert.deepEqual(q(query), {
    "a.$not": 1,
    "b.$like": "*x*",
    "c.$notLike": "y*",
    "d.$iLike": "*z",
    "e.$notILike": "w",
    "f.$in": [1, 2],
    "g.$notIn": [3],
    "h.$between": [1, 9],
    "i.$notBetween": ["a", "b"],
    j: null,
    "k.$not": null,
    "l.$gte": 1,
    "m.$lt": 2,
    "n.$lte": 3,
  });
});

test("where(field, null) is IS NULL; <> null is IS NOT NULL", () => {
  assert.deepEqual(q(posts.paginate().where("a", null).where("b", "<>", null)), { a: null, "b.$not": null });
});

const refuses = (code: string, build: () => unknown) =>
  assert.throws(build, (e: unknown) => e instanceof KervanQueryError && e.code === code);

test("AND and OR on one level are refused when added", () => {
  refuses("filter.ambiguous", () => posts.paginate().where("a", 1).orWhere("b", 2).where("c", 3));
  refuses("filter.ambiguous", () => posts.paginate().where("a", 1).where("b", 2).orWhere("c", 3));
  // the first condition's own join is not read: this is b OR c after a
  assert.deepEqual(q(posts.paginate().orWhere("a", 1).where("b", 2)), { a: 1, b: 2 });
});

test("values are checked like the server checks them", () => {
  refuses("filter.in_values", () => posts.paginate().whereIn("a", []));
  refuses("filter.in_values", () => posts.paginate().whereIn("a", Array.from({ length: 101 }, (_, i) => i)));
  refuses("filter.between_values", () => posts.paginate().where("a", "between", [1] as never));
  refuses("filter.like_text", () => posts.paginate().where("a", "like", 3));
  refuses("filter.null_operator", () => posts.paginate().where("a", ">", null));
  refuses("filter.unknown_operator", () => posts.paginate().where("a", "~" as never, 1 as never));
  refuses("filter.empty_group", () => posts.paginate().where((g) => g));
  refuses("filter.value", () => posts.paginate().where("a", undefined));
});

test("too many conditions or levels are refused before sending", async () => {
  let query = posts.paginate();
  for (let i = 0; i <= MAX_CONDITIONS; i++) query = query.where(`f${i}`, i);
  refuses("filter.too_many", () => query.params());
  await assert.rejects(query.send(), (e: unknown) => e instanceof KervanQueryError && e.code === "filter.too_many");

  // each group with two conditions adds a level: 1 (top) + 6 groups = 7 levels
  const nest = (depth: number): ((g: Where<AnyFilter>) => Where<AnyFilter>) =>
    depth === 0 ? (g) => g.where("x", 1).orWhere("y", 2) : (g) => g.where("x", 1).where(nest(depth - 1));
  refuses("filter.too_deep", () => posts.paginate().where("a", 1).where(nest(5)).params());
  assert.doesNotThrow(() => posts.paginate().where("a", 1).where(nest(4)).params());
});
