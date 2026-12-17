+++
title = "Middleware and auth"
description = "Who may call an endpoint: middlewares of your own, the caller they store on the request, and the hooks that read it."
+++

For sign-in with passwords, sessions, tokens and API keys, use the built-in
[authentication](05-authentication.md): its `auth::required(..)` is a middleware too. For every
other check, such as an admin token or a header from your gateway, you write a **middleware** and
attach it to the endpoints it guards. Everything later in the request, such as hooks, include
hooks and cache scopes, reads what the middleware found.

## A middleware

A middleware is an `async fn` that takes the request context and returns it, or an error:

```rust golden=src/middlewares.rs#require_admin
```

It runs before the transaction opens and before the handler, so a rejected request never opens
a transaction or touches the table. `Err(..)` stops the request with that error, and
`Err(Halt::respond(..))` answers with a response you build.

`ctx.db` in a middleware is the connection pool, never the request's transaction.

## Attaching it

```rust
posts.middleware(auth::required("auth"));                 // every endpoint of the resource
posts.delete().middleware(middlewares::require_admin);    // and this one, after it
```

Resource middlewares run first, in the order you wrote them, then the endpoint's. An endpoint
cannot remove a resource middleware. A preset can attach one to many endpoints; the golden
project's `admin_only` does:

```rust golden=src/shared.rs#admin_only
```

`cargo run -- kervan routes --explain "DELETE /api/posts/{id}"` lists every middleware a route runs.

## The caller, for later steps

`ctx.req.insert_extension(value)` stores a value on the request. Any later step reads it by its
type with `ctx.req.extension::<T>()`. Use a type of your own, not `String`, so two middlewares
never read each other's value:

```rust
#[derive(Clone)]
pub struct CurrentUser { pub id: i64, pub role: Role }

/// A gateway in front of the API has checked the user and sends who it is.
pub async fn trust_gateway(mut ctx: RequestCtx) -> HookResult<RequestCtx> {
    let user = user_from_gateway(&ctx).await?;              // your code
    ctx.req.insert_extension(user);
    Ok(ctx)
}
```

A hook, or the table's [row scope](09-row-scopes.md), then reads it. A rule for every endpoint
of a table belongs in the scope; a hook is for one endpoint:

```rust
pub async fn only_my_posts(mut ctx: ListQuery) -> HookResult<ListQuery> {
    let user = ctx.req.extension::<CurrentUser>()
        .ok_or_else(|| ApiError::unauthorized("auth.required", "Unauthorized"))?;
    ctx.query.where_eq(posts::USER_ID, user.id)?;
    Ok(ctx)
}
```

`extension::<T>()` returns `None` when no middleware on this route stored a `T`. Handle the
`None` with an error. Never `unwrap()` it: forgetting the middleware on one endpoint would turn
into a panic, which is a `500`.

### A middleware that refuses no one

Some endpoints answer everyone, but show more to some callers. The middleware only notes who is
calling:

```rust golden=src/middlewares.rs#notice_admin
```

The golden project puts it on its posts resources and on `GET /api/users/{id}`, next to
`auth::optional("auth")`, which stores the signed-in user without refusing visitors
([authentication](05-authentication.md)). The posts [row scope](09-row-scopes.md) reads both:
admins see every draft, a signed-in user their own, a visitor none, in the lists, the items,
search and `?with=posts`.

### With a cache

A [cached](../04-running-in-production/01-caching.md) answer skips the handler, so a hook that
narrows rows by the caller does not run on a hit. The cache key must tell those callers apart.
A cache scope can read what your middleware stored:

```rust
pub const PER_USER: CacheScope = CacheScope::new("per_user").from("user", current_user_id);

fn current_user_id(req: &Request) -> Option<String> {
    req.extension::<CurrentUser>().map(|user| user.id.to_string())
}
```

Middlewares run before the cache, so a request your middleware rejects is never answered from
it.

## Comparing secrets

Compare tokens with a constant-time comparison, not `==`. `==` stops at the first different
byte, so the response time tells an attacker how much of a guess was right. The golden project
has a small `constant_time_eq` in `src/middlewares.rs`.

## In the OpenAPI document

Kervan cannot see what a middleware checks. Wrap it in a `DocumentedMiddleware` to say what it
means for clients, and every endpoint it guards says so in the OpenAPI document:

```rust golden=src/middlewares.rs#admin_documented
```

A plain function works the same, but adds nothing to the document. See
[OpenAPI and docs UI](../05-api-and-clients/01-openapi-and-docs-ui.md).

## Testing a middleware

`RequestCtx::test(..)` builds a context without HTTP. Give it the headers you want:

```rust
let mut ctx = RequestCtx::test(state, None);
ctx.req = Request::test().with_header("authorization", "Bearer secret");
let ctx = require_admin(ctx).await?;
assert!(ctx.req.extension::<Admin>().is_some());
```
