/** One message of a field in a `400 validation` answer. */
export interface FieldError {
  /** The rule: `required`, `min.chars`, `type.integer`, `reference` .. */
  code: string;
  params: Record<string, unknown>;
  message: string;
}

/**
 * Every failure the client reports. Decide by `code`, never by `message`:
 *
 * - From the server: its own code (`validation`, `item.not_found`, `filter.not_allowed` ..) and
 *   the HTTP `status`.
 * - From the client (`status` 0): `client.network` (no answer), `client.timeout`,
 *   `client.invalid_json` (a 2xx body that is not JSON), `client.unexpected_response` (an error
 *   answer without a Kervan error body, e.g. from a proxy).
 *
 * A request you cancel with your own `AbortSignal` rejects with the signal's reason, not with a
 * `KervanError`.
 */
export class KervanError extends Error {
  override readonly name = "KervanError";
  readonly status: number;
  readonly code: string;
  readonly params: Record<string, unknown>;
  /** Per field, on `400 validation`. */
  readonly errors: Record<string, FieldError[]> | undefined;
  /**
   * Per item, on `400 validation` of a bulk write: the item's index in `items` (`bulkInsert`) or
   * its id (`bulkPatch`), then per field. Nothing was written.
   */
  readonly items: Record<string, Record<string, FieldError[]>> | undefined;
  /** Seconds, from `Retry-After` (`429 rate_limit.exceeded`). */
  readonly retryAfter: number | undefined;
  /** The HTTP response, when there was one. */
  readonly response: Response | undefined;

  constructor(init: {
    status: number;
    code: string;
    message: string;
    params?: Record<string, unknown> | undefined;
    errors?: Record<string, FieldError[]> | undefined;
    items?: Record<string, Record<string, FieldError[]>> | undefined;
    retryAfter?: number | undefined;
    response?: Response | undefined;
    cause?: unknown;
  }) {
    super(init.message, init.cause === undefined ? undefined : { cause: init.cause });
    this.status = init.status;
    this.code = init.code;
    this.params = init.params ?? {};
    this.errors = init.errors;
    this.items = init.items;
    this.retryAfter = init.retryAfter;
    this.response = init.response;
  }
}

/**
 * A query the server would refuse, caught before it is sent. `code` is the code the server would
 * answer with (`filter.ambiguous`, `filter.too_many`, `filter.in_values` ..).
 */
export class KervanQueryError extends Error {
  override readonly name = "KervanQueryError";
  readonly code: string;

  constructor(code: string, message: string) {
    super(message);
    this.code = code;
  }
}

/** `true` for a `KervanError`, and with `code`, only for that code. */
export function isKervanError(error: unknown, code?: string): error is KervanError {
  return error instanceof KervanError && (code === undefined || error.code === code);
}
