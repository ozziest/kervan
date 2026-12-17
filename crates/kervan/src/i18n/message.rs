use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::catalog;

/// The app's translation hook: `Api::translate(|code, params, language| ..)`. `None` → English.
pub type Translate = dyn Fn(&str, &Map<String, Value>, &str) -> Option<String> + Send + Sync;

/// How a response renders its messages: the request language and the app's translation hook.
#[derive(Clone, Copy)]
pub struct Render<'a> {
    pub language: &'a str,
    pub translate: Option<&'a Translate>,
}

impl Render<'static> {
    /// English, no hook.
    pub const ENGLISH: Render<'static> = Render { language: "en", translate: None };
}

impl<'a> Render<'a> {
    pub(crate) fn new(language: &'a str, translate: Option<&'a Arc<Translate>>) -> Self {
        Self { language, translate: translate.map(|t| t.as_ref()) }
    }

    /// The hook's text for `code`, if there is a hook and it has one.
    pub(crate) fn hook(&self, code: &str, params: &Map<String, Value>) -> Option<String> {
        self.translate.and_then(|t| t(code, params, self.language))
    }
}

/// One validation message: a stable `code`, its `params`, and an English text.
///
/// The code is the contract (`required`, `min.chars`, `type.integer` ..., or a custom rule's own
/// key). `params` never hold a value the client sent: only field names, limits and lists the
/// developer wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    code: &'static str,
    params: Map<String, Value>,
    /// A custom rule's English text, used instead of the catalog's.
    text: Option<Box<str>>,
    /// The project's own wording (`Rules::message(..)`), per language.
    wording: Option<Box<Messages>>,
}

impl Message {
    pub(crate) fn new(code: &'static str) -> Self {
        Self { code, params: Map::new(), text: None, wording: None }
    }

    /// A custom rule's message: its own code and English text.
    pub fn custom(code: &'static str, text: impl Into<String>) -> Self {
        Self { code, params: Map::new(), text: Some(text.into().into_boxed_str()), wording: None }
    }

    pub(crate) fn with(mut self, name: &'static str, value: impl Into<Value>) -> Self {
        self.params.insert(name.to_string(), value.into());
        self
    }

    pub(crate) fn worded(mut self, wording: Messages) -> Self {
        self.wording = Some(Box::new(wording));
        self
    }

    /// The stable code (`"required"`, `"min.chars"`, `"type.integer"`, a custom rule's key ...).
    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn params(&self) -> &Map<String, Value> {
        &self.params
    }

    /// The English text.
    pub fn english(&self) -> String {
        match &self.text {
            Some(text) => fill(text, &self.params),
            None => fill(catalog::template(self.code).unwrap_or(self.code), &self.params),
        }
    }

    /// The text for `render`: the project's wording in that language, then the hook, then the
    /// project's English wording, then Kervan's English.
    pub fn render(&self, render: Render<'_>) -> String {
        let wording = self.wording.as_deref();
        if let Some(template) = wording.and_then(|w| w.exact(render.language)) {
            return fill(template, &self.params);
        }
        if let Some(text) = render.hook(self.code, &self.params) {
            return text;
        }
        match wording.and_then(|w| w.exact("en")) {
            Some(template) => fill(template, &self.params),
            None => self.english(),
        }
    }

    /// `{ "code", "params", "message" }`.
    pub fn to_json(&self, render: Render<'_>) -> Value {
        json!({ "code": self.code, "params": self.params, "message": self.render(render) })
    }
}

/// How a param reads inside a sentence: text as is, a list joined with `, `.
fn shown(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(items) => items.iter().map(shown).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

/// Replaces `{name}` with its param in one pass over the template: a param that contains
/// `{..}` is never read as a placeholder.
pub(crate) fn fill(template: &str, params: &Map<String, Value>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('}') {
            Some(end) => {
                let name = &after[..end];
                match params.get(name) {
                    Some(value) => out.push_str(&shown(value)),
                    None => out.push_str(&rest[start..start + end + 2]),
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// A project's own wording of one rule's message, per language:
/// `Rules::new().message(EMAIL, "email", Messages::new().en("Use a real address.").language("tr", "Gerçek bir adres girin."))`.
/// The same `{field}`, `{n}` ... placeholders as the English messages work.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Messages {
    pub(crate) by_language: Vec<(String, String)>,
}

impl Messages {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn en(self, text: impl Into<String>) -> Self {
        self.language("en", text)
    }

    /// Any language tag (`"tr"`, `"en-GB"`); an exact tag wins over its base language.
    pub fn language(mut self, tag: impl Into<String>, text: impl Into<String>) -> Self {
        self.by_language.push((tag.into(), text.into()));
        self
    }

    /// The text for `language`: exact tag, then base language. No English fallback.
    pub(crate) fn exact(&self, language: &str) -> Option<&str> {
        let base = language.split('-').next().unwrap_or(language);
        let find = |tag: &str| {
            self.by_language
                .iter()
                .find(|(t, _)| t.eq_ignore_ascii_case(tag))
                .map(|(_, m)| m.as_str())
        };
        find(language).or_else(|| find(base))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_once_and_keeps_unknown_placeholders() {
        let params = Map::from_iter([("field".to_string(), json!("{n}")), ("n".to_string(), json!(3))]);
        assert_eq!(fill("The {field} must be at least {n} {unit}.", &params), "The {n} must be at least 3 {unit}.");
        assert_eq!(fill("open {", &params), "open {");
        let list = Map::from_iter([("values".to_string(), json!(["a", "b"]))]);
        assert_eq!(fill("one of: {values}", &list), "one of: a, b");
    }

    #[test]
    fn renders_wording_then_hook_then_english() {
        let m = Message::new("required").with("field", "email");
        assert_eq!(m.render(Render::ENGLISH), "The email field is required.");

        let hook: Arc<Translate> = Arc::new(|code, params, language| {
            (code == "required" && language == "tr").then(|| format!("{} zorunlu", params["field"].as_str().unwrap()))
        });
        let tr = Render::new("tr", Some(&hook));
        assert_eq!(m.render(tr), "email zorunlu");
        assert_eq!(
            m.render(Render::new("fr", Some(&hook))),
            "The email field is required.",
            "hook says None → English"
        );

        let worded = m.clone().worded(
            Messages::new()
                .en("Email please.")
                .language("tr", "{field} lazım."),
        );
        assert_eq!(worded.render(tr), "email lazım.", "the project's wording wins over the hook");
        assert_eq!(worded.render(Render::new("fr", Some(&hook))), "Email please.");
    }
}
