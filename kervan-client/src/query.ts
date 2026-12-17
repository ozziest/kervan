/**
 * A read request being built: `fields`, `sort`, `with`, `trashed`, the filter and the page. It is
 * sent when awaited (or with `.send(options)`), and every method returns a new query.
 */

import type { RequestOptions } from "./config.ts";
import type { Node } from "./filter.ts";
import { toJson } from "./filter.ts";
import { KervanQueryError } from "./errors.ts";
import type { ReadSpec } from "./spec.ts";
import { Where } from "./where.ts";

export interface QueryState {
  readonly fields: readonly string[];
  readonly sort: readonly string[];
  readonly with: readonly string[];
  readonly trashed: boolean;
  readonly page: number | undefined;
  readonly perPage: number | undefined;
  /** Cursor pages: where the page starts. */
  readonly cursor: { after: string } | { before: string } | { last: true } | undefined;
  readonly options: RequestOptions | undefined;
}

const EMPTY: QueryState = {
  fields: [],
  sort: [],
  with: [],
  trashed: false,
  page: undefined,
  perPage: undefined,
  cursor: undefined,
  options: undefined,
};

export type Runner<Out> = (params: URLSearchParams, options: RequestOptions | undefined) => Promise<Out>;

export class Query<R extends ReadSpec, Out> extends Where<R["filter"]> implements PromiseLike<Out> {
  readonly #run: Runner<Out>;
  readonly #state: QueryState;
  /** Fixed parameters of the endpoint (`text` of a search). */
  readonly #fixed: readonly [string, string][];

  constructor(run: Runner<Out>, fixed: readonly [string, string][] = [], state: QueryState = EMPTY, nodes: readonly Node[] = []) {
    super(nodes);
    this.#run = run;
    this.#fixed = fixed;
    this.#state = state;
  }

  protected override withNodes(nodes: readonly Node[]): this {
    return this.copy(this.#state, nodes);
  }

  private copy(state: QueryState, nodes: readonly Node[] = this.nodes): this {
    const Self = this.constructor as new (
      run: Runner<Out>,
      fixed: readonly [string, string][],
      state: QueryState,
      nodes: readonly Node[],
    ) => this;
    return new Self(this.#run, this.#fixed, state, nodes);
  }

  private set(change: Partial<QueryState>): this {
    return this.copy({ ...this.#state, ...change });
  }

  /** The columns to return (`?fields=`); without it, every column the view shows. */
  fields(...names: R["fields"][]): this {
    return this.set({ fields: [...this.#state.fields, ...names] });
  }

  /** Adds a sort column (`?sort=`); the first one sorts first. */
  sort(field: R["sort"], direction: "asc" | "desc" = "asc"): this {
    if (direction !== "asc" && direction !== "desc") {
      throw new KervanQueryError("sort.direction", `The sort direction is "asc" or "desc", not ${String(direction)}.`);
    }
    return this.set({ sort: [...this.#state.sort, direction === "desc" ? `-${field}` : field] });
  }

  /** Related rows (`?with=`): `"author"`, or `"author{name,role{title}}"` for fields and children. */
  with(...relations: R["with"][]): this {
    return this.set({ with: [...this.#state.with, ...relations] });
  }

  /** Soft-deleted rows too (`?trashed=true`), where the endpoint allows it. */
  withTrashed(this: R["trashed"] extends true ? this : never): this {
    return (this as this).set({ trashed: true });
  }

  /** `signal`, `headers` or `timeoutMs` for this request. */
  options(options: RequestOptions): this {
    return this.set({ options: { ...this.#state.options, ...options } });
  }

  protected state(): QueryState {
    return this.#state;
  }

  protected withState(change: Partial<QueryState>): this {
    return this.set(change);
  }

  /** The query string this query sends. */
  params(): URLSearchParams {
    const params = new URLSearchParams(this.#fixed.map(([k, v]) => [k, v]));
    const s = this.#state;
    if (s.page !== undefined) params.set("page", String(s.page));
    if (s.perPage !== undefined) params.set("per_page", String(s.perPage));
    if (s.cursor !== undefined && "after" in s.cursor) params.set("after", s.cursor.after);
    if (s.cursor !== undefined && "before" in s.cursor) params.set("before", s.cursor.before);
    if (s.cursor !== undefined && "last" in s.cursor) params.set("last", "true");
    if (s.fields.length > 0) params.set("fields", s.fields.join(","));
    if (s.sort.length > 0) params.set("sort", s.sort.join(","));
    const q = toJson(this.nodes);
    if (q !== undefined) params.set("q", JSON.stringify(q));
    if (s.with.length > 0) params.set("with", s.with.join(","));
    if (s.trashed) params.set("trashed", "true");
    return params;
  }

  /** Sends the request. Awaiting the query does the same, with the options set on it. */
  send(options?: RequestOptions): Promise<Out> {
    let params: URLSearchParams;
    try {
      params = this.params();
    } catch (error) {
      return Promise.reject(error);
    }
    return this.#run(params, options === undefined ? this.#state.options : { ...this.#state.options, ...options });
  }

  then<A = Out, B = never>(
    onFulfilled?: ((value: Out) => A | PromiseLike<A>) | null,
    onRejected?: ((reason: unknown) => B | PromiseLike<B>) | null,
  ): Promise<A | B> {
    return this.send().then(onFulfilled, onRejected);
  }
}

/** A query that pages: paginate and search. */
export class PageQuery<R extends ReadSpec, Out> extends Query<R, Out> {
  /** Page number from 1, and optionally rows per page (within the endpoint's range). */
  page(page: number, perPage?: number): this {
    if (!Number.isInteger(page) || page < 1) {
      throw new KervanQueryError("page.number", `The page is a whole number from 1, not ${page}.`);
    }
    return perPage === undefined ? this.withState({ page }) : this.withState({ page }).perPage(perPage);
  }

  /** Rows per page (within the endpoint's `per_page` range). */
  perPage(perPage: number): this {
    if (!Number.isInteger(perPage) || perPage < 1) {
      throw new KervanQueryError("page.per_page", `Rows per page is a whole number from 1, not ${perPage}.`);
    }
    return this.withState({ perPage });
  }
}

/** The answer of one cursor page, as `pages()` reads it. */
interface CursorAnswer {
  pagination: { next: string | null; previous: string | null };
}

/**
 * A query on keyset pages (cursor_paginate). `after(next)` and `before(previous)` move one page;
 * `last()` opens the last page; `pages()` walks them all.
 */
export class CursorQuery<R extends ReadSpec, Out extends CursorAnswer> extends Query<R, Out> {
  /** Rows per page (within the endpoint's `per_page` range). */
  perPage(perPage: number): this {
    if (!Number.isInteger(perPage) || perPage < 1) {
      throw new KervanQueryError("page.per_page", `Rows per page is a whole number from 1, not ${perPage}.`);
    }
    return this.withState({ perPage });
  }

  /** The page after this cursor: `pagination.next` of the page before. */
  after(cursor: string): this {
    return this.withState({ cursor: { after: cursor } });
  }

  /** The page before this cursor: `pagination.previous` of the page after. */
  before(cursor: string): this {
    return this.withState({ cursor: { before: cursor } });
  }

  /** The last page. */
  last(): this {
    return this.withState({ cursor: { last: true } });
  }

  /**
   * Every page, one request at a time: `for await (const page of query.pages()) ..`. Forward
   * from the start (or from `after(..)`), or `"backward"` from the end (or from `before(..)`).
   * Stop the loop to stop reading.
   */
  async *pages(direction: "forward" | "backward" = "forward"): AsyncGenerator<Out, void, undefined> {
    let query: this = this;
    if (direction === "backward" && this.state().cursor === undefined) query = this.last();
    for (;;) {
      const page = await query.send();
      yield page;
      const cursor = direction === "forward" ? page.pagination.next : page.pagination.previous;
      if (cursor === null) return;
      query = direction === "forward" ? this.after(cursor) : this.before(cursor);
    }
  }
}
