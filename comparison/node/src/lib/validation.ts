// Request bodies: picking the fillable fields, validation rules, and column type checks.

import { type Column, type Table, column } from '../schema.js';
import { ValidationError, badRequest } from './errors.js';
import { type Lang, type Message, message, render } from './i18n.js';

export type Body = Record<string, unknown>;

/** A rule returns a message when the value fails. Rules skip missing and null values, except `required`. */
export interface Rule {
  check(field: string, value: unknown): Message | null;
  onMissing?: boolean;
  /** For the OpenAPI document: the rule's name and numbers. */
  doc: [name: string, ...args: number[]];
}

export type Rules = [field: string, rules: Rule[]][];

type Measure = { kind: 'chars' | 'number'; size: number } | null;

const measure = (value: unknown): Measure =>
  typeof value === 'string'
    ? { kind: 'chars', size: [...value].length }
    : typeof value === 'number'
      ? { kind: 'number', size: value }
      : null;

export const required = (): Rule => ({
  onMissing: true,
  doc: ['required'],
  check: (field, value) =>
    value === undefined || value === null || (typeof value === 'string' && !value.trim())
      ? message('required', { field })
      : null,
});

export const integer = (): Rule => ({
  doc: ['integer'],
  check: (field, value) => (Number.isInteger(value) ? null : message('integer', { field })),
});

export const email = (): Rule => ({
  doc: ['email'],
  check: (field, value) => {
    const valid =
      typeof value === 'string' &&
      (() => {
        const parts = value.split('@');
        if (parts.length !== 2 || !parts[0] || /\s/.test(value)) return false;
        const labels = parts[1].split('.');
        return labels.length >= 2 && labels.every((l) => l.length > 0);
      })();
    return valid ? null : message('email', { field });
  },
});

export const min = (n: number): Rule => ({
  doc: ['min', n],
  check: (field, value) => {
    const m = measure(value);
    return m && m.size < n ? message(`min.${m.kind}`, { field, n }) : null;
  },
});

export const max = (n: number): Rule => ({
  doc: ['max', n],
  check: (field, value) => {
    const m = measure(value);
    return m && m.size > n ? message(`max.${m.kind}`, { field, n }) : null;
  },
});

export const between = (low: number, high: number): Rule => ({
  doc: ['between', low, high],
  check: (field, value) => {
    const m = measure(value);
    return m && (m.size < low || m.size > high) ? message('between', { field, low, high }) : null;
  },
});

const RFC3339 = /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?(Z|[+-]\d\d:\d\d)$/i;

/** The value fits the column's type, or why not. */
export function typeError(col: Column, value: unknown): Message | null {
  const field = col.name;
  if (value === null) return col.nullable ? null : message('type.null', { field });
  switch (col.type) {
    case 'bigint':
      return Number.isSafeInteger(value) ? null : message('type.integer', { field });
    case 'integer':
      if (!Number.isInteger(value)) return message('type.integer', { field });
      return Math.abs(value as number) <= 2 ** 31 ? null : message('type.int32', { field });
    case 'boolean':
      return typeof value === 'boolean' ? null : message('type.boolean', { field });
    case 'timestamp':
      return typeof value === 'string' && RFC3339.test(value) && !Number.isNaN(Date.parse(value))
        ? null
        : message('type.timestamp', { field });
    case 'varchar':
    case 'text':
      if (typeof value !== 'string') return message('type.string', { field });
      return col.max && [...value].length > col.max ? message('type.max_chars', { field, max: col.max }) : null;
  }
}

/** The body as an object, or 400. A missing body is an empty one. */
export function bodyObject(body: unknown): Body {
  if (body === undefined || body === null) return {};
  if (typeof body !== 'object' || Array.isArray(body)) {
    throw badRequest('The request body must be a JSON object.');
  }
  return body as Body;
}

/** The fillable fields of the body. With `rejectUnknown`, any other key is a 400. */
export function pick(body: unknown, fillable: string[], lang: Lang, rejectUnknown = false): Body {
  const object = bodyObject(body);
  if (rejectUnknown) {
    const errors: Record<string, string[]> = {};
    for (const key of Object.keys(object)) {
      if (!fillable.includes(key)) errors[key] = [render(message('not_allowed', { field: key }), lang)];
    }
    if (Object.keys(errors).length) throw new ValidationError(errors);
  }
  const picked: Body = {};
  for (const name of fillable) if (name in object) picked[name] = object[name];
  return picked;
}

/**
 * Rules see `subject` (the form, or for PATCH the stored row with the form on top); the types
 * of every sent value are checked too. Every problem is reported at once.
 */
export function validate(table: Table, rules: Rules, form: Body, lang: Lang, subject: Body = form) {
  const errors: Record<string, string[]> = {};
  const add = (field: string, msg: Message) => {
    const text = render(msg, lang);
    const list = (errors[field] ??= []);
    if (!list.includes(text)) list.push(text);
  };
  for (const [field, list] of rules) {
    const value = subject[field];
    for (const rule of list) {
      if ((value === undefined || value === null) && !rule.onMissing) continue;
      const failed = rule.check(field, value);
      if (failed) add(field, failed);
    }
  }
  for (const [key, value] of Object.entries(form)) {
    const col = column(table, key);
    const failed = col && typeError(col, value);
    if (failed) add(key, failed);
  }
  if (Object.keys(errors).length) throw new ValidationError(errors);
}

/** `2026-12-11T10:38:59.398000Z`: what the API stores and shows. */
export const timestamp = (date = new Date()) => date.toISOString().replace('Z', '000Z');
