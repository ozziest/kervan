// Cached responses in this process. A scope names the parts of the request that go into the
// key (besides the method, path and query string); tags let writes to a table clear entries.

import { createHmac, randomBytes } from 'node:crypto';
import type { FastifyReply, FastifyRequest } from 'fastify';

export interface CacheScope {
  name: string;
  parts: (req: FastifyRequest) => string[];
}

interface Entry {
  body: unknown;
  expires: number;
  tables: string[];
}

export class MemoryCache {
  private entries = new Map<string, Entry>();
  // Keys are hashed with a secret, so a stored key never holds a token in clear.
  private secret = randomBytes(32);

  key(req: FastifyRequest, scope: CacheScope): string {
    const parts = [req.method, req.url, scope.name, ...scope.parts(req)];
    return createHmac('sha256', this.secret).update(JSON.stringify(parts)).digest('hex');
  }

  get(key: string): unknown {
    const entry = this.entries.get(key);
    if (entry && entry.expires > Date.now()) return entry.body;
    this.entries.delete(key);
    return undefined;
  }

  set(key: string, body: unknown, ttlSeconds: number, tables: string[]) {
    this.entries.set(key, { body, expires: Date.now() + ttlSeconds * 1000, tables });
  }

  invalidate(table: string) {
    for (const [key, entry] of this.entries) if (entry.tables.includes(table)) this.entries.delete(key);
  }
}

/**
 * Wraps a GET handler: answers from the cache when it can (`X-Kervan-Cache: Hit`), else runs
 * the handler and keeps its answer (`Missed`).
 */
export function cached<T>(
  cache: MemoryCache,
  options: { ttl: number; scope: CacheScope; tables: string[] },
  handler: (req: FastifyRequest, reply: FastifyReply) => Promise<T>,
) {
  return async (req: FastifyRequest, reply: FastifyReply) => {
    const key = cache.key(req, options.scope);
    const hit = cache.get(key);
    if (hit !== undefined) {
      reply.header('x-kervan-cache', 'Hit');
      return hit;
    }
    const body = await handler(req, reply);
    cache.set(key, body, options.ttl, options.tables);
    reply.header('x-kervan-cache', 'Missed');
    return body;
  };
}
