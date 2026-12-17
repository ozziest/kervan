+++
title = "Validation"
description = "Rules are functions, not strings: a typo does not compile. Every rule of every field runs, and the client gets all errors at once."
+++

Rules say what a request may send. Write them once per table and give them to the writing
endpoints with `.validation(..)`:

```rust golden=src/tables/users.rs#users_validation
```

A failed request gets every problem in one answer. Each message has the rule's `code` and its
`params`; the `message` is English unless the app [translates](../05-api-and-clients/02-languages.md) it:

```json
400 {
  "code": "validation",
  "message": "The request has invalid fields.",
  "params": {},
  "errors": { "name": [{ "code": "min.chars", "params": { "field": "name", "n": 2 }, "message": "The name must be at least 2 characters." }] }
}
```

Column types are always checked too, with or without rules: an integer column refuses `"abc"`,
and a `VARCHAR(50)` refuses 51 characters.

## The rules

Each rule has its own entry, with bodies that pass and fail and the exact error, in
[Validation rules](03-validation-rules.md).

| Kind | Rules |
|---|---|
| Types | [`required`](03-validation-rules.md#required), [`nullable`](03-validation-rules.md#nullable), [`string`](03-validation-rules.md#string), [`integer`](03-validation-rules.md#integer), [`numeric`](03-validation-rules.md#numeric), [`boolean`](03-validation-rules.md#boolean), [`array`](03-validation-rules.md#array) |
| Presence | [`required_if`](03-validation-rules.md#required_if), [`required_unless`](03-validation-rules.md#required_unless), [`required_with`](03-validation-rules.md#required_with), [`required_with_all`](03-validation-rules.md#required_with_all), [`required_without`](03-validation-rules.md#required_without), [`required_without_all`](03-validation-rules.md#required_without_all), [`present`](03-validation-rules.md#present), [`filled`](03-validation-rules.md#filled), [`prohibited`](03-validation-rules.md#prohibited), [`prohibited_if`](03-validation-rules.md#prohibited_if), [`prohibited_unless`](03-validation-rules.md#prohibited_unless), [`accepted`](03-validation-rules.md#accepted), [`declined`](03-validation-rules.md#declined), [`confirmed`](03-validation-rules.md#confirmed) |
| Formats | [`email`](03-validation-rules.md#email), [`date`](03-validation-rules.md#date), [`date_format`](03-validation-rules.md#date_format), [`url`](03-validation-rules.md#url), [`uuid`](03-validation-rules.md#uuid), [`ulid`](03-validation-rules.md#ulid), [`ip`](03-validation-rules.md#ip), [`ipv4`](03-validation-rules.md#ipv4), [`ipv6`](03-validation-rules.md#ipv6), [`mac_address`](03-validation-rules.md#mac_address), [`json`](03-validation-rules.md#json), [`hex`](03-validation-rules.md#hex), [`ascii`](03-validation-rules.md#ascii), [`alpha`](03-validation-rules.md#alpha), [`alpha_num`](03-validation-rules.md#alpha_num), [`alpha_dash`](03-validation-rules.md#alpha_dash), [`lowercase`](03-validation-rules.md#lowercase), [`uppercase`](03-validation-rules.md#uppercase), [`regex`](03-validation-rules.md#regex) |
| Text | [`starts_with`](03-validation-rules.md#starts_with), [`ends_with`](03-validation-rules.md#ends_with), [`doesnt_contain`](03-validation-rules.md#doesnt_contain) |
| Sizes | [`min`](03-validation-rules.md#min), [`max`](03-validation-rules.md#max), [`between`](03-validation-rules.md#between), [`size`](03-validation-rules.md#size) |
| Numbers | [`digits`](03-validation-rules.md#digits), [`digits_between`](03-validation-rules.md#digits_between), [`decimal`](03-validation-rules.md#decimal), [`multiple_of`](03-validation-rules.md#multiple_of) |
| Arrays | [`distinct`](03-validation-rules.md#distinct) (and [`min`](03-validation-rules.md#min), [`max`](03-validation-rules.md#max), [`size`](03-validation-rules.md#size) on the item count) |
| Sets | [`in_list`](03-validation-rules.md#in_list), [`not_in`](03-validation-rules.md#not_in) |
| Dates | [`after`](03-validation-rules.md#after), [`after_or_equal`](03-validation-rules.md#after_or_equal), [`before`](03-validation-rules.md#before), [`before_or_equal`](03-validation-rules.md#before_or_equal), and [`after_field`](03-validation-rules.md#after_field), [`after_or_equal_field`](03-validation-rules.md#after_or_equal_field), [`before_field`](03-validation-rules.md#before_field), [`before_or_equal_field`](03-validation-rules.md#before_or_equal_field) against another field |
| Other fields | [`same`](03-validation-rules.md#same), [`different`](03-validation-rules.md#different), [`gt`](03-validation-rules.md#gt), [`gte`](03-validation-rules.md#gte), [`lt`](03-validation-rules.md#lt), [`lte`](03-validation-rules.md#lte) |
| Your own | [`custom("name", \|value, record\| ..)`](03-validation-rules.md#custom) |

Every rule skips a missing or `null` value, except the presence rules: looking at a missing
field is their job.

## Rules that read other fields

Rules that name another column take the column constant, so a renamed column is a compile error:

```rust
Rules::new()
    .field(COMPANY_NAME, [required_if(ACCOUNT_TYPE, "company")])
    .field(ENDS_AT, [required(), after_field(STARTS_AT)])
    .field(EMAIL, [required_without_all([PHONE])])
    .field(PHONE, [required_without_all([EMAIL])]);   // at least one of the two
```

On `patch`, rules see the stored row with the sent fields on top, so `after_field(STARTS_AT)`
still works when only `ends_at` is sent.

## Password confirmation

`confirmed()` wants a second key, `<field>_confirmation`, with the same value:

```rust
.field(PASSWORD, [required(), min(8), confirmed()])   // also send password_confirmation
```

That key is not a column. Kervan lets it through `fillable` and `reject_unknown` for this check
only: it is never written, and hooks never see it.

## Mistakes caught at startup

A rule that cannot work stops the build with `KERVAN-E004`: a regex that does not compile, a
date bound such as `after("someday")`, a `date_format` with an unknown `%` item, a range whose
low end is above its high end, or `multiple_of(0)`.

## Your own wording

```rust
Rules::new()
    .field(EMAIL, [required(), email()])
    .message(EMAIL, "email", Messages::new().en("Use a real address.").language("tr", "Gerçek bir adres girin."))
```
