//! The `posts` table, published twice: `/posts`, and again under its author at
//! `/users/{user_id}/posts`.

use kervan::auth::{self, Authenticated};
use kervan::prelude::*;
use kervan::rules::{integer, max, min, required};
use kervan::schema::Relation;

use crate::app::{Api, Nested, NestedInput, NestedRow, Policy, PolicyCtx, ScopeCtx};
use crate::middlewares::{self, Admin};
use crate::schema::posts::{BODY, CREATED_AT, DELETED_AT, ID, PUBLISHED, TABLE, TITLE, UPDATED_AT, USER_ID};
use crate::schema::{notes, post_tags, tags, users};
use crate::search::POSTS_INDEX;
use crate::shared::{PAGINATE_DEFAULTS, admin_only, public_user, write};
use crate::tables::{POST_NOTES, POST_TAGS, tags_of_post};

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

// docs:start visible_posts
/// Who sees which posts, written once for the table: an admin sees every post; a signed-in user
/// sees published posts OR their own drafts; a visitor only published ones. Kervan adds it to
/// every query it makes for a client on `posts`: both lists, search, show, update, patch,
/// delete, and `?with=posts` on a user. Someone else's draft is a 404. Inserts are not touched.
/// `middlewares::notice_admin` put the `Admin` mark on the request and `auth::optional("auth")`
/// the signed-in user; without them (a route that forgot one) the caller is a visitor.
pub async fn visible_posts(ctx: ScopeCtx) -> ScopeResult {
    if ctx.req.extension::<Admin>().is_some() {
        return Ok(Scope::all());
    }
    let published = Scope::where_eq(PUBLISHED, true);
    match ctx.req.extension::<Authenticated>() {
        // published = true OR user_id = <me>: one condition, in the same SQL statement
        Some(me) => Ok(published.or(Scope::where_eq(USER_ID, me.user_id.clone()))),
        None => Ok(published),
    }
}
// docs:end visible_posts

// docs:start posts_policy
/// Who may write a post. Anyone may submit one and edit what they can see (the scope already
/// hides other people's drafts); DELETE has `admin_only`. One column has its own rule:
/// `published` is set by admins only, on every endpoint that writes it.
pub fn policy() -> Policy {
    Policy::new(&TABLE)
        .create(Policy::allow)
        .update(Policy::allow)
        .delete(Policy::allow)
        .write_column(PUBLISHED, admins_only)
}

/// Runs only when `published` is in the form: `403` with `params.column = "published"`.
pub async fn admins_only(ctx: PolicyCtx) -> PolicyResult {
    match ctx.actor_opt() {
        Some(me) if me.admin => Ok(()),
        _ => Err(Deny::because("post.publish_admins_only").into()),
    }
}
// docs:end posts_policy

// docs:start posts_nested
/// `"tags": [1, 2]` on `POST /posts` and `PATCH /posts/{id}`: one `post_tags` row per tag,
/// written after the post, in the same transaction. Only keys of existing tags; a tag that does
/// not exist is a 400 on `tags` and nothing is written. On patch the sent list replaces the
/// post's tags (not sent: they stay). The response has the linked tags under `"tags"`.
fn tags_nested() -> Nested {
    Nested::through(POST_TAGS, View::raw(&tags::TABLE))
        .link()
        .pivot_timestamps([post_tags::CREATED_AT]) // NOT NULL in post_tags
        .replace() // on patch: the sent tags become the post's tags
        .max_items(5) // the same limit as the link routes (`at_most_five`)
}
// docs:end posts_nested

// docs:start posts_nested_notes
/// `"notes": ["Check the dates", "Ask Ada"]` on `POST /posts` and `PATCH /posts/{id}`: plain
/// texts, not objects. Each becomes a `notes` row of the post; the relation sets
/// `target_type = 'posts'` and `target_id`. On patch the list replaces the post's notes.
fn notes_nested() -> Nested {
    Nested::has_many(POST_NOTES, View::new(&notes::TABLE).hide([notes::TARGET_TYPE]))
        .input(notes_from_texts) // the body shape is ours: a list of strings
        .validation(Rules::new().field(notes::BODY, [required(), max(500)]))
        .before_each(tidy_note)
        .replace()
        .max_items(10)
}

/// The body value arrives as `Vec<String>` (anything else is a 400 on `notes`); each text is one
/// row to create. The rows then get the rules above and the notes policy, like a client's.
async fn notes_from_texts(mut ctx: NestedInput<Vec<String>>) -> HookResult<NestedInput<Vec<String>>> {
    let rows = ctx
        .body
        .iter()
        .map(|text| Record::new().with(notes::BODY, text.as_str()))
        .collect();
    ctx.create(rows);
    Ok(ctx)
}

/// Runs for each note just before it is written: `ctx.row` already has `target_type` and
/// `target_id`. A server-side value goes in here with a plain `set`.
async fn tidy_note(mut ctx: NestedRow) -> HookResult<NestedRow> {
    let body = ctx.row.require_str(notes::BODY)?.trim().to_string();
    ctx.row.set(notes::BODY, body);
    Ok(ctx)
}
// docs:end posts_nested_notes

pub fn posts(api: &mut Api) {
    // docs:start posts_scope
    api.scope(&TABLE, visible_posts); // every query on `posts` below, and in other files, gets it
    // docs:end posts_scope
    api.policy(policy()); // every write on `posts`: these endpoints, `/users/{id}/posts`, bulk

    // docs:start posts_soft_delete
    let posts = api.resource("posts", &TABLE);
    posts.soft_delete(DELETED_AT); // DELETE keeps the row; every read skips it
    // docs:end posts_soft_delete
    posts.middleware(middlewares::notice_admin); // marks admins, for `visible_posts`
    posts.middleware(auth::optional("auth")); // the signed-in user, if any, for `visible_posts`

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
        .nested(tags_nested()) // {"tags": [1, 2]}: links existing tags in the same transaction
        .nested(notes_nested()) // {"notes": [".."]}: creates the post's notes
        .sync_search(&POSTS_INDEX); // after the commit, the new post is sent to the index
    // docs:end posts_insert

    // docs:start posts_list
    // GET /posts: the posts the caller may see (`visible_posts`), newest first.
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
        .filter_related(POST_TAGS, tags::NAME, [Op::Eq, Op::In]) // ?q={"tags.name":"rust"}: posts with that tag
        .include(AUTHOR, public_user())
        .include_spec(tags_of_post()); // ?with=tags
    // docs:end posts_list

    // GET /posts/search?text=..: posts whose title or body has every word, best first. The
    // engine finds ids among the rows `visible_posts` allows (`published` is a key of the index);
    // the rows come from the database.
    // docs:start search
    posts
        .search(&POSTS_INDEX, PAGINATE_DEFAULTS)
        .fields([ID, TITLE, USER_ID, CREATED_AT])
        .include(AUTHOR, public_user())
        .filter(USER_ID, Ops::EQUALITY) // ?q={"user_id":7}: a key of the index, so the engine filters too
        .highlight([TITLE]) // each row gets `_highlight.title`: the matching words, as plain parts
        .sortable([CREATED_AT]); // ?sort=-created_at: newest first, best match among equals
    // docs:end search

    // GET /posts/{id}: a draft is a 404 for a visitor (`visible_posts`).
    posts
        .show()
        .include(AUTHOR, public_user())
        .include_spec(tags_of_post());

    // PUT and PATCH /posts/{id}: the author does not change; only admins can reach a draft.
    posts
        .update()
        .with(write)
        .fillable(FIELDS)
        .validation(validation())
        .touch(UPDATED_AT)
        .sync_search(&POSTS_INDEX);
    // docs:start posts_patch_nested
    posts
        .patch()
        .with(write)
        .fillable(FIELDS)
        .validation(validation())
        .touch(UPDATED_AT)
        .nested(tags_nested()) // the same definitions as on insert; `.replace()` applies here
        .nested(notes_nested())
        .sync_search(&POSTS_INDEX);
    // docs:end posts_patch_nested

    // docs:start posts_delete
    // DELETE /posts/{id} keeps the row; DELETE /posts/{id}/force removes it. Admins only.
    // Both take the post out of the search index.
    posts.delete().with(admin_only).sync_search(&POSTS_INDEX);
    posts
        .force_delete()
        .with(admin_only)
        .sync_search(&POSTS_INDEX);
    // docs:end posts_delete

    // docs:start posts_bulk
    // PATCH /posts/bulk {"ids": [..], "set": {"published": true}}: publish the selected posts.
    // DELETE /posts/bulk {"ids": [..]}: soft-delete them.
    // DELETE /posts/bulk/force {"ids": [..]}: delete them for real, soft-deleted or not.
    // Admins only, at most 100 ids, all or none: one id that is not found (or not visible) is a
    // 404 and nothing changes.
    posts
        .bulk_patch()
        .with(admin_only)
        .max_items(100)
        .fillable([PUBLISHED])
        .touch(UPDATED_AT)
        .sync_search(&POSTS_INDEX);
    posts
        .bulk_delete()
        .with(admin_only)
        .max_items(100)
        .sync_search(&POSTS_INDEX);
    posts
        .bulk_force_delete()
        .with(admin_only)
        .max_items(100)
        .sync_search(&POSTS_INDEX);
    // docs:end posts_bulk

    // docs:start posts_where
    // PATCH /posts?q={"user_id":7} {"published": false}: unpublish every post of user 7.
    // DELETE /posts?q={"published":false}: soft-delete every unpublished post.
    // The client must send a filter, and only on these columns. Admins only; more than 100
    // matching posts is a 400 and nothing changes.
    posts
        .patch_where()
        .with(admin_only)
        .filter(USER_ID, [Op::Eq])
        .filter(PUBLISHED, [Op::Eq])
        .require_filter()
        .max_items(100)
        .fillable([PUBLISHED])
        .touch(UPDATED_AT)
        .sync_search(&POSTS_INDEX);
    posts
        .delete_where()
        .with(admin_only)
        .filter(USER_ID, [Op::Eq])
        .filter(PUBLISHED, [Op::Eq])
        .require_filter()
        .max_items(100)
        .sync_search(&POSTS_INDEX);
    // docs:end posts_where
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
    user_posts.middleware(middlewares::notice_admin); // `visible_posts` applies here too
    user_posts.middleware(auth::optional("auth"));

    // POST /users/{user_id}/posts
    user_posts
        .insert()
        .fillable(FIELDS)
        .validation(validation())
        .timestamps(CREATED_AT, UPDATED_AT)
        .sync_search(&POSTS_INDEX);

    // GET /users/{user_id}/posts: the user's posts the caller may see.
    user_posts.paginate(PAGINATE_DEFAULTS);
}
// docs:end user_posts
