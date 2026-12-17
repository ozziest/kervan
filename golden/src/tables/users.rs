//! The `users` table: who signs up, what a list shows, and when a user may be deleted.

use kervan::prelude::*;
use kervan::rules::{between, email, integer, max, min, required};

use crate::app::{AfterInsert, Api, BeforeDelete, BeforeInsert, Policy, PolicyCtx};
use kervan::schema::Relation;

use crate::middlewares;
use crate::schema::posts;
use crate::schema::users::{self, AGE, BIRTHDAY, CREATED_AT, EMAIL, ID, NAME, TABLE, UPDATED_AT, User};
use crate::shared::{PAGINATE_DEFAULTS, admin_only, public_user};

/// The fields a request may set after sign-up. The email is set once, at sign-up.
const FIELDS: [Column; 3] = [NAME, AGE, BIRTHDAY];

// docs:start user_posts_relation
/// `users.id ← posts.user_id`: `?with=posts`. has_many, so the include below says how many.
const POSTS: Relation = Relation::has_many("posts", ID, posts::USER_ID);
// docs:end user_posts_relation

// docs:start users_validation
fn validation() -> Rules {
    Rules::new()
        .field(NAME, [required(), min(2), max(50)])
        .field(AGE, [integer(), between(13, 130)])
}
// docs:end users_validation

// docs:start users_policy
/// Who may write a user row. Sign-up is open (the bulk import has `admin_only`); a user changes
/// their own row and an admin any row; DELETE has the `admin_only` middleware, so its rule lets
/// through whoever reaches it.
pub fn policy() -> Policy {
    Policy::new(&TABLE)
        .create(Policy::allow)
        .update(self_or_admin)
        .delete(Policy::allow)
}

/// The caller's own row, or any row for an admin. A visitor is a 401 (`ctx.actor()?`).
pub async fn self_or_admin(ctx: PolicyCtx) -> PolicyResult {
    let me = ctx.actor()?;
    if me.admin || me.user_id.as_ref() == ctx.item()?.get(ID) {
        return Ok(());
    }
    Err(Deny::because("user.not_self").into())
}
// docs:end users_policy

// docs:start users_resource
pub fn users(api: &mut Api) {
    api.policy(policy()); // every write on `users` below, and in other files, runs it
    let users = api.resource("users", &TABLE);

    // POST /users: sign up.
    users
        .insert()
        .transaction()
        .middleware(middlewares::signup_limit())
        .fillable(FIELDS)
        .fillable([EMAIL])
        .validation(validation().field(EMAIL, [required(), email(), max(255)]))
        .timestamps(CREATED_AT, UPDATED_AT)
        .before_insert(normalize_email)
        .before_insert(email_must_be_unique)
        .after_commit_event(send_welcome_email);

    // docs:start users_bulk_insert
    // POST /users/bulk {"items": [{..}, ..]}: admins import up to 100 users at once, all or none.
    // The same rules and hooks as sign-up, once per item: a second item with the email of the
    // first fails `email_must_be_unique`, because the first is already written in this transaction.
    users
        .bulk_insert()
        .with(admin_only)
        .max_items(100)
        .fillable(FIELDS)
        .fillable([EMAIL])
        .validation(validation().field(EMAIL, [required(), email(), max(255)]))
        .timestamps(CREATED_AT, UPDATED_AT)
        .before_insert(normalize_email)
        .before_insert(email_must_be_unique);
    // docs:end users_bulk_insert

    // GET /users: lists do not show emails.
    users.paginate(PAGINATE_DEFAULTS).view(public_user());

    // GET /users/{id}, and ?with=posts: the user's newest 10 posts. The posts scope
    // (`visible_posts`) applies to the include too: drafts only for admins and their author.
    // docs:start user_posts_include
    users
        .show()
        .middleware(middlewares::notice_admin)
        .middleware(kervan::auth::optional("auth"))
        .can([Action::Update]) // each answer has `_can.update`: may the caller edit this user?
        .include_spec(
            Include::new(POSTS, View::new(&posts::TABLE).hide([posts::BODY]))
                .order_by([desc(posts::CREATED_AT)])
                .limit(10),
        );
    // docs:end user_posts_include

    // PUT and PATCH /users/{id}: the user themselves or an admin (`self_or_admin`). PATCH rules
    // see the stored row with the sent fields on top.
    users
        .update()
        .middleware(kervan::auth::optional("auth"))
        .fillable(FIELDS)
        .validation(validation())
        .touch(UPDATED_AT);
    users
        .patch()
        .middleware(kervan::auth::optional("auth"))
        .fillable(FIELDS)
        .validation(validation())
        .touch(UPDATED_AT);

    // DELETE /users/{id}: admins only, and never a user who still has posts.
    users
        .delete()
        .transaction()
        .with(admin_only)
        .before_delete(refuse_if_user_has_posts);
}
// docs:end users_resource

// ---- hooks: named async functions that take their slot's context and return it ---------------

// docs:start normalize_email
/// `Ada@Example.COM` → `ada@example.com`. Runs after validation, so the email is present.
pub async fn normalize_email(mut ctx: BeforeInsert) -> HookResult<BeforeInsert> {
    let email = ctx.form.require_str(users::EMAIL)?.to_lowercase();
    ctx.form.set(users::EMAIL, email);
    Ok(ctx)
}
// docs:end normalize_email

// docs:start email_must_be_unique
pub async fn email_must_be_unique(ctx: BeforeInsert) -> HookResult<BeforeInsert> {
    let mut query = SelectQuery::new(&users::TABLE);
    query.where_eq(users::EMAIL, ctx.form.require_str(users::EMAIL)?)?;
    if ctx.db.exists(&query).await? {
        return Err(ApiError::bad_request("user.email_taken", "The email is already in use.").into());
    }
    Ok(ctx)
}
// docs:end email_must_be_unique

// docs:start send_welcome_email
/// Mail cannot be undone, so it runs only after the user row is committed.
/// `User` is the typed row from `src/schema/users.rs` (`[structs]` in kervan.toml).
pub async fn send_welcome_email(ctx: AfterInsert) -> TaskResult {
    let user: User = ctx.item.read()?;
    ctx.state.mailer.send_welcome(&user.email).await
}
// docs:end send_welcome_email

/// Counts soft-deleted posts too: their rows still reference the user (the foreign key would
/// refuse the DELETE). Remove them for real with `DELETE /posts/{id}/force`.
pub async fn refuse_if_user_has_posts(ctx: BeforeDelete) -> HookResult<BeforeDelete> {
    let mut query = SelectQuery::new(&posts::TABLE);
    let user: User = ctx.item.read()?;
    query.where_eq(posts::USER_ID, user.id)?;
    let count = ctx.db.count(&query).await?;
    if count > 0 {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "user.has_posts",
            format!("The user still has {count} post(s)."),
        )
        .param("posts", count)
        .into());
    }
    Ok(ctx)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use kervan::prelude::*;
    use kervan::{EndpointInfo, EndpointKind};

    use super::normalize_email;
    use crate::app::{AppState, BeforeInsert};
    use crate::schema::users;
    use crate::services::Mailer;

    // A hook is a plain async function: build a context, call it, check the result.
    // docs:start hook_unit_test
    #[tokio::test]
    async fn lowercases_the_email() -> Result<(), Halt> {
        let state = AppState::new(Arc::new(Mailer::new()), String::new(), std::env::temp_dir());
        let endpoint = EndpointInfo::test(&users::TABLE, EndpointKind::Insert);
        let ctx = BeforeInsert::test(state, endpoint, Record::new().with(users::EMAIL, "Ada@Example.COM"));

        let ctx = normalize_email(ctx).await?;

        assert_eq!(ctx.form.require_str(users::EMAIL)?, "ada@example.com");
        Ok(())
    }
    // docs:end hook_unit_test
}
