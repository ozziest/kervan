# Forms and validation

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

```rust
// src/tables/users.rs: the field list and the rules at the top, the endpoints use them
const FIELDS: [Column; 3] = [NAME, AGE, BIRTHDAY];

fn validation() -> Rules {
    Rules::new().field(NAME, [required(), min(2), max(50)]).field(AGE, [integer(), between(13, 130)])
}

users.insert()
    .fillable(FIELDS)
    .fillable([EMAIL])                                                          // appends
    .validation(validation().field(EMAIL, [required(), email(), max(255)]));   // extend a set
users.update().fillable(FIELDS).validation(validation());
```

- `fillable` and `validation` are written on the endpoint. `Form` (`Form::new().fillable(..)
  .validation(..)`) holds both as one value, for a preset that takes the whole write shape as
  an argument (`crud`); `.form(form)` sets it.
- Fillable: body keys outside the list are dropped silently, so a client cannot set `id` or
  `is_admin`. With `.reject_unknown()` (on the endpoint or the `Form`) they are a
  `400 validation` with `{"code": "not_allowed"}` on `is_admin` instead. A body that is
  not an object returns 400.
- File uploads (`multipart/form-data`) work like this:
  - Text parts are the body, exactly like a form body: fillable, conversion and validation apply.
  - File parts are `ctx.req.file("avatar")` / `ctx.req.files()` (`UploadedFile { field, file_name,
    content_type, bytes }`). Handle them in a `before_insert`/`before_update` hook or a custom
    route, and store them yourself.
  - `file_name` and `content_type` come from the client: never use the name as a path, and check
    the content when it matters.
  - Limits come from `AppConfig`: `upload_max_files` (10; more is a 400) and
    `upload_max_file_size` (10 MiB per part; larger is a 413). The whole body is still capped by
    `request_body_limit` (2 MiB), so raise that for large uploads.

Golden stores an image in a custom route; it checks the bytes and makes its own file name:

```rust golden=src/routes.rs#upload
/// `POST /api/uploads` (admin, multipart): stores one image from the `file` field and answers
/// `201 {"file": "<name>"}`. Serve the folder with your web server or a CDN, not through the API.
pub fn upload(api: &mut Api) {
    api.route(route::post("/uploads"))
        .middleware(middlewares::admin())
        .handler(store_image)
        .doc(
            RouteDocument::new("Upload an image")
                .description("multipart/form-data with a PNG, JPEG or WebP image in the `file` field.")
                .response(
                    201,
                    "Stored.",
                    Shape::json(json!({
                        "type": "object",
                        "properties": { "file": { "type": "string" } },
                        "required": ["file"],
                    })),
                )
                .response(400, "No `file` field, or it is not an image.", Shape::error()),
        );
}

/// The image type, by the file's first bytes. The client's file name and content type are not
/// trusted: anyone can send `photo.png` that is not a PNG.
fn image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP".as_slice()) {
        Some("webp") // RIFF alone is also WAV and AVI
    } else {
        None
    }
}

pub async fn store_image(ctx: RequestCtx) -> Result<Response, Halt> {
    let Some(file) = ctx.req.file("file") else {
        return Err(ApiError::bad_request("upload.missing", "Send the image in the `file` field").into());
    };
    let Some(extension) = image_extension(&file.bytes) else {
        return Err(ApiError::bad_request("upload.not_an_image", "Only PNG, JPEG and WebP images are accepted").into());
    };
    // A name we make, never the client's: no `../`, no overwriting another file.
    let name = format!("{}.{extension}", uuid::Uuid::new_v4().simple());
    tokio::fs::create_dir_all(&ctx.state.upload_dir)
        .await
        .map_err(|e| Halt::internal(e.to_string()))?;
    tokio::fs::write(ctx.state.upload_dir.join(&name), &file.bytes)
        .await
        .map_err(|e| Halt::internal(e.to_string()))?;
    Ok(Response::created(json!({ "file": name })))
}
```

- Bodies: `application/json`, or `application/x-www-form-urlencoded`. Form values are strings;
  Kervan converts them by column type before validation (`"36"` → `36` for an integer column;
  `true/1/on`, `false/0/off` for a boolean). A value that does not convert stays a string and
  fails the type check. A key sent twice, or invalid UTF-8, is a 400.
- Rules (`use kervan::rules::{..}`). Every name below is a function; arguments are typed values
  (columns are `Column` consts, never strings):
  - Types: `required`, `nullable` (a marker), `string`, `integer`, `numeric`, `boolean`, `array`.
  - Presence (these also run when the field is missing or null):
    - `required_if(OTHER, value)`, `required_unless(OTHER, value)`
    - `required_with([A, B])` (any filled in), `required_with_all([A, B])`
    - `required_without([A, B])` (any missing), `required_without_all([A, B])` (none sent;
      put it on both columns for "send at least one of them")
    - `present()` (the key must be sent; `null` is fine), `filled()` (may be left out, but not
      sent empty)
    - `prohibited()`, `prohibited_if(OTHER, value)`, `prohibited_unless(OTHER, value)`
    - `accepted()` (`true`, `1`, `"yes"`, `"on"`, `"1"`, `"true"`), `declined()` (the opposites)
  - `confirmed()`: the body must also carry `<field>_confirmation` with the same value
    (`password` + `password_confirmation`). That key is let through `fillable` and
    `reject_unknown` for validation only; it is never written and hooks never see it.
  - Formats: `email`, `date` (`YYYY-MM-DD` or RFC 3339), `date_format("%d.%m.%Y")` (chrono
    syntax), `url` (http/https), `uuid`, `ulid`, `ip`, `ipv4`, `ipv6`, `mac_address`, `json` (a
    string holding JSON), `hex`, `ascii`, `alpha`, `alpha_num`, `alpha_dash`, `lowercase`,
    `uppercase`, `regex(r"^..$")` (Rust regex syntax, linear time).
  - Text: `starts_with(["https://"])`, `ends_with([".png", ".jpg"])`, `doesnt_contain(["<"])`.
  - Sizes: `min(n)`, `max(n)`, `between(a, b)`, `size(n)`. They count characters for strings and
    items for arrays, and compare the value for numbers.
  - Numbers: `digits(n)` and `digits_between(a, b)` (only digits; a string keeps leading zeros),
    `decimal(min_places, max_places)` (send money as a string: JSON turns `9.90` into `9.9`),
    `multiple_of(n)`.
  - Arrays: `array()`, `distinct()` (no two items equal), plus `min`/`max`/`size` on the count.
  - Sets: `in_list([..])`, `not_in([..])`.
  - Dates: `after("2026-01-01")`, `after_or_equal(..)`, `before(..)`, `before_or_equal(..)`, and the
    same against another field: `after_field(STARTS_AT)`, `after_or_equal_field(..)`,
    `before_field(..)`, `before_or_equal_field(..)`.
  - Other fields: `same(OTHER)`, `different(OTHER)`, `gt(OTHER)`, `gte(OTHER)`, `lt(OTHER)`,
    `lte(OTHER)` (numbers). When the other field is missing (or, for `gt`..`lte` and the date
    rules, not a number / not a date), there is nothing to compare, and the rule passes. `same` is
    the exception: a missing other field is not equal, so `same` fails. On patch, every rule sees
    the stored row plus the sent fields.
  - Your own: `custom("name", |value, record| Ok(()) / Err(msg))`.
  - Startup errors (`KERVAN-E004`): a regex that does not compile, a date bound that is not a
    date, a `date_format` with an unknown `%` item, `digits_between`/`decimal` with low > high,
    `multiple_of(0)`.
  - Every rule except the presence rules above skips a missing or null value.
  - Each failure is `{ "code": "<rule>", "params": {..}, "message": ".." }`; the message is
    English unless translated ("Languages" in this file). Reword one with
    `Rules::message(COLUMN, "rule key", Messages::new().en(..).language("tr", ..))`.
- Every rule with bodies that pass and fail, and its exact error: "Rule reference" in this file.
- Every rule column must be fillable, or the build fails with `KERVAN-E011`.
- Column type checks always run, rules or not. Example messages:
  - `The age must be an integer.`
  - `The age must be a 32-bit integer.`
  - `The name must be at most 50 characters.`
  - `The x field cannot be null.`
  - `must be an RFC 3339 timestamp`, `a date (YYYY-MM-DD, years 1000 to 9999)`, `a time of day
    (HH:MM, HH:MM:SS or HH:MM:SS.ffffff)`, `a UUID`, `a decimal number`, `true or false`.
- Response: `400 {"code": "validation", "message": "..", "params": {}, "errors": {"email": [{"code": "email", "params": {"field": "email"}, "message": "The email format is invalid."}], ...}}`.
- `timestamps` and `touch` set the current UTC time after validation. Their columns must be
  `Timestamp` columns, or the build fails with `KERVAN-E016`.

## `must_exist`: the row a foreign key points at must exist

How relations are written and where each kind works: "Relations" in [relations.md](relations.md).

```rust
// src/tables/posts.rs: the relations that START at posts.
// Argument order: (name, column of this table, column of the other table).
use kervan::schema::Relation;
const AUTHOR: Relation = Relation::has_one("author", USER_ID, users::ID);   // posts.user_id → users.id

// src/tables/users.rs: the other direction is a separate const, in the other table
const POSTS: Relation = Relation::has_many("posts", ID, posts::USER_ID);  // users.id ← posts.user_id

// many-to-many, over a pivot table (src/tables/post_tags.rs, "Many-to-many" in relations.md):
// (name, key of this table, pivot → this table, pivot → the other table, key of the other table)
const POST_TAGS: Relation = Relation::through("tags", posts::ID, post_tags::POST_ID, post_tags::TAG_ID, tags::ID);

// src/tables/posts.rs
posts.insert().fillable([USER_ID]).must_exist(AUTHOR);   // also on update and patch; one line per relation
```

Every relation is written by hand, in the table it starts from. Nothing is derived from the
database's foreign keys, and a relation does nothing until an endpoint names it.

- After validation, each `must_exist` `has_one` foreign key that is set (not null) in the form must
  point at an existing row. Otherwise:
  `400 validation` with `{"code": "reference", "params": {"field": "user_id"}}` on `user_id`, and
  nothing is written. The value is not repeated.
- Patch checks only the sent fields, not the stored foreign key.
- A `has_many` or `through` relation, or one that does not start at the resource table, is a
  build error (`KERVAN-E023`, `KERVAN-E010`).
- The check does not know about soft delete: a soft-deleted row still counts as existing.
- A relation creates no route and runs no query by itself.

## Languages

```rust
api.languages(["en", "tr"], "en");                             // supported, default
api.translate(|code, params, language| match (language, code) {
    ("tr", "required") => Some(format!("{} alanı zorunludur.", params["field"].as_str()?)),
    _ => None,                                                 // Kervan's English
});

Rules::new()
    .field(users::EMAIL, [required(), email()])
    .message(users::EMAIL, "email", Messages::new().en("Use a real address.").language("tr", "Gerçek bir adres girin."))
```

- The request language is chosen from `Accept-Language` among the supported tags, using the Axe
  API algorithm: q values, exact tag before base language, otherwise the default. It is
  `ctx.req.language()`. Every JSON response has `Content-Language`; with more than one language,
  also `Vary: Accept-Language`.
- Kervan writes English only. `api.translate(f)`: `f(code, params, language) -> Option<String>`
  runs for every message (system errors, the validation summary, each field's messages); `None`
  keeps English. A panic in `f` is not caught.
- `code` and `params` are the same in every language; clients decide by `code`.
- Without `api.languages(..)` the app is English only. A language other than English without
  `api.translate(..)`, or a default that is not in the list, is `KERVAN-E060`.
- `.message(column, rule, Messages)` rewords one rule on one field: the wording for the request
  language (exact tag, then base), then the hook, then the wording's `en`, then Kervan's English.
  The rule key is `required`, `email`, `min`, `max`, `between`, `in_list`, ... or a custom rule's
  name. Placeholders are the message's params: `{field}`, `{n}`, `{low}`, `{high}` ...
- A custom rule's `Err(text)` is its English message; its `code` is the rule's key. Never put the
  client's value in it.

## Rule reference

Every rule with bodies that pass and fail. Each "fails" cell is the field's error: `code`, its
`params` (besides `field`, which every error has) and the English message. These examples are
tested in `crates/kervan/tests/integration/rule_reference.rs`; the website page "Validation
rules" has the same examples with more words.

General behaviour:
- Missing and `null` skip every rule except the presence rules (`required*`, `present`, `filled`,
  `prohibited*`, `accepted`, `declined`).
- `""` is a value, not "missing": `email()` refuses `{"email": ""}`.
- Rules see JSON types: `integer()` refuses `"42"`; `in_list([1, 2])` refuses `"1"`. Form bodies
  are converted by column type first.
- A field gets one error per failed rule, in rule order; column type checks (`type.*`) run too.

Types:

| Rule | Passes | Fails → error |
|---|---|---|
| `required()` | `"Ada"`, `0`, `false` | missing, `null`, `""`, `"   "`, `[]` → `required` "The name field is required." |
| `nullable()` | anything; never fails (a marker) | — |
| `string()` | `"Ada"`, `""` | `42`, `["Ada"]` → `string` "The name must be a string." |
| `integer()` | `42`, `-1` | `4.5`, `3.0`, `"42"` → `integer` "The age must be an integer." |
| `numeric()` | `9.9`, `10` | `"9.9"` → `numeric` "The price must be a number." |
| `boolean()` | `true`, `false` | `1`, `"true"` → `boolean` "The active field must be true or false." |
| `array()` | `[]`, `["rust", 1]` | `"rust,api"`, `{"a": 1}` → `array` "The tags must be an array." |

Presence ("filled in" = not missing, not `null`, not blank, not `[]`; values compare as JSON):

```rust
Rules::new()
    .field(COMPANY_NAME, [required_if(ACCOUNT_TYPE, "company")])
    .field(REASON, [required_unless(STATUS, "approved")])
    .field(CVC, [required_with([CARD_NUMBER])])
    .field(CITY, [required_with_all([STREET, COUNTRY])])
    .field(PHONE, [required_without([EMAIL])])
    .field(DISCOUNT, [prohibited_if(COUPON, "NONE")])
    .field(PASSWORD, [required(), min(8), confirmed()])
    .field(TERMS, [accepted()])
```

| Rule (on field) | Passes | Fails → error |
|---|---|---|
| `required_if(ACCOUNT_TYPE, "company")` (company_name) | `{"account_type": "person"}`, `{}`, `{"account_type": "company", "company_name": "Acme"}` | `{"account_type": "company"}` → `required_if` {other: "account_type", value: "company"} "The company_name field is required when account_type is company." |
| `required_unless(STATUS, "approved")` (reason) | `{"status": "approved"}`, `{"status": "rejected", "reason": "Too late"}` | `{"status": "rejected"}`, `{}` → `required_unless` {other, value} "The reason field is required unless status is approved." |
| `required_with([CARD_NUMBER])` (cvc) | `{}`, `{"card_number": ""}`, both sent | `{"card_number": "4242"}` → `required_with` {others: ["card_number"]} "The cvc field is required when card_number is present." |
| `required_with_all([STREET, COUNTRY])` (city) | `{"street": "Main St"}` | `{"street": "Main St", "country": "DK"}` → `required_with_all` {others} "The city field is required when street, country are present." |
| `required_without([EMAIL])` (phone) | `{"email": "a@b.co"}`, `{"phone": "+45 1234"}` | `{}`, `{"email": null}` → `required_without` {others} "The phone field is required when email is not present." |
| `required_without_all([PHONE])` on email + `required_without_all([EMAIL])` on phone | either or both sent | `{}` → both fields get `required_without_all` {others} "The email field is required when none of phone are present." |
| `present()` (bio) | `{"bio": null}`, `{"bio": ""}`, `{"bio": "Hi"}` | `{}` → `present` "The bio field must be present." |
| `filled()` (nickname) | `{}`, `{"nickname": "ada"}` | `null`, `""`, `[]` → `filled` "The nickname field must have a value." |
| `prohibited()` (role) | `{}`, `null`, `""` | `{"role": "admin"}` → `prohibited` "The role field is prohibited." |
| `prohibited_if(COUPON, "NONE")` (discount) | `{"coupon": "NONE"}`, `{"coupon": "SPRING", "discount": 10}` | `{"coupon": "NONE", "discount": 10}` → `prohibited_if` {other, value} "The discount field is prohibited when coupon is NONE." |
| `prohibited_unless(STATUS, "rejected")` (reason) | `{"status": "rejected", "reason": ".."}`, `{"status": "approved"}` | `{"status": "approved", "reason": "Fine"}`, `{"reason": "Fine"}` → `prohibited_unless` {other, value} |
| `accepted()` (terms) | `true`, `1`, `"yes"`, `"on"`, `"1"`, `"true"` | missing, `false`, `"YES"`, `2` → `accepted` "The terms must be accepted." |
| `declined()` (newsletter) | `false`, `0`, `"no"`, `"off"`, `"0"`, `"false"` | missing, `true` → `declined` "The newsletter must be declined." |
| `confirmed()` (password) | `{"password": "s3cret!", "password_confirmation": "s3cret!"}` | no `password_confirmation`, or `"S3cret!"` → `confirmed` "The password confirmation does not match." |

Formats (a value that is not a string fails):

| Rule | Passes | Fails → error |
|---|---|---|
| `email()` | `"ada@example.com"`, `"first.last+tag@mail.example.org"` | `"ada@example"`, `"@example.com"`, `"ada@@example.com"`, `"ada @example.com"`, `"ada@example..com"`, `""` → `email` "The email format is invalid." |
| `date()` | `"1990-05-17"`, `"1990-05-17T08:30:00Z"`, `"1990-05-17T08:30:00+02:00"` | `"17.05.1990"`, `"1990-02-30"`, `19900517` → `date` "The birthday is not a valid date." |
| `date_format("%d.%m.%Y")` | `"17.05.1990"` (`date_format("%H:%M")`: `"09:30"`) | `"1990-05-17"` → `date_format` {format: "%d.%m.%Y"} "The birthday does not match the format %d.%m.%Y." |
| `url()` | `"https://example.com"`, `"http://example.com/a?b=1#c"` | `"ftp://example.com"`, `"example.com"`, `"https://"`, `"https://exa mple.com"` → `url` "The website format is invalid." |
| `uuid()` | `"67e55044-10b1-426f-9247-bb680e5fe0c8"`, `"67E5504410B1426F9247BB680E5FE0C8"` | `"67e55044"` → `uuid` "The external_id must be a UUID." |
| `ulid()` | `"01ARZ3NDEKTSV4RRFFQ69G5FAV"`, lower case too | `"81ARZ3NDEKTSV4RRFFQ69G5FAV"` (first char > 7), `"..FAI"` (`I` not base32), `"01ARZ3"` → `ulid` "The id must be a valid ULID." |
| `ip()` / `ipv4()` / `ipv6()` | `"192.168.0.1"`, `"::1"` / `"10.0.0.1"` / `"fe80::1"` | `"999.0.0.1"` / `"::1"` / `"10.0.0.1"` → `ip` / `ipv4` / `ipv6` "The ip must be a valid IPv4 address." |
| `mac_address()` | `"00:1A:2B:3C:4D:5E"`, `"00-1a-2b-3c-4d-5e"` | `"00:1A:2B:3C:4D"`, `"00:1A-2B:3C:4D:5E"` (mixed) → `mac_address` |
| `json()` | `"{\"theme\":\"dark\"}"`, `"[1,2]"` (strings) | `"{theme: dark}"`, `{"theme": "dark"}` (an object, not a string) → `json` "The settings must be a valid JSON string." |
| `hex()` | `"ff8800"`, `"FF8800"` | `"#ff8800"`, `"0x1"` → `hex` |
| `ascii()` | `"Hello, world!"` | `"Çay"` → `ascii` |
| `alpha()` | `"Ada"` | `"Ada1"`, `"Ada Lovelace"`, `"Çağla"` (ASCII letters only) → `alpha` |
| `alpha_num()` | `"ada1815"` | `"ada_1815"` → `alpha_num` |
| `alpha_dash()` | `"hello-world_2"` | `"hello world"`, `"hello/world"` → `alpha_dash` |
| `lowercase()` | `"çay-2"`, `"123"` | `"Çay"` → `lowercase` |
| `uppercase()` | `"DK"`, `"TÜRKİYE"` | `"Dk"` → `uppercase` |
| `regex(r"^[a-z][a-z0-9]{2,15}$")` | `"ada1815"` | `"1ada"`, `"Ada"`, `1815` → `regex` "The username format is invalid." |

- `regex` matches anywhere unless anchored: `regex("[0-9]")` accepts `"ada1815"`. Always write
  `^..$`. Its message does not show the pattern; reword it with `.message(..)`.
- Non-ASCII letters: `alpha*` are ASCII only; use `regex(r"^\p{L}+$")` for names in any language.

Text (case-sensitive):

| Rule | Passes | Fails → error |
|---|---|---|
| `starts_with(["https://"])` | `"https://example.com"` | `"http://example.com"`, `"HTTPS://example.com"` → `starts_with` {values: ["https://"]} "The website must start with one of: https://." |
| `ends_with([".png", ".jpg"])` | `"me.png"`, `"me.jpg"` | `"me.gif"`, `"me.PNG"` → `ends_with` {values} "The avatar must end with one of: .png, .jpg." |
| `doesnt_contain(["<", ">"])` | `"I write Rust."`, `42` (not a string: passes) | `"<b>Hi</b>"` → `doesnt_contain` {values} "The bio must not contain any of: <, >." |

Sizes (string → characters, `.chars`; number → value, exact, `.number`; array → items, `.items`;
other types pass):

| Rule | Passes | Fails → error |
|---|---|---|
| `min(2)` | `"Al"`, `"Çğ"` | `"A"` → `min.chars` {n: 2} "The name must be at least 2 characters." |
| `min(18)` | `18` | `17`, `17.9` → `min.number` {n: 18} "The age must be at least 18." |
| `min(1)` | `["a"]` | `[]` → `min.items` {n: 1} "The tags must have at least 1 items." |
| `max(5)` | `"Ada"` | `"Lovelace"` → `max.chars` {n: 5} "The name may not be greater than 5 characters." |
| `max(130)` | `130` | `130.5` → `max.number` {n: 130} "The age may not be greater than 130." |
| `max(3)` | `["a", "b", "c"]` | four items → `max.items` {n: 3} "The tags may not have more than 3 items." |
| `between(13, 130)` | `13`, `130` (both ends included) | `12`, `131` → `between` {low: 13, high: 130} "The age field must be between 13 and 130." (same code for strings and arrays) |
| `size(4)` | `"0042"` | `"042"` → `size.chars` {n: 4} "The pin must be 4 characters." |
| `size(12)` | `12` | `12.5` → `size.number` {n: 12} "The quantity must be 12." |
| `size(2)` | `["a", "b"]` | `["a"]` → `size.items` {n: 2} "The tags must contain 2 items." |

Numbers:

| Rule | Passes | Fails → error |
|---|---|---|
| `digits(4)` | `"0042"`, `1234` | `"042"`, `"12a4"`, `"-123"`, `"12.3"`, `42`, `-1234` → `digits` {n: 4} "The pin must be 4 digits." |
| `digits_between(13, 19)` | `"4242424242424242"` | `"4242 4242 4242 4242"`, `"42424242"` → `digits_between` {low, high} |
| `decimal(2, 2)` | `"9.90"`, `9.95` | `9.90` (JSON makes it `9.9`), `"9.9"`, `"9"`, `"abc"` → `decimal` {low: 2, high: 2} "The price must have between 2 and 2 decimal places." |
| `decimal(0, 2)` | `10`, `"10.5"` | `"10.555"` → `decimal` |
| `multiple_of(6)` | `12`, `0`, `-6` | `10`, `12.0`, `"12"` → `multiple_of` {n: 6} "The quantity must be a multiple of 6." |

Arrays and sets (JSON equality: type and case matter):

| Rule | Passes | Fails → error |
|---|---|---|
| `distinct()` | `["rust", "api"]`, `"rust"` (not an array: passes) | `["rust", "rust"]`, `[{"id": 1}, {"id": 1}]` → `distinct` "The tags field has a duplicate value." |
| `in_list(["admin", "editor"])` | `"admin"` | `"Admin"`, `"root"` → `in_list` "The selected role is invalid." |
| `in_list([1, 5, 10])` | `5` | `"5"` → `in_list` |
| `not_in(["admin", "root"])` | `"ada"`, `"Admin"` | `"root"` → `not_in` "The selected username is invalid." |

Dates (`YYYY-MM-DD` = midnight UTC, or RFC 3339; a value that is not a date fails):

| Rule | Passes | Fails → error |
|---|---|---|
| `after("2026-01-01")` | `"2026-01-02"`, `"2026-01-01T00:00:01Z"` | `"2026-01-01"`, `"next week"` → `after` {date: "2026-01-01"} "The starts_at must be a date after 2026-01-01." |
| `after_or_equal("2026-01-01")` | `"2026-01-01"`, `"2026-01-01T00:00:00Z"` | `"2025-12-31T23:59:59Z"` → `after_or_equal` {date} |
| `before("2010-01-01")` | `"2009-12-31"` | `"2010-01-01"` → `before` {date} "The birthday must be a date before 2010-01-01." |
| `before_or_equal("2010-01-01")` | `"2010-01-01"` | `"2010-01-02"` → `before_or_equal` {date} |
| `after_field(STARTS_AT)` (ends_at) | `{"starts_at": "2026-03-01", "ends_at": "2026-03-02"}`; `starts_at` missing or not a date | equal dates, or `"ends_at": "later"` → `after` {date: "starts_at"} "The ends_at must be a date after starts_at." |
| `after_or_equal_field(STARTS_AT)` (ends_at) | equal dates | `ends_at` a day earlier → `after_or_equal` {date: "starts_at"} |
| `before_field(ENDS_AT)` (starts_at) | `starts_at` earlier | equal dates → `before` {date: "ends_at"} |
| `before_or_equal_field(ENDS_AT)` (starts_at) | equal dates | `starts_at` later → `before_or_equal` {date: "ends_at"} |

- Fixed bounds only; "after now" is a `custom` rule.
- The `*_field` rules use the codes (and `.message` keys) of the fixed rules: `after`, `before`, ...

Other fields:

| Rule (on field) | Passes | Fails → error |
|---|---|---|
| `same(EMAIL)` (password) | `{"password": "x", "email": "x"}` | `{"password": "x", "email": "y"}`, `{"password": "x"}` (other missing) → `same` {other: "email"} "The password and email must match." |
| `different(EMAIL)` (password) | different values; `email` missing | equal values → `different` {other} "The password and email must be different." |
| `gt(MIN_PRICE)` (max_price) | `{"min_price": 10, "max_price": 20}`; `min_price` missing or not a number | `{"min_price": 10, "max_price": 10}`, `{"min_price": 10, "max_price": "20"}` → `gt` {other: "min_price"} "The max_price must be greater than min_price." |
| `gte(MIN_PRICE)` (max_price) | `10` vs `10` | `9.5` vs `10` → `gte` {other} |
| `lt(MAX_PRICE)` (min_price) | `9.99` vs `10` | `10` vs `10` → `lt` {other} |
| `lte(MAX_PRICE)` (min_price) | `10` vs `10` | `11` vs `10` → `lte` {other} |

Custom (sync closure, so no queries: database checks go in a `before_insert`/`before_update`
hook; it skips missing/`null`; `code` = the name, `params` = `{}`):

```rust
.field(TITLE, [custom("no_shouting", |value, _record| match value.as_str() {
    Some(text) if text.len() > 3 && text == text.to_uppercase() => Err("Please do not write in capitals.".into()),
    _ => Ok(()),
})])
.field(DISCOUNT, [custom("discount_below_price", |value, record| {
    let price = record.get(PRICE).and_then(|v| v.as_f64());   // other fields: record.get(COLUMN)
    match (value.as_f64(), price) {
        (Some(discount), Some(price)) if discount > price => Err("The discount cannot be more than the price.".into()),
        _ => Ok(()),
    }
})])
```

`{"title": "HELLO"}` → `{"code": "no_shouting", "params": {}, "message": "Please do not write in capitals."}`;
`"Hello"`, `"OK"` and a missing title pass.

`.message(COLUMN, key, ..)` keys: the function name, except `min`/`max`/`size` (one key for the
`.chars`/`.number`/`.items` codes) and the `*_field` date rules (`after`, `before`, ...).
Placeholders: `{field}`, `{n}`, `{low}`, `{high}`, `{other}`, `{value}`, `{others}`, `{values}`,
`{date}`, `{format}`.

```rust
Rules::new()
    .field(AGE, [min(18)])
    .message(AGE, "min", Messages::new().en("You must be {n} or older.").language("tr", "{n} yaşından büyük olmalısınız."))
```

`KERVAN-E004` at build: `regex("(unclosed")`, `after("tomorrow")` (any fixed date rule),
`date_format("%Q")`, `digits_between(5, 2)`, `decimal(3, 1)`, `multiple_of(0)`. A rule column,
or a column a rule reads (`same`, `gt`, `after_field`, `required_if`, ...), outside the table is
also a build error; a rule column that is not fillable is `KERVAN-E011`.
