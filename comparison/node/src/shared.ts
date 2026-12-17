// What several tables use: the page size rules and the public view of a user.

import type { Row } from './lib/db.js';
import type { PerPage } from './lib/query.js';
import type { View } from './lib/views.js';

/** 10 per page by default; a client may ask for 1 to 100. */
export const PAGINATE_DEFAULTS: PerPage = { default: 10, min: 1, max: 100 };

/** What anyone may see of a user: no email, and a display name. */
export const publicUser: View = {
  hide: ['email'],
  map: (row: Row) => ({
    ...row,
    display_name: row.age === null ? row.name : `${row.name} (${row.age})`,
  }),
};

export const publicUserFields = { display_name: { type: 'string' } };
