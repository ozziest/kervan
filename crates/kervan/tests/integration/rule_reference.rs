//! The examples of the validation rule reference (the website's "Validation rules" page and
//! llm/forms.md), checked against the rules. Each case is one line of the reference: a body, and
//! the errors it gets. When a rule changes, this test fails until the reference is updated.

use crate::common::schema::users;
use kervan::prelude::*;
use kervan::record::Record;
use kervan::rules as v;
use kervan::rules::Rule;
use kervan::schema::ColumnType;
use serde_json::{Value, json};

macro_rules! columns {
    ($($name:ident),* $(,)?) => {
        $(#[allow(dead_code)] pub const $name: Column = Column::new("t", stringify!($name), ColumnType::Text);)*
    };
}

// Lower-case names so the messages read like the reference (`The name field is required.`).
#[allow(non_upper_case_globals)]
mod c {
    use super::*;
    columns!(
        name,
        email,
        age,
        price,
        active,
        tags,
        account_type,
        company_name,
        phone,
        card_number,
        cvc,
        street,
        city,
        password,
        terms,
        newsletter,
        coupon,
        discount,
        nickname,
        starts_at,
        ends_at,
        birthday,
        website,
        avatar,
        bio,
        username,
        color,
        mac,
        ip,
        settings,
        slug,
        country,
        pin,
        quantity,
        min_price,
        max_price,
        role,
        reason,
        status,
        id,
        external_id,
        code,
        title
    );
}
use c::*;

/// `{ field: [{code, params, message}] }` for this body.
fn errors(rules: &Rules, body: Value) -> Value {
    let Value::Object(map) = body else { panic!("a body is an object") };
    let record = Record::from_map(map.into_iter().collect());
    Value::Object(
        rules
            .check(&record)
            .into_iter()
            .map(|(field, messages)| {
                let list: Vec<Value> = messages
                    .iter()
                    .map(|m| json!({ "code": m.code(), "params": m.params(), "message": m.english() }))
                    .collect();
                (field, Value::from(list))
            })
            .collect(),
    )
}

fn rules(column: Column, rule: Rule) -> Rules {
    Rules::new().field(column, [rule])
}

/// Every body passes.
fn passes(rules: &Rules, bodies: impl IntoIterator<Item = Value>) {
    for body in bodies {
        assert_eq!(errors(rules, body.clone()), json!({}), "should pass: {body}");
    }
}

/// Every body fails with exactly this one message on `field`.
fn fails(rules: &Rules, bodies: impl IntoIterator<Item = Value>, field: &str, expected: Value) {
    for body in bodies {
        assert_eq!(errors(rules, body.clone()), json!({ field: [expected.clone()] }), "body: {body}");
    }
}

fn msg(key: &str, params: Value, text: &str) -> Value {
    json!({ "code": key, "params": params, "message": text })
}

#[test]
fn types() {
    let r = rules(name, v::required());
    passes(&r, [json!({"name": "Ada"}), json!({"name": 0}), json!({"name": false})]);
    let e = msg("required", json!({"field": "name"}), "The name field is required.");
    fails(
        &r,
        [json!({}), json!({"name": null}), json!({"name": ""}), json!({"name": "   "}), json!({"name": []})],
        "name",
        e,
    );

    let r = rules(nickname, v::nullable());
    passes(&r, [json!({}), json!({"nickname": null}), json!({"nickname": "ada"})]);

    let r = rules(name, v::string());
    passes(&r, [json!({"name": "Ada"}), json!({"name": ""}), json!({}), json!({"name": null})]);
    fails(
        &r,
        [json!({"name": 42}), json!({"name": ["Ada"]})],
        "name",
        msg("string", json!({"field": "name"}), "The name must be a string."),
    );

    let r = rules(age, v::integer());
    passes(&r, [json!({"age": 42}), json!({"age": -1})]);
    let e = msg("integer", json!({"field": "age"}), "The age must be an integer.");
    fails(&r, [json!({"age": 4.5}), json!({"age": 3.0}), json!({"age": "42"})], "age", e);

    let r = rules(price, v::numeric());
    passes(&r, [json!({"price": 9.9}), json!({"price": 10})]);
    fails(
        &r,
        [json!({"price": "9.9"})],
        "price",
        msg("numeric", json!({"field": "price"}), "The price must be a number."),
    );

    let r = rules(active, v::boolean());
    passes(&r, [json!({"active": true}), json!({"active": false})]);
    let e = msg("boolean", json!({"field": "active"}), "The active field must be true or false.");
    fails(&r, [json!({"active": 1}), json!({"active": "true"})], "active", e);

    let r = rules(tags, v::array());
    passes(&r, [json!({"tags": []}), json!({"tags": ["rust", 1]})]);
    let e = msg("array", json!({"field": "tags"}), "The tags must be an array.");
    fails(&r, [json!({"tags": "rust,api"}), json!({"tags": {"a": 1}})], "tags", e);
}

#[test]
fn an_empty_string_is_a_value() {
    // Only `null` and a missing key are skipped: `""` reaches the format rules.
    let r = rules(email, v::email());
    passes(&r, [json!({}), json!({"email": null})]);
    fails(&r, [json!({"email": ""})], "email", msg("email", json!({"field": "email"}), "The email format is invalid."));
}

#[test]
fn conditional_presence() {
    let r = rules(company_name, v::required_if(account_type, "company"));
    passes(
        &r,
        [json!({"account_type": "person"}), json!({}), json!({"account_type": "company", "company_name": "Acme"})],
    );
    let e = msg(
        "required_if",
        json!({"field": "company_name", "other": "account_type", "value": "company"}),
        "The company_name field is required when account_type is company.",
    );
    fails(
        &r,
        [json!({"account_type": "company"}), json!({"account_type": "company", "company_name": " "})],
        "company_name",
        e,
    );

    let r = rules(reason, v::required_unless(status, "approved"));
    passes(&r, [json!({"status": "approved"}), json!({"status": "rejected", "reason": "Too late"})]);
    let e = msg(
        "required_unless",
        json!({"field": "reason", "other": "status", "value": "approved"}),
        "The reason field is required unless status is approved.",
    );
    fails(&r, [json!({"status": "rejected"}), json!({})], "reason", e);

    let r = rules(cvc, v::required_with([card_number]));
    passes(&r, [json!({}), json!({"card_number": ""}), json!({"card_number": "4242", "cvc": "123"})]);
    let e = msg(
        "required_with",
        json!({"field": "cvc", "others": ["card_number"]}),
        "The cvc field is required when card_number is present.",
    );
    fails(&r, [json!({"card_number": "4242"})], "cvc", e);

    let r = rules(city, v::required_with_all([street, country]));
    passes(&r, [json!({"street": "Main St"}), json!({"street": "Main St", "country": "DK", "city": "Aarhus"})]);
    let e = msg(
        "required_with_all",
        json!({"field": "city", "others": ["street", "country"]}),
        "The city field is required when street, country are present.",
    );
    fails(&r, [json!({"street": "Main St", "country": "DK"})], "city", e);

    let r = rules(phone, v::required_without([email]));
    passes(&r, [json!({"email": "a@b.co"}), json!({"phone": "+45 1234"})]);
    let e = msg(
        "required_without",
        json!({"field": "phone", "others": ["email"]}),
        "The phone field is required when email is not present.",
    );
    fails(&r, [json!({}), json!({"email": null})], "phone", e);

    let r = Rules::new()
        .field(email, [v::required_without_all([phone])])
        .field(phone, [v::required_without_all([email])]);
    passes(
        &r,
        [json!({"email": "a@b.co"}), json!({"phone": "+45 1234"}), json!({"email": "a@b.co", "phone": "+45 1234"})],
    );
    assert_eq!(
        errors(&r, json!({})),
        json!({
            "email": [msg("required_without_all", json!({"field": "email", "others": ["phone"]}), "The email field is required when none of phone are present.")],
            "phone": [msg("required_without_all", json!({"field": "phone", "others": ["email"]}), "The phone field is required when none of email are present.")],
        })
    );
}

#[test]
fn present_filled_and_prohibited() {
    let r = rules(bio, v::present());
    passes(&r, [json!({"bio": null}), json!({"bio": ""}), json!({"bio": "Hi"})]);
    fails(&r, [json!({})], "bio", msg("present", json!({"field": "bio"}), "The bio field must be present."));

    let r = rules(nickname, v::filled());
    passes(&r, [json!({}), json!({"nickname": "ada"})]);
    let e = msg("filled", json!({"field": "nickname"}), "The nickname field must have a value.");
    fails(&r, [json!({"nickname": null}), json!({"nickname": ""}), json!({"nickname": []})], "nickname", e);

    let r = rules(role, v::prohibited());
    passes(&r, [json!({}), json!({"role": null}), json!({"role": ""})]);
    fails(
        &r,
        [json!({"role": "admin"})],
        "role",
        msg("prohibited", json!({"field": "role"}), "The role field is prohibited."),
    );

    let r = rules(discount, v::prohibited_if(coupon, "NONE"));
    passes(&r, [json!({"coupon": "NONE"}), json!({"coupon": "SPRING", "discount": 10})]);
    let e = msg(
        "prohibited_if",
        json!({"field": "discount", "other": "coupon", "value": "NONE"}),
        "The discount field is prohibited when coupon is NONE.",
    );
    fails(&r, [json!({"coupon": "NONE", "discount": 10})], "discount", e);

    let r = rules(reason, v::prohibited_unless(status, "rejected"));
    passes(&r, [json!({"status": "rejected", "reason": "Too late"}), json!({"status": "approved"})]);
    let e = msg(
        "prohibited_unless",
        json!({"field": "reason", "other": "status", "value": "rejected"}),
        "The reason field is prohibited unless status is rejected.",
    );
    fails(&r, [json!({"status": "approved", "reason": "Fine"}), json!({"reason": "Fine"})], "reason", e);
}

#[test]
fn accepted_declined_confirmed() {
    let r = rules(terms, v::accepted());
    passes(
        &r,
        ["yes", "on", "1", "true"]
            .map(|v| json!({"terms": v}))
            .into_iter()
            .chain([json!({"terms": true}), json!({"terms": 1})]),
    );
    let e = msg("accepted", json!({"field": "terms"}), "The terms must be accepted.");
    fails(&r, [json!({}), json!({"terms": false}), json!({"terms": "YES"}), json!({"terms": 2})], "terms", e);

    let r = rules(newsletter, v::declined());
    passes(
        &r,
        ["no", "off", "0", "false"]
            .map(|v| json!({"newsletter": v}))
            .into_iter()
            .chain([json!({"newsletter": false}), json!({"newsletter": 0})]),
    );
    let e = msg("declined", json!({"field": "newsletter"}), "The newsletter must be declined.");
    fails(&r, [json!({}), json!({"newsletter": true})], "newsletter", e);

    let r = rules(password, v::confirmed());
    passes(&r, [json!({"password": "s3cret!", "password_confirmation": "s3cret!"}), json!({})]);
    let e = msg("confirmed", json!({"field": "password"}), "The password confirmation does not match.");
    fails(
        &r,
        [json!({"password": "s3cret!"}), json!({"password": "s3cret!", "password_confirmation": "S3cret!"})],
        "password",
        e,
    );
}

#[test]
fn formats() {
    let r = rules(email, v::email());
    passes(&r, [json!({"email": "ada@example.com"}), json!({"email": "first.last+tag@mail.example.org"})]);
    let e = msg("email", json!({"field": "email"}), "The email format is invalid.");
    fails(
        &r,
        ["ada@example", "@example.com", "ada@@example.com", "ada @example.com", "ada@example..com"]
            .map(|v| json!({"email": v})),
        "email",
        e,
    );

    let r = rules(birthday, v::date());
    passes(
        &r,
        [
            json!({"birthday": "1990-05-17"}),
            json!({"birthday": "1990-05-17T08:30:00Z"}),
            json!({"birthday": "1990-05-17T08:30:00+02:00"}),
        ],
    );
    let e = msg("date", json!({"field": "birthday"}), "The birthday is not a valid date.");
    fails(
        &r,
        [json!({"birthday": "17.05.1990"}), json!({"birthday": "1990-02-30"}), json!({"birthday": 19900517})],
        "birthday",
        e,
    );

    let r = rules(birthday, v::date_format("%d.%m.%Y"));
    passes(&r, [json!({"birthday": "17.05.1990"})]);
    let e = msg(
        "date_format",
        json!({"field": "birthday", "format": "%d.%m.%Y"}),
        "The birthday does not match the format %d.%m.%Y.",
    );
    fails(&r, [json!({"birthday": "1990-05-17"})], "birthday", e);
    passes(&rules(starts_at, v::date_format("%H:%M")), [json!({"starts_at": "09:30"})]);

    let r = rules(website, v::url());
    passes(&r, [json!({"website": "https://example.com"}), json!({"website": "http://example.com/a?b=1#c"})]);
    let e = msg("url", json!({"field": "website"}), "The website format is invalid.");
    fails(
        &r,
        ["ftp://example.com", "example.com", "https://", "https://exa mple.com"].map(|v| json!({"website": v})),
        "website",
        e,
    );

    let r = rules(external_id, v::uuid());
    passes(
        &r,
        [
            json!({"external_id": "67e55044-10b1-426f-9247-bb680e5fe0c8"}),
            json!({"external_id": "67E5504410B1426F9247BB680E5FE0C8"}),
        ],
    );
    fails(
        &r,
        [json!({"external_id": "67e55044"})],
        "external_id",
        msg("uuid", json!({"field": "external_id"}), "The external_id must be a UUID."),
    );

    let r = rules(id, v::ulid());
    passes(&r, [json!({"id": "01ARZ3NDEKTSV4RRFFQ69G5FAV"}), json!({"id": "01arz3ndektsv4rrffq69g5fav"})]);
    let e = msg("ulid", json!({"field": "id"}), "The id must be a valid ULID.");
    fails(
        &r,
        [
            json!({"id": "81ARZ3NDEKTSV4RRFFQ69G5FAV"}),
            json!({"id": "01ARZ3NDEKTSV4RRFFQ69G5FAI"}),
            json!({"id": "01ARZ3"}),
        ],
        "id",
        e,
    );

    let r = rules(ip, v::ip());
    passes(&r, [json!({"ip": "192.168.0.1"}), json!({"ip": "::1"})]);
    fails(
        &r,
        [json!({"ip": "999.0.0.1"})],
        "ip",
        msg("ip", json!({"field": "ip"}), "The ip must be a valid IP address."),
    );
    let r = rules(ip, v::ipv4());
    passes(&r, [json!({"ip": "10.0.0.1"})]);
    fails(
        &r,
        [json!({"ip": "::1"})],
        "ip",
        msg("ipv4", json!({"field": "ip"}), "The ip must be a valid IPv4 address."),
    );
    let r = rules(ip, v::ipv6());
    passes(&r, [json!({"ip": "fe80::1"})]);
    fails(
        &r,
        [json!({"ip": "10.0.0.1"})],
        "ip",
        msg("ipv6", json!({"field": "ip"}), "The ip must be a valid IPv6 address."),
    );

    let r = rules(mac, v::mac_address());
    passes(&r, [json!({"mac": "00:1A:2B:3C:4D:5E"}), json!({"mac": "00-1a-2b-3c-4d-5e"})]);
    let e = msg("mac_address", json!({"field": "mac"}), "The mac must be a valid MAC address.");
    fails(&r, [json!({"mac": "00:1A:2B:3C:4D"}), json!({"mac": "00:1A-2B:3C:4D:5E"})], "mac", e);

    let r = rules(settings, v::json());
    passes(&r, [json!({"settings": "{\"theme\":\"dark\"}"}), json!({"settings": "[1,2]"})]);
    let e = msg("json", json!({"field": "settings"}), "The settings must be a valid JSON string.");
    fails(&r, [json!({"settings": "{theme: dark}"}), json!({"settings": {"theme": "dark"}})], "settings", e);

    let r = rules(color, v::hex());
    passes(&r, [json!({"color": "ff8800"}), json!({"color": "FF8800"})]);
    fails(
        &r,
        [json!({"color": "#ff8800"}), json!({"color": "0x1"})],
        "color",
        msg("hex", json!({"field": "color"}), "The color must be hexadecimal."),
    );

    let r = rules(code, v::ascii());
    passes(&r, [json!({"code": "Hello, world!"})]);
    fails(
        &r,
        [json!({"code": "Çay"})],
        "code",
        msg("ascii", json!({"field": "code"}), "The code must only contain ASCII characters."),
    );

    let r = rules(name, v::alpha());
    passes(&r, [json!({"name": "Ada"})]);
    let e = msg("alpha", json!({"field": "name"}), "The name field must contain only alphabetic characters.");
    fails(&r, ["Ada1", "Ada Lovelace", "Çağla"].map(|v| json!({"name": v})), "name", e);

    let r = rules(username, v::alpha_num());
    passes(&r, [json!({"username": "ada1815"})]);
    fails(
        &r,
        [json!({"username": "ada_1815"})],
        "username",
        msg("alpha_num", json!({"field": "username"}), "The username field must be alphanumeric."),
    );

    let r = rules(slug, v::alpha_dash());
    passes(&r, [json!({"slug": "hello-world_2"})]);
    let e = msg(
        "alpha_dash",
        json!({"field": "slug"}),
        "The slug field may only contain letters, numbers, dashes and underscores.",
    );
    fails(&r, [json!({"slug": "hello world"}), json!({"slug": "hello/world"})], "slug", e);

    let r = rules(slug, v::lowercase());
    passes(&r, [json!({"slug": "çay-2"}), json!({"slug": "123"})]);
    fails(
        &r,
        [json!({"slug": "Çay"})],
        "slug",
        msg("lowercase", json!({"field": "slug"}), "The slug must be lowercase."),
    );

    let r = rules(country, v::uppercase());
    passes(&r, [json!({"country": "DK"}), json!({"country": "TÜRKİYE"})]);
    fails(
        &r,
        [json!({"country": "Dk"})],
        "country",
        msg("uppercase", json!({"field": "country"}), "The country must be uppercase."),
    );

    let r = rules(username, v::regex(r"^[a-z][a-z0-9]{2,15}$"));
    passes(&r, [json!({"username": "ada1815"})]);
    let e = msg("regex", json!({"field": "username"}), "The username format is invalid.");
    fails(&r, [json!({"username": "1ada"}), json!({"username": "Ada"}), json!({"username": 1815})], "username", e);
    // Without `^` and `$` the pattern may match anywhere in the text.
    passes(&rules(username, v::regex("[0-9]")), [json!({"username": "ada1815"})]);
}

#[test]
fn text() {
    let r = rules(website, v::starts_with(["https://"]));
    passes(&r, [json!({"website": "https://example.com"})]);
    let e = msg(
        "starts_with",
        json!({"field": "website", "values": ["https://"]}),
        "The website must start with one of: https://.",
    );
    fails(&r, [json!({"website": "http://example.com"}), json!({"website": "HTTPS://example.com"})], "website", e);

    let r = rules(avatar, v::ends_with([".png", ".jpg"]));
    passes(&r, [json!({"avatar": "me.png"}), json!({"avatar": "me.jpg"})]);
    let e = msg(
        "ends_with",
        json!({"field": "avatar", "values": [".png", ".jpg"]}),
        "The avatar must end with one of: .png, .jpg.",
    );
    fails(&r, [json!({"avatar": "me.gif"}), json!({"avatar": "me.PNG"})], "avatar", e);

    let r = rules(bio, v::doesnt_contain(["<", ">"]));
    passes(&r, [json!({"bio": "I write Rust."}), json!({"bio": 42})]);
    let e =
        msg("doesnt_contain", json!({"field": "bio", "values": ["<", ">"]}), "The bio must not contain any of: <, >.");
    fails(&r, [json!({"bio": "<b>Hi</b>"})], "bio", e);
}

#[test]
fn sizes() {
    let r = rules(name, v::min(2));
    passes(&r, [json!({"name": "Al"}), json!({"name": "Çğ"})]);
    fails(
        &r,
        [json!({"name": "A"})],
        "name",
        msg("min.chars", json!({"field": "name", "n": 2}), "The name must be at least 2 characters."),
    );
    let r = rules(age, v::min(18));
    passes(&r, [json!({"age": 18})]);
    fails(
        &r,
        [json!({"age": 17}), json!({"age": 17.9})],
        "age",
        msg("min.number", json!({"field": "age", "n": 18}), "The age must be at least 18."),
    );
    let r = rules(tags, v::min(1));
    passes(&r, [json!({"tags": ["a"]})]);
    fails(
        &r,
        [json!({"tags": []})],
        "tags",
        msg("min.items", json!({"field": "tags", "n": 1}), "The tags must have at least 1 items."),
    );

    let r = rules(name, v::max(5));
    passes(&r, [json!({"name": "Ada"})]);
    let e = msg("max.chars", json!({"field": "name", "n": 5}), "The name may not be greater than 5 characters.");
    fails(&r, [json!({"name": "Lovelace"})], "name", e);
    let r = rules(age, v::max(130));
    passes(&r, [json!({"age": 130})]);
    fails(
        &r,
        [json!({"age": 130.5})],
        "age",
        msg("max.number", json!({"field": "age", "n": 130}), "The age may not be greater than 130."),
    );
    let r = rules(tags, v::max(3));
    passes(&r, [json!({"tags": ["a", "b", "c"]})]);
    let e = msg("max.items", json!({"field": "tags", "n": 3}), "The tags may not have more than 3 items.");
    fails(&r, [json!({"tags": ["a", "b", "c", "d"]})], "tags", e);

    let r = rules(age, v::between(13, 130));
    passes(&r, [json!({"age": 13}), json!({"age": 130})]);
    let e =
        msg("between", json!({"field": "age", "low": 13, "high": 130}), "The age field must be between 13 and 130.");
    fails(&r, [json!({"age": 12}), json!({"age": 131})], "age", e);
    let r = rules(name, v::between(2, 50));
    let e = msg("between", json!({"field": "name", "low": 2, "high": 50}), "The name field must be between 2 and 50.");
    fails(&r, [json!({"name": "A"})], "name", e);

    let r = rules(pin, v::size(4));
    passes(&r, [json!({"pin": "0042"})]);
    fails(
        &r,
        [json!({"pin": "042"})],
        "pin",
        msg("size.chars", json!({"field": "pin", "n": 4}), "The pin must be 4 characters."),
    );
    let r = rules(quantity, v::size(12));
    passes(&r, [json!({"quantity": 12})]);
    fails(
        &r,
        [json!({"quantity": 12.5})],
        "quantity",
        msg("size.number", json!({"field": "quantity", "n": 12}), "The quantity must be 12."),
    );
    let r = rules(tags, v::size(2));
    passes(&r, [json!({"tags": ["a", "b"]})]);
    fails(
        &r,
        [json!({"tags": ["a"]})],
        "tags",
        msg("size.items", json!({"field": "tags", "n": 2}), "The tags must contain 2 items."),
    );
}

#[test]
fn numbers() {
    let r = rules(pin, v::digits(4));
    passes(&r, [json!({"pin": "0042"}), json!({"pin": 1234})]);
    let e = msg("digits", json!({"field": "pin", "n": 4}), "The pin must be 4 digits.");
    fails(
        &r,
        ["042", "12a4", "-123", "12.3"]
            .map(|v| json!({"pin": v}))
            .into_iter()
            .chain([json!({"pin": 42}), json!({"pin": -1234})]),
        "pin",
        e,
    );

    let r = rules(card_number, v::digits_between(13, 19));
    passes(&r, [json!({"card_number": "4242424242424242"})]);
    let e = msg(
        "digits_between",
        json!({"field": "card_number", "low": 13, "high": 19}),
        "The card_number must be between 13 and 19 digits.",
    );
    fails(&r, [json!({"card_number": "4242 4242 4242 4242"}), json!({"card_number": "42424242"})], "card_number", e);

    let r = rules(price, v::decimal(2, 2));
    passes(&r, [json!({"price": "9.90"}), json!({"price": 9.95})]);
    let e = msg(
        "decimal",
        json!({"field": "price", "low": 2, "high": 2}),
        "The price must have between 2 and 2 decimal places.",
    );
    fails(
        &r,
        [json!({"price": 9.90}), json!({"price": "9.9"}), json!({"price": "9"}), json!({"price": "abc"})],
        "price",
        e,
    );
    let r = rules(price, v::decimal(0, 2));
    passes(&r, [json!({"price": 10}), json!({"price": "10.5"})]);
    let e = msg(
        "decimal",
        json!({"field": "price", "low": 0, "high": 2}),
        "The price must have between 0 and 2 decimal places.",
    );
    fails(&r, [json!({"price": "10.555"})], "price", e);

    let r = rules(quantity, v::multiple_of(6));
    passes(&r, [json!({"quantity": 12}), json!({"quantity": 0}), json!({"quantity": -6})]);
    let e = msg("multiple_of", json!({"field": "quantity", "n": 6}), "The quantity must be a multiple of 6.");
    fails(&r, [json!({"quantity": 10}), json!({"quantity": 12.0}), json!({"quantity": "12"})], "quantity", e);
}

#[test]
fn arrays_and_sets() {
    let r = rules(tags, v::distinct());
    passes(&r, [json!({"tags": ["rust", "api"]}), json!({"tags": "rust"})]);
    let e = msg("distinct", json!({"field": "tags"}), "The tags field has a duplicate value.");
    fails(&r, [json!({"tags": ["rust", "rust"]}), json!({"tags": [{"id": 1}, {"id": 1}]})], "tags", e);

    let r = rules(role, v::in_list(["admin", "editor"]));
    passes(&r, [json!({"role": "admin"})]);
    let e = msg("in_list", json!({"field": "role"}), "The selected role is invalid.");
    fails(&r, [json!({"role": "Admin"}), json!({"role": "root"})], "role", e);
    let r = rules(quantity, v::in_list([1, 5, 10]));
    passes(&r, [json!({"quantity": 5})]);
    fails(
        &r,
        [json!({"quantity": "5"})],
        "quantity",
        msg("in_list", json!({"field": "quantity"}), "The selected quantity is invalid."),
    );

    let r = rules(username, v::not_in(["admin", "root"]));
    passes(&r, [json!({"username": "ada"}), json!({"username": "Admin"})]);
    fails(
        &r,
        [json!({"username": "root"})],
        "username",
        msg("not_in", json!({"field": "username"}), "The selected username is invalid."),
    );
}

#[test]
fn dates() {
    let r = rules(starts_at, v::after("2026-01-01"));
    passes(&r, [json!({"starts_at": "2026-01-02"}), json!({"starts_at": "2026-01-01T00:00:01Z"})]);
    let e = msg(
        "after",
        json!({"field": "starts_at", "date": "2026-01-01"}),
        "The starts_at must be a date after 2026-01-01.",
    );
    fails(&r, [json!({"starts_at": "2026-01-01"}), json!({"starts_at": "next week"})], "starts_at", e);

    let r = rules(starts_at, v::after_or_equal("2026-01-01"));
    passes(&r, [json!({"starts_at": "2026-01-01"}), json!({"starts_at": "2026-01-01T00:00:00Z"})]);
    let e = msg(
        "after_or_equal",
        json!({"field": "starts_at", "date": "2026-01-01"}),
        "The starts_at must be a date after or equal to 2026-01-01.",
    );
    fails(&r, [json!({"starts_at": "2025-12-31T23:59:59Z"})], "starts_at", e);

    let r = rules(birthday, v::before("2010-01-01"));
    passes(&r, [json!({"birthday": "2009-12-31"})]);
    let e = msg(
        "before",
        json!({"field": "birthday", "date": "2010-01-01"}),
        "The birthday must be a date before 2010-01-01.",
    );
    fails(&r, [json!({"birthday": "2010-01-01"})], "birthday", e);

    let r = rules(birthday, v::before_or_equal("2010-01-01"));
    passes(&r, [json!({"birthday": "2010-01-01"})]);
    let e = msg(
        "before_or_equal",
        json!({"field": "birthday", "date": "2010-01-01"}),
        "The birthday must be a date before or equal to 2010-01-01.",
    );
    fails(&r, [json!({"birthday": "2010-01-02"})], "birthday", e);

    // Against another field.
    let r = rules(ends_at, v::after_field(starts_at));
    passes(
        &r,
        [
            json!({"starts_at": "2026-03-01", "ends_at": "2026-03-02"}),
            json!({"ends_at": "2026-03-02"}),
            json!({"starts_at": "soon", "ends_at": "2026-03-02"}),
        ],
    );
    let e =
        msg("after", json!({"field": "ends_at", "date": "starts_at"}), "The ends_at must be a date after starts_at.");
    fails(
        &r,
        [
            json!({"starts_at": "2026-03-01", "ends_at": "2026-03-01"}),
            json!({"starts_at": "2026-03-01", "ends_at": "later"}),
        ],
        "ends_at",
        e,
    );

    let r = rules(ends_at, v::after_or_equal_field(starts_at));
    passes(&r, [json!({"starts_at": "2026-03-01", "ends_at": "2026-03-01"})]);
    let e = msg(
        "after_or_equal",
        json!({"field": "ends_at", "date": "starts_at"}),
        "The ends_at must be a date after or equal to starts_at.",
    );
    fails(&r, [json!({"starts_at": "2026-03-01", "ends_at": "2026-02-28"})], "ends_at", e);

    let r = rules(starts_at, v::before_field(ends_at));
    passes(&r, [json!({"starts_at": "2026-03-01", "ends_at": "2026-03-02"})]);
    let e =
        msg("before", json!({"field": "starts_at", "date": "ends_at"}), "The starts_at must be a date before ends_at.");
    fails(&r, [json!({"starts_at": "2026-03-02", "ends_at": "2026-03-02"})], "starts_at", e);

    let r = rules(starts_at, v::before_or_equal_field(ends_at));
    passes(&r, [json!({"starts_at": "2026-03-02", "ends_at": "2026-03-02"})]);
    let e = msg(
        "before_or_equal",
        json!({"field": "starts_at", "date": "ends_at"}),
        "The starts_at must be a date before or equal to ends_at.",
    );
    fails(&r, [json!({"starts_at": "2026-03-03", "ends_at": "2026-03-02"})], "starts_at", e);
}

#[test]
fn other_fields() {
    let r = rules(password, v::same(email));
    passes(&r, [json!({"password": "x", "email": "x"})]);
    let e = msg("same", json!({"field": "password", "other": "email"}), "The password and email must match.");
    // `same` fails when the other field is missing: there is nothing equal to it.
    fails(&r, [json!({"password": "x", "email": "y"}), json!({"password": "x"})], "password", e);

    let r = rules(password, v::different(email));
    passes(&r, [json!({"password": "s3cret!", "email": "ada@example.com"}), json!({"password": "s3cret!"})]);
    let e =
        msg("different", json!({"field": "password", "other": "email"}), "The password and email must be different.");
    fails(&r, [json!({"password": "ada@example.com", "email": "ada@example.com"})], "password", e);

    let r = rules(max_price, v::gt(min_price));
    passes(
        &r,
        [
            json!({"min_price": 10, "max_price": 20}),
            json!({"max_price": 20}),
            json!({"min_price": "10", "max_price": 20}),
        ],
    );
    let e =
        msg("gt", json!({"field": "max_price", "other": "min_price"}), "The max_price must be greater than min_price.");
    fails(&r, [json!({"min_price": 10, "max_price": 10}), json!({"min_price": 10, "max_price": "20"})], "max_price", e);

    let r = rules(max_price, v::gte(min_price));
    passes(&r, [json!({"min_price": 10, "max_price": 10})]);
    let e = msg(
        "gte",
        json!({"field": "max_price", "other": "min_price"}),
        "The max_price must be greater than or equal to min_price.",
    );
    fails(&r, [json!({"min_price": 10, "max_price": 9.5})], "max_price", e);

    let r = rules(min_price, v::lt(max_price));
    passes(&r, [json!({"min_price": 9.99, "max_price": 10})]);
    let e =
        msg("lt", json!({"field": "min_price", "other": "max_price"}), "The min_price must be less than max_price.");
    fails(&r, [json!({"min_price": 10, "max_price": 10})], "min_price", e);

    let r = rules(min_price, v::lte(max_price));
    passes(&r, [json!({"min_price": 10, "max_price": 10})]);
    let e = msg(
        "lte",
        json!({"field": "min_price", "other": "max_price"}),
        "The min_price must be less than or equal to max_price.",
    );
    fails(&r, [json!({"min_price": 11, "max_price": 10})], "min_price", e);
}

#[test]
fn custom_rules() {
    let r = rules(
        title,
        v::custom("no_shouting", |value, _record| match value.as_str() {
            Some(text) if text.len() > 3 && text == text.to_uppercase() => {
                Err("Please do not write in capitals.".into())
            }
            _ => Ok(()),
        }),
    );
    passes(&r, [json!({"title": "Hello"}), json!({"title": "OK"}), json!({})]);
    fails(&r, [json!({"title": "HELLO"})], "title", msg("no_shouting", json!({}), "Please do not write in capitals."));

    // The record is the whole form: read other columns from it.
    let r = rules(
        discount,
        v::custom("discount_below_price", |value, record| {
            let price_value = record.get(price).and_then(Value::as_f64);
            match (value.as_f64(), price_value) {
                (Some(d), Some(p)) if d > p => Err("The discount cannot be more than the price.".into()),
                _ => Ok(()),
            }
        }),
    );
    passes(&r, [json!({"price": 100, "discount": 20})]);
    let e = msg("discount_below_price", json!({}), "The discount cannot be more than the price.");
    fails(&r, [json!({"price": 100, "discount": 120})], "discount", e);
}

#[tokio::test]
async fn rules_that_cannot_work_are_found_at_startup() {
    let broken = [
        v::regex("(unclosed"),
        v::after("tomorrow"),
        v::date_format("%Q"),
        v::digits_between(5, 2),
        v::decimal(3, 1),
        v::multiple_of(0),
    ];
    for rule in broken {
        let shown = rule.name().to_string();
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.resource("users", &users::TABLE)
            .insert()
            .fillable([users::NAME])
            .validation(Rules::new().field(users::NAME, [rule]));
        let errors = api
            .build()
            .err()
            .unwrap_or_else(|| panic!("{shown} should not build"))
            .to_string();
        assert!(errors.contains("KERVAN-E004"), "{shown}: {errors}");
    }
}
