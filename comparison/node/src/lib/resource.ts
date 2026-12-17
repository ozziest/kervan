// Building blocks the table files share: path ids, lists, finding one row.

import type { FastifyRequest } from 'fastify';
import type { Knex } from 'knex';
import type { Table } from '../schema.js';
import { type Db, type Row, toRecord } from './db.js';
import { badRequest, notFound } from './errors.js';
import { type ListRules, applyFilter, applySort, pagination, parseConditions } from './query.js';
import { type View, loadIncludes, present } from './views.js';

/** A path id: an integer, or 400. */
export function parseId(raw: string): number {
  const n = Number(raw);
  if (!/^[+-]?\d+$/.test(raw) || !Number.isSafeInteger(n)) throw badRequest(`Unacceptable parameter: ${raw}`);
  return n;
}

export const query = (req: FastifyRequest) => req.query as Record<string, string>;

export interface ListOptions {
  table: Table;
  rules: ListRules;
  view?: View;
  softDelete?: string;
  /** Conditions the endpoint always adds (the parent link, `published = true`). */
  scope?: (qb: Knex.QueryBuilder) => void;
}

/** One page: `{ data, pagination }`. The client's filter is ANDed with the endpoint's scope. */
export async function listPage(db: Db, req: FastifyRequest, o: ListOptions) {
  const c = parseConditions(query(req), o.rules, o.table);
  const base = () => {
    const qb = db(o.table.name);
    o.scope?.(qb);
    if (o.softDelete) qb.whereNull(`${o.table.name}.${o.softDelete}`);
    if (c.filter) applyFilter(qb, c.filter, o.table);
    return qb;
  };
  const [{ count }] = await base().count({ count: '*' });
  const qb = base().select(`${o.table.name}.*`);
  applySort(qb, c.sort, o.table);
  const rows = (await qb.limit(c.perPage).offset((c.page - 1) * c.perPage)).map((r: Row) => toRecord(o.table, r));
  const data = rows.map((r) => present(r, o.view, req, c.fields));
  await loadIncludes(db, req, c.with, rows, data);
  return { data, pagination: pagination(Number(count), c, rows.length) };
}

/** The row with this id that passes `scope`, or 404. */
export async function findOr404(
  db: Db,
  table: Table,
  id: number,
  o: { softDelete?: string; scope?: (qb: Knex.QueryBuilder) => void } = {},
): Promise<Row> {
  const qb = db(table.name).where(`${table.name}.id`, id);
  o.scope?.(qb);
  if (o.softDelete) qb.whereNull(o.softDelete);
  const row = await qb.first();
  if (!row) throw notFound(table.name);
  return toRecord(table, row);
}

/** GET one row, with `?with=` includes. */
export async function showItem(
  db: Db,
  req: FastifyRequest,
  row: Row,
  o: { rules: ListRules; view?: View; table: Table },
) {
  const c = parseConditions(query(req), o.rules, o.table);
  const out = [present(row, o.view, req)];
  await loadIncludes(db, req, c.with, [row], out);
  return out[0];
}
