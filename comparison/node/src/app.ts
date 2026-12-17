// The whole application: every URL it serves starts at a line here.

import rateLimit from '@fastify/rate-limit';
import swagger from '@fastify/swagger';
import scalar from '@scalar/fastify-api-reference';
import Fastify, { type FastifyError, type FastifyInstance } from 'fastify';
import type { Knex } from 'knex';
import { MemoryCache } from './lib/cache.js';
import { HttpError } from './lib/errors.js';
import { type Lang, negotiate } from './lib/i18n.js';
import type { SearchEngine } from './lib/search.js';
import { health } from './routes.js';
import type { Mailer } from './services.js';
import { posts, userPosts } from './tables/posts.js';
import { tags } from './tables/tags.js';
import { users } from './tables/users.js';

declare module 'fastify' {
  interface FastifyRequest {
    lang: Lang;
  }
}

/** Services shared by every request. */
export interface App {
  db: Knex;
  cache: MemoryCache;
  search: SearchEngine;
  mailer: Mailer;
  adminToken: string;
}

export async function build(app: Omit<App, 'cache'>): Promise<FastifyInstance> {
  const ctx: App = { ...app, cache: new MemoryCache() };
  const server = Fastify({ logger: { level: process.env.LOG_LEVEL ?? 'warn' } });

  // Route schemas only document; the handlers validate and shape responses themselves.
  server.setValidatorCompiler(() => () => true);
  server.setSerializerCompiler(() => (data) => JSON.stringify(data));

  await server.register(swagger, {
    openapi: {
      info: { title: 'Golden blog API', version: '0.1.0' },
      components: {
        securitySchemes: { adminToken: { type: 'http', scheme: 'bearer', description: "The server's ADMIN_TOKEN." } },
      },
    },
  });
  await server.register(rateLimit, {
    global: false,
    hook: 'preHandler', // after the body is parsed: a request with a broken body is not counted
    addHeadersOnExceeding: { 'x-ratelimit-limit': false, 'x-ratelimit-remaining': false, 'x-ratelimit-reset': false },
    addHeaders: {
      'x-ratelimit-limit': true,
      'x-ratelimit-remaining': true,
      'x-ratelimit-reset': false,
      'retry-after': true,
    },
    errorResponseBuilder: () => new HttpError(429, 'Rate limit exceeded.'),
  });

  languages(server);
  errors(server);

  await server.register(
    async (api) => {
      users(api, ctx); // /api/users
      posts(api, ctx); // /api/posts
      userPosts(api, ctx); // /api/users/:user_id/posts
      tags(api, ctx); // /api/tags
      health(api, ctx); // /api/health
      api.get('/openapi.json', { schema: { hide: true } }, async () => server.swagger());
      await api.register(scalar, { routePrefix: '/docs', configuration: { url: '/api/openapi.json' } });
    },
    { prefix: '/api' },
  );
  return server;
}

/** Accept-Language → `req.lang`; every JSON answer of a route says it in Content-Language. */
function languages(server: FastifyInstance) {
  server.decorateRequest('lang', 'en');
  server.addHook('onRequest', async (req) => {
    req.lang = negotiate(req.headers['accept-language']);
  });
  server.addHook('onSend', async (req, reply) => {
    const json = String(reply.getHeader('content-type') ?? '').startsWith('application/json');
    if (json && req.routeOptions.url && !reply.getHeader('x-no-language')) reply.header('content-language', req.lang);
    reply.removeHeader('x-no-language');
  });
}

/** Every error is JSON; a 500 never shows its cause to the client. */
function errors(server: FastifyInstance) {
  server.setErrorHandler((err: FastifyError | HttpError, req, reply) => {
    if (err instanceof HttpError) return reply.code(err.status).headers(err.headers).send(err.body());
    if (err.code === 'FST_ERR_CTP_INVALID_JSON_BODY' || err.code?.startsWith('FST_ERR_CTP')) {
      const message = err.statusCode === 413 ? 'The request body is too large.' : 'The request body is not valid JSON.';
      return reply
        .code(err.statusCode ?? 400)
        .header('x-no-language', '1')
        .send({ error: message });
    }
    req.log.error(err);
    return reply.code(500).send({ error: 'Internal server error' });
  });
  // Known paths and their methods, for 405 on a known path.
  const routes: { pattern: RegExp; methods: string[] }[] = [];
  server.addHook('onRoute', (route) => {
    const pattern = new RegExp(`^${route.url.replace(/:\w+/g, '[^/]+')}$`);
    routes.push({ pattern, methods: [route.method].flat() });
  });
  server.setNotFoundHandler((req, reply) => {
    const path = req.url.split('?')[0];
    const allowed = routes.filter((r) => r.pattern.test(path)).flatMap((r) => r.methods);
    if (allowed.length) {
      return reply.code(405).header('allow', allowed.join(',')).send({ error: 'Method not allowed' });
    }
    return reply.code(404).send({ error: 'Resource not found' });
  });
}
