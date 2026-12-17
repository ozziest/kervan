//! Turkish messages, by code. Kervan writes its messages in English; this hook gives the
//! Turkish text for the codes this API's clients see most. Any other code stays English.

use kervan::prelude::{Map, Value};

// docs:start translate
/// `api.translate(translations::turkish)`: `Accept-Language: tr` → these texts.
pub fn turkish(code: &str, params: &Map<String, Value>, language: &str) -> Option<String> {
    if language != "tr" {
        return None;
    }
    let p = |name: &str| params.get(name).map(text).unwrap_or_default();
    Some(match code {
        "validation" => "İstek geçersiz alanlar içeriyor.".into(),
        "required" => format!("{} alanı zorunludur.", p("field")),
        "email" => format!("{} biçimi geçersiz.", p("field")),
        "min.chars" => format!("{} en az {} karakter olmalıdır.", p("field"), p("n")),
        "max.chars" => format!("{} en fazla {} karakter olabilir.", p("field"), p("n")),
        "not_allowed" => "Bu alan gönderilemez.".into(),
        "reference" => format!("Seçilen {} bulunamadı.", p("field")),
        "type.integer" => format!("{} bir tam sayı olmalıdır.", p("field")),
        "item.not_found" => format!("Kayıt {} tablosunda bulunamadı.", p("table")),
        "user.email_taken" => "Bu e-posta adresi zaten kullanılıyor.".into(),
        "rate_limit.exceeded" => "Çok fazla istek gönderildi. Biraz sonra tekrar deneyin.".into(),
        _ => return None,
    })
}
// docs:end translate

/// A param as it reads in a sentence: text as is, a list joined with `, `.
fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(items) => items.iter().map(text).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}
