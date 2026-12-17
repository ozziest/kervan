//! The `posts` table, published twice: `/posts`, and again under its author at
//! `/users/{user_id}/posts`.

use kervan::prelude::*;
use kervan::rules::{integer, max, min, required};
use kervan::schema::Relation;

use crate::app::Api;
use crate::schema::posts::{BODY, CREATED_AT, DELETED_AT, ID, PUBLISHED, TABLE, TITLE, UPDATED_AT, USER_ID};
use crate::schema::users;
use crate::search::POSTS_INDEX;
use crate::shared::{PAGINATE_DEFAULTS, admin_only, public_user, write};

/// The fields a request may set. The author (`user_id`) is added where the body names it.
const FIELDS: [Column; 3] = [TITLE, BODY, PUBLISHED];

/// `posts.user_id → users.id`: `?with=author`. A relation creates no route and runs no query by
/// itself; it works only where an endpoint line names it. Argument order: (name, column of
/// posts, column of the other table).
// docs:start author_relation
const AUTHOR: Relation = Relation::has_one("author", USER_ID, users::ID);
// docs:end author_relation

fn validation() -> Rules {
    Rules::new()
        .field(TITLE, [required(), min(3), max(200)])
        .field(BODY, [required()])
}

pub fn posts(api: &mut Api) {
    // docs:start posts_soft_delete
    let posts = api.resource("posts", &TABLE);
    posts.soft_delete(DELETED_AT); // DELETE keeps the row; every read skips it
    // docs:end posts_soft_delete

    // docs:start posts_insert
    // POST /posts: the body names the author, who must exist.
    posts
        .insert()
        .with(write)
        .fillable(FIELDS)
        .fillable([USER_ID])
        .validation(validation().field(USER_ID, [required(), integer()]))
        .must_exist(AUTHOR)
        .timestamps(CREATED_AT, UPDATED_AT)
        .sync_search(&POSTS_INDEX); // after the commit, the new post is sent to the index
    // docs:end posts_insert

    // docs:start posts_list
    // GET /posts: published posts, newest first.
    posts
        .paginate(PAGINATE_DEFAULTS)
        .per_page(20)
        .max_per_page(50)
        .fields([ID, TITLE, USER_ID, CREATED_AT])
        .sortable([CREATED_AT, TITLE])
        .default_sort([desc(CREATED_AT)])
        .filter(TITLE, Ops::TEXT)
        .filter(USER_ID, Ops::EQUALITY)
        .filter_related(AUTHOR, users::NAME, [Op::Eq]) // ?q={"author.name":"Ada"}
        .include(AUTHOR, public_user())
        .where_eq(PUBLISHED, true);
    // docs:end posts_list

    // GET /posts/search?text=..: published posts whose title or body has every word, best first.
    // The engine finds ids; the rows (and the `published` check) come from the database.
    // docs:start search
    posts
        .search(&POSTS_INDEX, PAGINATE_DEFAULTS)
        .fields([ID, TITLE, USER_ID, CREATED_AT])
        .include(AUTHOR, public_user())
        .filter(USER_ID, Ops::EQUALITY) // ?q={"user_id":7}: a key of the index, so the engine filters too
        .highlight([TITLE]) // each row gets `_highlight.title`: the matching words, as plain parts
        .sortable([CREATED_AT]) // ?sort=-created_at: newest first, best match among equals
        .where_eq(PUBLISHED, true);
    // docs:end search

    // GET /posts/{id}: a draft is a 404.
    posts
        .show()
        .include(AUTHOR, public_user())
        .where_eq(PUBLISHED, true);

    // PUT and PATCH /posts/{id}: the author does not change.
    posts
        .update()
        .with(write)
        .fillable(FIELDS)
        .validation(validation())
        .touch(UPDATED_AT)
        .sync_search(&POSTS_INDEX);
    posts
        .patch()
        .with(write)
        .fillable(FIELDS)
        .validation(validation())
        .touch(UPDATED_AT)
        .sync_search(&POSTS_INDEX);

    // docs:start posts_delete
    // DELETE /posts/{id} keeps the row; DELETE /posts/{id}/force removes it. Admins only.
    // Both take the post out of the search index.
    posts.delete().with(admin_only).sync_search(&POSTS_INDEX);
    posts
        .force_delete()
        .with(admin_only)
        .sync_search(&POSTS_INDEX);
    // docs:end posts_delete
}

/// The posts table published a second time, under its author. `.under(..)` is what nests it,
/// not a relation: Kervan checks the user exists, filters on `posts.user_id`, and sets it on
/// insert, so `user_id` is not fillable here.
// docs:start user_posts
pub fn user_posts(api: &mut Api) {
    let user_posts = api.resource("posts", &TABLE);
    user_posts.under(
        Parent::new("users", users::ID)
            .param("user_id")
            .link(USER_ID),
    );
    user_posts.soft_delete(DELETED_AT);

    // POST /users/{user_id}/posts
    user_posts
        .insert()
        .fillable(FIELDS)
        .validation(validation())
        .timestamps(CREATED_AT, UPDATED_AT)
        .sync_search(&POSTS_INDEX);

    // GET /users/{user_id}/posts: the user's published posts.
    user_posts
        .paginate(PAGINATE_DEFAULTS)
        .where_eq(PUBLISHED, true);
}
// docs:end user_posts
