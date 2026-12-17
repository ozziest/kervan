import { existsSync } from 'node:fs';
import { build } from './app.js';
import { connect } from './lib/db.js';
import { MemoryEngine, OpenSearch, type SearchEngine } from './lib/search.js';
import { migrate } from './migrate.js';
import { posts } from './schema.js';
import { POSTS_INDEX } from './search.js';
import { Mailer } from './services.js';
import { toRecord } from './lib/db.js';

const required = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`${name} is not set`);
  return value;
};

if (existsSync('.env')) process.loadEnvFile('.env');
const db = connect(required('DATABASE_URL'));

// `npm start -- migrate` applies migrations/<backend>/*.sql and exits.
if (process.argv[2] === 'migrate') {
  await migrate(db);
  await db.destroy();
  process.exit(0);
}

// OpenSearch when SEARCH_URL is set. Otherwise an index in this process: empty at every start,
// so it is rebuilt from the database below.
const searchUrl = process.env.SEARCH_URL ?? '';
const search: SearchEngine = searchUrl ? new OpenSearch(searchUrl) : new MemoryEngine();
await search.ensureIndex(POSTS_INDEX);
if (!searchUrl) {
  const rows = await db(posts.name).whereNull('deleted_at');
  await search.upsert(
    POSTS_INDEX,
    rows.map((r) => toRecord(posts, r)),
  );
}

const server = await build({ db, search, mailer: new Mailer(), adminToken: required('ADMIN_TOKEN') });
await server.listen({ host: process.env.APP_HOST ?? 'localhost', port: Number(process.env.APP_PORT ?? 3000) });
