/**
 * A resource (`users`) or a nested one (`users/7/posts`): one method per endpoint. With generated
 * types only the endpoints the API has exist, with their own rows, bodies, fields and filters.
 */

import type { ClientConfig, RequestOptions } from "./config.ts";
import { remember } from "./etag.ts";
import { type Answer, send } from "./http.ts";
import { type FilteredSender, FilteredWrite, STARTERS } from "./filtered.ts";
import { CursorQuery, PageQuery, Query, type Runner } from "./query.ts";
import type {
  ChildNames,
  CursorPage,
  FilterSpec,
  IdOf,
  Page,
  ReadSpec,
  SpecOf,
  Upserted,
  WriteSpec,
} from "./spec.ts";

type Segments = readonly (string | number)[];

type ReadOf<S, E extends string> = S extends { [P in E]: infer R extends ReadSpec } ? R : never;
type WriteOf<S, E extends string> = S extends { [P in E]: infer W extends WriteSpec } ? W : never;

/** A write body: the endpoint's fillable columns, or `FormData` for multipart (files). */
export type Body<W extends WriteSpec> = W["body"] | FormData;

type Endpoints<A, K extends string, S = SpecOf<A, K>> = (S extends { paginate: ReadSpec }
  ? {
      /** `GET /{path}`: a page of rows. Chain fields, sort, where, with and page, then await. */
      paginate(): PageQuery<ReadOf<S, "paginate">, Page<ReadOf<S, "paginate">["row"]>>;
    }
  : {}) &
  (S extends { cursor: ReadSpec }
    ? {
        /** `GET /{path}` with cursor pages: chain after, before or last, or walk them with `pages()`. */
        cursor(): CursorQuery<ReadOf<S, "cursor">, CursorPage<ReadOf<S, "cursor">["row"]>>;
      }
    : {}) &
  (S extends { search: ReadSpec }
    ? {
        /** `GET /{path}/search?text=`: a page of matching rows, best match first. */
        search(text: string): PageQuery<ReadOf<S, "search">, Page<ReadOf<S, "search">["row"]>>;
      }
    : {}) &
  (S extends { all: ReadSpec }
    ? {
        /** `GET /{path}/all`: every row, no pages. */
        all(): Query<ReadOf<S, "all">, ReadOf<S, "all">["row"][]>;
      }
    : {}) &
  (S extends { show: ReadSpec }
    ? {
        /** `GET /{path}/{id}`: one row; `404 item.not_found` when there is none. */
        show(id: IdOf<S>): Query<ReadOf<S, "show">, ReadOf<S, "show">["row"]>;
      }
    : {}) &
  (S extends { insert: WriteSpec }
    ? {
        /** `POST /{path}`: the created row (201). */
        insert(body: Body<WriteOf<S, "insert">>, options?: RequestOptions): Promise<WriteOf<S, "insert">["row"]>;
      }
    : {}) &
  (S extends { upsert: WriteSpec }
    ? {
        /** `PUT /{path}`: creates the row (201) or updates the one with the same conflict columns (200). */
        upsert(
          body: Body<WriteOf<S, "upsert">>,
          options?: RequestOptions,
        ): Promise<Upserted<WriteOf<S, "upsert">["row"]>>;
      }
    : {}) &
  (S extends { update: WriteSpec }
    ? {
        /** `PUT /{path}/{id}`: the updated row. */
        update(
          id: IdOf<S>,
          body: Body<WriteOf<S, "update">>,
          options?: RequestOptions,
        ): Promise<WriteOf<S, "update">["row"]>;
      }
    : {}) &
  (S extends { patch: WriteSpec }
    ? {
        /** `PATCH /{path}/{id}`: changes only the columns sent. */
        patch(
          id: IdOf<S>,
          body: Partial<Body<WriteOf<S, "patch">>>,
          options?: RequestOptions,
        ): Promise<WriteOf<S, "patch">["row"]>;
      }
    : {}) &
  (S extends { delete: true }
    ? {
        /** `DELETE /{path}/{id}` (a soft delete when the resource soft-deletes). */
        delete(id: IdOf<S>, options?: RequestOptions): Promise<void>;
      }
    : {}) &
  (S extends { forceDelete: true }
    ? {
        /** `DELETE /{path}/{id}/force`: deletes a soft-deletable row for real. */
        forceDelete(id: IdOf<S>, options?: RequestOptions): Promise<void>;
      }
    : {}) &
  (S extends { bulkInsert: WriteSpec }
    ? {
        /** `POST /{path}/bulk`: creates every item in one transaction, all or none; the rows in order. */
        bulkInsert(
          items: readonly WriteOf<S, "bulkInsert">["body"][],
          options?: RequestOptions,
        ): Promise<WriteOf<S, "bulkInsert">["row"][]>;
      }
    : {}) &
  (S extends { bulkPatch: WriteSpec }
    ? {
        /** `PATCH /{path}/bulk`: writes `set` to every row of `ids`, all or none; the rows in the order of `ids`. */
        bulkPatch(
          ids: readonly IdOf<S>[],
          set: Partial<WriteOf<S, "bulkPatch">["body"]>,
          options?: RequestOptions,
        ): Promise<WriteOf<S, "bulkPatch">["row"][]>;
      }
    : {}) &
  (S extends { bulkDelete: true }
    ? {
        /** `DELETE /{path}/bulk`: deletes (or soft-deletes) every row of `ids`, all or none; how many. */
        bulkDelete(ids: readonly IdOf<S>[], options?: RequestOptions): Promise<number>;
      }
    : {}) &
  (S extends { bulkForceDelete: true }
    ? {
        /** `DELETE /{path}/bulk/force`: deletes every row of `ids` for real, soft-deleted or not,
         * all or none; how many. */
        bulkForceDelete(ids: readonly IdOf<S>[], options?: RequestOptions): Promise<number>;
      }
    : {});

type FilterOf<S> = S extends { patchWhere: { filter: infer A extends FilterSpec } }
  ? S extends { deleteWhere: { filter: infer B extends FilterSpec } }
    ? A & B
    : A
  : S extends { deleteWhere: { filter: infer B extends FilterSpec } }
    ? B
    : never;

type PatchWhereOf<S> = S extends { patchWhere: infer P extends WriteSpec } ? P : never;
type DeleteWhereOf<S> = S extends { deleteWhere: unknown } ? true : never;

/** `patch_where` / `delete_where`: start with a `where` method, end with `.update(..)` or `.delete()`. */
type Filtered<S> = [FilterOf<S>] extends [never]
  ? {}
  : Omit<FilteredWrite<FilterOf<S>, PatchWhereOf<S>, DeleteWhereOf<S>>, "update" | "delete" | "nodes" | "params">;

/** One item of a resource, as a parent: `api.resource("users").item(7).resource("posts")`. */
export interface Item<A, K extends string> {
  resource<C extends ChildNames<A, K>>(name: C): Resource<A, `${K}.${C}`>;
}

export type Resource<A, K extends string> = Endpoints<A, K> &
  Filtered<SpecOf<A, K>> & {
  /** The item `id` as a parent of nested resources. */
  item(id: string | number): Item<A, K>;
};

/** Builds the untyped object behind `Resource`; the type above decides what callers see. */
export function resource<A, K extends string>(config: ClientConfig, path: Segments): Resource<A, K> {
  // The row of an answer, with its `ETag` remembered for `etagOf`.
  const row = (a: Answer) => {
    remember(a.data, a.response);
    return a.data;
  };
  const read = (segments: Segments) => (params: URLSearchParams, options: RequestOptions | undefined) =>
    send(config, { method: "GET", segments, query: params, options }).then(row);
  const write = (method: "POST" | "PUT" | "PATCH", segments: Segments, body: unknown, options?: RequestOptions) =>
    send(config, { method, segments, body, options });
  const remove = (segments: Segments, options?: RequestOptions) =>
    send(config, { method: "DELETE", segments, options }).then(() => undefined);
  // `{ "data": [..] }` of a bulk write. Its rows carry no `ETag`: read a row with `show` before
  // a conditional write.
  const rows = (a: Answer) => (a.data as { data: unknown[] }).data;
  const bulk = [...path, "bulk"];
  const deleteMany = (segments: Segments, ids: readonly (string | number)[], options?: RequestOptions) =>
    send(config, { method: "DELETE", segments, body: { ids }, options }).then(
      (a) => (a.data as { deleted: number }).deleted,
    );

  const sendFiltered: FilteredSender = (method, params, body, options) =>
    send(config, { method, segments: path, query: params, body, options }).then((a) => a.data);
  const starters = Object.fromEntries(
    STARTERS.map((name) => [
      name,
      (...args: unknown[]) => {
        const start = new FilteredWrite(sendFiltered) as unknown as Record<string, (...a: unknown[]) => unknown>;
        return start[name]!(...args);
      },
    ]),
  );

  const impl = {
    ...starters,
    paginate: () => new PageQuery(read(path)),
    cursor: () => new CursorQuery(read(path) as Runner<never>),
    search: (text: string) => new PageQuery(read([...path, "search"]), [["text", text]]),
    all: () => new Query(read([...path, "all"])),
    show: (id: string | number) => new Query(read([...path, id])),
    insert: (body: unknown, options?: RequestOptions) => write("POST", path, body, options).then(row),
    upsert: (body: unknown, options?: RequestOptions) =>
      write("PUT", path, body, options).then((a) => ({ data: row(a), created: a.status === 201 })),
    update: (id: string | number, body: unknown, options?: RequestOptions) =>
      write("PUT", [...path, id], body, options).then(row),
    patch: (id: string | number, body: unknown, options?: RequestOptions) =>
      write("PATCH", [...path, id], body, options).then(row),
    delete: (id: string | number, options?: RequestOptions) => remove([...path, id], options),
    forceDelete: (id: string | number, options?: RequestOptions) => remove([...path, id, "force"], options),
    bulkInsert: (items: readonly unknown[], options?: RequestOptions) =>
      write("POST", bulk, { items }, options).then(rows),
    bulkPatch: (ids: readonly (string | number)[], set: unknown, options?: RequestOptions) =>
      write("PATCH", bulk, { ids, set }, options).then(rows),
    bulkDelete: (ids: readonly (string | number)[], options?: RequestOptions) => deleteMany(bulk, ids, options),
    bulkForceDelete: (ids: readonly (string | number)[], options?: RequestOptions) =>
      deleteMany([...bulk, "force"], ids, options),
    item: (id: string | number) => ({
      resource: (name: string) => resource(config, [...path, id, name]),
    }),
  };
  return impl as unknown as Resource<A, K>;
}
