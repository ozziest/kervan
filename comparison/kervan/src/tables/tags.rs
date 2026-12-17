//! The `tags` table: CRUD written out (not the `crud` preset) because every write clears the
//! cached tag list, plus an upsert that finds a tag by its name.

use kervan::prelude::*;
use kervan::rules::{max, min, required};

use crate::app::Api;
use crate::cache::PUBLIC;
use crate::schema::tags::{NAME, TABLE};
use crate::shared::{PAGINATE_DEFAULTS, admin_only};

// docs:start tags_cache
pub fn tags(api: &mut Api) {
    let form = Form::new()
        .fillable([NAME])
        .validation(Rules::new().field(NAME, [required(), min(2), max(50)]));
    let tags = api.resource("tags", &TABLE);

    // Read often, written rarely: answered from the cache for 10 minutes, or until a write
    // below clears it. Every write to `tags` must say what it does with the cache (E043).
    // The list is the same for every caller: one entry per language, not per caller.
    tags.paginate(PAGINATE_DEFAULTS)
        .cache(Cache::ttl(600).tagged().scope(PUBLIC));
    tags.show();
    tags.insert().form(form.clone()).invalidate_cache();
    tags.update().form(form.clone()).invalidate_cache();
    tags.patch().form(form).invalidate_cache();
    tags.delete().with(admin_only).invalidate_cache();
    // docs:end tags_cache

    // PUT /tags {"name": "rust"}: the tag with that name, created if it does not exist yet.
    // `tags.name` is UNIQUE in the migrations, which ON CONFLICT needs.
    tags.upsert()
        .fillable([NAME])
        .validation(Rules::new().field(NAME, [required(), min(2), max(50)]))
        .conflict_on([NAME])
        .invalidate_cache();
}
