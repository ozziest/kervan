// Search indexes: which columns go to the search engine.

import type { Row } from './lib/db.js';
import type { SearchEngine, SearchIndex } from './lib/search.js';

/** Posts by title and body; a title word ranks higher. Keys are kept for filters and sorting. */
export const POSTS_INDEX: SearchIndex = {
  name: 'posts',
  fields: ['title', 'body'],
  weights: { title: 3 },
  keys: ['user_id', 'published', 'created_at'],
};

/** After a commit: a live post goes to the index, a deleted one leaves it. Failures are logged. */
export async function syncPost(search: SearchEngine, post: Row | { id: number; deleted: true }) {
  try {
    if ('deleted' in post || post.deleted_at !== null) await search.remove(POSTS_INDEX, [post.id as number]);
    else await search.upsert(POSTS_INDEX, [post]);
  } catch (err) {
    console.warn(`search sync failed for post ${post.id}: ${err}`);
  }
}
