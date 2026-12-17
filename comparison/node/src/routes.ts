// Routes that belong to no table.

import type { FastifyInstance } from 'fastify';
import type { App } from './app.js';

/** GET /health: 200 {"status":"ok"} when the database answers. */
export function health(api: FastifyInstance, app: App) {
  api.get(
    '/health',
    {
      schema: {
        summary: 'Health check',
        description: 'Answers when the server and its database work.',
        headers: { type: 'object', properties: { 'Accept-Language': { type: 'string' } } },
        response: {
          200: {
            description: 'Up.',
            type: 'object',
            properties: { status: { const: 'ok' } },
            required: ['status'],
          },
          500: { description: 'Internal server error.', type: 'object', properties: { error: { type: 'string' } } },
        },
      },
    },
    async () => {
      await app.db('users').count({ count: '*' });
      return { status: 'ok' };
    },
  );
}
