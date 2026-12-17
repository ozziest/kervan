// Who shares a cached response.

import type { FastifyRequest } from 'fastify';
import type { CacheScope } from './lib/cache.js';

/** One entry per caller and response language: an admin and a visitor never share one. */
export const PER_CALLER: CacheScope = {
  name: 'per_caller',
  parts: (req: FastifyRequest) => [req.headers.authorization ?? '', req.lang],
};

/** One entry per response language for every caller. */
export const PUBLIC: CacheScope = {
  name: 'public',
  parts: (req: FastifyRequest) => [req.lang],
};
