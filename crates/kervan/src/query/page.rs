use serde_json::{Value, json};

use crate::error::{ApiError, Halt};
use crate::http::Request;
use crate::record::Record;

/// The page size rules of a paginate endpoint: `paginate(PerPage { default: 10, min: 1, max: 100 })`.
/// A fixed size is `min == max == default`. Usually one shared `const` for the whole app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PerPage {
    pub default: u64,
    pub min: u64,
    pub max: u64,
}

/// The page the client asked for, after the rules were applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageRequest {
    pub page: u64,
    pub per_page: u64,
}

impl PageRequest {
    /// Reads `page` and `per_page`.
    ///
    /// - `page`: not a number or < 1 → 1.
    /// - `per_page` missing → `rules.default`.
    /// - `per_page` outside `rules.min..=rules.max` → 400.
    pub fn parse(req: &Request, rules: PerPage) -> Result<Self, Halt> {
        let page = req
            .query_param("page")
            .and_then(|p| p.parse::<u64>().ok())
            .filter(|p| *p >= 1)
            .unwrap_or(1);
        let per_page = match req.query_param("per_page") {
            None => rules.default,
            Some(raw) => match raw.parse::<u64>() {
                Ok(n) if (rules.min..=rules.max).contains(&n) => n,
                _ => {
                    return Err(ApiError::bad_request(
                        "page.per_page",
                        format!("per_page must be between {} and {}.", rules.min, rules.max),
                    )
                    .param("min", rules.min)
                    .param("max", rules.max)
                    .into());
                }
            },
        };
        Ok(Self { page, per_page })
    }

    /// Rows to skip. Checked: an absurd page number is a 400, not an overflow.
    pub fn offset(&self) -> Result<u64, Halt> {
        (self.page - 1)
            .checked_mul(self.per_page)
            .ok_or_else(|| ApiError::bad_request("page.too_far", "The page is too far.").into())
    }
}

/// One page of results: `{ data, pagination: { total, lastPage, perPage, currentPage, from, to, hasNext } }`.
/// With `.without_total()` there is no `COUNT(*)`: `total` is `None` and the JSON has no
/// `total` and no `lastPage`.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub data: Vec<Record>,
    pub total: Option<u64>,
    pub per_page: u64,
    pub current_page: u64,
    pub offset: u64,
    /// A next page exists.
    pub has_next: bool,
}

impl Page {
    /// `None` without a total.
    pub fn last_page(&self) -> Option<u64> {
        let total = self.total?;
        Some(if self.per_page == 0 { 0 } else { total.div_ceil(self.per_page) })
    }

    pub fn to_json(&self) -> Value {
        let mut pagination = serde_json::Map::new();
        if let (Some(total), Some(last)) = (self.total, self.last_page()) {
            pagination.insert("total".into(), total.into());
            pagination.insert("lastPage".into(), last.into());
        }
        let to = self
            .offset
            .saturating_add(u64::try_from(self.data.len()).unwrap_or(u64::MAX));
        pagination.insert("perPage".into(), self.per_page.into());
        pagination.insert("currentPage".into(), self.current_page.into());
        pagination.insert("from".into(), self.offset.into());
        pagination.insert("to".into(), to.into());
        pagination.insert("hasNext".into(), self.has_next.into());
        json!({
            "data": self.data.iter().map(Record::to_json).collect::<Vec<_>>(),
            "pagination": pagination,
        })
    }
}

/// Where a cursor page starts (`cursor_paginate`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CursorStart {
    /// No cursor: the first page.
    First,
    /// `?after=`: the rows after this cursor.
    After(String),
    /// `?before=`: the rows before this cursor.
    Before(String),
    /// `?last=true`: the last page.
    Last,
}

/// The cursor page the client asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorRequest {
    pub start: CursorStart,
    pub per_page: u64,
}

impl CursorRequest {
    /// Reads `per_page` (as `PageRequest`), `after`, `before` and `last`. More than one of the
    /// last three → `400 page.cursor_conflict`; `page` → `400 query.not_enabled` (there are no
    /// page numbers).
    pub fn parse(req: &Request, rules: PerPage) -> Result<Self, Halt> {
        if req.query_param("page").is_some() {
            return Err(ApiError::bad_request(
                "query.not_enabled",
                "The `page` parameter is not enabled on this endpoint.",
            )
            .param("param", "page")
            .into());
        }
        let per_page = PageRequest::parse(req, rules)?.per_page;
        let after = req.query_param("after").filter(|v| !v.is_empty());
        let before = req.query_param("before").filter(|v| !v.is_empty());
        let last = req
            .query_param("last")
            .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "on" | "yes"));
        let start = match (after, before, last) {
            (None, None, false) => CursorStart::First,
            (Some(c), None, false) => CursorStart::After(c.to_string()),
            (None, Some(c), false) => CursorStart::Before(c.to_string()),
            (None, None, true) => CursorStart::Last,
            _ => {
                return Err(ApiError::bad_request(
                    "page.cursor_conflict",
                    "Send only one of `after`, `before` and `last`.",
                )
                .into());
            }
        };
        Ok(Self { start, per_page })
    }
}

/// One cursor page: `{ data, pagination: { perPage, next, previous, hasNext, hasPrevious } }`.
/// `next` is the cursor of the last row (send it as `after`), `previous` the cursor of the
/// first row (send it as `before`); both are `null` when the page is empty.
#[derive(Debug, Clone, PartialEq)]
pub struct CursorPage {
    pub data: Vec<Record>,
    pub per_page: u64,
    pub next: Option<String>,
    pub previous: Option<String>,
    pub has_next: bool,
    pub has_previous: bool,
}

impl CursorPage {
    pub fn to_json(&self) -> Value {
        json!({
            "data": self.data.iter().map(Record::to_json).collect::<Vec<_>>(),
            "pagination": {
                "perPage": self.per_page,
                "next": self.next,
                "previous": self.previous,
                "hasNext": self.has_next,
                "hasPrevious": self.has_previous,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(q: &str, rules: PerPage) -> Result<PageRequest, String> {
        PageRequest::parse(&Request::test().with_query(q), rules).map_err(|e| e.to_string())
    }

    const RULES: PerPage = PerPage { default: 20, min: 1, max: 50 };

    #[test]
    fn defaults_and_ranges() {
        const FIXED: PerPage = PerPage { default: 10, min: 10, max: 10 };
        assert_eq!(parse("", FIXED), Ok(PageRequest { page: 1, per_page: 10 }));
        assert_eq!(parse("page=0", RULES), Ok(PageRequest { page: 1, per_page: 20 }));
        assert_eq!(parse("page=abc&per_page=50", RULES), Ok(PageRequest { page: 1, per_page: 50 }));
        assert!(
            parse("per_page=5", FIXED).is_err_and(|e| e.contains("page.per_page") && e.contains("between 10 and 10"))
        );
        assert!(parse("per_page=500", RULES).is_err_and(|e| e.contains("between 1 and 50")));
    }

    #[test]
    fn offset_overflow_is_an_error() {
        let req = PageRequest { page: u64::MAX, per_page: 10 };
        assert!(req.offset().is_err());
        assert_eq!(PageRequest { page: 3, per_page: 10 }.offset().ok(), Some(20));
    }
}
