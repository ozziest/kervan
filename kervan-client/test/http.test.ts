import assert from "node:assert/strict";
import { test } from "node:test";

import { createClient, isKervanError, KervanError } from "../src/index.ts";
import { fakeFetch } from "./fake.ts";

const rejectsWith = async (pending: PromiseLike<unknown>, check: (e: KervanError) => void) => {
  await assert.rejects(Promise.resolve(pending), (e: unknown) => {
    assert.ok(e instanceof KervanError, `not a KervanError: ${String(e)}`);
    check(e);
    return true;
  });
};

test("an error answer is a KervanError with the server's code", async () => {
  const { fetch } = fakeFetch({
    status: 400,
    body: {
      code: "validation",
      message: "The form is not valid.",
      params: {},
      errors: { name: [{ code: "required", params: {}, message: "name is required." }] },
    },
  });
  const users = createClient({ baseURL: "http://x/api", fetch }).resource("users");
  await rejectsWith(users.insert({}), (e) => {
    assert.equal(e.status, 400);
    assert.equal(e.code, "validation");
    assert.equal(e.errors?.name?.[0]?.code, "required");
    assert.ok(isKervanError(e, "validation"));
    assert.ok(!isKervanError(e, "item.not_found"));
  });
});

test("429 reads Retry-After", async () => {
  const { fetch } = fakeFetch({
    status: 429,
    headers: { "Retry-After": "12" },
    body: { code: "rate_limit.exceeded", message: "Too many requests.", params: { retry_after: 12 } },
  });
  await rejectsWith(createClient({ baseURL: "http://x", fetch }).resource("a").show(1), (e) => {
    assert.equal(e.retryAfter, 12);
    assert.equal(e.params.retry_after, 12);
  });
});

test("an error body that is not Kervan's, a 2xx that is not JSON, no server", async () => {
  const { fetch } = fakeFetch(
    { status: 502, body: "<html>Bad gateway</html>" },
    { status: 200, body: "not json" },
    () => Promise.reject(new TypeError("fetch failed")),
  );
  const a = createClient({ baseURL: "http://x", fetch }).resource("a");
  await rejectsWith(a.show(1), (e) => assert.deepEqual([e.status, e.code], [502, "client.unexpected_response"]));
  await rejectsWith(a.show(1), (e) => assert.equal(e.code, "client.invalid_json"));
  await rejectsWith(a.show(1), (e) => {
    assert.deepEqual([e.status, e.code], [0, "client.network"]);
    assert.ok(e.cause instanceof TypeError);
  });
});

/** A fetch that answers only when its signal aborts. */
const hanging: typeof fetch = (_input, init) =>
  new Promise((_resolve, reject) => {
    if (init?.signal?.aborted) reject(init.signal.reason); // as fetch does
    init?.signal?.addEventListener("abort", () => reject(init.signal?.reason));
  });

test("timeoutMs: client.timeout; your own signal: its reason", async () => {
  const api = createClient({ baseURL: "http://x", fetch: hanging, timeoutMs: 20 });
  await rejectsWith(api.resource("a").show(1), (e) => assert.equal(e.code, "client.timeout"));

  const controller = new AbortController();
  const query = api.resource("a").paginate().options({ signal: controller.signal, timeoutMs: 5000 });
  const sent = query.send();
  controller.abort(new Error("left the page"));
  await assert.rejects(sent, /left the page/);
});

test("headers: shared, from a function, language, per call", async () => {
  const { fetch, calls } = fakeFetch({ status: 200, body: {} }, { status: 200, body: {} });
  let n = 0;
  const api = createClient({
    baseURL: "http://x",
    fetch,
    language: "tr",
    headers: async () => ({ Authorization: `Bearer t${++n}` }),
  });
  await api.resource("a").show(1);
  await api.resource("a").show(1).options({ headers: { "Accept-Language": "en", "X-Trace": "1" } });
  assert.deepEqual(calls[0]?.headers, { Accept: "application/json", "Accept-Language": "tr", Authorization: "Bearer t1" });
  assert.deepEqual(calls[1]?.headers, {
    Accept: "application/json",
    "Accept-Language": "en",
    Authorization: "Bearer t2",
    "X-Trace": "1",
  });
});

test("hooks: onRequest changes the request, onResponse sees answers, onError sees failures", async () => {
  const { fetch, calls } = fakeFetch(
    { status: 200, body: {}, headers: { "Content-Language": "tr" } },
    { status: 401, body: { code: "auth.required", message: "Login required", params: {} } },
  );
  const seen: string[] = [];
  const api = createClient({
    baseURL: "http://x",
    fetch,
    onRequest: [
      async (r) => ({ ...r, headers: { ...r.headers, "X-A": "1" } }),
      (r) => ({ ...r, url: `${r.url}?via=hook` }),
    ],
    onResponse: (res) => {
      seen.push(`${res.status} ${res.headers.get("Content-Language") ?? "-"}`);
    },
    onError: (e) => {
      seen.push(`error ${(e as KervanError).code}`);
    },
  });
  await api.resource("a").show(1);
  await assert.rejects(api.resource("a").show(2).send());
  assert.equal(calls[0]?.url, "http://x/a/1?via=hook");
  assert.equal(calls[0]?.headers["X-A"], "1");
  assert.deepEqual(seen, ["200 tr", "401 -", "error auth.required"]);
});

test("credentials are passed to fetch", async () => {
  let credentials: RequestCredentials | undefined;
  const fetch: typeof globalThis.fetch = async (_i, init) => {
    credentials = init?.credentials;
    return new Response("{}");
  };
  await createClient({ baseURL: "http://x", fetch, credentials: "include" }).resource("a").show(1);
  assert.equal(credentials, "include");
});
