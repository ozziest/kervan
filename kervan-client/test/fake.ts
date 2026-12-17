/** A `fetch` that records each call and answers from a queue. */

export interface Recorded {
  url: string;
  method: string;
  headers: Record<string, string>;
  body: BodyInit | null | undefined;
  signal: AbortSignal | null | undefined;
}

export type Reply = { status: number; body?: unknown; headers?: Record<string, string> } | (() => Promise<Response>);

export function fakeFetch(...replies: Reply[]) {
  const calls: Recorded[] = [];
  const queue = [...replies];
  const run = async (input: string | URL | Request, init?: RequestInit): Promise<Response> => {
    calls.push({
      url: String(input),
      method: init?.method ?? "GET",
      headers: { ...(init?.headers as Record<string, string>) },
      body: init?.body,
      signal: init?.signal,
    });
    const reply = queue.shift() ?? { status: 200, body: {} };
    if (typeof reply === "function") {
      return reply();
    }
    const text = reply.body === undefined ? null : typeof reply.body === "string" ? reply.body : JSON.stringify(reply.body);
    return new Response(text, { status: reply.status, headers: reply.headers ?? {} });
  };
  return { fetch: run as typeof fetch, calls };
}

/** The decoded `?q=` of a URL. */
export function q(url: string): unknown {
  const raw = new URL(url).searchParams.get("q");
  return raw === null ? undefined : JSON.parse(raw);
}
