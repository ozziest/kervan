// What a list request may ask in its query string: page, fields, sort, q (filter), with, and
// how it becomes SQL. Every parameter is closed until the endpoint opens it.

import type { Knex } from 'knex';
import { type Table, column } from '../schema.js';
import { badRequest } from './errors.js';
import { render } from './i18n.js';
import { typeError } from './validation.js';
import { type Include, type WithRequest, parseWith } from './views.js';

export type Op =
  | 'eq'
  | 'neq'
  | 'gt'
  | 'gte'
  | 'lt'
  | 'lte'
  | 'like'
  | 'notLike'
  | 'in'
  | 'notIn'
  | 'between'
  | 'notBetween'
  | 'null'
  | 'notNull';

const SUFFIX: Record<string, Op> = {
  $not: 'neq',
  $gt: 'gt',
  $gte: 'gte',
  $lt: 'lt',
  $lte: 'lte',
  $like: 'like',
  $notLike: 'notLike',
  $in: 'in',
  $notIn: 'notIn',
  $between: 'between',
  $notBetween: 'notBetween',
};

const LABEL: Record<Op, string> = {
  eq: '=',
  neq: '<>',
  gt: '>',
  gte: '>=',
  lt: '<',
  lte: '<=',
  like: 'like',
  notLike: 'not like',
  in: 'in',
  notIn: 'not in',
  between: 'between',
  notBetween: 'not between',
  null: 'is null',
  notNull: 'is not null',
};

export const OPS = {
  EQUALITY: ['eq', 'neq'] as Op[],
  TEXT: ['eq', 'neq', 'like', 'notLike'] as Op[],
};

export interface Relation {
  name: string;
  local: string;
  table: Table;
  remote: string;
  many: boolean;
}

export interface PerPage {
  default: number;
  min: number;
  max: number;
}

export interface ListRules {
  perPage?: PerPage;
  fields?: string[];
  sortable?: string[];
  defaultSort?: Sort[];
  filters?: Record<string, Op[]>;
  related?: { relation: Relation; column: string; ops: Op[] }[];
  includes?: Include[];
}

export type Sort = [column: string, order: 'asc' | 'desc'];

type Field = { relation?: Relation; table: Table; column: string };
type Cond = { field: Field; op: Op; value: unknown };
export type Filter = { cond: Cond } | { group: 'and' | 'or'; items: Filter[] };

export interface Conditions {
  page: number;
  perPage: number;
  fields?: string[];
  sort: Sort[];
  filter?: Filter;
  with: WithRequest[];
}

const MAX_DEPTH = 6;
const MAX_CONDITIONS = 40;
const MAX_IN = 100;

export function parseConditions(query: Record<string, string>, rules: ListRules, table: Table): Conditions {
  for (const name of Object.keys(query)) {
    const open: Record<string, boolean> = {
      fields: !!rules.fields,
      sort: !!rules.sortable,
      q: !!rules.filters || !!rules.related,
      with: !!rules.includes?.length,
      trashed: false,
      page: !!rules.perPage,
      per_page: !!rules.perPage,
    };
    if (name in open && !open[name]) {
      throw badRequest(`The \`${name}\` parameter is not enabled on this endpoint.`);
    }
  }
  const conditions: Conditions = { page: 1, perPage: 0, sort: rules.defaultSort ?? [], with: [] };
  if (rules.perPage) Object.assign(conditions, parsePage(query, rules.perPage));
  if (query.fields !== undefined) conditions.fields = parseFields(query.fields, rules.fields!, table);
  if (query.sort?.trim()) conditions.sort = parseSort(query.sort, rules.sortable!, table);
  if (query.q !== undefined) conditions.filter = parseFilter(query.q, rules, table);
  if (query.with?.trim()) conditions.with = parseWith(query.with, rules.includes ?? []);
  return conditions;
}

function parsePage(query: Record<string, string>, rules: PerPage) {
  const page = /^\d+$/.test(query.page ?? '') && Number(query.page) >= 1 ? Number(query.page) : 1;
  const raw = query.per_page;
  if (raw === undefined) return { page, perPage: rules.default };
  const n = /^\d+$/.test(raw) ? Number(raw) : NaN;
  if (!(n >= rules.min && n <= rules.max)) {
    throw badRequest(
      `Unacceptable 'per_page' value! Current value is '${raw}'. It should be between ${rules.min}-${rules.max}`,
    );
  }
  return { page, perPage: n };
}

function parseFields(raw: string, allowed: string[], table: Table): string[] | undefined {
  if (!raw.trim() || raw.trim() === '*') return undefined;
  const picked: string[] = [];
  for (const name of raw
    .split(',')
    .map((n) => n.trim())
    .filter(Boolean)) {
    if (!column(table, name)) throw badRequest(`Undefined column names: ${name}`);
    if (!allowed.includes(name)) {
      throw badRequest(`The field \`${name}\` cannot be selected on this endpoint.`);
    }
    if (!picked.includes(name)) picked.push(name);
  }
  return picked;
}

function parseSort(raw: string, allowed: string[], table: Table): Sort[] {
  const out: Sort[] = [];
  for (const item of raw
    .split(',')
    .map((i) => i.trim())
    .filter(Boolean)) {
    const desc = item.startsWith('-');
    const name = desc ? item.slice(1) : item.replace(/^\+/, '');
    if (!column(table, name)) throw badRequest(`Undefined column names: ${name}`);
    if (!allowed.includes(name)) {
      throw badRequest(`Sorting by \`${name}\` is not allowed. Allowed: ${allowed.join(', ')}`);
    }
    if (out.some(([c]) => c === name)) throw badRequest(`\`${name}\` is sorted twice.`);
    out.push([name, desc ? 'desc' : 'asc']);
  }
  return out;
}

// ---- q: the JSON filter ----------------------------------------------------------------------

export function parseFilter(raw: string, rules: ListRules, table: Table): Filter {
  let json: unknown;
  try {
    json = JSON.parse(raw);
  } catch {
    throw badRequest(`Unacceptable query string: ${raw}`);
  }
  let count = 0;

  const node = (value: unknown, depth: number): [prefix: 'and' | 'or' | undefined, Filter] => {
    if (depth > MAX_DEPTH) {
      throw badRequest(`The filter is nested too deeply (more than ${MAX_DEPTH} levels).`);
    }
    const items: ['and' | 'or' | undefined, Filter][] = [];
    if (Array.isArray(value)) {
      for (const element of value) items.push(node(element, depth + 1));
    } else if (value && typeof value === 'object') {
      for (const [key, v] of Object.entries(value)) {
        const [prefix, rest] = key.startsWith('$or.')
          ? ['or' as const, key.slice(4)]
          : key.startsWith('$and.')
            ? ['and' as const, key.slice(5)]
            : [undefined, key];
        items.push([prefix, { cond: cond(rest, v) }]);
      }
    } else {
      throw badRequest('The filter must be a JSON object or array.');
    }
    if (!items.length) throw badRequest('A filter group is empty.');
    const joins = items.slice(1).map(([p]) => p ?? 'and');
    if (joins.some((j) => j !== joins[0])) {
      throw badRequest(
        'Ambiguous filter: AND and OR are mixed at the same level. Group conditions with arrays, e.g. [{"a":1},[{"$or.b":2},{"c":3}]]',
      );
    }
    const filter: Filter =
      items.length === 1 && !Array.isArray(value)
        ? items[0][1]
        : { group: joins[0] ?? 'and', items: items.map(([, f]) => f) };
    return [items[0][0], filter];
  };

  const cond = (key: string, value: unknown): Cond => {
    if (++count > MAX_CONDITIONS) {
      throw badRequest(`The filter has too many conditions (more than ${MAX_CONDITIONS}).`);
    }
    const at = key.lastIndexOf('.$');
    const [name, suffix] = at >= 0 ? [key.slice(0, at), key.slice(at + 1)] : [key, undefined];
    if (!name || !/^[A-Za-z0-9_.]+$/.test(name)) throw badRequest(`Unacceptable field name: ${key}`);
    if (name.startsWith('.') || name.endsWith('.') || name.split('.').length > 2) {
      throw badRequest(`You have to define the column specifically: ${key}`);
    }
    let op: Op = 'eq';
    if (suffix !== undefined) {
      if (!SUFFIX[suffix]) throw badRequest(`Unknown filter operator: ${suffix}`);
      op = SUFFIX[suffix];
    }
    if (value === null) {
      if (op === 'eq') op = 'null';
      else if (op === 'neq') op = 'notNull';
      else throw badRequest(`null is only allowed with = and $not: ${key}`);
    }
    const [field, allowed] = fieldOf(name);
    if (!allowed.includes(op)) {
      const list = allowed.map((o) => LABEL[o]).join(', ');
      throw badRequest(`The filter \`${name} ${LABEL[op]}\` is not allowed. Allowed on ${name}: ${list}`);
    }
    const typed = (v: unknown) => {
      const failed = typeError(column(field.table, field.column)!, v);
      if (failed) throw badRequest(`Invalid filter value for ${name}: ${render(failed, 'en')}`);
      return v;
    };
    if (op === 'null' || op === 'notNull') return { field, op, value: null };
    if (op === 'in' || op === 'notIn') {
      if (!Array.isArray(value)) throw badRequest(`${key} needs an array of values.`);
      if (!value.length || value.length > MAX_IN) throw badRequest(`${key} needs 1 to ${MAX_IN} values.`);
      return { field, op, value: value.map(typed) };
    }
    if (op === 'between' || op === 'notBetween') {
      if (!Array.isArray(value) || value.length !== 2) {
        throw badRequest(`${key} needs exactly two values: [from, to].`);
      }
      return { field, op, value: value.map(typed) };
    }
    if (op === 'like' || op === 'notLike') {
      if (typeof value !== 'string') throw badRequest(`${key} needs a text value.`);
      return { field, op, value: value.replace(/[\\%_]/g, (c) => `\\${c}`).replace(/\*/g, '%') };
    }
    return { field, op, value: typed(value) };
  };

  const fieldOf = (name: string): [Field, Op[]] => {
    const notAllowed = () => badRequest(`Filtering on \`${name}\` is not allowed on this endpoint.`);
    const [first, second] = name.split('.');
    if (second === undefined) {
      if (!column(table, name)) throw badRequest(`Undefined column names: ${name}`);
      const ops = rules.filters?.[name];
      if (!ops) throw notAllowed();
      return [{ table, column: name }, ops];
    }
    const rel = rules.related?.find((r) => r.relation.name === first && r.column === second);
    if (!rel) throw notAllowed();
    return [{ relation: rel.relation, table: rel.relation.table, column: second }, rel.ops];
  };

  return node(json, 1)[1];
}

/** The client's filter, as one parenthesized group joined with AND to the endpoint's own conditions. */
export function applyFilter(qb: Knex.QueryBuilder, filter: Filter, table: Table) {
  const relations = new Map<string, Relation>();
  const collect = (f: Filter) =>
    'cond' in f
      ? f.cond.field.relation && relations.set(f.cond.field.relation.name, f.cond.field.relation)
      : f.items.forEach(collect);
  collect(filter);
  for (const rel of relations.values()) {
    qb.leftJoin(`${rel.table.name} as ${rel.name}`, `${rel.name}.${rel.remote}`, `${table.name}.${rel.local}`);
  }
  qb.where((inner) => build(inner, filter, table));
}

function build(qb: Knex.QueryBuilder, filter: Filter, table: Table) {
  if ('cond' in filter) return condition(qb, filter.cond, table);
  filter.items.forEach((item, i) => {
    const method = i > 0 && filter.group === 'or' ? 'orWhere' : 'where';
    qb[method]((inner) => build(inner, item, table));
  });
}

function condition(qb: Knex.QueryBuilder, { field, op, value }: Cond, table: Table) {
  const col = `${field.relation ? field.relation.name : table.name}.${field.column}`;
  const v = value as any;
  switch (op) {
    case 'eq':
      return qb.where(col, v);
    case 'neq':
      return qb.whereNot(col, v);
    case 'gt':
      return qb.where(col, '>', v);
    case 'gte':
      return qb.where(col, '>=', v);
    case 'lt':
      return qb.where(col, '<', v);
    case 'lte':
      return qb.where(col, '<=', v);
    case 'like':
      return qb.whereRaw(`?? LIKE ? ESCAPE '\\'`, [col, v]);
    case 'notLike':
      return qb.whereRaw(`?? NOT LIKE ? ESCAPE '\\'`, [col, v]);
    case 'in':
      return qb.whereIn(col, v);
    case 'notIn':
      return qb.whereNotIn(col, v);
    case 'between':
      return qb.whereBetween(col, v);
    case 'notBetween':
      return qb.whereNotBetween(col, v);
    case 'null':
      return qb.whereNull(col);
    case 'notNull':
      return qb.whereNotNull(col);
  }
}

/** ORDER BY the sort, then the primary key (so pages never overlap). */
export function applySort(qb: Knex.QueryBuilder, sort: Sort[], table: Table) {
  for (const [col, order] of sort) qb.orderBy(`${table.name}.${col}`, order);
  if (!sort.some(([col]) => col === 'id')) qb.orderBy(`${table.name}.id`, 'asc');
}

export const pagination = (total: number, c: Conditions, count: number) => ({
  total,
  lastPage: Math.ceil(total / c.perPage),
  perPage: c.perPage,
  currentPage: c.page,
  from: (c.page - 1) * c.perPage,
  to: (c.page - 1) * c.perPage + count,
});
