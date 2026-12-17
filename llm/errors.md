# Errors and build codes

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

Every error body is `{"code": "..", "message": "..", "params": {..}}`; validation adds
`"errors": {field: [{"code", "params", "message"}]}`. Decide by `code`, never by `message`.
`params` and `message` never hold a value the client sent.

| Situation | Status and code |
|---|---|
| validation, type or reference error | `400 validation` (field codes: the rule, `type.*`, `not_allowed`, `reference`; nested writes add `object`, `array`, `max.items`, `prohibited`, `input` under paths like `author.email`, `comments.3.body`, [nested-writes.md](nested-writes.md)) |
| bad id (item or parent) | `400 param.unacceptable` (`param`) |
| query parameter not opened | `400 query.not_enabled` (`param`) |
| bad `per_page` / page | `400 page.per_page` (`min`, `max`) / `400 page.too_far` |
| bad cursor (changed, another secret, another `sort`) / more than one of `after`, `before`, `last` | `400 page.cursor` / `400 page.cursor_conflict` |
| bad `fields` / `sort` | `400 fields.unknown`, `fields.not_allowed`, `sort.unknown`, `sort.not_allowed`, `sort.duplicate` |
| bad `q` | `400 filter.*`: `syntax`, `shape`, `empty_group`, `too_deep`, `too_many`, `ambiguous`, `field_name`, `unknown`, `not_allowed`, `unknown_operator`, `null_operator`, `operator_not_allowed`, `in_values`, `between_values`, `like_text`, `binary`, `value` |
| bad `with` | `400 include.syntax`, `include.unknown`, `include.field_not_allowed`, `include.duplicate` |
| bulk body ([bulk.md](bulk.md)) | `400 bulk.malformed` (`expected`, `index`), `bulk.empty`, `bulk.too_many` (`max`; on `patch_where` / `delete_where`: the filter matches more rows), `filter.required` (`patch_where` / `delete_where` with `.require_filter()` and no `q`), `bulk.id_unacceptable` (`index`); `400 validation` with `items` (per item index or id); `404 item.not_found` with `missing` (the ids not found) |
| attach / sync body | `400 link.ids` (not `{"ids": [..]}` of key values), `400 link.too_many` (`max`), `400 validation` with `reference` on `ids` (a row that does not exist or the client may not see) |
| bad search | `400 search.text_required`, `search.text_too_long`, `search.too_far`; `503 search.unavailable` |
| invalid JSON / non-object / bad form or multipart body | `400 body.not_json`, `body.not_object`, `body.not_utf8`, `body.duplicate_field`, `multipart.invalid`, `multipart.too_many_files` |
| body or part too large | `413 body.too_large`, `multipart.part_too_large` |
| missing row or parent (or filtered by a hook) | `404 item.not_found` (`table`) |
| unknown URL / wrong method | `404 route.not_found` / `405 method.not_allowed` |
| concurrent MySQL upsert | `409 conflict.busy` |
| `If-Match` does not match the row's ETag (`.version(..)`, [concurrency.md](concurrency.md)) | `412 precondition.failed` |
| no `If-Match` on a write with `.require_if_match()` | `428 precondition.required` |
| a policy refused the write ("Policies" in [access.md](access.md)) | `403 authorization.denied` (`reason`, `action`; `column` for a column rule; `id` or `item` on bulk endpoints); `Deny::hidden()` is `404 item.not_found` (`table`) |
| not signed in, or the sign-in ended | `401 auth.required` (bearer and jwt add `WWW-Authenticate: Bearer`); `401 auth.expired` (a JWT past its `exp`) |
| sign-in | `401 auth.invalid_credentials` (unknown login and wrong password alike); `403 auth.unverified`; `401 auth.refresh_invalid`, `auth.refresh_reused`; `400 auth.token_invalid` (reset or verification token) |
| a cookie request from a site not in `trusted_origins` | `403 auth.csrf` |
| JWKS keys cannot be fetched | `503 auth.unavailable` |
| rate limit | `429 rate_limit.exceeded` (`retry_after`) + `Retry-After`; `503 rate_limit.unavailable` |
| programmer error, DB error, schema drift, panic | `500 internal`; the log has the detail and the fix |

`api.build()` reports every problem at once, before the server starts:

| Code | Meaning |
|---|---|
| KERVAN-E001 | the prefix is not a path like `/api` or `/api/v1` |
| KERVAN-E003 | resource path is not one URL segment, or a custom route path is invalid |
| KERVAN-E004 | a rule cannot work (e.g. `regex(..)` with a pattern that does not compile) |
| KERVAN-E010 | column (fillable, validation, timestamps, touch, soft_delete, view.hide, fields, sortable, filter, a must_exist foreign key) is not in its table |
| KERVAN-E011 | validation rule on a column that is not fillable |
| KERVAN-E012 | LIKE operator on a non-string column |
| KERVAN-E013 | `force_delete`, `bulk_force_delete` or `with_trashed` on a resource without `soft_delete` |
| KERVAN-E014 | `ILike`/`NotILike` on SQLite |
| KERVAN-E015 | ordering comparison on a NUMERIC column on SQLite |
| KERVAN-E020 | a related filter's or include's relation does not start at its table (or is named like it / included twice) |
| KERVAN-E016 | timestamps/touch column is not a Timestamp |
| KERVAN-E017 | soft_delete column (resource or parent) is not a nullable Timestamp |
| KERVAN-E018 | `Parent` without `param` or `link`, a bad segment or param, or a param used twice |
| KERVAN-E019 | nested resource: the parent link column, or a fixed column of the relation the parent was made from (`Parent::from_relation`), is fillable or has rules |
| KERVAN-E021 | the view (resource, endpoint or include) is for another table |
| KERVAN-E022 | related filter on a has_many or through relation back to the same table |
| KERVAN-E023 | `must_exist` got a has_many or through relation |
| KERVAN-E024 | `.where_eq(column, value)`: the column is not in the table, or the value does not fit its type |
| KERVAN-E030 | duplicate or conflicting route (an endpoint method called twice, too) |
| KERVAN-E031 | `docs_ui` without `openapi` |
| KERVAN-E032 | OpenAPI: one security scheme name with two definitions, also against `openapi_base` ([app.md](app.md)) |
| KERVAN-E033 | OpenAPI: a `path_param` that is not in the path, a status outside 100–599, or a status documented twice ([app.md](app.md)) |
| KERVAN-E034 | OpenAPI: `document_field` names a column, or the same field twice ([app.md](app.md)) |
| KERVAN-E035 | a custom route statement without `.handler(..)` |
| KERVAN-E036 | upsert without `.conflict_on([..])`, or a conflict column that is not fillable |
| KERVAN-E037 | upsert on a resource with `soft_delete` or `.under(..)` |
| KERVAN-E040 | `.cache(..)` / `.invalidate_cache()` without `api.cache_store(..)`, a `RedisStore` without `.key_secret(..)`, or `Cache::ttl(0)` |
| KERVAN-E043 | an endpoint writes to a table with a tagged cache without `.invalidate_cache()` or `.skip_cache_invalidation(..)` |
| KERVAN-E044 | an enum column whose type name is not plain lowercase, has no type name on PostgreSQL, or has a value with a control character |
| KERVAN-E045 | `.search(..)` or `.sync_search(..)` without `api.search_engine(..)` |
| KERVAN-E046 | an endpoint writes to an indexed table without `.sync_search(..)` or `.skip_search_sync(..)` |
| KERVAN-E047 | a bad `SearchIndex`: name not `[a-z0-9_-]+`, no fields, a non-text field, a column of another table, a column both field and key, a weight outside 1–10 or on a column that is not a field, an index of another table on the endpoint, or two definitions with one name |
| KERVAN-E048 | a search endpoint's parent link or `where_eq` column is not in the index's `keys` |
| KERVAN-E049 | an index stores a column a view hides, without `.allow_hidden(..)` |
| KERVAN-E050 | the resource soft-deletes but its index has no (or another) `.soft_delete(..)` |
| KERVAN-E051 | On a search endpoint: `.with_trashed()`, `.filter_related(..)`, `.filter(..)` on a column not in the index's `keys`, or an operator the engine cannot apply to that column type |
| KERVAN-E052 | `.highlight(..)` names a column that is not one of the index's `fields` |
| KERVAN-E053 | `Include::where_eq(column, value)`: the column is not in the related table, or the value does not fit its type |
| KERVAN-E054 | a has_many or through include without `.limit(n)` or `.unlimited("why")`, with both, with `n` outside 1 to 1000 or an empty reason, or a has_one include with either |
| KERVAN-E055 | `.cache(..)` without `api.cache_scopes(..)`, a `.scope(X)` not in it, two scopes with one name, or a header or cookie name no request can carry |
| KERVAN-E060 | a language other than English without `api.translate(..)`, or a default outside the list |
| KERVAN-E061 | `api.inspector(..)` in a release build or with `KERVAN_ENV=production` |
| KERVAN-E062 | a route under `/_inspector` while the inspector is on |
| KERVAN-E063 | an MCP tool without a description (every one listed) |
| KERVAN-E064 | MCP profiles and tools: `.mcp(..)` without `mcp_profiles`, a named profile that is not registered, does not let the method through or excludes the path, a bad or duplicate profile or tool name, an exclusion that is not a path, a parameter named `body` |
| KERVAN-E070 | an auth name that is not one lowercase segment or is used twice, or an empty reason in `.insecure_cookies(..)` / `.csrf_disabled(..)` |
| KERVAN-E071 | `auth::required(..)` / `required_any` / `optional` names an auth the app does not define |
| KERVAN-E072 | a cookie guard without `.trusted_origins(..)` or `.csrf_disabled(..)`, `SameSite::None` without `Secure`, or a trusted origin that is not `scheme://host[:port]` |
| KERVAN-E073 | unusable JWT keys (an HS256 secret under 32 bytes, a PEM that does not parse, a JWKS URL that is not https) |
| KERVAN-E074 | an `AuthUsers` or `SessionTable` column that is not in its table or has the wrong type |
| KERVAN-E075 | a route or setting the guard cannot serve (key routes on a non-key guard, `refresh()` without `.refresh(..)`, a mail route without `.send_with(..)`, a store-less guard with routes that need one, sign-in routes with verify-only JWT keys, the login column in register's `fillable`) |
| KERVAN-E076 | an auth's password column in a `fillable` list |
| KERVAN-E080 | `cursor_paginate` without `.order([..])` |
| KERVAN-E081 | `cursor_paginate` without `api.cursor_secret(..)`, or a secret under 32 bytes |
| KERVAN-E082 | a JSON or binary column in a `cursor_paginate` order or `sortable` |
| KERVAN-E083 | two `api.scope(..)` for one table |
| KERVAN-E084 | an upsert on a table with a row scope without `.unscoped("why")`, `.unscoped(..)` on a table without one, or an empty reason |
| KERVAN-E085 | a cached endpoint reads a table with a row scope (its own, an include's or a parent's) with a cache scope that has no parts |
| KERVAN-E090 | `Include::pivot(..)` on a relation that is not `through`, or with a column that is not of its pivot table |
| KERVAN-E091 | `.through(..)`: not a through relation, one that does not end at the resource table, no `.under(..)`, a last parent that is not the relation's first column linked by its pivot column, an insert, upsert, update, patch, delete, force_delete, bulk endpoint or search on it, `attach` / `detach` / `sync` without `.through(..)`, or `.max_ids(n)` outside 1 to 1000 |
| KERVAN-E100 | `AppConfig::client_ip`: a range that is not an address or CIDR, a `/0` range, or an empty proxy or Cloudflare list |
| KERVAN-E101 | `api.health(..)` twice, a path that does not start with `/` (or ends with one, or has a parameter), `check_search()` without a search engine, or two checks with one name (`db` included) |
| KERVAN-E102 | `api.metrics(..)` without a middleware or `.public(why)`, with both, with an empty reason, or twice |
| KERVAN-E103 | `.version(column)`: the column is not in the table, is nullable, is the primary key, or is not a timestamp or integer |
| KERVAN-E104 | `.version(..)`: an update, patch or bulk_patch that does not `.touch(..)` the timestamp version, an upsert whose `.timestamps(..)` does not set it, an integer version in a `fillable` list, or an upsert with an integer version |
| KERVAN-E105 | `.require_if_match()` without `.version(..)` |
| KERVAN-E106 | `.version(..)` without `api.etag_secret(..)`, or a secret under 32 bytes |
| KERVAN-E107 | a bulk endpoint without `.max_items(n)` or `.unlimited("why")`, with both, with `n` outside 1 to 10 000, or an empty reason |
| KERVAN-E108 | `bulk_patch`, `bulk_delete` or `bulk_force_delete` on a resource with `.require_if_match()` |
| KERVAN-E109 | a write endpoint on a table whose policy has no rule for its action, or an `upsert`/link endpoint on a table with a policy, without `.skip_policy("why")` ("Policies" in [access.md](access.md)); a `.nested(..)` that creates rows of a table whose policy has no `create` rule, or links over a pivot table that has a policy; on update / patch, `.replace()` / `.sync()` on a table whose policy has no `delete` rule, or `.sync()` without an `update` rule ([nested-writes.md](nested-writes.md)) |
| KERVAN-E110 | `Policy::write_column` with a column of another table |
| KERVAN-E111 | `Policy::write_column` on a column no endpoint of the table has in its `fillable` |
| KERVAN-E112 | actor: two `api.actor(..)` calls, a policy whose actor type has no `api.actor(..)`, or a type different from the loader's ("The actor" in [access.md](access.md)) |
| KERVAN-E113 | two policies for one table; `.skip_policy(..)` on an endpoint that writes nothing, on a table without a policy, or with an empty reason |
| KERVAN-E114 | `.can(..)` on a table without a policy, or with an action the policy has no rule for |
| KERVAN-E115 | `.filter(..)` / `.require_filter()` on `bulk_patch` or `bulk_delete` (they take ids) |
| KERVAN-E116 | `patch_where` / `delete_where` without `.require_filter()` + `.filter(..)` and without `.where_eq(..)`: a request without `q` would reach every row |
| KERVAN-E117 | `.nested(..)` server values and row hooks: `.pivot(..)` not on a through or with another table; `.key` / `.position` on a wrong column (not the key, not an integer, in `.create`, a link or fixed column); `.position` on has_one; `.key`, `.position` or row hooks on a through without `.pivot(..)` or on a has_one that only links; `before_remove` on a through without `.pivot(..)` ([nested-writes.md](nested-writes.md)) |
| KERVAN-E118 | `insert().key(..)` on a fillable or ruled primary key, or a key type it cannot fill (uuid / text only) |
| KERVAN-E119 | `.nested(..)` on update / patch: a has_many or through without `.replace()`, `.append()` or `.sync()`, or a mode on has_one |
| KERVAN-E120 | `.sync()` on a through relation (it updates rows by key: has_many that creates only) |
| KERVAN-E121 | `.nested(..)`: a relation that does not start at the endpoint's table, a constructor of another kind, a view of another table, a name that is also a fillable column, a relation twice, or a mode the kind lacks (has_many only `.create`, through only `.link`, has_one needs one) |
| KERVAN-E122 | `.nested(..)` has_many / through without `.max_items(n)` or with `n` outside 1 to 1000; `.max_items` on has_one |
| KERVAN-E124 | `.nested(..)`: the has_many foreign key or a fixed column of the relation in `.create([..])`; `.pivot_timestamps(..)` with a column that is not a timestamp of the pivot table (or a link or fixed column), or on a relation without a pivot |
| KERVAN-E065 | MCP tokens: a scope without `mcp_auth`, `mcp_auth` without profiles, a `public_url` or authorization server that is not https (or has a path), no authorization server |
