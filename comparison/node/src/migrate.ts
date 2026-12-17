// Migrations are plain SQL per backend: migrations/<backend>/*.sql, applied once each, in order.

import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import type { Knex } from 'knex';
import { backend } from './lib/db.js';

const DIRS: Record<string, string> = { 'better-sqlite3': 'sqlite', pg: 'postgres', mysql2: 'mysql' };

export async function migrate(db: Knex) {
  const dir = join(import.meta.dirname, '..', 'migrations', DIRS[backend(db)]);
  if (!(await db.schema.hasTable('_migrations'))) {
    await db.schema.createTable('_migrations', (t) => t.string('name').primary());
  }
  const done = new Set((await db('_migrations').select('name')).map((r) => r.name));
  for (const file of readdirSync(dir)
    .filter((f) => f.endsWith('.sql'))
    .sort()) {
    if (done.has(file)) continue;
    const sql = readFileSync(join(dir, file), 'utf8').replace(/--[^\n]*/g, '');
    await db.transaction(async (trx) => {
      for (const statement of sql
        .split(';')
        .map((s) => s.trim())
        .filter(Boolean)) {
        await trx.raw(statement);
      }
      await trx('_migrations').insert({ name: file });
    });
    console.info(`applied ${file}`);
  }
}
