// The `users` table: who signs up, what a list shows, and when a user may be deleted.

import type { FastifyInstance, FastifyRequest } from 'fastify';
import type { App } from '../app.js';
import { type Db, type Row, insertRow, updateRow } from '../lib/db.js';
import { HttpError, badRequest } from '../lib/errors.js';
import * as doc from '../lib/openapi.js';
import type { ListRules } from '../lib/query.js';
import { findOr404, listPage, parseId, showItem } from '../lib/resource.js';
import {
  type Rules,
  between,
  email,
  integer,
  max,
  min,
  pick,
  required,
  timestamp,
  validate,
} from '../lib/validation.js';
import { type Include, relation } from '../lib/views.js';
import { SIGNUP_LIMIT, noticeAdmin, requireAdmin } from '../middlewares.js';
import { posts, users as TABLE } from '../schema.js';
import { PAGINATE_DEFAULTS, publicUser, publicUserFields } from '../shared.js';

/** The fields a request may set after sign-up. The email is set once, at sign-up. */
const FIELDS = ['name', 'age'];

const rules = (): Rules => [
  ['name', [required(), min(2), max(50)]],
  ['age', [integer(), between(13, 130)]],
];
const insertRules = (): Rules => [...rules(), ['email', [required(), email(), max(255)]]];

/** `?with=posts`: the user's newest 10 posts without their body. Drafts only for admins. */
const POSTS: Include = {
  relation: relation('posts', 'id', posts, 'user_id', true),
  view: { hide: ['body'] },
  orderBy: [['created_at', 'desc']],
  limit: 10,
  softDelete: 'deleted_at',
  beforeQuery: (qb, req) => {
    if (!req.admin) qb.where('published', true);
  },
};
const SHOW: ListRules = { includes: [POSTS] };
const LIST: ListRules = { perPage: PAGINATE_DEFAULTS };

const record = doc.record(TABLE);
const tag = 'users';

export function users(api: FastifyInstance, app: App) {
  const { db } = app;
  const id = (req: FastifyRequest) => parseId((req.params as { id: string }).id);

  // POST /users: sign up.
  api.post(
    '/users',
    {
      config: { rateLimit: SIGNUP_LIMIT },
      schema: doc.route({
        summary: 'Sign up',
        tag,
        body: doc.body(TABLE, [...FIELDS, 'email'], insertRules()),
        ok: [201, record],
        errors: [429],
      }),
    },
    async (req, reply) => {
      const form = pick(req.body, [...FIELDS, 'email'], req.lang);
      validate(TABLE, insertRules(), form, req.lang);
      const now = timestamp();
      Object.assign(form, { created_at: now, updated_at: now });
      const user = await db.transaction(async (trx) => {
        form.email = String(form.email).toLowerCase();
        await emailMustBeUnique(trx, form.email as string);
        return insertRow(trx, TABLE, form);
      });
      // Mail cannot be undone, so it runs only after the user row is committed.
      app.mailer.sendWelcome(user.email as string).catch((err) => req.log.error(err));
      return reply.code(201).send(user);
    },
  );

  // GET /users: lists do not show emails.
  api.get(
    '/users',
    {
      schema: doc.route({
        summary: 'List users',
        tag,
        list: LIST,
        ok: [200, doc.page(doc.record(TABLE, ['email'], publicUserFields))],
      }),
    },
    async (req) => listPage(db, req, { table: TABLE, rules: LIST, view: publicUser }),
  );

  // GET /users/:id, and ?with=posts.
  api.get(
    '/users/:id',
    {
      preHandler: noticeAdmin(app.adminToken),
      schema: doc.route({
        summary: 'Show a user',
        tag,
        params: ['id'],
        with: ['posts'],
        ok: [200, doc.record(TABLE, [], { posts: { type: 'array', items: doc.record(posts, ['body']) } })],
        errors: [404],
      }),
    },
    async (req) => showItem(db, req, await findOr404(db, TABLE, id(req)), { rules: SHOW, table: TABLE }),
  );

  // PUT and PATCH /users/:id. PATCH rules see the stored row with the sent fields on top.
  for (const method of ['put', 'patch'] as const) {
    api[method](
      '/users/:id',
      {
        schema: doc.route({
          summary: method === 'put' ? 'Replace a user' : 'Change a user',
          tag,
          params: ['id'],
          body: doc.body(TABLE, FIELDS, rules(), false, method === 'patch'),
          ok: [200, record],
          errors: [404],
        }),
      },
      async (req) => {
        const user = await findOr404(db, TABLE, id(req));
        const form = pick(req.body, FIELDS, req.lang);
        validate(TABLE, rules(), form, req.lang, method === 'patch' ? { ...user, ...form } : form);
        return updateRow(db, TABLE, user.id as number, { ...form, updated_at: timestamp() });
      },
    );
  }

  // DELETE /users/:id: admins only, and never a user who still has posts.
  api.delete(
    '/users/:id',
    {
      preHandler: requireAdmin(app.adminToken),
      schema: doc.route({ summary: 'Delete a user', tag, params: ['id'], ok: [204], errors: [404], admin: true }),
    },
    async (req, reply) => {
      await db.transaction(async (trx) => {
        const user = await findOr404(trx, TABLE, id(req));
        await refuseIfUserHasPosts(trx, user);
        await trx(TABLE.name).where('id', user.id).delete();
      });
      return reply.code(204).send();
    },
  );
}

async function emailMustBeUnique(db: Db, address: string) {
  if (await db(TABLE.name).where('email', address).first()) {
    throw badRequest('The email is already in use.');
  }
}

/** Counts soft-deleted posts too: their rows still reference the user. */
async function refuseIfUserHasPosts(db: Db, user: Row) {
  const [{ count }] = await db(posts.name).where('user_id', user.id).count({ count: '*' });
  if (Number(count) > 0) throw new HttpError(409, `The user still has ${count} post(s).`);
}
