//! The `post_tags` table: which tags a post has. Nobody edits its rows as rows; the links are
//! read and written from the post's side, at `/posts/{post_id}/tags`, and shown on a post with
//! `?with=tags`.

use kervan::prelude::*;
use kervan::schema::Relation;
use kervan::value::{format_timestamp, now};

use crate::app::{Api, BeforeLink};
use crate::middlewares;
use crate::schema::{post_tags, posts, tags};
use crate::shared::{PAGINATE_DEFAULTS, admin_only};

// docs:start post_tags_relation
/// `posts.id ← post_tags.post_id · post_tags.tag_id → tags.id`: the tags of a post, over the
/// `post_tags` table. Argument order: (name, key of posts, pivot column that holds it, pivot
/// column of the other table, key of tags). Nothing is guessed from the names.
pub const POST_TAGS: Relation = Relation::through("tags", posts::ID, post_tags::POST_ID, post_tags::TAG_ID, tags::ID);
// docs:end post_tags_relation

/// The tags of a post in `?with=tags`, with when each was added (`"pivot": {"created_at": ..}`).
// docs:start post_tags_include
pub fn tags_of_post() -> Include {
    Include::new(POST_TAGS, View::raw(&tags::TABLE))
        .order_by([asc(tags::NAME)])
        .pivot([post_tags::CREATED_AT])
        .limit(20)
}
// docs:end post_tags_include

// docs:start post_tags_routes
pub fn post_tags(api: &mut Api) {
    // /posts/{post_id}/tags: the tags linked to one post. The parent's link is the pivot column
    // that holds the post's id; the post must exist and be visible (`visible_posts`).
    let links = api.resource("tags", &tags::TABLE);
    links
        .under(
            Parent::new("posts", posts::ID)
                .param("post_id")
                .link(post_tags::POST_ID),
        )
        .through(POST_TAGS);
    links.middleware(middlewares::notice_admin); // drafts are visible to admins and their author
    links.middleware(kervan::auth::optional("auth"));

    // GET /posts/{post_id}/tags
    links
        .paginate(PAGINATE_DEFAULTS)
        .default_sort([asc(tags::NAME)]);

    // POST   /posts/{post_id}/tags      {"ids": [1, 2]}  → {"attached": [..]}
    // DELETE /posts/{post_id}/tags/{id}                 → 204
    // PUT    /posts/{post_id}/tags      {"ids": [2, 3]}  → {"attached": [..], "detached": [..]}
    links
        .attach()
        .with(admin_only)
        .max_ids(10)
        .before_link(at_most_five)
        .before_link(stamp);
    links.detach().with(admin_only);
    links
        .sync()
        .with(admin_only)
        .max_ids(10)
        .before_link(at_most_five)
        .before_link(stamp);
}
// docs:end post_tags_routes

// docs:start post_tags_hooks
/// A post has at most five tags. `linked` is what the post has now; `attach` and `detach` are
/// what this request changes.
async fn at_most_five(ctx: BeforeLink) -> HookResult<BeforeLink> {
    if ctx.linked.len() + ctx.attach.len() - ctx.detach.len() > 5 {
        return Err(ApiError::bad_request("post_tags.too_many", "A post has at most 5 tags.").into());
    }
    Ok(ctx)
}

/// `post_tags.created_at` is NOT NULL: every new link gets the current time.
async fn stamp(mut ctx: BeforeLink) -> HookResult<BeforeLink> {
    ctx.set(post_tags::CREATED_AT, format_timestamp(&now()));
    Ok(ctx)
}
// docs:end post_tags_hooks
