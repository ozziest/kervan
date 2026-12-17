// Route schemas for @fastify/swagger: built from the same tables, rules and list settings the
// handlers use, so the document cannot drift from them. They document only: the app turns
// Fastify's own validation and serialization off.

import type { FastifySchema } from 'fastify';
import type { Column, Table } from '../schema.js';
import type { ListRules } from './query.js';
import type { Rules } from './validation.js';

type Schema = Record<string, unknown>;

const columnSchema = (col: Column): Schema => {
  const type = {
    bigint: { type: 'integer', format: 'int64' },
    integer: { type: 'integer', format: 'int32' },
    varchar: { type: 'string', maxLength: col.max },
    text: { type: 'string' },
    boolean: { type: 'boolean' },
    timestamp: { type: 'string', format: 'date-time' },
  }[col.type];
  return col.nullable ? { ...type, nullable: true } : type;
};

/** A row as the response shows it: hidden columns left out, added values documented. */
export function record(table: Table, hide: string[] = [], extra: Record<string, Schema> = {}): Schema {
  const shown = table.columns.filter((c) => !hide.includes(c.name));
  return {
    type: 'object',
    properties: { ...Object.fromEntries(shown.map((c) => [c.name, columnSchema(c)])), ...extra },
    required: shown.map((c) => c.name),
  };
}

/** A request body: the fillable columns, with what the rules add. */
export function body(table: Table, fillable: string[], rules: Rules, strict = false, patch = false): Schema {
  const properties: Record<string, Schema> = {};
  const required: string[] = [];
  for (const name of fillable) {
    const col = table.columns.find((c) => c.name === name)!;
    const prop = { ...columnSchema(col) };
    const text = col.type === 'varchar' || col.type === 'text';
    for (const rule of rules.find(([f]) => f === name)?.[1] ?? []) {
      const [kind, a, b] = rule.doc;
      if (kind === 'required' && !patch) required.push(name);
      if (kind === 'email') prop.format = 'email';
      if (kind === 'min' || kind === 'between') prop[text ? 'minLength' : 'minimum'] = a;
      if (kind === 'max') prop[text ? 'maxLength' : 'maximum'] = a;
      if (kind === 'between') prop[text ? 'maxLength' : 'maximum'] = b;
    }
    properties[name] = prop;
  }
  return { type: 'object', properties, required, additionalProperties: !strict };
}

const ERROR = { type: 'object', properties: { error: { type: 'string' } }, required: ['error'] };
const VALIDATION = {
  type: 'object',
  properties: { errors: { type: 'object', additionalProperties: { type: 'array', items: { type: 'string' } } } },
};

const PAGINATION = {
  type: 'object',
  properties: Object.fromEntries(
    ['total', 'lastPage', 'perPage', 'currentPage', 'from', 'to'].map((k) => [k, { type: 'integer' }]),
  ),
};

export const page = (item: Schema): Schema => ({
  type: 'object',
  properties: { data: { type: 'array', items: item }, pagination: PAGINATION },
});

const DESCRIPTIONS: Record<number, string> = {
  200: 'OK.',
  201: 'Created.',
  204: 'Done.',
  400: 'The request is not valid.',
  401: 'The admin token is missing or wrong.',
  404: 'The item is not found.',
  413: 'The body is too large.',
  429: 'Too many requests.',
  500: 'Internal server error.',
  503: 'The search engine is unavailable.',
};

export interface RouteDoc {
  summary: string;
  tag: string;
  params?: string[];
  list?: ListRules & { text?: boolean };
  with?: string[];
  body?: Schema;
  ok: [status: number, schema?: Schema] | [status: number, schema: Schema, alsoStatus: number];
  errors?: number[];
  admin?: boolean;
}

export function route(doc: RouteDoc): FastifySchema {
  const querystring: Record<string, Schema> = {};
  if (doc.list?.perPage) {
    querystring.page = { type: 'integer', minimum: 1 };
    querystring.per_page = { type: 'integer', minimum: doc.list.perPage.min, maximum: doc.list.perPage.max };
  }
  if (doc.list?.fields) querystring.fields = { type: 'string', description: `Any of: ${doc.list.fields.join(', ')}` };
  if (doc.list?.sortable) {
    querystring.sort = { type: 'string', description: `Any of: ${doc.list.sortable.join(', ')}; - for descending` };
  }
  if (doc.list?.filters) querystring.q = { type: 'string', description: 'A JSON filter.' };
  const withs = doc.with ?? doc.list?.includes?.map((i) => i.relation.name);
  if (withs?.length) querystring.with = { type: 'string', description: `Any of: ${withs.join(', ')}` };
  if (doc.list?.text) querystring.text = { type: 'string', maxLength: 200 };

  const [status, schema, also] = doc.ok;
  const response: Record<number, Schema> = {
    [status]: schema
      ? { description: DESCRIPTIONS[status], ...schema }
      : { description: DESCRIPTIONS[status], type: 'null' },
  };
  if (also) response[also] = { description: DESCRIPTIONS[also], ...schema };
  const errors = [400, ...(doc.errors ?? []), ...(doc.admin ? [401] : []), ...(doc.body ? [413] : []), 500];
  for (const code of errors.sort()) {
    response[code] = { description: DESCRIPTIONS[code], ...(code === 400 && doc.body ? VALIDATION : ERROR) };
  }
  return {
    summary: doc.summary,
    tags: [doc.tag],
    headers: { type: 'object', properties: { 'Accept-Language': { type: 'string', example: 'tr' } } },
    ...(doc.params && {
      params: { type: 'object', properties: Object.fromEntries(doc.params.map((p) => [p, { type: 'integer' }])) },
    }),
    ...(Object.keys(querystring).length && { querystring: { type: 'object', properties: querystring } }),
    ...(doc.body && { body: doc.body }),
    response,
    ...(doc.admin && { security: [{ adminToken: [] }] }),
  };
}
