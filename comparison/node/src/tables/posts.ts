// The `posts` table, published twice: `/posts`, and again under its author at
// `/users/:user_id/posts`.

import type { FastifyInstance, FastifyRequest } from 'fastify';
import type { App } from '../app.js';
import { type Row, findRow, insertRow, toRecord, updateRow } from '../lib/db.js';
import { ValidationError, badRequest } from '../lib/errors.js';
import { message, render } from '../lib/i18n.js';
import * as doc from '../lib/openapi.js';
import { type ListRules, OPS, pagination, parseConditions } from '../lib/query.js';
import { findOr404, listPage, parseId, query, showItem } from '../lib/resource.js';
import { highlight, words } from '../lib/search.js';
import { type Rules, integer, max, min, pick, required, timestamp, validate } from '../lib/validation.js';
import { type Include, loadIncludes, present, relation } from '../lib/views.js';
import { requireAdmin } from '../middlewares.js';
import { posts as TABLE, users } from '../schema.js';
import { POSTS_INDEX, syncPost } from '../search.js';
import { PAGINATE_DEFAULTS, publicUser, publicUserFields } from '../shared.js';

/** The fields a request may set. The author (`user_id`) is added where the body names it. */
const FIELDS = ['title', 'body', 'published'];

/** `posts.user_id → users.id`: `?with=author`. */
const AUTHOR = relation('author', 'user_id', users, 'id');
const WITH_AUTHOR: Include = { relation: AUTHOR, view: publicUser };

const rules = (): Rules => [
  ['title', [required(), min(3), max(200)]],
  ['body', [required()]],
];
const insertRules = (): Rules => [...rules(), ['user_id', [required(), integer()]]];

// GET /posts: published posts, newest first.
const LIST: ListRules = {
  perPage: { ...PAGINATE_DEFAULTS, default: 20, max: 50 },
  fields: ['id', 'title', 'user_id', 'created_at'],
  sortable: ['created_at', 'title'],
  defaultSort: [['created_at', 'desc']],
  filters: { title: OPS.TEXT, user_id: OPS.EQUALITY },
  related: [{ relation: AUTHOR, column: 'name', ops: ['eq'] }],
  includes: [WITH_AUTHOR],
};

// GET /posts/search?text=..
const SEARCH: ListRules = {
  perPage: PAGINATE_DEFAULTS,
  fields: ['id', 'title', 'user_id', 'created_at'],
  sortable: ['created_at'],
  filters: { user_id: OPS.EQUALITY },
  includes: [WITH_AUTHOR],
};
const MAX_TEXT = 200;

const SHOW: ListRules = { includes: [WITH_AUTHOR] };
const NESTED: ListRules = { perPage: PAGINATE_DEFAULTS };

const published = (qb: { where: (c: string, v: boolean) => unknown }) => qb.where('posts.published', true);
const live = { softDelete: 'deleted_at' };
const tag = 'posts';
const record = doc.record(TABLE);
const withAuthor = doc.record(TABLE, [], { author: doc.record(users, ['email'], publicUserFields) });

export function posts(api: FastifyInstance, app: App) {
  const { db, search } = app;
  const id = (req: FastifyRequest) => parseId((req.params as { id: string }).id);
  const admin = requireAdmin(app.adminToken);

  // POST /posts: the body names the author, who must exist. Unknown keys are a 400.
  api.post(
    '/posts',
    {
      schema: doc.route({
        summary: 'Create a post',
        tag,
        body: doc.body(TABLE, [...FIELDS, 'user_id'], insertRules(), true),
        ok: [201, record],
      }),
    },
    async (req, reply) => {
      const form = pick(req.body, [...FIELDS, 'user_id'], req.lang, true);
      validate(TABLE, insertRules(), form, req.lang);
      if (!(await findRow(db, users, form.user_id as number))) {
        const text = render(message('reference', { field: 'user_id', value: String(form.user_id) }), req.lang);
        throw new ValidationError({ user_id: [text] });
      }
      const now = timestamp();
      const post = await db.transaction((trx) => insertRow(trx, TABLE, { ...form, created_at: now, updated_at: now }));
      await syncPost(search, post);
      return reply.code(201).send(post);
    },
  );

  api.get(
    '/posts',
    { schema: doc.route({ summary: 'List published posts', tag, list: LIST, ok: [200, doc.page(withAuthor)] }) },
    async (req) => listPage(db, req, { table: TABLE, rules: LIST, scope: published, ...live }),
  );

  // GET /posts/search?text=..: published posts whose title or body has every word, best first.
  // The engine finds ids; the rows (and the `published` check) come from the database.
  api.get(
    '/posts/search',
    {
      schema: doc.route({
        summary: 'Search published posts',
        tag,
        list: { ...SEARCH, text: true },
        ok: [200, doc.page(withAuthor)],
        errors: [503],
      }),
    },
    async (req) => {
      const c = parseConditions(query(req), SEARCH, TABLE);
      const text = query(req).text;
      if (text === undefined) throw badRequest('The text parameter is required.');
      if ([...text].length > MAX_TEXT) {
        throw badRequest(`The text parameter is too long (at most ${MAX_TEXT} characters).`);
      }
      const hits = await search.search(POSTS_INDEX, {
        text,
        equals: [['published', true]],
        filter: c.filter,
        sort: c.sort,
        from: (c.page - 1) * c.perPage,
        size: c.perPage,
      });
      const found = hits.ids.length
        ? await db(TABLE.name).whereIn('id', hits.ids).where('published', true).whereNull('deleted_at')
        : [];
      const rows = hits.ids
        .map((hit) => found.find((r: Row) => Number(r.id) === hit))
        .filter(Boolean)
        .map((r: Row) => toRecord(TABLE, r));
      const data = rows.map((r) => present(r, undefined, req, c.fields));
      await loadIncludes(db, req, c.with, rows, data);
      const wanted = words(text);
      rows.forEach((row, i) => {
        const title = highlight(String(row.title), wanted);
        data[i]._highlight = title.length ? { title } : {};
      });
      return { data, pagination: pagination(hits.total, c, rows.length) };
    },
  );

  // GET /posts/:id: a draft is a 404.
  api.get(
    '/posts/:id',
    {
      schema: doc.route({
        summary: 'Show a published post',
        tag,
        params: ['id'],
        with: ['author'],
        ok: [200, withAuthor],
        errors: [404],
      }),
    },
    async (req) => {
      const post = await findOr404(db, TABLE, id(req), { ...live, scope: published });
      return showItem(db, req, post, { rules: SHOW, table: TABLE });
    },
  );

  // PUT and PATCH /posts/:id: the author does not change.
  for (const method of ['put', 'patch'] as const) {
    api[method](
      '/posts/:id',
      {
        schema: doc.route({
          summary: method === 'put' ? 'Replace a post' : 'Change a post',
          tag,
          params: ['id'],
          body: doc.body(TABLE, FIELDS, rules(), true, method === 'patch'),
          ok: [200, record],
          errors: [404],
        }),
      },
      async (req) => {
        const post = await db.transaction(async (trx) => {
          const post = await findOr404(trx, TABLE, id(req), live);
          const form = pick(req.body, FIELDS, req.lang, true);
          validate(TABLE, rules(), form, req.lang, method === 'patch' ? { ...post, ...form } : form);
          return updateRow(trx, TABLE, post.id as number, { ...form, updated_at: timestamp() });
        });
        await syncPost(search, post);
        return post;
      },
    );
  }

  // DELETE /posts/:id keeps the row; DELETE /posts/:id/force removes it. Admins only.
  api.delete(
    '/posts/:id',
    {
      preHandler: admin,
      schema: doc.route({ summary: 'Delete a post', tag, params: ['id'], ok: [204], errors: [404], admin: true }),
    },
    async (req, reply) => {
      const post = await findOr404(db, TABLE, id(req), live);
      await db(TABLE.name).where('id', post.id).update({ deleted_at: timestamp() });
      await syncPost(search, { id: post.id as number, deleted: true });
      return reply.code(204).send();
    },
  );
  api.delete(
    '/posts/:id/force',
    {
      preHandler: admin,
      schema: doc.route({
        summary: 'Delete a post for good',
        tag,
        params: ['id'],
        ok: [204],
        errors: [404],
        admin: true,
      }),
    },
    async (req, reply) => {
      const post = await findOr404(db, TABLE, id(req));
      await db(TABLE.name).where('id', post.id).delete();
      await syncPost(search, { id: post.id as number, deleted: true });
      return reply.code(204).send();
    },
  );
}

/** The posts table under its author: the user must exist, and `user_id` comes from the path. */
export function userPosts(api: FastifyInstance, app: App) {
  const { db, search } = app;
  const userId = async (req: FastifyRequest) => {
    const user = await findOr404(db, users, parseId((req.params as { user_id: string }).user_id));
    return user.id as number;
  };

  // POST /users/:user_id/posts
  api.post(
    '/users/:user_id/posts',
    {
      schema: doc.route({
        summary: 'Create a post for a user',
        tag,
        params: ['user_id'],
        body: doc.body(TABLE, FIELDS, rules()),
        ok: [201, record],
        errors: [404],
      }),
    },
    async (req, reply) => {
      const user_id = await userId(req);
      const form = pick(req.body, FIELDS, req.lang);
      validate(TABLE, rules(), form, req.lang);
      const now = timestamp();
      const post = await insertRow(db, TABLE, { ...form, user_id, created_at: now, updated_at: now });
      await syncPost(search, post);
      return reply.code(201).send(post);
    },
  );

  // GET /users/:user_id/posts: the user's published posts.
  api.get(
    '/users/:user_id/posts',
    {
      schema: doc.route({
        summary: "List a user's published posts",
        tag,
        params: ['user_id'],
        list: NESTED,
        ok: [200, doc.page(record)],
        errors: [404],
      }),
    },
    async (req) => {
      const user_id = await userId(req);
      return listPage(db, req, {
        table: TABLE,
        rules: NESTED,
        ...live,
        scope: (qb) => qb.where('posts.user_id', user_id).where('posts.published', true),
      });
    },
  );
}
