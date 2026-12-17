// Views reshape rows on the response (hidden columns, added values). Includes bring related
// rows when the client asks with `?with=`.

import type { FastifyRequest } from 'fastify';
import type { Knex } from 'knex';
import type { Table } from '../schema.js';
import { type Db, type Row, toRecord } from './db.js';
import { badRequest } from './errors.js';
import type { Relation, Sort } from './query.js';

export interface View {
  hide?: string[];
  map?: (row: Row, req: FastifyRequest) => Row;
}

/** The row as a client sees it: `fields` picks columns, the view hides and maps. */
export function present(row: Row, view: View | undefined, req: FastifyRequest, fields?: string[]): Row {
  let out = { ...row };
  if (view?.map) out = view.map(out, req);
  for (const name of view?.hide ?? []) delete out[name];
  if (fields) {
    const table = Object.keys(row);
    for (const key of Object.keys(out)) {
      if (table.includes(key) && !fields.includes(key)) delete out[key];
    }
  }
  return out;
}

export interface Include {
  relation: Relation;
  view?: View;
  /** Columns a client may pick with `?with=name{a,b}`; none by default. */
  fields?: string[];
  /** has_many only: the order and the most rows per parent. */
  orderBy?: Sort[];
  limit?: number;
  /** Changes the query before it runs (after the link, before the soft delete and the limit). */
  beforeQuery?: (qb: Knex.QueryBuilder, req: FastifyRequest) => void;
  softDelete?: string;
}

export interface WithRequest {
  include: Include;
  fields?: string[];
}

/** `?with=author,posts{title}`. */
export function parseWith(raw: string, includes: Include[]): WithRequest[] {
  const unacceptable = () => badRequest(`Unacceptable with: ${raw}`);
  const tokens = raw.match(/[A-Za-z0-9_]+|[,|{} ]|./g) ?? [];
  const out: WithRequest[] = [];
  let i = 0;
  while (i < tokens.length) {
    const token = tokens[i];
    if (token === ',' || token === '|' || token === ' ') {
      i++;
      continue;
    }
    if (!/^\w+$/.test(token)) throw unacceptable();
    const name = token;
    const inner: string[] = [];
    i++;
    if (tokens[i] === '{') {
      i++;
      while (i < tokens.length && tokens[i] !== '}') {
        if (/^\w+$/.test(tokens[i])) inner.push(tokens[i]);
        else if (![',', '|', ' '].includes(tokens[i])) throw unacceptable();
        i++;
      }
      if (tokens[i] !== '}') throw unacceptable();
      i++;
    }
    const include = includes.find((inc) => inc.relation.name === name);
    if (!include) throw badRequest(`Undefined relation: ${name}`);
    const fields: string[] = [];
    for (const field of inner) {
      if (!include.relation.table.columns.some((c) => c.name === field)) {
        throw badRequest(`It is not a field or a relation: ${name}.${field}`);
      }
      if (!include.fields?.includes(field)) {
        throw badRequest(`The field \`${field}\` cannot be selected in \`${name}\`.`);
      }
      if (!fields.includes(field)) fields.push(field);
    }
    if (out.some((w) => w.include.relation.name === name)) {
      throw badRequest(`\`${name}\` is requested twice in with: ${raw}`);
    }
    out.push({ include, fields: fields.length ? fields : undefined });
  }
  return out;
}

/** One `IN (..)` query per requested relation; the related rows are set on each row by name. */
export async function loadIncludes(db: Db, req: FastifyRequest, withs: WithRequest[], rows: Row[], out: Row[]) {
  for (const { include, fields } of withs) {
    const { relation: rel } = include;
    const keys = [...new Set(rows.map((r) => r[rel.local]).filter((v) => v !== null))];
    let related: Row[] = [];
    if (keys.length) {
      const qb = db(rel.table.name).whereIn(rel.remote, keys as number[]);
      include.beforeQuery?.(qb, req);
      if (include.softDelete) qb.whereNull(include.softDelete);
      for (const [col, order] of include.orderBy ?? []) qb.orderBy(col, order);
      qb.orderBy(rel.table.columns[0].name, 'asc');
      related = (await qb).map((r: Row) => toRecord(rel.table, r));
    }
    const show = (r: Row) => present(r, include.view, req, fields);
    rows.forEach((row, i) => {
      const matching = related.filter((r) => r[rel.remote] === row[rel.local]);
      out[i][rel.name] = rel.many ? matching.slice(0, include.limit).map(show) : matching[0] ? show(matching[0]) : null;
    });
  }
}

export const relation = (name: string, local: string, table: Table, remote: string, many = false): Relation => ({
  name,
  local,
  table,
  remote,
  many,
});
