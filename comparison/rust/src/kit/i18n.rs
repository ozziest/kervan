//! Validation messages in English and Turkish, and the language picked from Accept-Language.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Tr,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::En, Lang::Tr];
    pub const DEFAULT: Lang = Lang::En;

    pub fn tag(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Tr => "tr",
        }
    }

    fn from_tag(tag: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| l.tag() == tag)
    }
}

/// A message key and its arguments: `{field}`, `{n}`, `{low}`, `{high}`, `{max}`, `{value}`.
#[derive(Clone, Debug)]
pub struct Message {
    pub key: &'static str,
    pub args: Vec<(&'static str, String)>,
}

impl Message {
    pub fn new(key: &'static str, field: &str) -> Self {
        Self { key, args: vec![("field", field.to_string())] }
    }

    pub fn with(mut self, name: &'static str, value: impl ToString) -> Self {
        self.args.push((name, value.to_string()));
        self
    }

    pub fn render(&self, lang: Lang) -> String {
        let template = match lang {
            Lang::En => english(self.key),
            Lang::Tr => turkish(self.key).unwrap_or_else(|| english(self.key)),
        };
        self.args
            .iter()
            .fold(template.to_string(), |text, (name, value)| text.replace(&format!("{{{name}}}"), value))
    }
}

fn english(key: &str) -> &'static str {
    match key {
        "required" => "The {field} field is required.",
        "integer" => "The {field} must be an integer.",
        "email" => "The {field} format is invalid.",
        "min.chars" => "The {field} must be at least {n} characters.",
        "min.number" => "The {field} must be at least {n}.",
        "max.chars" => "The {field} may not be greater than {n} characters.",
        "max.number" => "The {field} may not be greater than {n}.",
        "between" => "The {field} field must be between {low} and {high}.",
        "not_allowed" => "The {field} field is not allowed.",
        "reference" => "Invalid value: {field} = {value}",
        "type.null" => "The {field} field cannot be null.",
        "type.integer" => "The {field} must be an integer.",
        "type.int32" => "The {field} must be a 32-bit integer.",
        "type.boolean" => "The {field} must be true or false.",
        "type.string" => "The {field} must be a string.",
        "type.max_chars" => "The {field} must be at most {max} characters.",
        "type.timestamp" => "The {field} must be an RFC 3339 timestamp.",
        _ => "The {field} is invalid.",
    }
}

fn turkish(key: &str) -> Option<&'static str> {
    Some(match key {
        "required" => "{field} alanı zorunludur.",
        "integer" => "{field} bir tam sayı olmalıdır.",
        "email" => "{field} biçimi geçersiz.",
        "min.chars" => "{field} en az {n} karakter olmalıdır.",
        "min.number" => "{field} en az {n} olmalıdır.",
        "max.chars" => "{field} en fazla {n} karakter olabilir.",
        "max.number" => "{field} en fazla {n} olabilir.",
        "between" => "{field} alanı {low} ile {high} arasında olmalıdır.",
        "not_allowed" => "{field} alanı gönderilemez.",
        "reference" => "Geçersiz değer: {field} = {value}",
        "type.null" => "{field} alanı boş (null) olamaz.",
        "type.integer" => "{field} bir tam sayı olmalıdır.",
        "type.int32" => "{field} 32 bitlik bir tam sayı olmalıdır.",
        "type.boolean" => "{field} true veya false olmalıdır.",
        "type.string" => "{field} bir metin olmalıdır.",
        "type.max_chars" => "{field} en fazla {max} karakter olmalıdır.",
        "type.timestamp" => "{field} bir RFC 3339 zaman damgası olmalıdır.",
        _ => return None,
    })
}

/// Accept-Language → a supported language: preferences by q, an exact tag first, then a base
/// language; the exact match wins when its q is at least the base match's.
pub fn negotiate(header: Option<&str>) -> Lang {
    let Some(header) = header.map(str::trim).filter(|h| !h.is_empty() && *h != "*") else {
        return Lang::DEFAULT;
    };
    let mut prefs: Vec<(String, f32)> = header
        .split(',')
        .take(20)
        .filter_map(|part| {
            let mut pieces = part.split(';');
            let tag = pieces.next()?.trim().to_ascii_lowercase();
            let q = match pieces.find_map(|p| p.trim().strip_prefix("q=").map(str::to_string)) {
                None => 1.0,
                Some(q) => q
                    .trim()
                    .parse::<f32>()
                    .ok()
                    .filter(|q| (0.0..=1.0).contains(q))
                    .unwrap_or(0.0),
            };
            (!tag.is_empty() && tag != "*" && q > 0.0).then_some((tag, q))
        })
        .collect();
    prefs.sort_by(|a, b| b.1.total_cmp(&a.1));
    let base = |tag: &str| tag.split('-').next().unwrap_or(tag).to_string();
    let perfect = prefs
        .iter()
        .find_map(|(tag, q)| Lang::from_tag(tag).map(|l| (l, *q)));
    let any = prefs
        .iter()
        .find_map(|(tag, q)| Lang::from_tag(&base(tag)).map(|l| (l, *q)));
    match (perfect, any) {
        (Some((p, pq)), Some((a, aq))) => {
            if pq >= aq {
                p
            } else {
                a
            }
        }
        (Some((l, _)), None) | (None, Some((l, _))) => l,
        (None, None) => Lang::DEFAULT,
    }
}
