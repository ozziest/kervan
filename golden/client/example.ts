// How a web app uses the golden API through `kervan-client`. Type-checked by kervan-client's
// tests against `golden/api.ts`, which `kervan-client generate` writes from `golden/openapi.json`;
// the docs show these regions.

// docs:start client_setup
import { bearer, createClient, isKervanError } from "kervan-client";
import type { Api } from "../api.ts"; // npx kervan-client generate --url <document> --out api.ts

export const api = createClient<Api>({
  baseURL: "http://localhost:3000/api",
  language: "tr", // Accept-Language: error messages in Turkish
  timeoutMs: 10_000,
  headers: async () => ({ Authorization: `Bearer ${await currentToken()}` }),
});
// docs:end client_setup

/** The golden app signs browsers in with a session cookie (`src/auth.rs`). */
export async function signInWithCookie() {
  // docs:start client_cookie
  // The browser keeps the HttpOnly cookie; the client only sends it. No token code, no CSRF
  // header: the API checks the Origin of changing requests against its trusted origins.
  const web = createClient<Api>({ baseURL: "http://localhost:3000/api", credentials: "include" });
  await web.request("POST", "auth/login", { body: { email: "ada@example.com", password: "a long password" } });
  const me = await web.request<{ id: number; name: string }>("GET", "auth/me");
  await web.request("POST", "auth/logout");
  // docs:end client_cookie
  return me;
}

/** An API whose guard is `Guard::bearer(store).refresh(Refresh::rotating(..))` (a mobile app). */
export async function signInWithBearer(showSignIn: () => void) {
  // docs:start client_bearer
  const auth = bearer({
    refresh: "auth/refresh", // after the base URL
    storage: {
      get: () => JSON.parse(localStorage.getItem("tokens") ?? "null"),
      set: (tokens) => localStorage.setItem("tokens", JSON.stringify(tokens)),
    }, // in memory when left out
    onSignedOut: () => showSignIn(), // the refresh token was refused: sign in again
  });
  const app = createClient<Api>({ baseURL: "https://api.example.com/api", auth });

  const answer = await app.request("POST", "auth/login", { body: { email: "ada@example.com", password: ".." } });
  await auth.signIn(answer); // you hand the sign-in over; the client never picks it up by itself
  await app.resource("posts").paginate().page(1); // Authorization: Bearer <access token>
  // An expired token: one refresh (shared by requests that fail at the same time), then the
  // request once more.

  const kept = await auth.tokens();
  await app.request("POST", "auth/logout", { body: { refresh_token: kept?.refreshToken } });
  await auth.signOut(); // forgets the tokens here
  // docs:end client_bearer
}

async function currentToken(): Promise<string> {
  return "token";
}

export async function examples() {
  // docs:start client_read
  const page = await api
    .resource("posts")
    .paginate() // GET /api/posts
    .fields("id", "title", "user_id") // ?fields=   only columns the endpoint allows
    .sort("created_at", "desc") // ?sort=-created_at
    .where("user_id", 7) // ?q={"user_id":7,..}
    .where((q) => q.whereLike("title", "*rust*").orWhere("author.name", "Ada")) // a group
    .with("author") // ?with=author
    .page(2, 20); // ?page=2&per_page=20
  page.data[0]?.author?.display_name; // typed from the endpoint's view
  page.pagination.total;

  const post = await api.resource("posts").show(1).with("author"); // GET /api/posts/1?with=author
  const found = await api.resource("posts").search("rust ownership").page(1); // GET /api/posts/search?text=..
  // docs:end client_read

  // docs:start client_write
  const created = await api.resource("posts").insert({ title: "Hello", body: "..", user_id: 7, published: true }); // 201
  await api.resource("posts").patch(created.id, { title: "Hello again" }); // PATCH /api/posts/{id}
  const tag = await api.resource("tags").upsert({ name: "rust" }); // PUT /api/tags
  tag.created; // true: 201, false: 200 (it existed)
  const mine = await api.resource("users").item(7).resource("posts").paginate(); // GET /api/users/7/posts
  await api.request("GET", "health"); // a custom route
  // docs:end client_write

  // docs:start client_nested
  // POST /api/posts with `tags`: the post and its tag links in one request, one transaction.
  const tagged = await api.resource("posts").insert({ title: "Tagged", body: "..", user_id: 7, tags: [1, 2] });
  tagged.tags?.map((t) => t.name); // the linked tags, typed; absent when the body did not send `tags`
  // docs:end client_nested

  // docs:start client_bulk
  // One request, one transaction, all or none (the routes are admin-only in the golden app).
  const users = await api.resource("users").bulkInsert([
    { email: "ada@example.com", name: "Ada" },
    { email: "grace@example.com", name: "Grace" },
  ]); // POST /api/users/bulk → the rows, in order
  await api.resource("posts").bulkPatch([1, 2], { published: true }); // PATCH /api/posts/bulk → the rows
  const deleted = await api.resource("posts").bulkDelete([1, 2]); // DELETE /api/posts/bulk → 2 (soft)
  await api.resource("posts").bulkForceDelete([1, 2]); // DELETE /api/posts/bulk/force → 2, for real
  try {
    await api.resource("users").bulkInsert([{ email: "x@example.com", name: "X" }]);
  } catch (error) {
    if (isKervanError(error, "validation")) {
      error.items?.["0"]?.name?.[0]?.code; // "min.chars": item 0, field name; nothing was written
    } else if (isKervanError(error, "item.not_found")) {
      error.params["missing"]; // bulkPatch, bulkDelete, bulkForceDelete: the ids that were not found
    }
  }
  // docs:end client_bulk

  // docs:start client_where
  // The rows a filter matches: the same `where` methods as a read, then `.update` or `.delete`.
  const unpublished = await api
    .resource("posts")
    .where("user_id", 7)
    .update({ published: false }); // PATCH /api/posts?q={"user_id":7} → the rows
  const removed = await api
    .resource("posts")
    .where("published", false)
    .delete(); // DELETE /api/posts?q={"published":false} → how many (soft)
  // More matching rows than the endpoint's max_items: `bulk.too_many`, nothing written.
  // docs:end client_where

  // docs:start client_errors
  try {
    await api.resource("users").insert({ name: "A", email: "not an email" });
  } catch (error) {
    if (isKervanError(error, "validation")) {
      error.errors?.email?.[0]?.code; // "email"
    } else if (isKervanError(error)) {
      error.status; // 404, 429 (error.retryAfter), 0 for client.network / client.timeout
    }
  }
  // docs:end client_errors

  // docs:start client_policy
  // `GET /users/{id}` has `.can([Action::Update])`: each answer says whether the caller may edit it.
  const user = await api.resource("users").show(7); // GET /api/users/7
  const showEditButton: boolean = user._can.update;
  try {
    await api.resource("users").patch(7, { name: "Ada L." }); // PATCH /api/users/7
  } catch (error) {
    if (isKervanError(error, "authorization.denied")) {
      error.params["reason"]; // "user.not_self": the policy refused; `params.action`, `params.column`
    }
  }
  // docs:end client_policy
  return [post, found, mine, users, deleted, showEditButton];
}
