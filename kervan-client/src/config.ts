import type { ClientAuth } from "./auth.ts";

/** The request as it is about to be sent; an `onRequest` hook may change it and return it. */
export interface KervanRequest {
  method: string;
  url: string;
  headers: Record<string, string>;
  body: string | FormData | undefined;
}

export type RequestHook = (request: KervanRequest) => KervanRequest | Promise<KervanRequest>;
export type ResponseHook = (response: Response, request: KervanRequest) => void | Promise<void>;
export type ErrorHook = (error: unknown, request: KervanRequest) => void | Promise<void>;

type Headers = Record<string, string>;

export interface ClientConfig {
  /** Where the API's prefix is: `https://example.com/api`. */
  baseURL: string;
  /** Sent with every request. A function runs before each request (a fresh token, say). */
  headers?: Headers | (() => Headers | Promise<Headers>);
  /** `Accept-Language`: the language of the server's messages, among the app's languages. */
  language?: string;
  /** Milliseconds before a request fails with `client.timeout`. No limit by default. */
  timeoutMs?: number;
  /**
   * Signs each request: `bearer({ refresh: "auth/refresh" })` sends the access token and refreshes
   * it once when it expires. A browser signed in with a session cookie needs no `auth`, only
   * `credentials` (`"include"` when the API is on another origin).
   */
  auth?: ClientAuth;
  /** `fetch`'s `credentials` (`"include"` sends cookies to another origin). */
  credentials?: RequestCredentials;
  /** Another `fetch` (tests, a server runtime). The global one by default. */
  fetch?: typeof fetch;
  /** Run in order before each request; each gets what the one before returned. */
  onRequest?: RequestHook | RequestHook[];
  /** Run in order after each answer, also an error answer. */
  onResponse?: ResponseHook | ResponseHook[];
  /**
   * Run in order before the client throws (`401` → sign in again, say). They cannot stop it. With
   * `auth`, a request that is sent again after a refresh runs them only if it fails again.
   */
  onError?: ErrorHook | ErrorHook[];
}

/** Per call: added to (and winning over) the client's settings. */
export interface RequestOptions {
  signal?: AbortSignal;
  headers?: Headers;
  timeoutMs?: number;
  /**
   * `If-Match` for update, patch, delete and forceDelete: the row's `etagOf(row)`. The write
   * happens only if the row still has that version (`412 precondition.failed` otherwise).
   */
  ifMatch?: string | undefined;
}

export function list<T>(value: T | T[] | undefined): T[] {
  if (value === undefined) {
    return [];
  }
  return Array.isArray(value) ? value : [value];
}
