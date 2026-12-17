/**
 * A write on every row a filter matches: `patch_where` and `delete_where`. Build the filter with
 * the same `where` methods a read has, then end with `.update(body)` or `.delete()`.
 */

import type { RequestOptions } from "./config.ts";
import type { Node } from "./filter.ts";
import { toJson } from "./filter.ts";
import type { FilterSpec, WriteSpec } from "./spec.ts";
import { Where } from "./where.ts";

/** Sends the write with the filter as `q`. */
export type FilteredSender = (
  method: "PATCH" | "DELETE",
  params: URLSearchParams,
  body: unknown,
  options: RequestOptions | undefined,
) => Promise<unknown>;

/**
 * `P`: the `patch_where` spec (`never` when the resource has none), `D`: `true` when it has
 * `delete_where`. Every `where` method returns a new object.
 */
export class FilteredWrite<F extends FilterSpec, P, D> extends Where<F> {
  readonly #send: FilteredSender;

  constructor(send: FilteredSender, nodes: readonly Node[] = []) {
    super(nodes);
    this.#send = send;
  }

  protected override withNodes(nodes: readonly Node[]): this {
    return new FilteredWrite<F, P, D>(this.#send, nodes) as this;
  }

  /** The query string this write sends. */
  params(): URLSearchParams {
    const params = new URLSearchParams();
    const q = toJson(this.nodes);
    if (q !== undefined) params.set("q", JSON.stringify(q));
    return params;
  }

  /** `PATCH /{path}?q=..`: writes `body` to every matching row, all or none; the updated rows. */
  update(
    body: P extends WriteSpec ? Partial<P["body"]> : never,
    options?: RequestOptions,
  ): Promise<P extends WriteSpec ? P["row"][] : never> {
    return this.#run("PATCH", body, options).then(
      (data) => (data as { data: unknown[] }).data,
    ) as Promise<P extends WriteSpec ? P["row"][] : never>;
  }

  /** `DELETE /{path}?q=..`: deletes (or soft-deletes) every matching row, all or none; how many. */
  delete(...args: D extends true ? [options?: RequestOptions] : never): Promise<number> {
    const [options] = args as unknown as [RequestOptions?];
    return this.#run("DELETE", undefined, options).then((data) => (data as { deleted: number }).deleted);
  }

  #run(method: "PATCH" | "DELETE", body: unknown, options: RequestOptions | undefined): Promise<unknown> {
    let params: URLSearchParams;
    try {
      params = this.params();
    } catch (error) {
      return Promise.reject(error);
    }
    return this.#send(method, params, body, options);
  }
}

/** The `where` methods a resource starts a filtered write with. */
export const STARTERS = Object.getOwnPropertyNames(Where.prototype).filter(
  (name) => name.startsWith("where") || name.startsWith("orWhere"),
);
