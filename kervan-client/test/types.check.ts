/**
 * Compile-time checks against the golden app's generated types (`golden/api.ts`). Run by
 * `npm run check` (tsc), never executed: each `@ts-expect-error` line must fail to compile.
 */

import type { Api } from "../../golden/api.ts";
import { createClient, type Page } from "../src/index.ts";

const api = createClient<Api>({ baseURL: "http://localhost:3000/api" });
const posts = api.resource("posts");

export async function allowed() {
  const page = await posts
    .paginate()
    .fields("id", "title")
    .sort("created_at", "desc")
    .with("author")
    .where("title", "like", "*rust*")
    .where("user_id", 7)
    .orWhere((q) => q.where("author.name", "Ada"))
    .whereIn("user_id" as never, [] as never) // `in` is not allowed: only `as never` passes
    .page(2, 20);
  const title: string | undefined = page.data[0]?.title;
  const author = page.data[0]?.author?.display_name;

  const found = await posts.search("rust").where("user_id", 7).sort("created_at");
  const parts = found.data[0]?._highlight.title?.[0]?.[0]?.text;

  const post = await posts.show(1).with("author");
  const id: number = post.id;

  const created = await posts.insert({ title: "Hello", body: "..", user_id: 1 });
  await posts.patch(created.id, { published: true });
  await posts.forceDelete(1);

  const imported = await api.resource("users").bulkInsert([{ email: "a@x.io", name: "Ada" }]);
  const importedEmail: string | undefined = imported[0]?.email;
  const published = await posts.bulkPatch([1, 2], { published: true });
  const flag: boolean | undefined = published[0]?.published;
  const deleted: number = await posts.bulkDelete([1, 2]);
  const purged: number = await posts.bulkForceDelete([1, 2]);
  const unpublished = await posts.where("user_id", 7).update({ published: false });
  const stillOne: boolean | undefined = unpublished[0]?.published;
  const removed: number = await posts.where("published", false).delete();

  const tag = await api.resource("tags").upsert({ name: "rust" });
  const created201: boolean = tag.created;

  const nested: Page<Api["users.posts"]["paginate"]["row"]> = await api.resource("users").item(1).resource("posts").paginate();
  await api.resource("users").item(1).resource("posts").insert({ title: "t", body: "b" });
  return [title, author, parts, id, created201, nested, importedEmail, flag, deleted, purged, stillOne, removed];
}

export async function refused() {
  // @ts-expect-error: there is no such resource
  api.resource("comments");
  // @ts-expect-error: `body` is not a field the endpoint allows in `?fields=`
  posts.paginate().fields("body");
  // @ts-expect-error: sorting by `user_id` is not allowed
  posts.paginate().sort("user_id");
  // @ts-expect-error: `>` is not allowed on title
  posts.paginate().where("title", ">", "a");
  // @ts-expect-error: user_id is a number
  posts.paginate().where("user_id", "7");
  // @ts-expect-error: not a filter field
  posts.paginate().where("body", "x");
  // @ts-expect-error: like is not allowed on user_id
  posts.paginate().whereLike("user_id", "*1*");
  // @ts-expect-error: whereNull needs a field that allows IS NULL
  posts.paginate().whereNull("title");
  // @ts-expect-error: posts has no list_all endpoint
  posts.all();
  // @ts-expect-error: soft-deleted rows are not opened on this endpoint
  posts.paginate().withTrashed();
  // @ts-expect-error: users has no upsert
  api.resource("users").upsert({});
  // @ts-expect-error: bulk_patch of posts may set only `published`
  posts.bulkPatch([1], { title: "x" });
  // @ts-expect-error: the ids are numbers
  posts.bulkDelete(["1"]);
  // @ts-expect-error: the ids are numbers
  posts.bulkForceDelete(["1"]);
  // @ts-expect-error: users has no bulk_force_delete
  api.resource("users").bulkForceDelete([1]);
  // @ts-expect-error: patch_where of posts may set only `published`
  posts.where("user_id", 7).update({ title: "x" });
  // @ts-expect-error: `title` is not a filter of patch_where / delete_where
  posts.where("title", "x").delete();
  // @ts-expect-error: users has no patch_where or delete_where
  api.resource("users").where("id", 1);
  // @ts-expect-error: posts has no bulk_insert
  posts.bulkInsert([]);
  // @ts-expect-error: every imported user needs an email
  api.resource("users").bulkInsert([{ name: "Ada" }]);
  // @ts-expect-error: show does not page
  posts.show(1).page(2);
  // @ts-expect-error: the id is a number
  posts.show("1");
  // @ts-expect-error: insert needs title, body and user_id
  await posts.insert({ title: "only a title" });
  // @ts-expect-error: users has no nested `tags`
  api.resource("users").item(1).resource("tags");
  // @ts-expect-error: `with` names a relation the endpoint has
  posts.show(1).with("comments");
}

/** Without generated types every name and value is accepted. */
export async function untyped() {
  const loose = createClient({ baseURL: "http://localhost:3000/api" });
  const page = await loose.resource("anything").paginate().where("x", ">", 1).withTrashed().fields("a");
  const name: unknown = page.data[0]?.name;
  await loose.resource("a").item("b").resource("c").all();
  return name;
}
