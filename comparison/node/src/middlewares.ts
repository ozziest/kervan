// Who may call an endpoint. Attached as `preHandler` on a route.

import { timingSafeEqual } from 'node:crypto';
import type { FastifyRequest } from 'fastify';
import { unauthorized } from './lib/errors.js';

declare module 'fastify' {
  interface FastifyRequest {
    /** Set by `requireAdmin` and `noticeAdmin`. */
    admin?: boolean;
  }
}

/** The request's bearer token is the admin token. An empty admin token never matches. */
function isAdmin(req: FastifyRequest, adminToken: string): boolean {
  const header = req.headers.authorization ?? '';
  const token = Buffer.from(header.startsWith('Bearer ') ? header.slice(7).trim() : '');
  const expected = Buffer.from(adminToken);
  return expected.length > 0 && token.length === expected.length && timingSafeEqual(token, expected);
}

/** `Authorization: Bearer <ADMIN_TOKEN>` or 401. */
export const requireAdmin = (adminToken: string) => async (req: FastifyRequest) => {
  if (!isAdmin(req, adminToken)) throw unauthorized();
  req.admin = true;
};

/** Refuses no one: marks admins, lets visitors through. */
export const noticeAdmin = (adminToken: string) => async (req: FastifyRequest) => {
  req.admin = isAdmin(req, adminToken);
};

/** Sign-ups: 20 per client IP per minute, then 429 (counted by @fastify/rate-limit). */
export const SIGNUP_LIMIT = { max: 20, timeWindow: 60_000 };
