import assert from "node:assert/strict";
import { test } from "node:test";

import { createClient, etagOf, KervanError } from "../src/index.ts";
import { fakeFetch } from "./fake.ts";

const page = { data: [{ id: 1 }], pagination: { total: 1, lastPage: 1, perPage: 10, currentPage: 1, from: 0, to: 1 } };

test("each endpoint has its method and URL", async () => {
  const { fetch, calls } = fakeFetch(
    { status: 200, body: page },
    { status: 200, body: page },
    { status: 200, body: [] },
    { status: 200, body: { id: 7 } },
    { status: 201, body: { id: 8 } },
    { status: 200, body: { id: 7 } },
    { status: 200, body: { id: 7 } },
    { status: 204 },
    { status: 204 },
  );
  const users = createClient({ baseURL: "http://x/api/", fetch }).resource("users");
  assert.deepEqual(await users.paginate(), page);
  await users.search("ada lovelace").page(2);
  assert.deepEqual(await users.all(), []);
  assert.deepEqual(await users.show(7), { id: 7 });
  assert.deepEqual(await users.insert({ name: "Ada" }), { id: 8 });
  await users.update(7, { name: "Ada" });
  await users.patch(7, { name: "Ada" });
  assert.equal(await users.delete(7), undefined);
  assert.equal(await users.forceDelete(7), undefined);
  assert.deepEqual(
    calls.map((c) => `${c.method} ${c.url}`),
    [
      "GET http://x/api/users",
      "GET http://x/api/users/search?text=ada+lovelace&page=2",
      "GET http://x/api/users/all",
      "GET http://x/api/users/7",
      "POST http://x/api/users",
      "PUT http://x/api/users/7",
      "PATCH http://x/api/users/7",
      "DELETE http://x/api/users/7",
      "DELETE http://x/api/users/7/force",
    ],
  );
  assert.equal(calls[4]?.body, '{"name":"Ada"}');
  assert.equal(calls[4]?.headers["Content-Type"], "application/json");
  assert.equal(calls[0]?.headers["Content-Type"], undefined, "no body, no Content-Type (no CORS preflight)");
});

test("bulk writes: one request, the rows or the count back", async () => {
  const { fetch, calls } = fakeFetch(
    { status: 201, body: { data: [{ id: 1 }, { id: 2 }] } },
    { status: 200, body: { data: [{ id: 2 }, { id: 1 }] } },
    { status: 200, body: { deleted: 2 } },
    { status: 200, body: { deleted: 2 } },
    {
      status: 400,
      body: {
        code: "validation",
        message: "The request has invalid items.",
        params: {},
        items: { "1": { name: [{ code: "required", params: {}, message: "The name is required." }] } },
      },
    },
  );
  const users = createClient({ baseURL: "http://x/api", fetch }).resource("users");
  assert.deepEqual(await users.bulkInsert([{ name: "Ada" }, { name: "Grace" }]), [{ id: 1 }, { id: 2 }]);
  assert.deepEqual(await users.bulkPatch([2, 1], { active: false }), [{ id: 2 }, { id: 1 }]);
  assert.equal(await users.bulkDelete([1, 2]), 2);
  assert.equal(await users.bulkForceDelete([1, 2]), 2);
  const error = await users.bulkInsert([{ name: "Ada" }, {}]).catch((e: unknown) => e);
  assert.ok(error instanceof KervanError);
  assert.equal(error.items?.["1"]?.["name"]?.[0]?.code, "required");
  assert.deepEqual(
    calls.map((c) => `${c.method} ${c.url} ${c.body}`),
    [
      'POST http://x/api/users/bulk {"items":[{"name":"Ada"},{"name":"Grace"}]}',
      'PATCH http://x/api/users/bulk {"ids":[2,1],"set":{"active":false}}',
      'DELETE http://x/api/users/bulk {"ids":[1,2]}',
      'DELETE http://x/api/users/bulk/force {"ids":[1,2]}',
      'POST http://x/api/users/bulk {"items":[{"name":"Ada"},{}]}',
    ],
  );
});

test("a filtered write sends the filter as q", async () => {
  const { fetch, calls } = fakeFetch({ status: 200, body: { data: [{ id: 3 }] } }, { status: 200, body: { deleted: 2 } });
  const posts = createClient({ baseURL: "http://x/api", fetch }).resource("posts");
  assert.deepEqual(await posts.where("user_id", 7).update({ published: false }), [{ id: 3 }]);
  assert.equal(await posts.where("published", false).orWhere("user_id", 7).delete(), 2);
  assert.deepEqual(
    calls.map((c) => `${c.method} ${decodeURIComponent(c.url)} ${c.body}`),
    [
      'PATCH http://x/api/posts?q={"user_id":7} {"published":false}',
      'DELETE http://x/api/posts?q={"published":false,"$or.user_id":7} undefined',
    ],
  );
});

test("upsert says whether the row was created", async () => {
  const { fetch, calls } = fakeFetch({ status: 201, body: { id: 1 } }, { status: 200, body: { id: 1 } });
  const tags = createClient({ baseURL: "http://x/api", fetch }).resource("tags");
  assert.deepEqual(await tags.upsert({ name: "rust" }), { data: { id: 1 }, created: true });
  assert.deepEqual(await tags.upsert({ name: "rust" }), { data: { id: 1 }, created: false });
  assert.equal(calls[0]?.method, "PUT");
  assert.equal(calls[0]?.url, "http://x/api/tags");
});

test("nested resources: item(id).resource(name); segments are encoded", async () => {
  const { fetch, calls } = fakeFetch({ status: 200, body: page }, { status: 201, body: {} });
  const api = createClient({ baseURL: "http://x/api", fetch });
  await api.resource("users").item(7).resource("posts").paginate();
  await api.resource("users").item("a/b c").resource("posts").insert({ title: "t" });
  assert.equal(calls[0]?.url, "http://x/api/users/7/posts");
  assert.equal(calls[1]?.url, "http://x/api/users/a%2Fb%20c/posts");
});

test("query parameters in the server's syntax", async () => {
  const { fetch, calls } = fakeFetch();
  const posts = createClient({ baseURL: "http://x/api", fetch }).resource("posts");
  await posts
    .paginate()
    .fields("id", "title")
    .sort("created_at", "desc")
    .sort("title")
    .with("author{name}", "comments")
    .withTrashed()
    .where("published", true)
    .page(3, 20);
  const url = new URL(calls[0]?.url ?? "");
  assert.deepEqual(Object.fromEntries(url.searchParams), {
    page: "3",
    per_page: "20",
    fields: "id,title",
    sort: "-created_at,title",
    q: '{"published":true}',
    with: "author{name},comments",
    trashed: "true",
  });
});

test("a query does not change: each method returns a new one", async () => {
  const { fetch, calls } = fakeFetch();
  const posts = createClient({ baseURL: "http://x/api", fetch }).resource("posts");
  const base = posts.paginate().where("published", true);
  const first = base.page(1);
  const second = base.page(2).sort("title");
  await first;
  await second;
  await first;
  assert.deepEqual(
    calls.map((c) => new URL(c.url).search),
    [
      "?page=1&q=%7B%22published%22%3Atrue%7D",
      "?page=2&sort=title&q=%7B%22published%22%3Atrue%7D",
      "?page=1&q=%7B%22published%22%3Atrue%7D",
    ],
  );
  assert.equal(base.params().toString(), "q=%7B%22published%22%3Atrue%7D");
});

test("a query is sent only when awaited or sent", async () => {
  const { fetch, calls } = fakeFetch();
  const posts = createClient({ baseURL: "http://x/api", fetch }).resource("posts");
  const query = posts.paginate().where("a", 1);
  assert.equal(calls.length, 0);
  await query.send();
  assert.equal(calls.length, 1);
});

test("custom routes through request()", async () => {
  const { fetch, calls } = fakeFetch({ status: 200, body: { ok: true } }, { status: 201, body: { id: 1 } });
  const api = createClient({ baseURL: "http://x/api", fetch });
  assert.deepEqual(await api.request("GET", "/posts/stats", { query: { from: 2024, all: true } }), { ok: true });
  const form = new FormData();
  form.set("file", new Blob(["x"]), "a.png");
  await api.request("POST", "uploads", { body: form });
  assert.equal(calls[0]?.url, "http://x/api/posts/stats?from=2024&all=true");
  assert.equal(calls[1]?.body, form);
  assert.equal(calls[1]?.headers["Content-Type"], undefined, "fetch writes the multipart boundary");
});

test("page and sort arguments are checked", () => {
  const posts = createClient({ baseURL: "http://x/api" }).resource("posts");
  assert.throws(() => posts.paginate().page(0));
  assert.throws(() => posts.paginate().perPage(1.5));
  assert.throws(() => posts.paginate().sort("a", "DESC" as never));
  assert.throws(() => createClient({ baseURL: "" }));
});

test("cursor pages: after, before, last, and pages() both ways", async () => {
  const at = (next: string | null, previous: string | null, id: number) => ({
    status: 200,
    body: {
      data: [{ id }],
      pagination: { perPage: 1, next, previous, hasNext: next !== null, hasPrevious: previous !== null },
    },
  });
  const { fetch, calls } = fakeFetch(
    at("c1", null, 1),
    at("c2", "c1", 2),
    at(null, "c2", 3),
    at(null, "c2", 3),
    at("c2", "c1", 2),
    at("c1", null, 1),
    at("c9", "c8", 9),
  );
  const posts = createClient({ baseURL: "http://x/api", fetch }).resource("posts");
  const forward: number[] = [];
  for await (const page of posts.cursor().perPage(1).sort("title", "desc").pages()) {
    forward.push(...page.data.map((r) => r["id"]));
  }
  const backward: number[] = [];
  for await (const page of posts.cursor().perPage(1).pages("backward")) {
    backward.unshift(...page.data.map((r) => r["id"]));
  }
  assert.deepEqual(forward, [1, 2, 3]);
  assert.deepEqual(backward, [1, 2, 3]);
  await posts.cursor().after("c8").before("c9");
  assert.deepEqual(
    calls.map((c) => c.url),
    [
      "http://x/api/posts?per_page=1&sort=-title",
      "http://x/api/posts?per_page=1&after=c1&sort=-title",
      "http://x/api/posts?per_page=1&after=c2&sort=-title",
      "http://x/api/posts?per_page=1&last=true",
      "http://x/api/posts?per_page=1&before=c2",
      "http://x/api/posts?per_page=1&before=c1",
      "http://x/api/posts?before=c9",
    ],
  );
});

test("etagOf reads the ETag of a row; ifMatch sends it back", async () => {
  const { fetch, calls } = fakeFetch(
    { status: 200, body: { id: 7 }, headers: { etag: '"v1"' } },
    { status: 200, body: { id: 7 }, headers: { etag: '"v2"' } },
    { status: 204 },
  );
  const posts = createClient({ baseURL: "http://x/api", fetch }).resource("posts");
  const post = await posts.show(7);
  assert.equal(etagOf(post), '"v1"');
  const patched = await posts.patch(7, { title: "b" }, { ifMatch: etagOf(post) });
  assert.equal(etagOf(patched), '"v2"');
  await posts.delete(7, { ifMatch: etagOf(patched) });
  assert.equal(calls[1]?.headers["If-Match"], '"v1"');
  assert.equal(calls[2]?.headers["If-Match"], '"v2"');
  assert.equal(calls[0]?.headers["If-Match"], undefined);
  assert.equal(etagOf({ id: 1 }), undefined);
});
