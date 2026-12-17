// The tables, as the migrations create them. Keep in step with migrations/ by hand.

export type ColumnType = 'bigint' | 'integer' | 'varchar' | 'text' | 'boolean' | 'timestamp';

export interface Column {
  name: string;
  type: ColumnType;
  max?: number;
  nullable?: boolean;
}

export interface Table {
  name: string;
  columns: Column[];
}

const c = (name: string, type: ColumnType, extra: Partial<Column> = {}): Column => ({
  name,
  type,
  ...extra,
});

export const users: Table = {
  name: 'users',
  columns: [
    c('id', 'bigint'),
    c('email', 'varchar', { max: 255 }),
    c('name', 'varchar', { max: 50 }),
    c('age', 'integer', { nullable: true }),
    c('created_at', 'timestamp', { nullable: true }),
    c('updated_at', 'timestamp', { nullable: true }),
  ],
};

export const posts: Table = {
  name: 'posts',
  columns: [
    c('id', 'bigint'),
    c('user_id', 'bigint'),
    c('title', 'varchar', { max: 200 }),
    c('body', 'text'),
    c('published', 'boolean'),
    c('created_at', 'timestamp', { nullable: true }),
    c('updated_at', 'timestamp', { nullable: true }),
    c('deleted_at', 'timestamp', { nullable: true }),
  ],
};

export const tags: Table = {
  name: 'tags',
  columns: [c('id', 'bigint'), c('name', 'varchar', { max: 50 })],
};

export const column = (table: Table, name: string): Column | undefined =>
  table.columns.find((col) => col.name === name);
