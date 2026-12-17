// The database: SQLite, PostgreSQL or MySQL from DATABASE_URL, and rows as JSON values.

import knex, { type Knex } from 'knex';
import type { Table } from '../schema.js';
import { timestamp } from './validation.js';

export type Db = Knex | Knex.Transaction;
export type Row = Record<string, any>;

export function connect(url: string): Knex {
  if (url.startsWith('sqlite:')) {
    const filename = url.replace(/^sqlite:(\/\/)?/, '').split('?')[0];
    return knex({ client: 'better-sqlite3', connection: { filename }, useNullAsDefault: true });
  }
  if (url.startsWith('postgres')) return knex({ client: 'pg', connection: url });
  if (url.startsWith('mysql')) return knex({ client: 'mysql2', connection: url });
  throw new Error(`unsupported DATABASE_URL: ${url}`);
}

export const backend = (db: Db) => db.client.config.client as string;

/** A database row as the API shows it: column order, booleans, numbers and timestamps typed. */
export function toRecord(table: Table, row: Row): Row {
  const out: Row = {};
  for (const col of table.columns) {
    const value = row[col.name];
    if (value === null || value === undefined) {
      out[col.name] = null;
    } else if (col.type === 'boolean') {
      out[col.name] = value === true || value === 1 || value === '1';
    } else if (col.type === 'bigint' || col.type === 'integer') {
      out[col.name] = Number(value);
    } else if (col.type === 'timestamp') {
      out[col.name] = value instanceof Date ? timestamp(value) : String(value);
    } else {
      out[col.name] = value;
    }
  }
  return out;
}

/** Values for the database: timestamps as dates where the driver wants them. */
function toDb(db: Db, table: Table, form: Row): Row {
  if (backend(db) === 'better-sqlite3') {
    const out: Row = {};
    for (const [key, value] of Object.entries(form)) {
      out[key] = typeof value === 'boolean' ? (value ? 1 : 0) : value;
    }
    return out;
  }
  const out: Row = {};
  for (const [key, value] of Object.entries(form)) {
    const col = table.columns.find((c) => c.name === key);
    out[key] = col?.type === 'timestamp' && typeof value === 'string' ? new Date(value) : value;
  }
  return out;
}

export async function insertRow(db: Db, table: Table, form: Row): Promise<Row> {
  if (backend(db) === 'mysql2') {
    const [id] = await db(table.name).insert(toDb(db, table, form));
    return findRow(db, table, id) as Promise<Row>;
  }
  const [row] = await db(table.name)
    .insert(toDb(db, table, form))
    .returning('*');
  return toRecord(table, row);
}

export async function updateRow(db: Db, table: Table, id: number, form: Row): Promise<Row> {
  if (Object.keys(form).length)
    await db(table.name)
      .where('id', id)
      .update(toDb(db, table, form));
  return findRow(db, table, id) as Promise<Row>;
}

export async function findRow(db: Db, table: Table, id: number): Promise<Row | undefined> {
  const row = await db(table.name).where('id', id).first();
  return row && toRecord(table, row);
}

/** INSERT .. ON CONFLICT (columns) DO UPDATE, and whether the row was there before. */
export async function upsertRow(db: Db, table: Table, form: Row, conflict: string[]) {
  const where = Object.fromEntries(conflict.map((c) => [c, form[c]]));
  const existed = !!(await db(table.name).where(where).first());
  const query = db(table.name)
    .insert(toDb(db, table, form))
    .onConflict(conflict)
    .merge();
  if (backend(db) === 'mysql2') await query;
  else await query.returning('*');
  const row = await db(table.name).where(where).first();
  return { row: toRecord(table, row), existed };
}
