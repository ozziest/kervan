+++
title = "Languages"
description = "Error codes stay the same; messages follow the client's language through your translation hook."
+++

Kervan writes its messages in English. Every error also carries a stable `code` and its `params`,
so a client can show its own text and never has to read `message`. When the API itself should
answer in another language, list the languages and give a translation hook.

```rust
api.languages(["en", "tr"], "en");        // supported, then the default
api.translate(translations::turkish);     // code + params + language → text
```

A language other than English without `api.translate(..)`, or a default outside the list, stops
the build (`KERVAN-E060`).

## Choosing the language

The request's `Accept-Language` is matched against the supported tags: by quality value, an exact
tag before a base language, otherwise the default. Hooks read the result with
`ctx.req.language()`. Every JSON response says it in `Content-Language`, and an app with more
than one language adds `Vary: Accept-Language`, so a shared cache keeps the languages apart.

```text
Accept-Language: tr-TR, en;q=0.5      →  tr
Accept-Language: fr                   →  en (the default)
```

A cache that serves several languages needs the language in its key. The golden cache scopes add
it; see [caching](../04-running-in-production/01-caching.md).

## The translation hook

The hook gets the code, the params and the request language, and returns the text, or `None` for
Kervan's English. It runs for every message: system errors (`item.not_found`, `filter.value` ..),
the validation summary, and each field's messages.

```rust golden=src/translations.rs#translate
```

- `params` hold names and limits only, never what the client sent, so a translated text cannot
  leak it either.
- A code the hook does not know stays English. Start with the codes your clients see most.
- A panic in the hook is not caught: test it like any other function.

The [errors](03-errors.md) page lists every code and its params.

## One rule's wording

`.message(column, rule, Messages)` replaces one rule's text on one field, in any language:

```rust
Rules::new()
    .field(users::EMAIL, [required(), email()])
    .message(users::EMAIL, "email", Messages::new().en("Use a real address.").language("tr", "Gerçek bir adres girin."))
```

- The wording for the request language wins, then the hook, then the wording's English, then
  Kervan's English.
- A language is looked up by exact tag, then base language.
- `{field}`, `{n}`, `{low}`, `{high}` .. are replaced with the message's params.
- The `code` stays the rule's name: only the text changes.

## Your data

Data is never translated: only messages.
