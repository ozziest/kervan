+++
title = "Errors"
description = "What a failed request returns: a stable code, a message and params. And every startup error code with its fix."
+++

Kervan reports two kinds of errors. A **request error** is the answer to one request: the client
did something the endpoint does not accept, or something went wrong on the server. A **startup
error** is a mistake in your code that `api.build()` finds before the server starts.

## Request errors

Every error body has the same three fields:

```json
404
{ "code": "item.not_found", "message": "The item is not found on posts.", "params": { "table": "posts" } }
```

- `code` is the contract. Clients decide by it, never by `message`. A code is never renamed or
  removed.
- `message` is for people. It is English unless the app translates it (see
  [languages](02-languages.md)).
- `params` holds the limits and names that complete the message, typed (`{ "max": 50 }`). It never
  holds a value the client sent, and neither does `message`.

A validation error adds `errors`: each failing field with every rule it broke.

```json
400
{
  "code": "validation",
  "message": "The request has invalid fields.",
  "params": {},
  "errors": {
    "email": [{ "code": "required", "params": { "field": "email" }, "message": "The email field is required." }],
    "name": [{ "code": "min.chars", "params": { "field": "name", "n": 3 }, "message": "The name must be at least 3 characters." }]
  }
}
```

A [bulk write](../02-core-concepts/11-bulk-operations.md) reports its failing items under `items`
instead, keyed by the item's index in `items` (or its id, for `bulk_patch`), each with the same
per-field shape:

```json
400
{ "code": "validation", "message": "The request has invalid items.", "params": {},
  "items": { "1": { "name": [{ "code": "required", "params": { "field": "name" }, "message": "The name field is required." }] } } }
```

A field's `code` is the rule's name (`required`, `min.chars`, `between`, `type.integer`, ..), or a
custom rule's own key.

### Codes

| Status | Code | When | Params |
|---|---|---|---|
| 400 | `validation` | rules, column types, `reject_unknown` (`not_allowed`), `must_exist` (`reference`); [nested writes](../02-core-concepts/12-nested-writes.md) add `object`, `array`, `max.items`, `prohibited`, `input` and `reference`, under paths such as `author.email` and `comments.1.body` | `errors`, or `items` on a bulk write |
| 400 | `body.not_json` | the body is not valid JSON | |
| 400 | `body.not_object` | the JSON body is not an object | |
| 400 | `body.not_utf8` | a form body or text part is not UTF-8 | |
| 400 | `body.duplicate_field` | a form or multipart field is sent twice | |
| 413 | `body.too_large` | the body is over `request_body_limit` | |
| 400 | `multipart.invalid` | the multipart body cannot be read | |
| 400 | `multipart.too_many_files` | more files than `upload_max_files` | `max` |
| 413 | `multipart.part_too_large` | a part is over `upload_max_file_size` | `max_bytes` |
| 400 | `param.unacceptable` | an id or parent id in the path does not fit its column | `param` |
| 400 | `query.not_enabled` | a query parameter the endpoint did not open (`sort`, `fields`, `q`, `with`, `trashed`, `per_page`) | `param` |
| 400 | `page.per_page` | `per_page` outside its range | `min`, `max` |
| 400 | `page.too_far` | a page number so large the offset overflows | |
| 400 | `page.cursor` | a cursor that was changed, signed with another secret, or made for another `sort` | |
| 400 | `page.cursor_conflict` | more than one of `after`, `before` and `last` | |
| 400 | `fields.unknown` | `fields` names a column the table does not have | |
| 400 | `fields.not_allowed` | `fields` names a column the endpoint does not allow | `field` |
| 400 | `sort.unknown` | `sort` names a column the table does not have | |
| 400 | `sort.not_allowed` | `sort` names a column that is not sortable | `field`, `allowed` |
| 400 | `sort.duplicate` | a column sorted twice | `field` |
| 400 | `filter.syntax` | `q` is not JSON | |
| 400 | `filter.shape` | `q` is not an object or an array | |
| 400 | `filter.empty_group` | an empty group | |
| 400 | `filter.too_deep` | groups nested too deeply | `max` |
| 400 | `filter.too_many` | too many conditions | `max` |
| 400 | `filter.ambiguous` | AND and OR mixed on one level | |
| 400 | `filter.field_name` | a field name with characters a column cannot have | |
| 400 | `filter.unknown` | a column the table does not have | |
| 400 | `filter.not_allowed` | a field the endpoint does not filter on | |
| 400 | `filter.unknown_operator` | an operator that does not exist | |
| 400 | `filter.null_operator` | `null` with an operator other than `=` and `$not` | |
| 400 | `filter.operator_not_allowed` | an operator the field does not allow | `field`, `operator`, `allowed` |
| 400 | `filter.in_values` | `$in` / `$notIn` without 1 to 100 values | `field`, `max` |
| 400 | `filter.between_values` | `$between` without exactly two values | `field` |
| 400 | `filter.like_text` | a LIKE operator with a value that is not text | `field` |
| 400 | `filter.binary` | a filter on a binary column | `field` |
| 400 | `filter.value` | a value that does not fit the column | `field`, `type` (the type error's code) |
| 400 | `include.syntax` | `with` cannot be read | |
| 400 | `include.unknown` | `with` names a relation (or, inside `{..}`, a field) that is not there | `relation` inside `{..}` |
| 400 | `include.field_not_allowed` | a field the include does not allow | `field`, `relation` |
| 400 | `include.duplicate` | a relation asked for twice | `relation` |
| 400 | `bulk.malformed` | a bulk body that is not the JSON object the endpoint reads (`{"items": [..]}`, `{"ids": [..], "set": {..}}`, `{"ids": [..]}`), or an item that is not an object | `expected`, `index` |
| 400 | `bulk.empty` | a bulk body with an empty list | |
| 400 | `bulk.too_many` | more items than the endpoint's `.max_items(n)`, or on `patch_where` / `delete_where` more rows match the filter | `max` |
| 400 | `filter.required` | `patch_where` / `delete_where` with `.require_filter()`, and no `q` | |
| 400 | `bulk.id_unacceptable` | an id in `ids` that does not fit the primary key | `index` |
| 400 | `link.ids` | an attach, detach or sync body without an `ids` array of keys | |
| 400 | `link.too_many` | more ids than the endpoint's `.max_ids(n)` | `max` |
| 400 | `search.text_required` | a search without `text` | |
| 400 | `search.text_too_long` | `text` over the limit | `max` |
| 400 | `search.too_far` | a page past the last result the engine returns | `max` |
| 404 | `item.not_found` | the row, or a parent of a nested resource, is missing (or a hook filtered it out); on `bulk_patch`, `bulk_delete` and `bulk_force_delete`, one or more ids | `table`, `missing` (bulk: the ids not found) |
| 404 | `route.not_found` | no route has this URL | |
| 405 | `method.not_allowed` | the URL exists, the method does not | |
| 409 | `conflict.busy` | two writes to one row at once (MySQL upsert) | |
| 412 | `precondition.failed` | `If-Match` names an old version of the row ([Concurrent edits](../02-core-concepts/10-concurrent-edits.md)) | |
| 428 | `precondition.required` | a write without `If-Match` on a resource with `.require_if_match()` | |
| 401 | `auth.required` | not signed in, or the sign-in ended; bearer and JWT guards add `WWW-Authenticate: Bearer` | |
| 401 | `auth.expired` | a JWT past its `exp` | |
| 403 | `authorization.denied` | a [policy](../03-business-logic/10-actor-and-policies.md) refused the write | `reason` (the policy's code), `action` (`create`, `update`, `delete`); `column` for a column rule; `id` (bulk_patch, bulk_delete) or `item` (bulk_insert) |
| 401 | `auth.invalid_credentials` | the login or the password is wrong (one answer for both) | |
| 401 | `auth.refresh_invalid` | the refresh token is unknown or expired | |
| 401 | `auth.refresh_reused` | a used refresh token came back; the whole sign-in ended | |
| 400 | `auth.token_invalid` | a password reset or email verification token is unknown, used or expired | |
| 403 | `auth.unverified` | `login().require_verified()` and the email is not verified | |
| 403 | `auth.csrf` | a changing cookie request from a site not in `trusted_origins` | |
| 503 | `auth.unavailable` | a JWKS guard cannot fetch the keys | |
| 429 | `rate_limit.exceeded` | over a rate limit; `Retry-After` says when to try again | `retry_after` |
| 503 | `rate_limit.unavailable` | the Redis rate limit store is down and the limit fails closed | |
| 503 | `search.unavailable` | the search engine is down | |
| 500 | `internal` | programmer error, database error, schema drift, panic | |

A middleware that refuses a request answers with its own status and code, such as `401` or `403`.

A `500` never shows the client what went wrong. The log does: it names the cause and, when it
can, the fix. Run with `kervan=debug` logging to see every step of a request.

### Your own errors

A hook or middleware returns its own error with `ApiError`: a status, a code of your own and an
English message. Add params with `.param(..)`; the translation hook reads them.

```rust
return Err(ApiError::bad_request("user.email_taken", "The email is already in use.").into()); // 400
return Err(ApiError::new(StatusCode::CONFLICT, "user.has_posts", format!("The user still has {count} post(s)."))
    .param("posts", count)
    .into()); // 409
```

Pick codes that say what happened (`order.paid`, not `error_17`), and never put a value the client
sent in the message or the params.

## Startup errors

`api.build()` checks every endpoint line and reports **every** problem at once, each with a code,
the place it comes from and what to change. Nothing is served until the list is empty.

| Code | Meaning |
|---|---|
| `KERVAN-E001` | the prefix is not a path like `/api` or `/api/v1` |
| `KERVAN-E003` | resource path is not one URL segment, or a custom route path is invalid |
| `KERVAN-E004` | a rule cannot work (e.g. `regex(..)` with a pattern that does not compile) |
| `KERVAN-E010` | column (fillable, validation, timestamps, touch, soft_delete, view.hide, fields, sortable, filter, a must_exist foreign key) is not in its table |
| `KERVAN-E011` | validation rule on a column that is not fillable |
| `KERVAN-E012` | LIKE operator on a non-string column |
| `KERVAN-E013` | `force_delete`, `bulk_force_delete` or `with_trashed` on a resource without `soft_delete` |
| `KERVAN-E014` | `ILike`/`NotILike` on SQLite |
| `KERVAN-E015` | ordering comparison on a NUMERIC column on SQLite |
| `KERVAN-E016` | timestamps/touch column is not a Timestamp |
| `KERVAN-E017` | soft_delete column (resource or parent) is not a nullable Timestamp |
| `KERVAN-E018` | `Parent` without `param` or `link`, a bad segment or param, or a param used twice |
| `KERVAN-E019` | nested resource: the parent link column, or a fixed column of the relation the parent was made from (`Parent::from_relation`), is fillable or has rules |
| `KERVAN-E020` | a related filter's or include's relation does not start at its table (or is named like it / included twice) |
| `KERVAN-E021` | the view (resource, endpoint or include) is for another table |
| `KERVAN-E022` | related filter on a list relation (`has_many` or `through`) back to the same table |
| `KERVAN-E023` | `must_exist` got a `has_many` or `through` relation |
| `KERVAN-E024` | `.where_eq(column, value)`: the column is not in the table, or the value does not fit its type |
| `KERVAN-E030` | duplicate or conflicting route (an endpoint method called twice, too) |
| `KERVAN-E031` | `docs_ui` without `openapi` |
| `KERVAN-E032` | one security scheme name with two definitions, also against `openapi_base` |
| `KERVAN-E033` | a route document's `path_param` that is not in the path, a status outside 100–599, or a status documented twice |
| `KERVAN-E034` | `document_field` names a column, or the same field twice |
| `KERVAN-E035` | a custom route statement without `.handler(..)` |
| `KERVAN-E036` | upsert without `.conflict_on([..])`, or a conflict column that is not fillable |
| `KERVAN-E037` | upsert on a resource with `soft_delete` or `.under(..)` |
| `KERVAN-E040` | `.cache(..)` / `.invalidate_cache()` without `api.cache_store(..)`, a `RedisStore` without `.key_secret(..)`, or `Cache::ttl(0)` |
| `KERVAN-E043` | an endpoint writes to a table with a tagged cache without `.invalidate_cache()` or `.skip_cache_invalidation(..)` |
| `KERVAN-E044` | an enum column whose type name is not plain lowercase, has no type name on PostgreSQL, or has a value with a control character |
| `KERVAN-E045` | `.search(..)` or `.sync_search(..)` without `api.search_engine(..)` |
| `KERVAN-E046` | an endpoint writes to an indexed table without `.sync_search(..)` or `.skip_search_sync(..)` |
| `KERVAN-E047` | a bad `SearchIndex`: name not `[a-z0-9_-]+`, no fields, a non-text field, a column of another table, a column both field and key, a weight outside 1–10 or on a column that is not a field, an index of another table on the endpoint, or two definitions with one name |
| `KERVAN-E048` | a search endpoint's parent link or `where_eq` column is not in the index's `keys` |
| `KERVAN-E049` | an index stores a column a view hides, without `.allow_hidden(..)` |
| `KERVAN-E050` | the resource soft-deletes but its index has no (or another) `.soft_delete(..)` |
| `KERVAN-E051` | On a search endpoint: `.with_trashed()`, `.filter_related(..)`, `.filter(..)` on a column not in the index's `keys`, or an operator the engine cannot apply to that column type |
| `KERVAN-E052` | `.highlight(..)` names a column that is not one of the index's `fields` |
| `KERVAN-E053` | `Include::where_eq(column, value)`: the column is not in the related table, or the value does not fit its type |
| `KERVAN-E054` | a has_many or through include without `.limit(n)` or `.unlimited("why")`, with both, with `n` outside 1 to 1000 or an empty reason, or a has_one include with either |
| `KERVAN-E055` | `.cache(..)` without `api.cache_scopes(..)`, a `.scope(X)` not in it, two scopes with one name, or a header or cookie name no request can carry |
| `KERVAN-E060` | a language other than English without `api.translate(..)`, or a default outside the list |
| `KERVAN-E061` | `api.inspector(..)` in a release build or with `KERVAN_ENV=production` |
| `KERVAN-E062` | a route under `/_inspector` while the inspector is on |
| `KERVAN-E063` | a route an [MCP](04-mcp.md) profile offers has no description (all of them are listed) |
| `KERVAN-E064` | MCP profiles and tools: `.mcp(..)` without `mcp_profiles`, a profile named on a route that is not registered, does not let its method through or excludes its path, a bad or duplicate profile or tool name, an exclusion that is not a path, a parameter named `body` |
| `KERVAN-E065` | MCP tokens: a scope without `mcp_auth`, `mcp_auth` without profiles, a public URL or authorization server that is not https (or has a path), no authorization server |
| `KERVAN-E070` | an auth name that is not one lowercase segment or is used twice, or an empty reason in `.insecure_cookies(..)` / `.csrf_disabled(..)` |
| `KERVAN-E071` | `auth::required(..)`, `required_any` or `optional` names an auth the app does not define |
| `KERVAN-E072` | a cookie guard without `.trusted_origins(..)` or `.csrf_disabled(..)`, `SameSite::None` without `Secure`, or a trusted origin that is not `scheme://host[:port]` |
| `KERVAN-E073` | unusable JWT keys: an HS256 secret under 32 bytes, a PEM that does not parse, a JWKS URL that is not https |
| `KERVAN-E074` | an `AuthUsers` or `SessionTable` column that is not in its table or has the wrong type |
| `KERVAN-E075` | a route or setting the guard cannot serve, such as key routes on a non-key guard, `refresh()` without `.refresh(..)`, or a mail route without `.send_with(..)` |
| `KERVAN-E076` | an auth's password column in a `fillable` list |
| `KERVAN-E080` | `cursor_paginate` without `.order([..])` |
| `KERVAN-E081` | `cursor_paginate` without `api.cursor_secret(..)`, or a secret under 32 bytes |
| `KERVAN-E082` | a JSON or binary column in a `cursor_paginate` order or `sortable` |
| `KERVAN-E083` | two `api.scope(..)` for one table |
| `KERVAN-E084` | an upsert on a table with a row scope without `.unscoped("why")`, `.unscoped(..)` on a table without one, or an empty reason |
| `KERVAN-E090` | `.pivot([..])` on an include whose relation is not `through`, or a column that is not in its pivot table |
| `KERVAN-E091` | attach, detach or sync on a resource without `.through(..)`, a `.through(..)` relation that does not start at the parent, a row write (insert, update, patch, delete, a bulk endpoint ..) on a `.through(..)` resource, or `.max_ids(n)` outside 1 to 1000 |
| `KERVAN-E085` | a cached endpoint reads a table with a row scope (its own, an include's or a parent's) with a cache scope that has no parts |
| `KERVAN-E100` | `AppConfig.client_ip`: a range that is not an address or CIDR, a `/0` range that trusts everyone, or an empty proxy or Cloudflare list |
| `KERVAN-E101` | `api.health(..)` twice, a path that does not start with `/` (or ends with one, or has a parameter), `check_search()` without a search engine, or two checks with one name (`db` included) |
| `KERVAN-E102` | `api.metrics(..)` without a middleware or `.public(why)`, with both, with an empty reason, or twice |
| `KERVAN-E103` | `.version(column)`: the column is not in the table, is nullable, is the primary key, or is not a timestamp or integer |
| `KERVAN-E104` | `.version(..)`: an update, patch or bulk_patch that does not touch the timestamp version, an upsert that does not set it, an integer version that is fillable, or an upsert with an integer version |
| `KERVAN-E105` | `.require_if_match()` without `.version(..)` |
| `KERVAN-E106` | `.version(..)` without `api.etag_secret(..)`, or a secret under 32 bytes |
| `KERVAN-E107` | a bulk endpoint without `.max_items(n)` or `.unlimited("why")`, with both, with `n` outside 1 to 10 000, or with an empty reason |
| `KERVAN-E108` | `bulk_patch`, `bulk_delete` or `bulk_force_delete` on a resource with `.require_if_match()`: they write many rows without an `If-Match` for each |
| `KERVAN-E109` | a write endpoint on a table whose policy has no rule for its action, or an `upsert` or link endpoint on a table with a policy, without `.skip_policy("why")`; a [nested write](../02-core-concepts/12-nested-writes.md) that creates rows of a table whose policy has no `create` rule, or links over a pivot table with a policy; on update, `.replace()` / `.sync()` on a table whose policy has no `delete` rule, or `.sync()` without an `update` rule |
| `KERVAN-E110` | `Policy::write_column` with a column of another table |
| `KERVAN-E111` | `Policy::write_column` on a column that no endpoint of the table has in its `fillable` |
| `KERVAN-E112` | the actor: two `api.actor(..)` calls, a policy that needs an actor with no `api.actor(..)`, or a policy whose actor type is not the loader's |
| `KERVAN-E113` | two policies for one table; `.skip_policy(..)` on an endpoint that writes nothing, on a table without a policy, or with an empty reason |
| `KERVAN-E114` | `.can(..)` on a table without a policy, or with an action the policy has no rule for |
| `KERVAN-E115` | `.filter(..)` or `.require_filter()` on `bulk_patch` / `bulk_delete`, which take ids |
| `KERVAN-E116` | `patch_where` / `delete_where` that a request without `q` would run on every row: add `.require_filter()` with a `.filter(..)`, or a `.where_eq(..)` |
| `KERVAN-E117` | `.nested(..)`: `.pivot(..)` not on a through or with another table; `.key` / `.position` on a wrong column; `.position` on has_one; `.key`, `.position` or row hooks on a through without `.pivot(..)` or on a has_one that only links; `.before_remove` on a through without `.pivot(..)` |
| `KERVAN-E118` | `insert().key(..)` on a fillable or ruled primary key, or one of a type it cannot fill (uuid and text only) |
| `KERVAN-E119` | `.nested(..)` on update or patch: a has_many or through without `.replace()`, `.append()` or `.sync()`, or a mode on has_one |
| `KERVAN-E120` | `.sync()` on a through relation |
| `KERVAN-E121` | `.nested(..)`: a relation that does not start at the endpoint's table, a constructor that does not match the relation's kind, a view of another table, a name that is also a fillable column, a relation written twice, or a mode the kind does not have |
| `KERVAN-E122` | `.nested(..)` has_many or through without `.max_items(n)`, or with `n` outside 1 to 1000; `.max_items` on has_one |
| `KERVAN-E124` | `.nested(..)`: the has_many foreign key or a fixed column of the relation (`.where_eq(..)`) in `.create([..])`; `.pivot_timestamps(..)` with a column that is not a timestamp of the pivot table (or is a link or fixed column), or on a relation without one |
