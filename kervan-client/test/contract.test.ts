/**
 * The contract with the server's filter parser. Each case is a query built with the client and
 * the meaning the server must read from it (`Filter::describe`). The cases are stored in
 * `contract/filters.json`; Kervan's Rust tests parse every stored `q` and compare the meaning
 * (`crates/kervan/src/query/client_contract.rs`), so the two sides cannot drift apart.
 *
 * After an intended change: `KERVAN_UPDATE_SNAPSHOT=1 npm test`, then run the Rust test.
 */

import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { test } from "node:test";

import { createClient } from "../src/index.ts";

const t = createClient({ baseURL: "http://x" }).resource("t").paginate();

const cases: { name: string; query: typeof t; meaning: string }[] = [
  { name: "one condition", query: t.where("a", 1), meaning: "a = 1" },
  { name: "AND on one level", query: t.where("a", 1).where("b", ">", 2), meaning: "(a = 1 AND b > 2)" },
  { name: "OR on one level", query: t.where("a", 1).orWhere("b", 2).orWhere("c", 3), meaning: "(a = 1 OR b = 2 OR c = 3)" },
  {
    name: "a OR (b AND c)",
    query: t.where("a", 1).orWhere((q) => q.where("b", 2).where("c", 3)),
    meaning: "(a = 1 OR (b = 2 AND c = 3))",
  },
  {
    name: "a AND (b OR c)",
    query: t.where("a", 1).where((q) => q.where("b", 2).orWhere("c", 3)),
    meaning: "(a = 1 AND (b = 2 OR c = 3))",
  },
  {
    name: "(a OR b) AND (c OR d)",
    query: t.where((q) => q.where("a", 1).orWhere("b", 2)).where((q) => q.where("c", 3).orWhere("d", 4)),
    meaning: "((a = 1 OR b = 2) AND (c = 3 OR d = 4))",
  },
  {
    name: "nested: a OR ((b OR c) AND d)",
    query: t.where("a", 1).orWhere((q) => q.where((r) => r.where("b", 2).orWhere("c", 3)).where("d", 4)),
    meaning: "(a = 1 OR ((b = 2 OR c = 3) AND d = 4))",
  },
  {
    name: "one-condition group",
    query: t.where("a", 1).orWhere((q) => q.where("b", 2)),
    meaning: "(a = 1 OR b = 2)",
  },
  {
    name: "same key twice",
    query: t.where("a", ">", 1).where("a", "<", 9).where("a", ">", 2),
    meaning: "(a > 1 AND a < 9 AND a > 2)",
  },
  {
    name: "every operator",
    query: t
      .whereNot("a", 1)
      .where("b", ">=", 2)
      .where("c", "<=", 3)
      .where("d", "<", 4)
      .whereLike("s", "*x*")
      .whereNotLike("s2", "y*")
      .whereILike("s3", "Z")
      .whereNotILike("s4", "w")
      .whereIn("e", [1, 2])
      .whereNotIn("f", [3])
      .whereBetween("g", 1, 5)
      .whereNotBetween("h", 6, 7)
      .whereNull("n")
      .whereNotNull("n2"),
    meaning:
      '(a <> 1 AND b >= 2 AND c <= 3 AND d < 4 AND s like "*x*" AND s2 not like "y*" AND s3 ilike "Z" AND s4 not ilike "w" AND e in [1,2] AND f not in [3] AND g between [1,5] AND h not between [6,7] AND n is null AND n2 is not null)',
  },
];

const FILE = new URL("./contract/filters.json", import.meta.url);

test("the stored contract is what the client builds today", () => {
  const built = cases.map((c) => ({
    name: c.name,
    q: JSON.parse(c.query.params().get("q") ?? "null"),
    meaning: c.meaning,
  }));
  const text = `${JSON.stringify(built, null, 2)}\n`;
  if (process.env.KERVAN_UPDATE_SNAPSHOT === "1") {
    writeFileSync(FILE, text);
  }
  assert.equal(
    readFileSync(FILE, "utf8"),
    text,
    "the filters changed: KERVAN_UPDATE_SNAPSHOT=1 npm test, then cargo test -p kervan --lib client_contract",
  );
});
