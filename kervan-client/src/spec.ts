/**
 * The shape of an API as the client sees it. `kervan-client generate` writes one for your app (a type
 * named `Api`); without it every resource takes any name, field and value.
 */

/** Filter operators, as the endpoint's `.filter(column, ..)` line allows them. */
export type Operator =
  | "="
  | "<>"
  | ">"
  | ">="
  | "<"
  | "<="
  | "like"
  | "notLike"
  | "iLike"
  | "notILike"
  | "in"
  | "notIn"
  | "between"
  | "notBetween";

/** `null` and `notNull` are the `IS NULL` / `IS NOT NULL` checks (`whereNull`, `whereNotNull`). */
export type FilterKey = Operator | "null" | "notNull";

/** Per field (`title`, `author.name`): each allowed operator and the type of one value. */
export type FilterSpec = { [field: string]: { [O in FilterKey]?: unknown } };

/** A read endpoint: paginate, search, all or show. `never` means the endpoint did not open it. */
export interface ReadSpec {
  row: unknown;
  fields: string;
  sort: string;
  with: string;
  filter: FilterSpec;
  trashed: boolean;
}

/** A write endpoint: what it takes and the row it answers with. */
export interface WriteSpec {
  body: unknown;
  row: unknown;
}

/** One resource: `users`, or `users.posts` under a parent. A missing key: no such endpoint. */
export interface ResourceSpec {
  id?: string | number;
  paginate?: ReadSpec;
  /** `cursor_paginate`: keyset pages. */
  cursor?: ReadSpec;
  search?: ReadSpec;
  all?: ReadSpec;
  show?: ReadSpec;
  insert?: WriteSpec;
  upsert?: WriteSpec;
  update?: WriteSpec;
  patch?: WriteSpec;
  delete?: true;
  forceDelete?: true;
  /** `bulk_insert`: `body` is one item. */
  bulkInsert?: WriteSpec;
  /** `bulk_patch`: `body` is `set`. */
  bulkPatch?: WriteSpec;
  bulkDelete?: true;
  bulkForceDelete?: true;
  /** `patch_where`: `body` is what is written, `filter` what `q` may hold. */
  patchWhere?: WriteSpec & { filter: FilterSpec };
  /** `delete_where`: `filter` is what `q` may hold. */
  deleteWhere?: { filter: FilterSpec };
}

/** Resource names (`users`, `users.posts`) to their endpoints. */
export type ApiSpec = { [resource: string]: ResourceSpec };

/** A row when no types were generated. */
export type AnyRow = { [column: string]: any };

/** Filters when no types were generated: any field, any operator, any value. */
export type AnyFilter = { [field: string]: { [O in FilterKey]: any } };

type AnyRead = {
  row: AnyRow;
  fields: string;
  sort: string;
  with: string;
  filter: AnyFilter;
  trashed: true;
};

type AnyWrite = { body: { [column: string]: unknown }; row: AnyRow };

/** Every endpoint, any name, any value: the API when no types were generated. */
export type UntypedApi = {
  [resource: string]: {
    id: string | number;
    paginate: AnyRead;
    cursor: AnyRead;
    search: AnyRead;
    all: AnyRead;
    show: AnyRead;
    insert: AnyWrite;
    upsert: AnyWrite;
    update: AnyWrite;
    patch: AnyWrite;
    delete: true;
    forceDelete: true;
    bulkInsert: AnyWrite;
    bulkPatch: AnyWrite;
    bulkDelete: true;
    bulkForceDelete: true;
    patchWhere: AnyWrite & { filter: AnyFilter };
    deleteWhere: { filter: AnyFilter };
  };
};

/** The `pagination` object of a page. `total` and `lastPage` are missing when the endpoint has
 * `.without_total()`. */
export interface Pagination {
  total?: number;
  lastPage?: number;
  perPage: number;
  currentPage: number;
  from: number;
  to: number;
  hasNext: boolean;
}

/** What paginate and search answer. */
export interface Page<Row> {
  data: Row[];
  pagination: Pagination;
}

/** The `pagination` object of a cursor page. A cursor is opaque: send it back as is. */
export interface CursorPagination {
  perPage: number;
  /** Send as `after(..)` for the next page; `null` on the last page. */
  next: string | null;
  /** Send as `before(..)` for the page before; `null` on the first page. */
  previous: string | null;
  hasNext: boolean;
  hasPrevious: boolean;
}

/** What cursor_paginate answers. */
export interface CursorPage<Row> {
  data: Row[];
  pagination: CursorPagination;
}

/** What upsert answers: the row, and whether it was created (201) or updated (200). */
export interface Upserted<Row> {
  data: Row;
  created: boolean;
}

// ---- type helpers used by the builders ----

/** The spec of resource `K`, or no endpoints. */
export type SpecOf<A, K extends string> = K extends keyof A ? A[K] : {};

/** Top-level resource names: `users` from `users` and from `users.posts`. */
export type TopNames<A> = string extends keyof A
  ? string
  : { [P in keyof A & string]: P extends `${infer Top}.${string}` ? Top : P }[keyof A & string];

/** The resources directly under `K`: `posts` for `users` when `users.posts` exists. */
export type ChildNames<A, K extends string> = string extends keyof A
  ? string
  : {
      [P in keyof A & string]: P extends `${K}.${infer C}` ? (C extends `${string}.${string}` ? never : C) : never;
    }[keyof A & string];

/** The id type of resource `K`. */
export type IdOf<S> = S extends { id: infer I } ? I : string | number;

/** The fields of `F` that allow operator `O`. */
export type FieldsWith<F, O extends FilterKey> = {
  [K in keyof F & string]: O extends keyof F[K] ? K : never;
}[keyof F & string];

/** The operators field `K` allows, without the null checks (they have their own methods). */
export type OperatorsOf<F, K> = K extends keyof F ? keyof F[K] & Operator : never;

/** The type of one value of `K` under `O`. */
export type ValueOf<F, K, O> = K extends keyof F ? (O extends keyof F[K] ? F[K][O] : never) : never;

/** What operator `O` takes: a list for `in`, a pair for `between`, otherwise one value. */
export type ValueFor<O, V> = O extends "in" | "notIn"
  ? readonly V[]
  : O extends "between" | "notBetween"
    ? readonly [V, V]
    : V;
