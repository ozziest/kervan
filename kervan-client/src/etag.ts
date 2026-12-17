/**
 * ETags of rows (`Resource::version` on the server). Rows stay plain objects: the tag is kept
 * beside them, and `etagOf(row)` reads it back for `{ ifMatch }`.
 */

const tags = new WeakMap<object, string>();

/** Remembers the `ETag` of an answer for the row it returned. */
export function remember(data: unknown, response: Response): void {
  const etag = response.headers.get("etag");
  if (etag !== null && typeof data === "object" && data !== null) {
    tags.set(data, etag);
  }
}

/**
 * The `ETag` the server sent with this row (from `show`, `insert`, `upsert`, `update` or `patch`),
 * or `undefined`. Send it back to write only if nobody changed the row since:
 * `posts.patch(id, body, { ifMatch: etagOf(post) })` → `412 precondition.failed` otherwise.
 */
export function etagOf(row: unknown): string | undefined {
  return typeof row === "object" && row !== null ? tags.get(row) : undefined;
}
