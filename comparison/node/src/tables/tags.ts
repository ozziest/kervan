// The `tags` table: CRUD where every write clears the cached tag list, plus an upsert that
// finds a tag by its name.

import type { FastifyInstance, FastifyRequest } from 'fastify';
import type { App } from '../app.js';
import { PUBLIC } from '../cache.js';
import { cached } from '../lib/cache.js';
import { insertRow, updateRow, upsertRow } from '../lib/db.js';
import * as doc from '../lib/openapi.js';
import type { ListRules } from '../lib/query.js';
import { findOr404, listPage, parseId, showItem } from '../lib/resource.js';
import { type Rules, max, min, pick, required, validate } from '../lib/validation.js';
import { requireAdmin } from '../middlewares.js';
import { tags as TABLE } from '../schema.js';
import { PAGINATE_DEFAULTS } from '../shared.js';

const FIELDS = ['name'];
const rules = (): Rules => [['name', [required(), min(2), max(50)]]];
const LIST: ListRules = { perPage: PAGINATE_DEFAULTS };
const tag = 'tags';
const record = doc.record(TABLE);

export function tags(api: FastifyInstance, app: App) {
  const { db, cache } = app;
  const id = (req: FastifyRequest) => parseId((req.params as { id: string }).id);
  const body = (patch = false) => doc.body(TABLE, FIELDS, rules(), false, patch);

  // Read often, written rarely: answered from the cache for 10 minutes, or until a write below
  // clears it. The list is the same for every caller: one entry per language.
  api.get(
    '/tags',
    { schema: doc.route({ summary: 'List tags', tag, list: LIST, ok: [200, doc.page(record)] }) },
    cached(cache, { ttl: 600, scope: PUBLIC, tables: [TABLE.name] }, (req) =>
      listPage(db, req, { table: TABLE, rules: LIST }),
    ),
  );

  api.get(
    '/tags/:id',
    { schema: doc.route({ summary: 'Show a tag', tag, params: ['id'], ok: [200, record], errors: [404] }) },
    async (req) => showItem(db, req, await findOr404(db, TABLE, id(req)), { rules: {}, table: TABLE }),
  );

  api.post(
    '/tags',
    { schema: doc.route({ summary: 'Create a tag', tag, body: body(), ok: [201, record] }) },
    async (req, reply) => {
      const form = pick(req.body, FIELDS, req.lang);
      validate(TABLE, rules(), form, req.lang);
      const row = await insertRow(db, TABLE, form);
      cache.invalidate(TABLE.name);
      return reply.code(201).send(row);
    },
  );

  for (const method of ['put', 'patch'] as const) {
    api[method](
      '/tags/:id',
      {
        schema: doc.route({
          summary: `${method === 'put' ? 'Replace' : 'Change'} a tag`,
          tag,
          params: ['id'],
          body: body(method === 'patch'),
          ok: [200, record],
          errors: [404],
        }),
      },
      async (req) => {
        const row = await findOr404(db, TABLE, id(req));
        const form = pick(req.body, FIELDS, req.lang);
        validate(TABLE, rules(), form, req.lang, method === 'patch' ? { ...row, ...form } : form);
        const updated = await updateRow(db, TABLE, row.id as number, form);
        cache.invalidate(TABLE.name);
        return updated;
      },
    );
  }

  api.delete(
    '/tags/:id',
    {
      preHandler: requireAdmin(app.adminToken),
      schema: doc.route({ summary: 'Delete a tag', tag, params: ['id'], ok: [204], errors: [404], admin: true }),
    },
    async (req, reply) => {
      const row = await findOr404(db, TABLE, id(req));
      await db(TABLE.name).where('id', row.id).delete();
      cache.invalidate(TABLE.name);
      return reply.code(204).send();
    },
  );

  // PUT /tags {"name": "rust"}: the tag with that name, created if it does not exist yet.
  // `tags.name` is UNIQUE in the migrations, which ON CONFLICT needs.
  api.put(
    '/tags',
    { schema: doc.route({ summary: 'Find or create a tag by name', tag, body: body(), ok: [201, record, 200] }) },
    async (req, reply) => {
      const form = pick(req.body, FIELDS, req.lang);
      validate(TABLE, rules(), form, req.lang);
      const { row, existed } = await upsertRow(db, TABLE, form, ['name']);
      cache.invalidate(TABLE.name);
      return reply.code(existed ? 200 : 201).send(row);
    },
  );
}
