import assert from "node:assert/strict";
import { test } from "node:test";

import { bearer, createClient, KervanError, type TokenStorage, type Tokens } from "../src/index.ts";
import { fakeFetch, type Reply } from "./fake.ts";

const expired: Reply = { status: 401, body: { code: "auth.expired", message: "The access token has expired." } };
const required: Reply = { status: 401, body: { code: "auth.required", message: "Sign in first." } };
const reused: Reply = {
  status: 401,
  body: { code: "auth.refresh_reused", message: "The refresh token was already used. Sign in again." },
};
const fresh = (n: number): Reply => ({
  status: 200,
  body: { token_type: "Bearer", access_token: `access-${n}`, expires_in: 3600, refresh_token: `refresh-${n}` },
});

const signedIn = async (options: Parameters<typeof bearer>[0] = { refresh: "auth/refresh" }) => {
  const auth = bearer(options);
  await auth.signIn({ access_token: "access-0", refresh_token: "refresh-0" });
  return auth;
};

test("sends the access token; none before signIn and after signOut", async () => {
  const { fetch, calls } = fakeFetch({ status: 200, body: {} }, { status: 200, body: {} }, { status: 200, body: {} });
  const auth = bearer();
  const api = createClient({ baseURL: "http://x/api", fetch, auth });
  await api.request("GET", "a");
  await auth.signIn({ access_token: "abc", refresh_token: "r", expires_in: 60 });
  await api.request("GET", "a");
  await auth.signOut();
  await api.request("GET", "a");
  assert.deepEqual(
    calls.map((c) => c.headers["Authorization"]),
    [undefined, "Bearer abc", undefined],
  );
});

test("expired: one refresh with the refresh token, then the request once more", async () => {
  const { fetch, calls } = fakeFetch(expired, fresh(1), { status: 200, body: { ok: true } });
  const auth = await signedIn();
  const api = createClient({ baseURL: "http://x/api", fetch, auth });
  assert.deepEqual(await api.request("GET", "posts"), { ok: true });

  assert.deepEqual(
    calls.map((c) => `${c.method} ${c.url} ${c.headers["Authorization"] ?? "-"}`),
    [
      "GET http://x/api/posts Bearer access-0",
      "POST http://x/api/auth/refresh -", // never with the expired access token
      "GET http://x/api/posts Bearer access-1",
    ],
  );
  assert.deepEqual(JSON.parse(String(calls[1]?.body)), { refresh_token: "refresh-0" });
  assert.deepEqual(await auth.tokens(), { accessToken: "access-1", refreshToken: "refresh-1" });
});

test("an opaque bearer token that expired answers auth.required: refreshed too", async () => {
  const { fetch, calls } = fakeFetch(required, fresh(1), { status: 200, body: {} });
  const api = createClient({ baseURL: "http://x", fetch, auth: await signedIn() });
  await api.request("GET", "a");
  assert.equal(calls.length, 3);
});

test("requests that fail at once wait for one refresh", async () => {
  let release = () => {};
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  const slowRefresh: Reply = async () => {
    await gate;
    return new Response(JSON.stringify((fresh(1) as { body: unknown }).body), { status: 200 });
  };
  const { fetch, calls } = fakeFetch(expired, expired, expired, slowRefresh, { status: 200 }, { status: 200 }, {
    status: 200,
  });
  const api = createClient({ baseURL: "http://x", fetch, auth: await signedIn() });
  const all = Promise.all([api.request("GET", "a"), api.request("GET", "b"), api.request("GET", "c")]);
  setTimeout(release, 10);
  await all;
  assert.equal(calls.filter((c) => c.url.endsWith("/auth/refresh")).length, 1);
  assert.deepEqual(
    calls.slice(4).map((c) => c.headers["Authorization"]),
    ["Bearer access-1", "Bearer access-1", "Bearer access-1"],
  );
});

test("a 401 to an older token after a refresh: sent again without refreshing", async () => {
  const kept: { tokens: Tokens | null } = { tokens: { accessToken: "access-0", refreshToken: "refresh-0" } };
  const storage: TokenStorage = { get: () => kept.tokens, set: (t) => void (kept.tokens = t) };
  const late: Reply = async () => {
    kept.tokens = { accessToken: "access-1", refreshToken: "refresh-1" }; // another tab refreshed
    return new Response(JSON.stringify((expired as { body: unknown }).body), { status: 401 });
  };
  const { fetch, calls } = fakeFetch(late, { status: 200, body: {} });
  const api = createClient({ baseURL: "http://x", fetch, auth: bearer({ refresh: "auth/refresh", storage }) });
  await api.request("GET", "a");
  assert.deepEqual(
    calls.map((c) => c.headers["Authorization"]),
    ["Bearer access-0", "Bearer access-1"],
  );
});

test("refresh refused: tokens removed, onSignedOut, the request's own error thrown", async () => {
  const { fetch } = fakeFetch(expired, reused);
  const ended: string[] = [];
  const errors: string[] = [];
  const auth = await signedIn({ refresh: "auth/refresh", onSignedOut: (e) => void ended.push(e.code) });
  const api = createClient({
    baseURL: "http://x",
    fetch,
    auth,
    onError: (e) => void errors.push((e as KervanError).code),
  });
  await assert.rejects(api.request("GET", "a"), (e: unknown) => e instanceof KervanError && e.code === "auth.expired");
  assert.deepEqual(ended, ["auth.refresh_reused"]);
  assert.deepEqual(errors, ["auth.expired"], "onError runs once, for the error the caller gets");
  assert.equal(await auth.tokens(), null);
});

test("no second refresh when the request fails again; other errors are not refreshed", async () => {
  const { fetch, calls } = fakeFetch(expired, fresh(1), expired, {
    status: 403,
    body: { code: "auth.csrf", message: "no" },
  });
  const api = createClient({ baseURL: "http://x", fetch, auth: await signedIn() });
  await assert.rejects(api.request("GET", "a"), (e: unknown) => e instanceof KervanError && e.code === "auth.expired");
  assert.equal(calls.length, 3);
  await assert.rejects(api.request("POST", "a"), (e: unknown) => e instanceof KervanError && e.code === "auth.csrf");
  assert.equal(calls.length, 4);
});

test("without refresh, an expired token signs out", async () => {
  const { fetch } = fakeFetch(expired);
  const ended: string[] = [];
  const auth = await signedIn({ onSignedOut: (e) => void ended.push(e.code) });
  const api = createClient({ baseURL: "http://x", fetch, auth });
  await assert.rejects(api.request("GET", "a"));
  assert.deepEqual(ended, ["auth.expired"]);
  assert.equal(await auth.tokens(), null);
});

test("refresh token in a cookie: an empty refresh body, the cookie sent by fetch", async () => {
  const { fetch, calls } = fakeFetch(
    expired,
    { status: 200, body: { token_type: "Bearer", access_token: "access-1", expires_in: 900 } },
    { status: 200, body: {} },
  );
  const auth = bearer({ refresh: "auth/refresh" });
  await auth.signIn({ access_token: "access-0", expires_in: 900 });
  const api = createClient({ baseURL: "http://x", fetch, auth, credentials: "include" });
  await api.request("GET", "a");
  assert.equal(calls[1]?.body, undefined);
  assert.deepEqual(await auth.tokens(), { accessToken: "access-1", refreshToken: undefined });
});

test("a reusable refresh token is kept when the refresh answer has none", async () => {
  const { fetch } = fakeFetch(expired, { status: 200, body: { access_token: "access-1" } }, { status: 200 });
  const auth = await signedIn();
  await createClient({ baseURL: "http://x", fetch, auth }).request("GET", "a");
  assert.deepEqual(await auth.tokens(), { accessToken: "access-1", refreshToken: "refresh-0" });
});

test("a refresh without an answer keeps the tokens and throws the network error", async () => {
  const { fetch } = fakeFetch(expired, () => Promise.reject(new TypeError("fetch failed")));
  const auth = await signedIn();
  const api = createClient({ baseURL: "http://x", fetch, auth });
  await assert.rejects(api.request("GET", "a"), (e: unknown) => e instanceof KervanError && e.code === "client.network");
  assert.deepEqual(await auth.tokens(), { accessToken: "access-0", refreshToken: "refresh-0" });
});

test("a header you set yourself wins, and is never refreshed", async () => {
  const { fetch, calls } = fakeFetch(expired);
  const api = createClient({ baseURL: "http://x", fetch, auth: await signedIn() });
  await assert.rejects(api.request("GET", "a", { headers: { Authorization: "Bearer admin" } }));
  assert.equal(calls.length, 1);
  assert.equal(calls[0]?.headers["Authorization"], "Bearer admin");
});

test("signIn refuses an answer without an access token", async () => {
  await assert.rejects(bearer().signIn({ expires_in: 60 }), TypeError);
});
