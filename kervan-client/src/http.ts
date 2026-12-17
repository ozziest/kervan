/** One request: URL, headers, hooks, timeout, and the answer read into data or a `KervanError`. */

import { type ClientConfig, type KervanRequest, list, type RequestOptions } from "./config.ts";
import { type FieldError, KervanError } from "./errors.ts";

export interface Call {
  method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
  /** Path segments after the base URL; each is URL-encoded. */
  segments: readonly (string | number)[];
  query?: URLSearchParams | undefined;
  body?: unknown;
  options?: RequestOptions | undefined;
  /** The refresh request: sent without the client's `auth`, and without `onError`. */
  anonymous?: boolean;
}

export interface Answer {
  status: number;
  data: unknown;
  response: Response;
}

/** The URL of a call: base URL, encoded segments, query. */
export function url(baseURL: string, segments: readonly (string | number)[], query?: URLSearchParams): string {
  const base = baseURL.replace(/\/+$/, "");
  const path = segments.map((s) => encodeURIComponent(String(s))).join("/");
  const search = query?.toString() ?? "";
  return `${base}/${path}${search ? `?${search}` : ""}`;
}

export async function send(config: ClientConfig, call: Call): Promise<Answer> {
  const auth = call.anonymous ? undefined : config.auth;
  const signed = await auth?.authorize();
  let outcome = await attempt(config, call, signed?.headers);
  if (
    !outcome.ok &&
    auth !== undefined &&
    signed?.token !== undefined &&
    outcome.error instanceof KervanError &&
    outcome.request.headers["Authorization"] === signed.headers["Authorization"]
  ) {
    const refresh = async (path: string, body: unknown) => {
      const segments = path.split("/").filter((s) => s.length > 0);
      return (await send(config, { method: "POST", segments, body, anonymous: true })).data;
    };
    let again: boolean;
    try {
      again = await auth.recover(outcome.error, signed.token, refresh);
    } catch (error) {
      outcome = { ok: false, error, request: outcome.request };
      again = false;
    }
    if (again) {
      outcome = await attempt(config, call, (await auth.authorize()).headers);
    }
  }
  if (outcome.ok) {
    return outcome.answer;
  }
  // The refresh request's failure reaches you through the request that needed it.
  for (const hook of call.anonymous ? [] : list(config.onError)) {
    await hook(outcome.error, outcome.request);
  }
  throw outcome.error;
}

type Outcome = { ok: true; answer: Answer } | { ok: false; error: unknown; request: KervanRequest };

/** One try: hooks, fetch, the answer read. */
async function attempt(config: ClientConfig, call: Call, signed: Record<string, string> | undefined): Promise<Outcome> {
  let request = await prepare(config, call, signed);
  for (const hook of list(config.onRequest)) {
    request = await hook(request); // a hook that throws is your error, not the API's: onError does not run
  }
  try {
    const response = await fetchWithTimeout(config, request, call.options);
    for (const hook of list(config.onResponse)) {
      await hook(response, request);
    }
    return { ok: true, answer: await read(response) };
  } catch (error) {
    return { ok: false, error, request };
  }
}

async function prepare(
  config: ClientConfig,
  call: Call,
  signed: Record<string, string> | undefined,
): Promise<KervanRequest> {
  // The auth's headers first: a header you set yourself wins.
  const headers: Record<string, string> = { Accept: "application/json", ...signed };
  if (config.language !== undefined) {
    headers["Accept-Language"] = config.language;
  }
  const shared = typeof config.headers === "function" ? await config.headers() : config.headers;
  if (call.options?.ifMatch !== undefined) {
    headers["If-Match"] = call.options.ifMatch;
  }
  Object.assign(headers, shared, call.options?.headers);

  let body: string | FormData | undefined;
  if (call.body instanceof FormData) {
    body = call.body; // fetch writes the multipart Content-Type with its boundary
  } else if (call.body !== undefined) {
    body = JSON.stringify(call.body);
    headers["Content-Type"] = "application/json";
  }
  return { method: call.method, url: url(config.baseURL, call.segments, call.query), headers, body };
}

async function fetchWithTimeout(
  config: ClientConfig,
  request: KervanRequest,
  options: RequestOptions | undefined,
): Promise<Response> {
  const timeoutMs = options?.timeoutMs ?? config.timeoutMs;
  const timer = new AbortController();
  const signals = [options?.signal, timeoutMs === undefined ? undefined : timer.signal].filter(
    (s): s is AbortSignal => s !== undefined,
  );
  const handle = timeoutMs === undefined ? undefined : setTimeout(() => timer.abort(), timeoutMs);
  const init: RequestInit = { method: request.method, headers: request.headers };
  if (request.body !== undefined) init.body = request.body;
  if (config.credentials !== undefined) init.credentials = config.credentials;
  const signal = signals.length > 1 ? AbortSignal.any(signals) : signals[0];
  if (signal !== undefined) init.signal = signal;
  const run = config.fetch ?? globalThis.fetch;
  try {
    return await run(request.url, init);
  } catch (error) {
    if (options?.signal?.aborted) {
      throw options.signal.reason ?? error; // the caller cancelled: their reason, not ours
    }
    if (timer.signal.aborted) {
      throw new KervanError({
        status: 0,
        code: "client.timeout",
        message: `No answer within ${timeoutMs} ms.`,
        cause: error,
      });
    }
    throw new KervanError({ status: 0, code: "client.network", message: "The server could not be reached.", cause: error });
  } finally {
    if (handle !== undefined) clearTimeout(handle);
  }
}

/** A 2xx answer's JSON (`undefined` for an empty body), or the error answer as a `KervanError`. */
async function read(response: Response): Promise<Answer> {
  const text = await response.text();
  if (response.ok) {
    if (text.length === 0) {
      return { status: response.status, data: undefined, response };
    }
    try {
      return { status: response.status, data: JSON.parse(text), response };
    } catch (cause) {
      throw new KervanError({
        status: 0,
        code: "client.invalid_json",
        message: `The server answered ${response.status} with a body that is not JSON.`,
        response,
        cause,
      });
    }
  }
  let body: unknown;
  try {
    body = JSON.parse(text);
  } catch {
    body = undefined;
  }
  const retryAfter = seconds(response.headers.get("Retry-After"));
  if (isErrorBody(body)) {
    throw new KervanError({
      status: response.status,
      code: body.code,
      message: body.message,
      params: body.params,
      errors: body.errors,
      items: body.items,
      retryAfter,
      response,
    });
  }
  throw new KervanError({
    status: response.status,
    code: "client.unexpected_response",
    message: `The server answered ${response.status} without a Kervan error body.`,
    retryAfter,
    response,
  });
}

interface ErrorBody {
  code: string;
  message: string;
  params?: Record<string, unknown>;
  errors?: Record<string, FieldError[]>;
  items?: Record<string, Record<string, FieldError[]>>;
}

function isErrorBody(body: unknown): body is ErrorBody {
  return (
    typeof body === "object" &&
    body !== null &&
    typeof (body as ErrorBody).code === "string" &&
    typeof (body as ErrorBody).message === "string"
  );
}

function seconds(header: string | null): number | undefined {
  if (header === null || !/^\d+$/.test(header.trim())) {
    return undefined;
  }
  return Number(header.trim());
}
