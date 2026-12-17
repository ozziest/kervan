/**
 * The client against the real golden app (`golden/`), with its generated types. Run by
 * `scripts/golden.sh`, which starts the app on a fresh SQLite database and sets `KERVAN_URL`
 * and `ADMIN_TOKEN`.
 */

import assert from "node:assert/strict";
import { test } from "node:test";

import type { Api } from "../../../golden/api.ts";
import { createClient, isKervanError, KervanError, KervanQueryError } from "../../src/index.ts";

const baseURL = process.env.KERVAN_URL ?? "";
const adminToken = process.env.ADMIN_TOKEN ?? "";
if (baseURL === "" || adminToken === "") {
  throw new Error("Run through scripts/golden.sh (KERVAN_URL and ADMIN_TOKEN are not set).");
}

const api = createClient<Api>({ baseURL });
const admin = createClient<Api>({ baseURL, headers: { Authorization: `Bearer ${adminToken}` } });

const fails = async (pending: PromiseLike<unknown>, status: number, code: string) => {
  await assert.rejects(Promise.resolve(pending), (e: unknown) => {
    assert.ok(e instanceof KervanError, String(e));
    assert.deepEqual([e.status, e.code], [status, code], e.message);
    return true;
  });
};

test("users: insert, validation, show, update, patch, paginate", async () => {
  const users = api.resource("users");
  const ada = await users.insert({ name: "Ada", email: "ada@example.com", age: 36 });
  assert.equal(ada.name, "Ada");

  await assert.rejects(Promise.resolve(users.insert({ name: "", email: "x" })), (e: unknown) => {
    assert.ok(isKervanError(e, "validation"));
    assert.ok(e.errors?.name?.some((m) => m.code.startsWith("min")) ?? false, JSON.stringify(e.errors));
    return true;
  });

  const shown = await users.show(ada.id).with("posts");
  assert.deepEqual(shown.posts, []);
  assert.equal((await users.update(ada.id, { name: "Ada L." })).name, "Ada L.");
  assert.equal((await users.patch(ada.id, { age: 37 })).age, 37);

  const page = await users.paginate().page(1, 10);
  assert.equal(page.pagination.currentPage, 1);
  assert.ok(page.data.some((u) => u.display_name !== undefined), "the view map adds display_name");
});

test("posts: fields, sort, filters, with, search, nested, delete", async () => {
  const author = await api.resource("users").insert({ name: "Grace", email: "grace@example.com" });
  const posts = api.resource("posts");
  for (const title of ["Rust ownership", "Rust traits", "Cooking pasta"]) {
    await posts.insert({ title, body: `About ${title}`, user_id: author.id, published: true });
  }
  await posts.insert({ title: "Draft rust", body: "not yet", user_id: author.id, published: false });

  const page = await posts
    .paginate()
    .fields("id", "title", "user_id")
    .sort("title", "desc")
    .where("user_id", author.id)
    .where((q) => q.whereLike("title", "Rust*").orWhere("title", "Cooking pasta"))
    .with("author");
  assert.deepEqual(
    page.data.map((p) => p.title),
    ["Rust traits", "Rust ownership", "Cooking pasta"],
  );
  assert.equal(page.data[0]?.body, undefined, "fields leaves body out");
  assert.equal(page.data[0]?.author?.name, "Grace");

  const found = await posts.search("rust").where("user_id", author.id);
  assert.deepEqual(found.data.map((p) => p.title).sort(), ["Rust ownership", "Rust traits"]);

  const nested = api.resource("users").item(author.id).resource("posts");
  await nested.insert({ title: "Nested post", body: "under its author", published: true });
  const mine = await nested.paginate();
  assert.equal(mine.pagination.total, 4);
  await fails(api.resource("users").item(999999).resource("posts").paginate(), 404, "item.not_found");

  const first = page.data[0]?.id ?? 0;
  await fails(posts.delete(first), 401, "auth.required");
  await admin.resource("posts").delete(first);
  await fails(posts.show(first), 404, "item.not_found");
  await admin.resource("posts").forceDelete(first);
});

test("bulk writes: all or none", async () => {
  const users = admin.resource("users");
  const imported = await users.bulkInsert([
    { email: "Bulk1@Example.com", name: "Bulk One" },
    { email: "bulk2@example.com", name: "Bulk Two" },
  ]);
  assert.deepEqual(
    imported.map((u) => u.email),
    ["bulk1@example.com", "bulk2@example.com"],
  );
  const error = await users.bulkInsert([{ email: "bulk3@example.com", name: "B" }, { email: "x", name: "Ok name" }]).catch((e: unknown) => e);
  assert.ok(error instanceof KervanError && error.code === "validation");
  assert.deepEqual(Object.keys(error.items ?? {}), ["0", "1"]);

  const posts = admin.resource("posts");
  const author = imported[0]?.id ?? 0;
  const a = await posts.insert({ title: "Bulk A", body: "..", user_id: author });
  const b = await posts.insert({ title: "Bulk B", body: "..", user_id: author });
  await fails(posts.bulkPatch([a.id, 999999], { published: true }), 404, "item.not_found");
  const published = await posts.bulkPatch([a.id, b.id], { published: true });
  assert.deepEqual(published.map((p) => p.published), [true, true]);
  assert.equal(await posts.bulkDelete([a.id, b.id]), 2);
  assert.equal(await posts.bulkForceDelete([a.id, b.id]), 2, "soft-deleted rows go for real");
  await fails(posts.bulkForceDelete([a.id]), 404, "item.not_found");
});

test("tags: upsert says created or updated", async () => {
  const tags = api.resource("tags");
  const first = await tags.upsert({ name: "rust" });
  const again = await tags.upsert({ name: "rust" });
  assert.deepEqual([first.created, again.created, again.data.id], [true, false, first.data.id]);
});

test("the server's refusals, language and custom routes", async () => {
  const loose = createClient({ baseURL, language: "tr" });
  await fails(loose.resource("posts").paginate().where("body", "x"), 400, "filter.not_allowed");
  await fails(loose.resource("posts").paginate().sort("body"), 400, "sort.not_allowed");
  await fails(loose.resource("users").paginate().withTrashed(), 400, "query.not_enabled");
  await fails(loose.resource("posts").paginate().perPage(1000), 400, "page.per_page");

  let language = "";
  const tr = createClient<Api>({
    baseURL,
    language: "tr",
    onResponse: (response) => {
      language = response.headers.get("Content-Language") ?? "";
    },
  });
  await assert.rejects(Promise.resolve(tr.resource("users").show(424242)), (e: unknown) => {
    assert.ok(isKervanError(e, "item.not_found"));
    return true;
  });
  assert.equal(language, "tr");

  assert.deepEqual(await api.request("GET", "health"), { status: "ok" });

  assert.throws(
    () => api.resource("posts").paginate().where("user_id", 1).orWhere("user_id", 2).where("title", "x"),
    KervanQueryError,
  );
});
