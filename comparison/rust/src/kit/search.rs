//! Full-text search: an index definition, an engine in this process, and OpenSearch.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;

use sea_query::Order;
use serde_json::{Map, Value, json};

use super::query::{Filter, Op};
use super::validation::Form;

pub struct SearchIndex {
    pub name: &'static str,
    /// Text columns that are searched, with their weights (1 when not listed).
    pub fields: &'static [&'static str],
    pub weights: &'static [(&'static str, usize)],
    /// Columns kept for filters and sorting.
    pub keys: &'static [&'static str],
}

impl SearchIndex {
    fn weight(&self, field: &str) -> usize {
        self.weights
            .iter()
            .find(|(f, _)| *f == field)
            .map_or(1, |(_, w)| *w)
    }

    fn document(&self, row: &Form) -> Form {
        self.fields
            .iter()
            .chain(self.keys)
            .map(|c| (c.to_string(), row.get(*c).cloned().unwrap_or(Value::Null)))
            .collect()
    }
}

pub struct SearchQuery<'a> {
    pub text: &'a str,
    pub equals: Vec<(&'static str, Value)>,
    /// The client's `?q=`, on index keys only.
    pub filter: Option<&'a Filter>,
    pub sort: &'a [(&'static str, Order)],
    pub from: usize,
    pub size: usize,
}

#[derive(Default)]
pub struct SearchHits {
    pub ids: Vec<i64>,
    pub total: u64,
}

pub type SearchResult<T> = Result<T, String>;
type Fut<'a, T> = Pin<Box<dyn Future<Output = SearchResult<T>> + Send + 'a>>;

pub trait SearchEngine: Send + Sync {
    fn ensure_index<'a>(&'a self, index: &'a SearchIndex) -> Fut<'a, ()>;
    fn upsert<'a>(&'a self, index: &'a SearchIndex, rows: &'a [Form]) -> Fut<'a, ()>;
    fn remove<'a>(&'a self, index: &'a SearchIndex, ids: &'a [i64]) -> Fut<'a, ()>;
    fn search<'a>(&'a self, index: &'a SearchIndex, query: &'a SearchQuery<'a>) -> Fut<'a, SearchHits>;
}

pub fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// A typo away: none for words up to 2 letters, 1 up to 5, else 2 (Damerau–Levenshtein).
pub fn close(a: &str, b: &str) -> bool {
    let allowed = match b.chars().count() {
        0..=2 => 0,
        3..=5 => 1,
        _ => 2,
    };
    allowed > 0 && distance(a, b) <= allowed
}

fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = best;
        }
    }
    d[a.len()][b.len()]
}

/// Every word must be in a field (or a typo away); a word in a heavier field scores more.
fn score(index: &SearchIndex, doc: &Form, wanted: &[String]) -> Option<usize> {
    if wanted.is_empty() {
        return None;
    }
    let fields: Vec<(usize, Vec<String>)> = index
        .fields
        .iter()
        .map(|f| (index.weight(f), words(doc.get(*f).and_then(Value::as_str).unwrap_or(""))))
        .collect();
    wanted.iter().try_fold(0, |total, word| {
        let best = fields
            .iter()
            .map(|(weight, stored)| {
                if stored.contains(word) {
                    2 * weight
                } else if stored.iter().any(|s| close(s, word)) {
                    *weight
                } else {
                    0
                }
            })
            .max()
            .unwrap_or(0);
        (best > 0).then_some(total + best)
    })
}

fn compare(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x
            .as_f64()
            .unwrap_or(0.0)
            .total_cmp(&y.as_f64().unwrap_or(0.0)),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::String(x), Value::String(y)) => x.cmp(y),
        _ => a.to_string().cmp(&b.to_string()),
    }
}

fn matches(filter: &Filter, doc: &Form) -> bool {
    match filter {
        Filter::Group { or: true, items } => items.iter().any(|f| matches(f, doc)),
        Filter::Group { or: false, items } => items.iter().all(|f| matches(f, doc)),
        Filter::Cond { field, op, values } => {
            let Some(stored) = doc.get(field.column).filter(|v| !v.is_null()) else { return *op == Op::Null };
            let cmp = |i: usize| compare(stored, &values[i]);
            match op {
                Op::Eq => stored == &values[0],
                Op::NotEq => stored != &values[0],
                Op::Gt => cmp(0).is_gt(),
                Op::Gte => cmp(0).is_ge(),
                Op::Lt => cmp(0).is_lt(),
                Op::Lte => cmp(0).is_le(),
                Op::In => values.contains(stored),
                Op::NotIn => !values.contains(stored),
                Op::Between => cmp(0).is_ge() && cmp(1).is_le(),
                Op::NotBetween => cmp(0).is_lt() || cmp(1).is_gt(),
                Op::NotNull => true,
                Op::Null | Op::Like | Op::NotLike => false,
            }
        }
    }
}

/// An index in this process: empty at every start. Fine for trying the API, not for production.
#[derive(Default)]
pub struct MemoryEngine {
    indexes: Mutex<HashMap<&'static str, BTreeMap<i64, Form>>>,
}

impl MemoryEngine {
    fn find(&self, index: &SearchIndex, query: &SearchQuery<'_>) -> SearchHits {
        let wanted = words(query.text);
        let indexes = self.indexes.lock().unwrap_or_else(|p| p.into_inner());
        let Some(docs) = indexes.get(index.name) else { return SearchHits::default() };
        let mut hits: Vec<(i64, &Form, usize)> = docs
            .iter()
            .filter(|(_, doc)| query.equals.iter().all(|(c, v)| doc.get(*c) == Some(v)))
            .filter(|(_, doc)| query.filter.is_none_or(|f| matches(f, doc)))
            .filter_map(|(id, doc)| score(index, doc, &wanted).map(|s| (*id, doc, s)))
            .collect();
        hits.sort_by(|(ia, a, sa), (ib, b, sb)| {
            query
                .sort
                .iter()
                .map(|(c, order)| match (a.get(*c).filter(|v| !v.is_null()), b.get(*c).filter(|v| !v.is_null())) {
                    (None, None) => Ordering::Equal,
                    (None, Some(_)) => Ordering::Greater,
                    (Some(_), None) => Ordering::Less,
                    (Some(x), Some(y)) if matches!(order, Order::Desc) => compare(x, y).reverse(),
                    (Some(x), Some(y)) => compare(x, y),
                })
                .find(|o| o.is_ne())
                .unwrap_or(Ordering::Equal)
                .then(sb.cmp(sa))
                .then(ia.cmp(ib))
        });
        let total = hits.len() as u64;
        SearchHits {
            ids: hits
                .into_iter()
                .skip(query.from)
                .take(query.size)
                .map(|(id, _, _)| id)
                .collect(),
            total,
        }
    }
}

impl SearchEngine for MemoryEngine {
    fn ensure_index<'a>(&'a self, index: &'a SearchIndex) -> Fut<'a, ()> {
        self.indexes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(index.name)
            .or_default();
        Box::pin(async { Ok(()) })
    }

    fn upsert<'a>(&'a self, index: &'a SearchIndex, rows: &'a [Form]) -> Fut<'a, ()> {
        let mut indexes = self.indexes.lock().unwrap_or_else(|p| p.into_inner());
        let docs = indexes.entry(index.name).or_default();
        for row in rows {
            docs.insert(row["id"].as_i64().unwrap_or_default(), index.document(row));
        }
        Box::pin(async { Ok(()) })
    }

    fn remove<'a>(&'a self, index: &'a SearchIndex, ids: &'a [i64]) -> Fut<'a, ()> {
        if let Some(docs) = self
            .indexes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_mut(index.name)
        {
            ids.iter().for_each(|id| _ = docs.remove(id));
        }
        Box::pin(async { Ok(()) })
    }

    fn search<'a>(&'a self, index: &'a SearchIndex, query: &'a SearchQuery<'a>) -> Fut<'a, SearchHits> {
        let hits = self.find(index, query);
        Box::pin(async { Ok(hits) })
    }
}

/// OpenSearch over HTTP: one index per definition, named `<prefix>-<name>`.
pub struct OpenSearch {
    url: String,
    prefix: &'static str,
    http: reqwest::Client,
}

impl OpenSearch {
    pub fn new(url: &str, prefix: &'static str) -> Self {
        Self { url: url.trim_end_matches('/').to_string(), prefix, http: reqwest::Client::new() }
    }

    fn name(&self, index: &SearchIndex) -> String {
        format!("{}-{}", self.prefix, index.name)
    }

    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<String>,
        ndjson: bool,
    ) -> SearchResult<Value> {
        let mut request = self.http.request(method, format!("{}/{path}", self.url));
        if let Some(body) = body {
            let kind = if ndjson { "application/x-ndjson" } else { "application/json" };
            request = request.header("content-type", kind).body(body);
        }
        let response = request.send().await.map_err(|e| e.to_string())?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(Value::Null);
        }
        let text = response.text().await.map_err(|e| e.to_string())?;
        if !status.is_success() {
            return Err(format!("OpenSearch {status}: {text}"));
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }
}

/// The filter as an OpenSearch bool query.
fn to_query(filter: &Filter) -> Value {
    match filter {
        Filter::Group { or, items } => {
            let items: Vec<Value> = items.iter().map(to_query).collect();
            if *or {
                json!({ "bool": { "should": items, "minimum_should_match": 1 } })
            } else {
                json!({ "bool": { "filter": items } })
            }
        }
        Filter::Cond { field, op, values } => {
            let c = field.column;
            let not = |q: Value| json!({ "bool": { "must_not": [q] } });
            let range = |bounds: Value| json!({ "range": { c: bounds } });
            match op {
                Op::Eq => json!({ "term": { c: values[0] } }),
                Op::NotEq => not(json!({ "term": { c: values[0] } })),
                Op::Gt => range(json!({ "gt": values[0] })),
                Op::Gte => range(json!({ "gte": values[0] })),
                Op::Lt => range(json!({ "lt": values[0] })),
                Op::Lte => range(json!({ "lte": values[0] })),
                Op::In => json!({ "terms": { c: values } }),
                Op::NotIn => not(json!({ "terms": { c: values } })),
                Op::Between => range(json!({ "gte": values[0], "lte": values[1] })),
                Op::NotBetween => not(range(json!({ "gte": values[0], "lte": values[1] }))),
                Op::Null => not(json!({ "exists": { "field": c } })),
                Op::NotNull => json!({ "exists": { "field": c } }),
                Op::Like | Op::NotLike => json!({ "match_none": {} }),
            }
        }
    }
}

impl SearchEngine for OpenSearch {
    fn ensure_index<'a>(&'a self, index: &'a SearchIndex) -> Fut<'a, ()> {
        Box::pin(async move {
            if !self
                .call(reqwest::Method::GET, &self.name(index), None, false)
                .await?
                .is_null()
            {
                return Ok(());
            }
            let mut properties = Map::new();
            for f in index.fields {
                properties.insert(f.to_string(), json!({ "type": "text" }));
            }
            for k in index.keys {
                let ty = if k.ends_with("_at") {
                    "date"
                } else if *k == "published" {
                    "boolean"
                } else {
                    "long"
                };
                properties.insert(k.to_string(), json!({ "type": ty }));
            }
            let body = json!({ "mappings": { "properties": properties } }).to_string();
            self.call(reqwest::Method::PUT, &self.name(index), Some(body), false)
                .await
                .map(drop)
        })
    }

    fn upsert<'a>(&'a self, index: &'a SearchIndex, rows: &'a [Form]) -> Fut<'a, ()> {
        Box::pin(async move {
            if rows.is_empty() {
                return Ok(());
            }
            let mut lines = String::new();
            for row in rows {
                lines +=
                    &format!("{}\n", json!({ "index": { "_index": self.name(index), "_id": row["id"].to_string() } }));
                lines += &format!("{}\n", Value::Object(index.document(row)));
            }
            self.call(reqwest::Method::POST, "_bulk?refresh=true", Some(lines), true)
                .await
                .map(drop)
        })
    }

    fn remove<'a>(&'a self, index: &'a SearchIndex, ids: &'a [i64]) -> Fut<'a, ()> {
        Box::pin(async move {
            for id in ids {
                let path = format!("{}/_doc/{id}?refresh=true", self.name(index));
                self.call(reqwest::Method::DELETE, &path, None, false)
                    .await?;
            }
            Ok(())
        })
    }

    fn search<'a>(&'a self, index: &'a SearchIndex, query: &'a SearchQuery<'a>) -> Fut<'a, SearchHits> {
        Box::pin(async move {
            let fields: Vec<String> = index
                .fields
                .iter()
                .map(|f| format!("{f}^{}", index.weight(f)))
                .collect();
            let mut filter: Vec<Value> = query
                .equals
                .iter()
                .map(|(c, v)| json!({ "term": { *c: v } }))
                .collect();
            filter.extend(query.filter.map(to_query));
            let mut sort: Vec<Value> = query
                .sort
                .iter()
                .map(|(c, o)| json!({ *c: if matches!(o, Order::Desc) { "desc" } else { "asc" } }))
                .collect();
            sort.extend([json!("_score"), json!({ "_id": "asc" })]);
            let body = json!({
                "from": query.from, "size": query.size, "track_total_hits": true, "_source": false,
                "query": { "bool": {
                    "must": { "multi_match": { "query": query.text, "fields": fields, "operator": "and", "fuzziness": "AUTO" } },
                    "filter": filter,
                } },
                "sort": sort,
            });
            let path = format!("{}/_search", self.name(index));
            let res = self
                .call(reqwest::Method::POST, &path, Some(body.to_string()), false)
                .await?;
            let ids = res["hits"]["hits"]
                .as_array()
                .map(|hits| {
                    hits.iter()
                        .filter_map(|h| h["_id"].as_str()?.parse().ok())
                        .collect()
                })
                .unwrap_or_default();
            Ok(SearchHits { ids, total: res["hits"]["total"]["value"].as_u64().unwrap_or(0) })
        })
    }
}

// ---- highlight ---------------------------------------------------------------------------------

const FRAGMENT: usize = 150;
const MAX_FRAGMENTS: usize = 3;
const LEAD: usize = 40;

/// The matching words of `text` as plain parts, in up to 3 fragments of about 150 characters.
pub fn highlight(text: &str, wanted: &[String]) -> Vec<Value> {
    let chars: Vec<char> = text.chars().collect();
    let mut hits: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_alphanumeric() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && chars[i].is_alphanumeric() {
            i += 1;
        }
        let word = chars[start..i].iter().collect::<String>().to_lowercase();
        if wanted.iter().any(|w| *w == word || close(&word, w)) {
            hits.push((start, i));
        }
    }
    if hits.is_empty() {
        return Vec::new();
    }
    let mut windows: Vec<(usize, usize)> = Vec::new();
    if chars.len() <= FRAGMENT {
        windows.push((0, chars.len()));
    } else {
        for &(start, end) in &hits {
            if windows.last().is_some_and(|&(_, last)| end <= last) {
                continue;
            }
            let at = start.saturating_sub(LEAD);
            let from = if at == 0 {
                0
            } else {
                (at..start)
                    .find(|&i| chars[i - 1].is_whitespace())
                    .unwrap_or(at)
            };
            let to = (from + FRAGMENT).min(chars.len()).max(end);
            let to = if to >= chars.len() {
                chars.len()
            } else {
                (end..=to)
                    .rev()
                    .find(|&i| chars[i].is_whitespace())
                    .unwrap_or(to)
            };
            let count = windows.len();
            match windows.last_mut() {
                Some(last) if from <= last.1 => last.1 = to.max(last.1),
                _ if count == MAX_FRAGMENTS => break,
                _ => windows.push((from, to)),
            }
        }
    }
    let text = |a: usize, b: usize| chars[a..b].iter().collect::<String>();
    windows
        .into_iter()
        .map(|(start, end)| {
            let mut parts = Vec::new();
            let mut at = start;
            for &(s, e) in hits.iter().filter(|&&(s, e)| s >= start && e <= end) {
                if s > at {
                    parts.push(json!({ "text": text(at, s) }));
                }
                parts.push(json!({ "text": text(s, e), "match": true }));
                at = e;
            }
            if at < end {
                parts.push(json!({ "text": text(at, end) }));
            }
            Value::Array(parts)
        })
        .collect()
}
