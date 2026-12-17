+++
title = "Validation rules"
description = "Every validation rule, one by one: what it accepts, what it refuses, and the code, params and message a client gets back."
+++

This page lists every rule in `kervan::rules`. Each entry shows the call, what the rule checks,
a few request bodies with their results, and the error the client gets. To see how rules are
attached to endpoints, read [Validation](02-validation.md).

Every example on this page is also a test (`crates/kervan/tests/integration/rule_reference.rs`),
so the results shown are what Kervan does.

## How to read the entries

- **Body** is the JSON a client sends. The examples show only the fields the rule looks at.
- **Result** is either *passes* or the error the field gets: its `code` and its English
  `message`. The full error has `params` too, listed under each table. `field` is always the
  column's name.
- The whole response for a failed request looks like this:

```json
400 {
  "code": "validation",
  "message": "The request has invalid fields.",
  "params": {},
  "errors": {
    "name": [{ "code": "min.chars", "params": { "field": "name", "n": 2 }, "message": "The name must be at least 2 characters." }]
  }
}
```

Import the rules you use:

```rust
use kervan::rules::{between, email, max, min, required};
```

## Rules every rule follows

- **Missing and `null` are skipped.** Most rules only look at a value that was sent. A missing
  key or `null` passes them. To demand a value, add `required()` or one of the
  [presence rules](#presence). The presence rules run on missing values, because that is what
  they check.
- **An empty string is a value.** `""` is not skipped. `email()` refuses `{"email": ""}`. A
  client that means "no value" should leave the key out or send `null`.
- **Rules see JSON types.** `integer()` refuses the string `"42"`, and `in_list([1, 2])` refuses
  `"1"`. Form bodies (`application/x-www-form-urlencoded`, multipart text parts) are converted
  by column type *before* the rules run, so `"42"` from a form arrives as `42` for an integer
  column.
- **Every rule runs.** A field gets one message for each rule it fails, in the order the rules
  were written. The client gets every field's errors in one response.
- **Column types are checked as well.** With or without rules, an integer column refuses `"abc"`
  and a `VARCHAR(50)` refuses 51 characters. Those errors have `type.*` codes (see
  [Errors](../05-api-and-clients/03-errors.md)).
- **On `patch`, rules see the whole row.** The stored row with the sent fields on top. So
  `after_field(STARTS_AT)` still works when only `ends_at` is sent.
- **Fixed rules are checked at startup.** A rule that can never work stops the build with
  `KERVAN-E004`. See [Mistakes caught at startup](#mistakes-caught-at-startup).

## Types

### `required`

```rust
required()
```

The value must be sent, and must not be `null`, a string of only spaces, or an empty array.
`0` and `false` are values, so they pass.

| Body | Result |
|---|---|
| `{"name": "Ada"}`, `{"name": 0}`, `{"name": false}` | passes |
| `{}`, `{"name": null}`, `{"name": ""}`, `{"name": "   "}`, `{"name": []}` | `required`: The name field is required. |

Params: `field`.

### `nullable`

```rust
nullable()
```

A marker that says `null` is fine. It never fails. Every rule except the presence rules already
skips `null`, so `nullable()` is there for the reader. A `NOT NULL` column still refuses `null`
with its type check (`type.null`).

| Body | Result |
|---|---|
| `{}`, `{"nickname": null}`, `{"nickname": "ada"}` | passes |

### `string`

```rust
string()
```

A JSON string. The empty string is a string.

| Body | Result |
|---|---|
| `{"name": "Ada"}`, `{"name": ""}` | passes |
| `{"name": 42}`, `{"name": ["Ada"]}` | `string`: The name must be a string. |

Params: `field`.

### `integer`

```rust
integer()
```

A JSON number without a fraction. JSON keeps `3.0` as a float, so it fails.

| Body | Result |
|---|---|
| `{"age": 42}`, `{"age": -1}` | passes |
| `{"age": 4.5}`, `{"age": 3.0}`, `{"age": "42"}` | `integer`: The age must be an integer. |

Params: `field`.

### `numeric`

```rust
numeric()
```

Any JSON number, whole or not. A string that holds a number is still a string.

| Body | Result |
|---|---|
| `{"price": 9.9}`, `{"price": 10}` | passes |
| `{"price": "9.9"}` | `numeric`: The price must be a number. |

Params: `field`.

### `boolean`

```rust
boolean()
```

JSON `true` or `false`. To also take `1`, `"yes"` or `"on"`, use [`accepted`](#accepted) or
[`declined`](#declined).

| Body | Result |
|---|---|
| `{"active": true}`, `{"active": false}` | passes |
| `{"active": 1}`, `{"active": "true"}` | `boolean`: The active field must be true or false. |

Params: `field`.

### `array`

```rust
array()
```

A JSON array. The items can be anything. Check their count with [`min`](#min), [`max`](#max)
or [`size`](#size), and repeats with [`distinct`](#distinct).

| Body | Result |
|---|---|
| `{"tags": []}`, `{"tags": ["rust", 1]}` | passes |
| `{"tags": "rust,api"}`, `{"tags": {"a": 1}}` | `array`: The tags must be an array. |

Params: `field`.

## Presence

These rules decide whether a field must be sent, may be sent, or must not be sent. Unlike the
other rules, they run when the field is missing or `null`.

"Filled in" means what `required()` accepts: sent, not `null`, not blank, not an empty array.
Values are compared as JSON, so `required_if(ACCOUNT_TYPE, "company")` does not match
`"Company"`, and `required_if(LEVEL, 2)` does not match `"2"`.

### `required_if`

```rust
required_if(ACCOUNT_TYPE, "company")    // on COMPANY_NAME
```

Required when the other field equals the value.

| Body | Result |
|---|---|
| `{"account_type": "person"}`, `{}` | passes |
| `{"account_type": "company", "company_name": "Acme"}` | passes |
| `{"account_type": "company"}`, `{"account_type": "company", "company_name": " "}` | `required_if`: The company_name field is required when account_type is company. |

Params: `field`, `other` (the other column), `value`.

### `required_unless`

```rust
required_unless(STATUS, "approved")     // on REASON
```

Required unless the other field equals the value. A missing `status` is not `"approved"`, so
`reason` is required then.

| Body | Result |
|---|---|
| `{"status": "approved"}` | passes |
| `{"status": "rejected", "reason": "Too late"}` | passes |
| `{"status": "rejected"}`, `{}` | `required_unless`: The reason field is required unless status is approved. |

Params: `field`, `other`, `value`.

### `required_with`

```rust
required_with([CARD_NUMBER])            // on CVC
```

Required when **any** of the listed fields is filled in.

| Body | Result |
|---|---|
| `{}`, `{"card_number": ""}` | passes |
| `{"card_number": "4242", "cvc": "123"}` | passes |
| `{"card_number": "4242"}` | `required_with`: The cvc field is required when card_number is present. |

Params: `field`, `others` (a list of column names).

### `required_with_all`

```rust
required_with_all([STREET, COUNTRY])    // on CITY
```

Required when **all** of the listed fields are filled in.

| Body | Result |
|---|---|
| `{"street": "Main St"}` | passes |
| `{"street": "Main St", "country": "DK", "city": "Aarhus"}` | passes |
| `{"street": "Main St", "country": "DK"}` | `required_with_all`: The city field is required when street, country are present. |

Params: `field`, `others`.

### `required_without`

```rust
required_without([EMAIL])               // on PHONE
```

Required when **any** of the listed fields is not filled in.

| Body | Result |
|---|---|
| `{"email": "a@b.co"}`, `{"phone": "+45 1234"}` | passes |
| `{}`, `{"email": null}` | `required_without`: The phone field is required when email is not present. |

Params: `field`, `others`.

### `required_without_all`

```rust
Rules::new()
    .field(EMAIL, [required_without_all([PHONE])])
    .field(PHONE, [required_without_all([EMAIL])])
```

Required when **none** of the listed fields is filled in. Put it on both fields, as above, for
"send at least one of them".

| Body | Result |
|---|---|
| `{"email": "a@b.co"}`, `{"phone": "+45 1234"}`, both | passes |
| `{}` | `email`: `required_without_all`: The email field is required when none of phone are present. `phone`: the same with the names swapped. |

Params: `field`, `others`.

### `present`

```rust
present()
```

The key must be in the body. Its value can be anything, `null` and `""` included. Use it when
a client must say "no value" on purpose.

| Body | Result |
|---|---|
| `{"bio": null}`, `{"bio": ""}`, `{"bio": "Hi"}` | passes |
| `{}` | `present`: The bio field must be present. |

Params: `field`.

### `filled`

```rust
filled()
```

The key may be left out. If it is sent, it must be filled in.

| Body | Result |
|---|---|
| `{}`, `{"nickname": "ada"}` | passes |
| `{"nickname": null}`, `{"nickname": ""}`, `{"nickname": []}` | `filled`: The nickname field must have a value. |

Params: `field`.

### `prohibited`

```rust
prohibited()
```

The field must be missing or empty. If a column must never be sent, leave it out of `fillable`
instead. `prohibited()` is for a column that one endpoint takes and another must refuse loudly.

| Body | Result |
|---|---|
| `{}`, `{"role": null}`, `{"role": ""}` | passes |
| `{"role": "admin"}` | `prohibited`: The role field is prohibited. |

Params: `field`.

### `prohibited_if`

```rust
prohibited_if(COUPON, "NONE")           // on DISCOUNT
```

Must be missing or empty when the other field equals the value.

| Body | Result |
|---|---|
| `{"coupon": "NONE"}` | passes |
| `{"coupon": "SPRING", "discount": 10}` | passes |
| `{"coupon": "NONE", "discount": 10}` | `prohibited_if`: The discount field is prohibited when coupon is NONE. |

Params: `field`, `other`, `value`.

### `prohibited_unless`

```rust
prohibited_unless(STATUS, "rejected")   // on REASON
```

Must be missing or empty unless the other field equals the value.

| Body | Result |
|---|---|
| `{"status": "rejected", "reason": "Too late"}`, `{"status": "approved"}` | passes |
| `{"status": "approved", "reason": "Fine"}`, `{"reason": "Fine"}` | `prohibited_unless`: The reason field is prohibited unless status is rejected. |

Params: `field`, `other`, `value`.

### `accepted`

```rust
accepted()
```

Must be sent, and be one of `true`, `1`, `"yes"`, `"on"`, `"1"`, `"true"`. The words are
lower case only. Use it for "I accept the terms".

| Body | Result |
|---|---|
| `{"terms": true}`, `{"terms": 1}`, `{"terms": "yes"}`, `{"terms": "on"}`, `{"terms": "1"}`, `{"terms": "true"}` | passes |
| `{}`, `{"terms": false}`, `{"terms": "YES"}`, `{"terms": 2}` | `accepted`: The terms must be accepted. |

Params: `field`.

### `declined`

```rust
declined()
```

The opposite of `accepted`: must be sent, and be one of `false`, `0`, `"no"`, `"off"`, `"0"`,
`"false"`.

| Body | Result |
|---|---|
| `{"newsletter": false}`, `{"newsletter": 0}`, `{"newsletter": "no"}`, `{"newsletter": "off"}`, `{"newsletter": "0"}`, `{"newsletter": "false"}` | passes |
| `{}`, `{"newsletter": true}` | `declined`: The newsletter must be declined. |

Params: `field`.

### `confirmed`

```rust
.field(PASSWORD, [required(), min(8), confirmed()])
```

The body must also carry `<field>_confirmation` with exactly the same value. That key is not a
column: Kervan lets it through `fillable` and `reject_unknown` for this check only. It is never
written, and hooks never see it.

| Body | Result |
|---|---|
| `{"password": "s3cret!", "password_confirmation": "s3cret!"}` | passes |
| `{"password": "s3cret!"}`, `{"password": "s3cret!", "password_confirmation": "S3cret!"}` | `confirmed`: The password confirmation does not match. |

Params: `field`.

## Formats

These rules check what a string looks like. A value that is not a string fails them.

### `email`

```rust
email()
```

A simple, practical check: exactly one `@`, something before it, a domain with at least one dot
and no empty parts, and no spaces. It does not ask the domain whether the address exists.

| Body | Result |
|---|---|
| `{"email": "ada@example.com"}`, `{"email": "first.last+tag@mail.example.org"}` | passes |
| `"ada@example"`, `"@example.com"`, `"ada@@example.com"`, `"ada @example.com"`, `"ada@example..com"` | `email`: The email format is invalid. |

Params: `field`.

### `date`

```rust
date()
```

A calendar date `YYYY-MM-DD`, or an RFC 3339 timestamp with a time zone. The date must exist.

| Body | Result |
|---|---|
| `"1990-05-17"`, `"1990-05-17T08:30:00Z"`, `"1990-05-17T08:30:00+02:00"` | passes |
| `"17.05.1990"`, `"1990-02-30"`, `19900517` (a number) | `date`: The birthday is not a valid date. |

Params: `field`.

### `date_format`

```rust
date_format("%d.%m.%Y")
```

A date, time or date-time written in this format. The format uses
[chrono's syntax](https://docs.rs/chrono/latest/chrono/format/strftime/index.html): `%Y` year,
`%m` month, `%d` day, `%H` hour, `%M` minute, `%S` second. `date_format("%H:%M")` takes a time
of day such as `"09:30"`.

| Body | Result |
|---|---|
| `{"birthday": "17.05.1990"}` | passes |
| `{"birthday": "1990-05-17"}` | `date_format`: The birthday does not match the format %d.%m.%Y. |

Params: `field`, `format`. An unknown `%` item is `KERVAN-E004` at startup.

### `url`

```rust
url()
```

An `http://` or `https://` address with a host and no spaces. Other schemes (`ftp:`,
`mailto:`, `javascript:`) fail.

| Body | Result |
|---|---|
| `"https://example.com"`, `"http://example.com/a?b=1#c"` | passes |
| `"ftp://example.com"`, `"example.com"`, `"https://"`, `"https://exa mple.com"` | `url`: The website format is invalid. |

Params: `field`. To allow only `https://`, add [`starts_with(["https://"])`](#starts_with).

### `uuid`

```rust
uuid()
```

A UUID in a text column. Upper and lower case pass, with or without dashes. A `Uuid` column
already checks this by its type.

| Body | Result |
|---|---|
| `"67e55044-10b1-426f-9247-bb680e5fe0c8"`, `"67E5504410B1426F9247BB680E5FE0C8"` | passes |
| `"67e55044"` | `uuid`: The external_id must be a UUID. |

Params: `field`.

### `ulid`

```rust
ulid()
```

A ULID: 26 characters of Crockford base32 (no `I`, `L`, `O`, `U`), the first one `0` to `7`.
Upper and lower case pass.

| Body | Result |
|---|---|
| `"01ARZ3NDEKTSV4RRFFQ69G5FAV"`, `"01arz3ndektsv4rrffq69g5fav"` | passes |
| `"81ARZ3NDEKTSV4RRFFQ69G5FAV"`, `"01ARZ3NDEKTSV4RRFFQ69G5FAI"`, `"01ARZ3"` | `ulid`: The id must be a valid ULID. |

Params: `field`.

### `ip`

```rust
ip()
```

An IPv4 or IPv6 address.

| Body | Result |
|---|---|
| `"192.168.0.1"`, `"::1"` | passes |
| `"999.0.0.1"` | `ip`: The ip must be a valid IP address. |

Params: `field`.

### `ipv4`

```rust
ipv4()
```

An IPv4 address only.

| Body | Result |
|---|---|
| `"10.0.0.1"` | passes |
| `"::1"` | `ipv4`: The ip must be a valid IPv4 address. |

Params: `field`.

### `ipv6`

```rust
ipv6()
```

An IPv6 address only.

| Body | Result |
|---|---|
| `"fe80::1"` | passes |
| `"10.0.0.1"` | `ipv6`: The ip must be a valid IPv6 address. |

Params: `field`.

### `mac_address`

```rust
mac_address()
```

Six pairs of hex digits, all split by `:` or all split by `-`. Either case.

| Body | Result |
|---|---|
| `"00:1A:2B:3C:4D:5E"`, `"00-1a-2b-3c-4d-5e"` | passes |
| `"00:1A:2B:3C:4D"`, `"00:1A-2B:3C:4D:5E"` | `mac_address`: The mac must be a valid MAC address. |

Params: `field`.

### `json`

```rust
json()
```

A **string** that holds valid JSON text. An object sent directly is not a string, so it fails.
For a `Json` column, send the object itself and skip this rule: the column type checks it.

| Body | Result |
|---|---|
| `{"settings": "{\"theme\":\"dark\"}"}`, `{"settings": "[1,2]"}` | passes |
| `{"settings": "{theme: dark}"}`, `{"settings": {"theme": "dark"}}` | `json`: The settings must be a valid JSON string. |

Params: `field`.

### `hex`

```rust
hex()
```

Only hexadecimal digits, `0-9`, `a-f`, `A-F`, at least one. No `#` or `0x` prefix.

| Body | Result |
|---|---|
| `"ff8800"`, `"FF8800"` | passes |
| `"#ff8800"`, `"0x1"` | `hex`: The color must be hexadecimal. |

Params: `field`.

### `ascii`

```rust
ascii()
```

Only ASCII characters (codes 0 to 127). Spaces and punctuation are ASCII.

| Body | Result |
|---|---|
| `"Hello, world!"` | passes |
| `"Çay"` | `ascii`: The code must only contain ASCII characters. |

Params: `field`.

### `alpha`

```rust
alpha()
```

Only ASCII letters `A-Z` and `a-z`, at least one. No spaces, no digits, no letters outside
ASCII such as `ç` or `ğ`. For names in any language, use [`regex`](#regex) with `\p{L}` instead.

| Body | Result |
|---|---|
| `"Ada"` | passes |
| `"Ada1"`, `"Ada Lovelace"`, `"Çağla"` | `alpha`: The name field must contain only alphabetic characters. |

Params: `field`.

### `alpha_num`

```rust
alpha_num()
```

Only ASCII letters and digits, at least one.

| Body | Result |
|---|---|
| `"ada1815"` | passes |
| `"ada_1815"` | `alpha_num`: The username field must be alphanumeric. |

Params: `field`.

### `alpha_dash`

```rust
alpha_dash()
```

Only ASCII letters, digits, `-` and `_`, at least one. A good fit for slugs.

| Body | Result |
|---|---|
| `"hello-world_2"` | passes |
| `"hello world"`, `"hello/world"` | `alpha_dash`: The slug field may only contain letters, numbers, dashes and underscores. |

Params: `field`.

### `lowercase`

```rust
lowercase()
```

No upper-case letters, in any language. Digits and symbols are fine.

| Body | Result |
|---|---|
| `"çay-2"`, `"123"` | passes |
| `"Çay"` | `lowercase`: The slug must be lowercase. |

Params: `field`.

### `uppercase`

```rust
uppercase()
```

No lower-case letters, in any language.

| Body | Result |
|---|---|
| `"DK"`, `"TÜRKİYE"` | passes |
| `"Dk"` | `uppercase`: The country must be uppercase. |

Params: `field`.

### `regex`

```rust
regex(r"^[a-z][a-z0-9]{2,15}$")
```

The string must match the pattern. The syntax is the
[Rust `regex` crate's](https://docs.rs/regex/latest/regex/#syntax). Matching always takes linear
time, so no input can make it slow. It has no look-around and no back-references.

The pattern may match **anywhere** in the string unless you anchor it with `^` and `$`:
`regex("[0-9]")` accepts `"ada1815"` because it contains a digit.

| Body | Result |
|---|---|
| `{"username": "ada1815"}` | passes |
| `{"username": "1ada"}`, `{"username": "Ada"}`, `{"username": 1815}` | `regex`: The username format is invalid. |

Params: `field`. The message does not show the pattern. Give it your own wording with
[`.message(..)`](02-validation.md#your-own-wording). A pattern that does not compile is
`KERVAN-E004` at startup.

## Text

These rules compare strings exactly: case matters.

### `starts_with`

```rust
starts_with(["https://"])
```

Starts with one of the listed prefixes. A value that is not a string fails.

| Body | Result |
|---|---|
| `"https://example.com"` | passes |
| `"http://example.com"`, `"HTTPS://example.com"` | `starts_with`: The website must start with one of: https://. |

Params: `field`, `values` (the list).

### `ends_with`

```rust
ends_with([".png", ".jpg"])
```

Ends with one of the listed suffixes. A value that is not a string fails.

| Body | Result |
|---|---|
| `"me.png"`, `"me.jpg"` | passes |
| `"me.gif"`, `"me.PNG"` | `ends_with`: The avatar must end with one of: .png, .jpg. |

Params: `field`, `values`. A file name says nothing about the file's content. For uploads,
check the bytes (see [File uploads](../07-extensions/06-file-uploads.md)).

### `doesnt_contain`

```rust
doesnt_contain(["<", ">"])
```

Contains none of the listed parts. A value that is not a string passes, because it contains
no text.

| Body | Result |
|---|---|
| `"I write Rust."`, `42` | passes |
| `"<b>Hi</b>"` | `doesnt_contain`: The bio must not contain any of: <, >. |

Params: `field`, `values`.

## Sizes

`min`, `max`, `between` and `size` measure by the value's JSON type:

| Value | Measured as | Code suffix |
|---|---|---|
| string | its characters (`"çğ"` is 2) | `.chars` |
| number | its value, exactly (`17.9` is below `18`) | `.number` |
| array | its items | `.items` |

Other types (`true`, objects) are not measured and pass. Remember that a form body's values
are converted by column type first, so `"17"` for an integer column is measured as the number
17.

### `min`

```rust
min(2)
```

At least `n`.

| Rule | Body | Result |
|---|---|---|
| `min(2)` | `{"name": "Al"}` | passes |
| `min(2)` | `{"name": "A"}` | `min.chars`: The name must be at least 2 characters. |
| `min(18)` | `{"age": 17}`, `{"age": 17.9}` | `min.number`: The age must be at least 18. |
| `min(1)` | `{"tags": []}` | `min.items`: The tags must have at least 1 items. |

Params: `field`, `n`.

### `max`

```rust
max(50)
```

At most `n`.

| Rule | Body | Result |
|---|---|---|
| `max(5)` | `{"name": "Ada"}` | passes |
| `max(5)` | `{"name": "Lovelace"}` | `max.chars`: The name may not be greater than 5 characters. |
| `max(130)` | `{"age": 130.5}` | `max.number`: The age may not be greater than 130. |
| `max(3)` | `{"tags": ["a", "b", "c", "d"]}` | `max.items`: The tags may not have more than 3 items. |

Params: `field`, `n`.

### `between`

```rust
between(13, 130)
```

`min(low)` and `max(high)` in one rule, with one message. Both ends are included. The code is
`between` for every type.

| Rule | Body | Result |
|---|---|---|
| `between(13, 130)` | `{"age": 13}`, `{"age": 130}` | passes |
| `between(13, 130)` | `{"age": 12}`, `{"age": 131}` | `between`: The age field must be between 13 and 130. |
| `between(2, 50)` | `{"name": "A"}` | `between`: The name field must be between 2 and 50. |

Params: `field`, `low`, `high`.

### `size`

```rust
size(4)
```

Exactly `n`.

| Rule | Body | Result |
|---|---|---|
| `size(4)` | `{"pin": "0042"}` | passes |
| `size(4)` | `{"pin": "042"}` | `size.chars`: The pin must be 4 characters. |
| `size(12)` | `{"quantity": 12.5}` | `size.number`: The quantity must be 12. |
| `size(2)` | `{"tags": ["a"]}` | `size.items`: The tags must contain 2 items. |

Params: `field`, `n`.

## Numbers

### `digits`

```rust
digits(4)
```

Only digits, exactly `n` of them: a non-negative whole number, or a string of digits. A string
keeps its leading zeros, so send PIN codes and postal codes as strings.

| Body | Result |
|---|---|
| `{"pin": "0042"}`, `{"pin": 1234}` | passes |
| `"042"`, `"12a4"`, `"-123"`, `"12.3"`, `42`, `-1234` | `digits`: The pin must be 4 digits. |

Params: `field`, `n`.

### `digits_between`

```rust
digits_between(13, 19)
```

Only digits, between `low` and `high` of them (both included). Spaces are not digits.

| Body | Result |
|---|---|
| `{"card_number": "4242424242424242"}` | passes |
| `"4242 4242 4242 4242"`, `"42424242"` | `digits_between`: The card_number must be between 13 and 19 digits. |

Params: `field`, `low`, `high`. `low` above `high` is `KERVAN-E004` at startup.

### `decimal`

```rust
decimal(2, 2)
```

A number, or a string holding a number, with between `low` and `high` digits after the point.
**Send money as a string.** JSON numbers lose trailing zeros: `9.90` arrives as `9.9`, which has
one place.

| Rule | Body | Result |
|---|---|---|
| `decimal(2, 2)` | `{"price": "9.90"}`, `{"price": 9.95}` | passes |
| `decimal(2, 2)` | `{"price": 9.90}`, `{"price": "9.9"}`, `{"price": "9"}`, `{"price": "abc"}` | `decimal`: The price must have between 2 and 2 decimal places. |
| `decimal(0, 2)` | `{"price": 10}`, `{"price": "10.5"}` | passes |

Params: `field`, `low`, `high`. `low` above `high` is `KERVAN-E004` at startup.

### `multiple_of`

```rust
multiple_of(6)
```

A whole JSON number that `n` divides. `0` and negative multiples pass. A float or a string fails.

| Body | Result |
|---|---|
| `{"quantity": 12}`, `{"quantity": 0}`, `{"quantity": -6}` | passes |
| `{"quantity": 10}`, `{"quantity": 12.0}`, `{"quantity": "12"}` | `multiple_of`: The quantity must be a multiple of 6. |

Params: `field`, `n`. `multiple_of(0)` is `KERVAN-E004` at startup.

## Arrays

For the item count, use [`min`](#min), [`max`](#max) and [`size`](#size). To demand an array,
use [`array`](#array).

### `distinct`

```rust
distinct()
```

No two items of the array are equal. Items are compared as JSON, objects included. A value that
is not an array passes (add `array()` to refuse it).

| Body | Result |
|---|---|
| `{"tags": ["rust", "api"]}`, `{"tags": "rust"}` | passes |
| `{"tags": ["rust", "rust"]}`, `{"tags": [{"id": 1}, {"id": 1}]}` | `distinct`: The tags field has a duplicate value. |

Params: `field`.

## Sets

Both rules compare JSON values exactly: type and case matter.

### `in_list`

```rust
in_list(["admin", "editor"])
in_list([1, 5, 10])
```

The value must be one of the list. The message does not name the allowed values. Give it your
own wording with [`.message(..)`](02-validation.md#your-own-wording) if the client should see them.
For a fixed set of values on a column, an `Enum` column type checks it too.

| Rule | Body | Result |
|---|---|---|
| `in_list(["admin", "editor"])` | `{"role": "admin"}` | passes |
| `in_list(["admin", "editor"])` | `{"role": "Admin"}`, `{"role": "root"}` | `in_list`: The selected role is invalid. |
| `in_list([1, 5, 10])` | `{"quantity": 5}` | passes |
| `in_list([1, 5, 10])` | `{"quantity": "5"}` | `in_list`: The selected quantity is invalid. |

Params: `field`.

### `not_in`

```rust
not_in(["admin", "root"])
```

The value must not be one of the list. It is exact, so `"Admin"` is not `"admin"`. Normalise the
value first (a `before_insert` hook) if case should not matter.

| Body | Result |
|---|---|
| `{"username": "ada"}`, `{"username": "Admin"}` | passes |
| `{"username": "root"}` | `not_in`: The selected username is invalid. |

Params: `field`.

## Dates

The value must be a date that [`date`](#date) accepts: `YYYY-MM-DD` or an RFC 3339 timestamp.
A plain date means midnight UTC, so `"2026-01-01"` and `"2026-01-01T00:00:00Z"` are the same
moment. A value that is not a date fails these rules.

### `after`

```rust
after("2026-01-01")
```

Strictly later than the date.

| Body | Result |
|---|---|
| `"2026-01-02"`, `"2026-01-01T00:00:01Z"` | passes |
| `"2026-01-01"`, `"next week"` | `after`: The starts_at must be a date after 2026-01-01. |

Params: `field`, `date`. A bound that is not a date (`after("tomorrow")`) is `KERVAN-E004` at
startup. The bound is fixed. For "after now", use a [custom rule](#custom).

### `after_or_equal`

```rust
after_or_equal("2026-01-01")
```

The same moment or later.

| Body | Result |
|---|---|
| `"2026-01-01"`, `"2026-01-01T00:00:00Z"` | passes |
| `"2025-12-31T23:59:59Z"` | `after_or_equal`: The starts_at must be a date after or equal to 2026-01-01. |

Params: `field`, `date`.

### `before`

```rust
before("2010-01-01")
```

Strictly earlier than the date.

| Body | Result |
|---|---|
| `"2009-12-31"` | passes |
| `"2010-01-01"` | `before`: The birthday must be a date before 2010-01-01. |

Params: `field`, `date`.

### `before_or_equal`

```rust
before_or_equal("2010-01-01")
```

The same moment or earlier.

| Body | Result |
|---|---|
| `"2010-01-01"` | passes |
| `"2010-01-02"` | `before_or_equal`: The birthday must be a date before or equal to 2010-01-01. |

Params: `field`, `date`.

### `after_field`

```rust
.field(ENDS_AT, [after_field(STARTS_AT)])
```

Strictly later than the date in another field. When the other field is missing or is not a
date, there is nothing to compare with, so the rule passes. Give the other field its own rules
(`required()`, `date()`) if it must be there.

| Body | Result |
|---|---|
| `{"starts_at": "2026-03-01", "ends_at": "2026-03-02"}` | passes |
| `{"ends_at": "2026-03-02"}`, `{"starts_at": "soon", "ends_at": "2026-03-02"}` | passes |
| `{"starts_at": "2026-03-01", "ends_at": "2026-03-01"}`, `{"starts_at": "2026-03-01", "ends_at": "later"}` | `after`: The ends_at must be a date after starts_at. |

Params: `field`, `date` (here the other column's name). The code and the message key are
`after`, like the fixed-date rule.

### `after_or_equal_field`

```rust
.field(ENDS_AT, [after_or_equal_field(STARTS_AT)])
```

The same moment as the other field or later.

| Body | Result |
|---|---|
| `{"starts_at": "2026-03-01", "ends_at": "2026-03-01"}` | passes |
| `{"starts_at": "2026-03-01", "ends_at": "2026-02-28"}` | `after_or_equal`: The ends_at must be a date after or equal to starts_at. |

Params: `field`, `date`.

### `before_field`

```rust
.field(STARTS_AT, [before_field(ENDS_AT)])
```

Strictly earlier than the date in another field.

| Body | Result |
|---|---|
| `{"starts_at": "2026-03-01", "ends_at": "2026-03-02"}` | passes |
| `{"starts_at": "2026-03-02", "ends_at": "2026-03-02"}` | `before`: The starts_at must be a date before ends_at. |

Params: `field`, `date`.

### `before_or_equal_field`

```rust
.field(STARTS_AT, [before_or_equal_field(ENDS_AT)])
```

The same moment as the other field or earlier.

| Body | Result |
|---|---|
| `{"starts_at": "2026-03-02", "ends_at": "2026-03-02"}` | passes |
| `{"starts_at": "2026-03-03", "ends_at": "2026-03-02"}` | `before_or_equal`: The starts_at must be a date before or equal to ends_at. |

Params: `field`, `date`.

## Other fields

Each of these rules names another column of the same table. Kervan checks at startup that the
column belongs to the table.

### `same`

```rust
.field(PASSWORD, [same(EMAIL)])
```

Equal to the other field's value, compared as JSON. When the other field is missing, nothing is
equal to it, so the rule **fails**. For a password repeated by the user, prefer
[`confirmed`](#confirmed): its second key is not a column.

| Body | Result |
|---|---|
| `{"password": "x", "email": "x"}` | passes |
| `{"password": "x", "email": "y"}`, `{"password": "x"}` | `same`: The password and email must match. |

Params: `field`, `other`.

### `different`

```rust
.field(PASSWORD, [different(EMAIL)])
```

Not equal to the other field's value. A missing other field is different, so the rule passes.

| Body | Result |
|---|---|
| `{"password": "s3cret!", "email": "ada@example.com"}`, `{"password": "s3cret!"}` | passes |
| `{"password": "ada@example.com", "email": "ada@example.com"}` | `different`: The password and email must be different. |

Params: `field`, `other`.

### `gt`

```rust
.field(MAX_PRICE, [gt(MIN_PRICE)])
```

A number greater than the other field's number. When the other field is missing or not a number,
the rule passes. When it is a number, this value must be a number too.

| Body | Result |
|---|---|
| `{"min_price": 10, "max_price": 20}`, `{"max_price": 20}`, `{"min_price": "10", "max_price": 20}` | passes |
| `{"min_price": 10, "max_price": 10}`, `{"min_price": 10, "max_price": "20"}` | `gt`: The max_price must be greater than min_price. |

Params: `field`, `other`.

### `gte`

```rust
.field(MAX_PRICE, [gte(MIN_PRICE)])
```

Greater than or equal to the other field's number.

| Body | Result |
|---|---|
| `{"min_price": 10, "max_price": 10}` | passes |
| `{"min_price": 10, "max_price": 9.5}` | `gte`: The max_price must be greater than or equal to min_price. |

Params: `field`, `other`.

### `lt`

```rust
.field(MIN_PRICE, [lt(MAX_PRICE)])
```

Less than the other field's number.

| Body | Result |
|---|---|
| `{"min_price": 9.99, "max_price": 10}` | passes |
| `{"min_price": 10, "max_price": 10}` | `lt`: The min_price must be less than max_price. |

Params: `field`, `other`.

### `lte`

```rust
.field(MIN_PRICE, [lte(MAX_PRICE)])
```

Less than or equal to the other field's number.

| Body | Result |
|---|---|
| `{"min_price": 10, "max_price": 10}` | passes |
| `{"min_price": 11, "max_price": 10}` | `lte`: The min_price must be less than or equal to max_price. |

Params: `field`, `other`.

## Your own rules

### `custom`

```rust
custom("no_shouting", |value, _record| match value.as_str() {
    Some(text) if text.len() > 3 && text == text.to_uppercase() => Err("Please do not write in capitals.".into()),
    _ => Ok(()),
})
```

A rule you write as a closure. It gets the field's value (`&serde_json::Value`) and the whole
form (`&Record`), and returns `Ok(())` or `Err(message)`.

- The first argument is the rule's name. It is the error's `code` and the key for
  `.message(..)`. Pick a stable `snake_case` name: clients may decide by it.
- `Err(text)` is the English message, shown as written. Translate it with
  [`.message(..)`](02-validation.md#your-own-wording) or [`api.translate`](../05-api-and-clients/02-languages.md).
- Never put the client's value in the message.
- Like most rules, it does not run when the value is missing or `null`.
- `params` is empty.
- A custom rule cannot wait for anything, so it cannot run a query. Checks that need the
  database belong in a [`before_insert` / `before_update` hook](01-hooks-and-events.md).

| Body | Result |
|---|---|
| `{"title": "Hello"}`, `{"title": "OK"}`, `{}` | passes |
| `{"title": "HELLO"}` | `no_shouting`: Please do not write in capitals. |

Read other fields from the record with the column constant:

```rust
.field(DISCOUNT, [custom("discount_below_price", |value, record| {
    let price = record.get(PRICE).and_then(|v| v.as_f64());
    match (value.as_f64(), price) {
        (Some(discount), Some(price)) if discount > price => Err("The discount cannot be more than the price.".into()),
        _ => Ok(()),
    }
})])
```

`{"price": 100, "discount": 120}` gets `discount_below_price`: The discount cannot be more than
the price.

## Message keys

`.message(COLUMN, "<key>", ..)` rewords one rule on one field. The key is the function's name,
with these exceptions:

| Rule | Error codes | Key for `.message` |
|---|---|---|
| `min` | `min.chars`, `min.number`, `min.items` | `min` |
| `max` | `max.chars`, `max.number`, `max.items` | `max` |
| `size` | `size.chars`, `size.number`, `size.items` | `size` |
| `after_field`, `after_or_equal_field`, `before_field`, `before_or_equal_field` | `after`, `after_or_equal`, `before`, `before_or_equal` | the same as the code |
| `custom("name", ..)` | `name` | `name` |

A wording can use the params as placeholders: `{field}`, `{n}`, `{low}`, `{high}`, `{other}`,
`{value}`, `{others}`, `{values}`, `{date}`, `{format}`.

```rust
Rules::new()
    .field(AGE, [min(18)])
    .message(AGE, "min", Messages::new().en("You must be {n} or older.").language("tr", "{n} yaşından büyük olmalısınız."))
```

## Mistakes caught at startup

These rules check their own arguments when the app is built. A rule that can never work stops
the build with `KERVAN-E004`, naming the column and the rule:

| Rule | Mistake |
|---|---|
| `regex("(unclosed")` | the pattern does not compile |
| `after("tomorrow")`, and `after_or_equal`, `before`, `before_or_equal` | the bound is not a date |
| `date_format("%Q")` | an unknown `%` item |
| `digits_between(5, 2)`, `decimal(3, 1)` | `low` is above `high` |
| `multiple_of(0)` | nothing is a multiple of 0 |

A rule that names another column (`same`, `gt`, `after_field`, `required_if`, ...) must name a
column of the same table, and every column with rules must be in `fillable`. Otherwise the build
fails too.
