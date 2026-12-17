import type { ClientConfig, RequestOptions } from "./config.ts";
import { send } from "./http.ts";
import { type Resource, resource } from "./resource.ts";
import type { ApiSpec, TopNames, UntypedApi } from "./spec.ts";

/** A request to a custom route: `api.request("GET", "posts/stats")`. */
export interface RequestInit extends RequestOptions {
  /** Query parameters. */
  query?: Record<string, string | number | boolean> | URLSearchParams;
  /** JSON, or `FormData` for multipart. */
  body?: unknown;
}

export interface Client<A extends ApiSpec> {
  /** A resource by its path segment: `users`. Nested ones: `.item(id).resource("posts")`. */
  resource<K extends TopNames<A>>(name: K): Resource<A, K>;
  /** Any route under the base URL (custom routes); the JSON answer, `undefined` when empty. */
  request<T = unknown>(
    method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE",
    path: string,
    init?: RequestInit,
  ): Promise<T>;
  readonly config: Readonly<ClientConfig>;
}

/**
 * A client for one Kervan API. Pass the generated `Api` type for typed rows, bodies, fields and
 * filters: `createClient<Api>({ baseURL: "https://example.com/api" })`.
 */
export function createClient<A extends ApiSpec = UntypedApi>(config: ClientConfig): Client<A> {
  if (typeof config?.baseURL !== "string" || config.baseURL.length === 0) {
    throw new TypeError("createClient needs a baseURL, e.g. https://example.com/api");
  }
  const settings: ClientConfig = { ...config };
  return {
    config: settings,
    resource: ((name: string) => resource<A, string>(settings, [name])) as unknown as Client<A>["resource"],
    request: async (method, path, init = {}) => {
      const { query, body, ...options } = init;
      const params =
        query instanceof URLSearchParams
          ? query
          : new URLSearchParams(Object.entries(query ?? {}).map(([k, v]) => [k, String(v)]));
      const segments = path.split("/").filter((s) => s.length > 0);
      const answer = await send(settings, {
        method,
        segments,
        query: params,
        body,
        options: Object.keys(options).length > 0 ? options : undefined,
      });
      return answer.data as never;
    },
  };
}
