//! The `notes` table: short notes that several tables share. `target_type` says which table a
//! row belongs to and `target_id` which row of it, so one relation per owning table says which
//! rows are its own, with `.where_eq(..)`. Posts are the only owner for now: their notes are read
//! and written at `/posts/{post_id}/notes`.

use kervan::prelude::*;
use kervan::rules::{max, required};
use kervan::schema::Relation;

use crate::app::Api;
use crate::middlewares;
use crate::schema::{notes, posts};
use crate::shared::{PAGINATE_DEFAULTS, admin_only};

// docs:start post_notes_relation
/// `posts.id ← notes.target_id`, only the rows with `target_type = 'posts'`. Every use of the
/// relation adds that condition, and every write through it sets the column, so the client
/// never sends `target_type`. Checked while compiling: `target_type` is a column of notes and
/// `'posts'` fits its `VARCHAR(20)`.
pub const POST_NOTES: Relation =
    Relation::has_many("notes", posts::ID, notes::TARGET_ID).where_eq(notes::TARGET_TYPE, "posts");
// docs:end post_notes_relation

// docs:start post_notes_routes
pub fn post_notes(api: &mut Api) {
    // /posts/{post_id}/notes: the relation is the parent, so the route also filters on
    // `target_type = 'posts'` and insert sets it (with `target_id` from the URL).
    let post_notes = api.resource("notes", &notes::TABLE);
    post_notes.under(Parent::from_relation(POST_NOTES, "posts").param("post_id"));
    post_notes.middleware(middlewares::notice_admin); // the post must be visible (`visible_posts`)
    post_notes.middleware(kervan::auth::optional("auth"));

    // GET /posts/{post_id}/notes
    post_notes.paginate(PAGINATE_DEFAULTS);

    // POST /posts/{post_id}/notes  {"body": ".."}  → target_type = 'posts', target_id = {post_id}
    post_notes
        .insert()
        .with(admin_only)
        .fillable([notes::BODY])
        .validation(Rules::new().field(notes::BODY, [required(), max(500)]));
}
// docs:end post_notes_routes
