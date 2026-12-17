// Full-text search: an index definition, an engine in this process, and OpenSearch.

import type { Row } from './db.js';
import type { Filter } from './query.js';

export interface SearchIndex {
  name: string;
  /** Text columns that are searched, with their weights (1 by default). */
  fields: string[];
  weights: Record<string, number>;
  /** Columns kept for filters and sorting. */
  keys: string[];
}

export interface SearchQuery {
  text: string;
  equals: [string, unknown][];
  /** The client's `?q=`, on index keys only. */
  filter?: Filter;
  sort: [string, 'asc' | 'desc'][];
  from: number;
  size: number;
}

export interface SearchHits {
  ids: number[];
  total: number;
}

export interface SearchEngine {
  ensureIndex(index: SearchIndex): Promise<void>;
  upsert(index: SearchIndex, rows: Row[]): Promise<void>;
  remove(index: SearchIndex, ids: number[]): Promise<void>;
  search(index: SearchIndex, query: SearchQuery): Promise<SearchHits>;
}

const document = (index: SearchIndex, row: Row): Row =>
  Object.fromEntries([...index.fields, ...index.keys].map((c) => [c, row[c]]));

export const words = (text: string) =>
  text
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean)
    .map((w) => w.toLowerCase());

/** A typo away: none for words up to 2 letters, 1 up to 5, else 2 (Damerau–Levenshtein). */
export function close(a: string, b: string): boolean {
  const n = [...b].length;
  const allowed = n <= 2 ? 0 : n <= 5 ? 1 : 2;
  return allowed > 0 && distance([...a], [...b]) <= allowed;
}

function distance(a: string[], b: string[]): number {
  const d = Array.from({ length: a.length + 1 }, (_, i) =>
    Array.from({ length: b.length + 1 }, (_, j) => (i === 0 ? j : j === 0 ? i : 0)),
  );
  for (let i = 1; i <= a.length; i++) {
    for (let j = 1; j <= b.length; j++) {
      let best = Math.min(d[i - 1][j] + 1, d[i][j - 1] + 1, d[i - 1][j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
      if (i > 1 && j > 1 && a[i - 1] === b[j - 2] && a[i - 2] === b[j - 1]) {
        best = Math.min(best, d[i - 2][j - 2] + 1);
      }
      d[i][j] = best;
    }
  }
  return d[a.length][b.length];
}

/** Every word must be in a field (or a typo away); a word in a heavier field scores more. */
function score(index: SearchIndex, doc: Row, wanted: string[]): number | null {
  if (!wanted.length) return null;
  const fields = index.fields.map((f) => [index.weights[f] ?? 1, words(String(doc[f] ?? ''))] as const);
  let total = 0;
  for (const word of wanted) {
    const best = Math.max(
      0,
      ...fields.map(([weight, stored]) =>
        stored.includes(word) ? 2 * weight : stored.some((s) => close(s, word)) ? weight : 0,
      ),
    );
    if (!best) return null;
    total += best;
  }
  return total;
}

const compare = (a: unknown, b: unknown): number => {
  if (typeof a === 'number' && typeof b === 'number') return a - b;
  if (typeof a === 'boolean' && typeof b === 'boolean') return Number(a) - Number(b);
  return String(a) < String(b) ? -1 : String(a) > String(b) ? 1 : 0;
};

function matches(filter: Filter, doc: Row): boolean {
  if (!('cond' in filter)) {
    return filter.group === 'or'
      ? filter.items.some((f) => matches(f, doc))
      : filter.items.every((f) => matches(f, doc));
  }
  const { field, op, value } = filter.cond;
  const stored = doc[field.column];
  const values = Array.isArray(value) ? value : [value];
  if (stored === null || stored === undefined) return op === 'null';
  const c = (i: number) => compare(stored, values[i]);
  switch (op) {
    case 'eq':
      return stored === value;
    case 'neq':
      return stored !== value;
    case 'gt':
      return c(0) > 0;
    case 'gte':
      return c(0) >= 0;
    case 'lt':
      return c(0) < 0;
    case 'lte':
      return c(0) <= 0;
    case 'in':
      return values.includes(stored);
    case 'notIn':
      return !values.includes(stored);
    case 'between':
      return c(0) >= 0 && c(1) <= 0;
    case 'notBetween':
      return c(0) < 0 || c(1) > 0;
    case 'notNull':
      return true;
    default:
      return false;
  }
}

/** The filter as an OpenSearch bool query. */
function toQuery(filter: Filter): unknown {
  if (!('cond' in filter)) {
    const items = filter.items.map(toQuery);
    return { bool: filter.group === 'or' ? { should: items, minimum_should_match: 1 } : { filter: items } };
  }
  const { field, op, value } = filter.cond;
  const col = field.column;
  const [a, b] = Array.isArray(value) ? value : [value];
  const not = (q: unknown) => ({ bool: { must_not: [q] } });
  switch (op) {
    case 'eq':
      return { term: { [col]: value } };
    case 'neq':
      return not({ term: { [col]: value } });
    case 'gt':
    case 'gte':
    case 'lt':
    case 'lte':
      return { range: { [col]: { [op]: value } } };
    case 'in':
      return { terms: { [col]: value } };
    case 'notIn':
      return not({ terms: { [col]: value } });
    case 'between':
      return { range: { [col]: { gte: a, lte: b } } };
    case 'notBetween':
      return not({ range: { [col]: { gte: a, lte: b } } });
    case 'null':
      return not({ exists: { field: col } });
    case 'notNull':
      return { exists: { field: col } };
    default:
      throw new Error(`the search engine cannot apply ${op}`);
  }
}

/** An index in this process: empty at every start. Fine for trying the API, not for production. */
export class MemoryEngine implements SearchEngine {
  private indexes = new Map<string, Map<number, Row>>();

  private docs(index: SearchIndex) {
    let docs = this.indexes.get(index.name);
    if (!docs) this.indexes.set(index.name, (docs = new Map()));
    return docs;
  }

  async ensureIndex(index: SearchIndex) {
    this.docs(index);
  }

  async upsert(index: SearchIndex, rows: Row[]) {
    for (const row of rows) this.docs(index).set(row.id as number, document(index, row));
  }

  async remove(index: SearchIndex, ids: number[]) {
    for (const id of ids) this.docs(index).delete(id);
  }

  async search(index: SearchIndex, query: SearchQuery): Promise<SearchHits> {
    const wanted = words(query.text);
    const hits: { id: number; doc: Row; score: number }[] = [];
    for (const [id, doc] of this.docs(index)) {
      if (!query.equals.every(([col, value]) => doc[col] === value)) continue;
      if (query.filter && !matches(query.filter, doc)) continue;
      const s = score(index, doc, wanted);
      if (s !== null) hits.push({ id, doc, score: s });
    }
    hits.sort((a, b) => {
      for (const [col, order] of query.sort) {
        const [x, y] = [a.doc[col], b.doc[col]];
        if (x == null || y == null) {
          if (x != y) return x == null ? 1 : -1;
          continue;
        }
        const c = compare(x, y);
        if (c) return order === 'asc' ? c : -c;
      }
      return b.score - a.score || a.id - b.id;
    });
    return { ids: hits.slice(query.from, query.from + query.size).map((h) => h.id), total: hits.length };
  }
}

/** OpenSearch over HTTP: one index per definition, named `<prefix>-<name>`. */
export class OpenSearch implements SearchEngine {
  constructor(
    private url: string,
    private prefix = 'golden',
  ) {}

  private async call(method: string, path: string, body?: unknown, ok404 = false) {
    const res = await fetch(`${this.url.replace(/\/$/, '')}/${path}`, {
      method,
      headers: { 'content-type': body && path.endsWith('_bulk') ? 'application/x-ndjson' : 'application/json' },
      body: typeof body === 'string' ? body : body === undefined ? undefined : JSON.stringify(body),
    });
    if (!res.ok && !(ok404 && res.status === 404)) throw new Error(`OpenSearch ${res.status}: ${await res.text()}`);
    return res.status === 404 ? null : res.json();
  }

  private name = (index: SearchIndex) => `${this.prefix}-${index.name}`;

  async ensureIndex(index: SearchIndex) {
    if (await this.call('HEAD', this.name(index), undefined, true).catch(() => null)) return;
    const properties: Record<string, unknown> = {};
    for (const f of index.fields) properties[f] = { type: 'text' };
    for (const k of index.keys)
      properties[k] = { type: k.endsWith('_at') ? 'date' : k === 'published' ? 'boolean' : 'long' };
    await this.call('PUT', this.name(index), { mappings: { properties } });
  }

  async upsert(index: SearchIndex, rows: Row[]) {
    if (!rows.length) return;
    const lines = rows.flatMap((row) => [
      JSON.stringify({ index: { _index: this.name(index), _id: String(row.id) } }),
      JSON.stringify(document(index, row)),
    ]);
    await this.call('POST', '_bulk?refresh=true', lines.join('\n') + '\n');
  }

  async remove(index: SearchIndex, ids: number[]) {
    for (const id of ids) await this.call('DELETE', `${this.name(index)}/_doc/${id}?refresh=true`, undefined, true);
  }

  async search(index: SearchIndex, query: SearchQuery): Promise<SearchHits> {
    const body = {
      from: query.from,
      size: query.size,
      track_total_hits: true,
      _source: false,
      query: {
        bool: {
          must: {
            multi_match: {
              query: query.text,
              fields: index.fields.map((f) => `${f}^${index.weights[f] ?? 1}`),
              operator: 'and',
              fuzziness: 'AUTO',
            },
          },
          filter: [
            ...query.equals.map(([col, value]) => ({ term: { [col]: value } })),
            ...(query.filter ? [toQuery(query.filter)] : []),
          ],
        },
      },
      sort: [...query.sort.map(([col, order]) => ({ [col]: order })), '_score', { _id: 'asc' }],
    };
    const res = await this.call('POST', `${this.name(index)}/_search`, body);
    return { ids: res.hits.hits.map((h: { _id: string }) => Number(h._id)), total: res.hits.total.value };
  }
}

// ---- highlight ---------------------------------------------------------------------------------

type Part = { text: string; match?: true };
const FRAGMENT = 150;
const MAX_FRAGMENTS = 3;
const LEAD = 40;

/** The matching words of `text` as plain parts, in up to 3 fragments of about 150 characters. */
export function highlight(text: string, wanted: string[]): Part[][] {
  const chars = [...text];
  const isWord = (c: string) => /[\p{L}\p{N}]/u.test(c);
  const hits: [number, number][] = [];
  for (let i = 0; i < chars.length;) {
    if (!isWord(chars[i])) {
      i++;
      continue;
    }
    const start = i;
    while (i < chars.length && isWord(chars[i])) i++;
    const word = chars.slice(start, i).join('').toLowerCase();
    if (wanted.some((w) => w === word || close(word, w))) hits.push([start, i]);
  }
  if (!hits.length) return [];
  const space = (i: number) => /\s/.test(chars[i]);
  let windows: [number, number][] = [];
  if (chars.length <= FRAGMENT) {
    windows = [[0, chars.length]];
  } else {
    for (const [start, end] of hits) {
      const last = windows[windows.length - 1];
      if (last && end <= last[1]) continue;
      let from = Math.max(0, start - LEAD);
      if (from > 0)
        for (let i = from; i < start; i++)
          if (space(i - 1)) {
            from = i;
            break;
          }
      let to = Math.max(Math.min(from + FRAGMENT, chars.length), end);
      if (to < chars.length)
        for (let i = to; i >= end; i--)
          if (space(i)) {
            to = i;
            break;
          }
      if (last && from <= last[1]) last[1] = Math.max(to, last[1]);
      else if (windows.length === MAX_FRAGMENTS) break;
      else windows.push([from, to]);
    }
  }
  return windows.map(([start, end]) => {
    const parts: Part[] = [];
    let at = start;
    for (const [s, e] of hits.filter(([s, e]) => s >= start && e <= end)) {
      if (s > at) parts.push({ text: chars.slice(at, s).join('') });
      parts.push({ text: chars.slice(s, e).join(''), match: true });
      at = e;
    }
    if (at < end) parts.push({ text: chars.slice(at, end).join('') });
    return parts;
  });
}
