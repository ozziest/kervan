//! `?with=author{name,role{title}},comments{id|body}` → `WithRequest`s, checked against the
//! endpoint's includes. Only declared relations and allowed fields get through.

use super::Include;
use crate::error::{ApiError, Halt};
use crate::schema::Column;

/// One requested relation, resolved to its declared include.
#[derive(Clone, Debug, PartialEq)]
pub struct WithRequest {
    /// The relation's name (as declared).
    pub name: &'static str,
    /// `None`: the whole related row.
    pub fields: Option<Vec<Column>>,
    pub children: Vec<WithRequest>,
}

pub(crate) fn parse_with(raw: &str, includes: &[Include]) -> Result<Vec<WithRequest>, Halt> {
    let tokens = tokenize(raw)?;
    let mut pos = 0;
    let items = items(&tokens, &mut pos)?;
    if pos != tokens.len() {
        return Err(syntax().into());
    }
    let mut out: Vec<WithRequest> = Vec::new();
    for item in items {
        let include = includes
            .iter()
            .find(|i| i.name() == item.name)
            .ok_or_else(|| bad("include.unknown", "`with` names a relation this endpoint does not include."))?;
        push_unique(&mut out, resolve(include, &item)?)?;
    }
    Ok(out)
}

#[derive(Debug, PartialEq)]
enum Token<'a> {
    Name(&'a str),
    Sep,
    Open,
    Close,
}

/// Names are letters, digits and `_`; `,` and `|` separate; `{` `}` nest.
fn tokenize(raw: &str) -> Result<Vec<Token<'_>>, Halt> {
    let mut tokens = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in raw.char_indices() {
        if c.is_ascii_alphanumeric() || c == '_' {
            start.get_or_insert(i);
            continue;
        }
        if let Some(s) = start.take() {
            tokens.push(Token::Name(&raw[s..i]));
        }
        tokens.push(match c {
            ',' | '|' => Token::Sep,
            '{' => Token::Open,
            '}' => Token::Close,
            ' ' => continue,
            _ => return Err(syntax().into()),
        });
    }
    if let Some(s) = start {
        tokens.push(Token::Name(&raw[s..]));
    }
    Ok(tokens)
}

/// A parsed but unresolved item: `name{inner, ..}`.
struct Item<'a> {
    name: &'a str,
    inner: Vec<Item<'a>>,
}

fn items<'a>(tokens: &[Token<'a>], pos: &mut usize) -> Result<Vec<Item<'a>>, Halt> {
    let mut out = Vec::new();
    while *pos < tokens.len() {
        match tokens[*pos] {
            Token::Name(name) => {
                *pos += 1;
                let mut inner = Vec::new();
                if tokens.get(*pos) == Some(&Token::Open) {
                    *pos += 1;
                    inner = items(tokens, pos)?;
                    if tokens.get(*pos) != Some(&Token::Close) {
                        return Err(syntax().into());
                    }
                    *pos += 1;
                }
                out.push(Item { name, inner });
            }
            Token::Sep => *pos += 1,
            Token::Close => break,
            Token::Open => return Err(syntax().into()),
        }
    }
    Ok(out)
}

/// Inside `{..}` a name is a nested relation, or a column the include allows.
fn resolve(include: &Include, item: &Item<'_>) -> Result<WithRequest, Halt> {
    let mut fields: Vec<Column> = Vec::new();
    let mut children: Vec<WithRequest> = Vec::new();
    for inner in &item.inner {
        if let Some(child) = include.children.iter().find(|c| c.name() == inner.name) {
            push_unique(&mut children, resolve(child, inner)?)?;
            continue;
        }
        if !inner.inner.is_empty() {
            return Err(unknown_in(include.name()).into());
        }
        let column = include
            .view
            .table
            .find(inner.name)
            .ok_or_else(|| unknown_in(include.name()))?;
        if !include
            .fields
            .as_ref()
            .is_some_and(|allowed| allowed.contains(&column))
        {
            return Err(bad(
                "include.field_not_allowed",
                format!("The field `{}` cannot be selected in `{}`.", column.name, include.name()),
            )
            .param("field", column.name)
            .param("relation", include.name())
            .into());
        }
        if !fields.contains(&column) {
            fields.push(column);
        }
    }
    Ok(WithRequest { name: include.name(), fields: (!fields.is_empty()).then_some(fields), children })
}

fn push_unique(into: &mut Vec<WithRequest>, request: WithRequest) -> Result<(), Halt> {
    if into.iter().any(|r| r.name == request.name) {
        return Err(bad("include.duplicate", format!("`{}` is requested twice in with.", request.name))
            .param("relation", request.name)
            .into());
    }
    into.push(request);
    Ok(())
}

fn bad(code: &'static str, message: impl Into<String>) -> ApiError {
    ApiError::bad_request(code, message)
}

/// `with` is not valid syntax. The value is not echoed.
fn syntax() -> ApiError {
    bad("include.syntax", "The `with` parameter is not valid.")
}

/// A name inside `relation{..}` that is neither a nested relation nor a column of it.
fn unknown_in(relation: &'static str) -> ApiError {
    bad("include.unknown", format!("`with` names something `{relation}` does not have.")).param("relation", relation)
}
