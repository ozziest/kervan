use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

use super::text::{close, words};
use super::{SearchDoc, SearchEngine, SearchError, SearchFilter, SearchFuture, SearchHits, SearchIndex, SearchQuery};
use crate::query::Op;

/// An in-process search engine for tests: hook tests and integration tests run without a
/// search server. Not for production (no persistence, one process, linear scans).
///
/// Matching follows `OpenSearch`: every word of the text must match a word of one of the
/// `fields` (case ignored); with typo tolerance (the default) a word of 3–5 letters may differ
/// by one letter and a longer one by two.
#[derive(Debug, Default)]
pub struct MemoryEngine {
    indexes: Mutex<HashMap<String, BTreeMap<String, SearchDoc>>>,
    down: AtomicBool,
}

impl MemoryEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// For tests: `false` makes every call fail as if the engine were unreachable.
    pub fn set_available(&self, available: bool) {
        self.down.store(!available, Ordering::SeqCst);
    }

    /// For tests: the ids stored in `index`, in id order.
    pub fn ids(&self, index: &SearchIndex) -> Vec<Value> {
        self.lock()
            .get(index.name)
            .map(|docs| docs.values().map(|d| d.id.clone()).collect())
            .unwrap_or_default()
    }

    /// For tests: the stored document of `id`, if any.
    pub fn document(&self, index: &SearchIndex, id: &Value) -> Option<SearchDoc> {
        self.lock()
            .get(index.name)
            .and_then(|docs| docs.get(&key(id)).cloned())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, BTreeMap<String, SearchDoc>>> {
        self.indexes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn up(&self) -> Result<(), SearchError> {
        if self.down.load(Ordering::SeqCst) {
            Err(SearchError::Unavailable("MemoryEngine is set unavailable".into()))
        } else {
            Ok(())
        }
    }

    fn write(&self, name: &str, docs: &[SearchDoc]) -> Result<(), SearchError> {
        self.up()?;
        let mut indexes = self.lock();
        let stored = indexes.entry(name.to_string()).or_default();
        for doc in docs {
            stored.insert(key(&doc.id), doc.clone());
        }
        Ok(())
    }

    fn find(&self, index: &SearchIndex, query: &SearchQuery) -> Result<SearchHits, SearchError> {
        self.up()?;
        let words = words(&query.text);
        let indexes = self.lock();
        let Some(docs) = indexes.get(index.name) else { return Ok(SearchHits::default()) };
        let mut hits: Vec<(usize, &SearchDoc)> = docs
            .values()
            .filter(|doc| {
                query
                    .equals
                    .iter()
                    .all(|(column, value)| same(doc.values.get(column.name), value))
            })
            .filter(|doc| query.filter.as_ref().is_none_or(|f| matches(f, doc)))
            .filter_map(|doc| score(index, doc, &words).map(|s| (s, doc)))
            .collect();
        // The asked order first (missing and null last), then best first; equal scores in id
        // order, so pages are stable.
        hits.sort_by(|(a, da), (b, db)| {
            query
                .sort
                .iter()
                .map(|(column, direction)| by_value(da.values.get(column.name), db.values.get(column.name), *direction))
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.cmp(a))
                .then_with(|| order(&da.id, &db.id))
        });
        let total = hits.len() as u64;
        let ids = hits
            .into_iter()
            .skip(usize::try_from(query.from).unwrap_or(usize::MAX))
            .take(usize::try_from(query.size).unwrap_or(usize::MAX))
            .map(|(_, doc)| doc.id.clone())
            .collect();
        Ok(SearchHits { ids, total })
    }
}

impl SearchEngine for MemoryEngine {
    fn ping(&self) -> SearchFuture<'_, ()> {
        Box::pin(async move { self.up() })
    }

    fn ensure_index<'a>(&'a self, index: &'a SearchIndex) -> SearchFuture<'a, ()> {
        Box::pin(async move {
            self.up()?;
            self.lock().entry(index.name.to_string()).or_default();
            Ok(())
        })
    }

    fn upsert<'a>(&'a self, index: &'a SearchIndex, docs: &'a [SearchDoc]) -> SearchFuture<'a, ()> {
        Box::pin(async move { self.write(index.name, docs) })
    }

    fn remove<'a>(&'a self, index: &'a SearchIndex, ids: &'a [Value]) -> SearchFuture<'a, ()> {
        Box::pin(async move {
            self.up()?;
            if let Some(docs) = self.lock().get_mut(index.name) {
                for id in ids {
                    docs.remove(&key(id));
                }
            }
            Ok(())
        })
    }

    fn search<'a>(&'a self, index: &'a SearchIndex, query: &'a SearchQuery) -> SearchFuture<'a, SearchHits> {
        Box::pin(async move { self.find(index, query) })
    }

    fn begin_rebuild<'a>(&'a self, index: &'a SearchIndex) -> SearchFuture<'a, String> {
        Box::pin(async move {
            self.up()?;
            let target = format!("{}.rebuild", index.name);
            self.lock().insert(target.clone(), BTreeMap::new());
            Ok(target)
        })
    }

    fn rebuild_upsert<'a>(
        &'a self,
        _index: &'a SearchIndex,
        target: &'a str,
        docs: &'a [SearchDoc],
    ) -> SearchFuture<'a, ()> {
        Box::pin(async move { self.write(target, docs) })
    }

    fn finish_rebuild<'a>(&'a self, index: &'a SearchIndex, target: &'a str) -> SearchFuture<'a, ()> {
        Box::pin(async move {
            self.up()?;
            let mut indexes = self.lock();
            let docs = indexes
                .remove(target)
                .ok_or_else(|| SearchError::Rejected(format!("no rebuild `{target}` in progress")))?;
            indexes.insert(index.name.to_string(), docs);
            Ok(())
        })
    }

    fn check<'a>(&'a self, index: &'a SearchIndex) -> SearchFuture<'a, Vec<String>> {
        Box::pin(async move {
            self.up()?;
            Ok(match self.lock().contains_key(index.name) {
                true => Vec::new(),
                false => vec![format!("index `{}` does not exist", index.name)],
            })
        })
    }
}

/// The map key of an id: numbers and strings never collide (`1` vs `"1"`).
fn key(id: &Value) -> String {
    id.to_string()
}

fn same(stored: Option<&Value>, wanted: &Value) -> bool {
    match (stored, wanted) {
        (Some(Value::Number(a)), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Some(a), b) => a == b,
        (None, _) => false,
    }
}

/// SQL meaning: a condition on a missing or `null` value is false, except `Null`.
fn matches(filter: &SearchFilter, doc: &SearchDoc) -> bool {
    match filter {
        SearchFilter::All(items) => items.iter().all(|f| matches(f, doc)),
        SearchFilter::Any(items) => items.iter().any(|f| matches(f, doc)),
        SearchFilter::Cond { column, op, values } => {
            let stored = doc.values.get(column.name).filter(|v| !v.is_null());
            let Some(stored) = stored else { return *op == Op::Null };
            let cmp = |i: usize| values.get(i).map(|v| order(stored, v));
            let is = |i: usize| values.get(i).is_some_and(|v| same(Some(stored), v));
            use std::cmp::Ordering::{Equal, Greater, Less};
            match op {
                Op::Null => false,
                Op::NotNull => true,
                Op::Eq => is(0),
                Op::NotEq => !is(0),
                Op::Gt => cmp(0) == Some(Greater),
                Op::Gte => matches!(cmp(0), Some(Greater | Equal)),
                Op::Lt => cmp(0) == Some(Less),
                Op::Lte => matches!(cmp(0), Some(Less | Equal)),
                Op::In => values.iter().any(|v| same(Some(stored), v)),
                Op::NotIn => !values.iter().any(|v| same(Some(stored), v)),
                Op::Between => matches!(cmp(0), Some(Greater | Equal)) && matches!(cmp(1), Some(Less | Equal)),
                Op::NotBetween => cmp(0) == Some(Less) || cmp(1) == Some(Greater),
                // Never sent to an engine (KERVAN-E051).
                Op::Like | Op::NotLike | Op::ILike | Op::NotILike => false,
            }
        }
    }
}

/// Numbers in numeric order, before strings; strings in byte order.
fn order(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.to_string().cmp(&b.to_string()),
    }
}

/// One sort column: missing and `null` last in both directions; numbers as numbers, booleans
/// false first, text (timestamps) as text.
fn by_value(a: Option<&Value>, b: Option<&Value>, direction: crate::query::Order) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let a = a.filter(|v| !v.is_null());
    let b = b.filter(|v| !v.is_null());
    let (a, b) = match (a, b) {
        (None, None) => return Ordering::Equal,
        (None, Some(_)) => return Ordering::Greater,
        (Some(_), None) => return Ordering::Less,
        (Some(a), Some(b)) => (a, b),
    };
    let ascending = match (a, b) {
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::String(x), Value::String(y)) => x.cmp(y),
        _ => order(a, b),
    };
    match direction {
        crate::query::Order::Asc => ascending,
        crate::query::Order::Desc => ascending.reverse(),
    }
}

/// `None` when a word of the text matches no field; otherwise, per word, its best field: 2 for
/// an exact match, 1 for a near one, times the field's weight.
fn score(index: &SearchIndex, doc: &SearchDoc, wanted: &[String]) -> Option<usize> {
    if wanted.is_empty() {
        return None;
    }
    let fields: Vec<(usize, Vec<String>)> = index
        .fields
        .iter()
        .map(|c| {
            let text = doc.values.get(c.name).and_then(Value::as_str).unwrap_or("");
            (usize::from(index.weight(*c)), words(text))
        })
        .collect();
    let mut score = 0;
    for word in wanted {
        let best = fields
            .iter()
            .map(|(weight, stored)| {
                if stored.iter().any(|s| s == word) {
                    2 * weight
                } else if !index.exact && stored.iter().any(|s| close(s, word)) {
                    *weight
                } else {
                    0
                }
            })
            .max()
            .unwrap_or(0);
        if best == 0 {
            return None;
        }
        score += best;
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{Column, ColumnType, Table};

    const ID: Column = Column::new("posts", "id", ColumnType::BigInt);
    const USER: Column = Column::new("posts", "user_id", ColumnType::BigInt);
    const TITLE: Column = Column::new("posts", "title", ColumnType::Text);
    const TABLE: Table = Table::new("posts", ID, &[ID, USER, TITLE]);
    const INDEX: SearchIndex = SearchIndex::new("posts", &TABLE)
        .fields(&[TITLE])
        .keys(&[USER]);

    fn doc(id: i64, user: i64, title: &str) -> SearchDoc {
        let mut values = serde_json::Map::new();
        values.insert("title".into(), title.into());
        values.insert("user_id".into(), user.into());
        SearchDoc { id: id.into(), values }
    }

    fn query(text: &str) -> SearchQuery {
        SearchQuery { text: text.into(), equals: Vec::new(), filter: None, sort: Vec::new(), from: 0, size: 10 }
    }

    #[tokio::test]
    async fn matches_every_word_with_typos_and_filters() {
        let engine = MemoryEngine::new();
        let docs = [doc(1, 7, "Async Rust in practice"), doc(2, 8, "Rust macros"), doc(3, 7, "Gardening")];
        engine.upsert(&INDEX, &docs).await.unwrap();

        let hits = engine.search(&INDEX, &query("rust")).await.unwrap();
        assert_eq!((hits.ids, hits.total), (vec![Value::from(1), Value::from(2)], 2));
        let hits = engine.search(&INDEX, &query("rust asnyc")).await.unwrap();
        assert_eq!(hits.ids, vec![Value::from(1)], "a swap of two letters is one edit");
        let mut q = query("rust");
        q.equals.push((USER, 8.into()));
        assert_eq!(engine.search(&INDEX, &q).await.unwrap().ids, vec![Value::from(2)]);
        assert_eq!(engine.search(&INDEX, &query("*")).await.unwrap().total, 0, "no word, no match");
        let mut q = query("rust");
        let cond = |op, values: Vec<Value>| SearchFilter::Cond { column: USER, op, values };
        q.filter = Some(SearchFilter::Any(vec![cond(Op::Gt, vec![7.into()]), cond(Op::Null, vec![])]));
        assert_eq!(engine.search(&INDEX, &q).await.unwrap().ids, vec![Value::from(2)]);
        q.filter = Some(cond(Op::NotIn, vec![8.into(), 9.into()]));
        assert_eq!(engine.search(&INDEX, &q).await.unwrap().ids, vec![Value::from(1)]);

        let exact = INDEX.exact();
        assert_eq!(engine.search(&exact, &query("rsut")).await.unwrap().total, 0);
    }

    #[tokio::test]
    async fn words_match_in_any_field_and_weights_order() {
        const BODY: Column = Column::new("posts", "body", ColumnType::Text);
        const T: Table = Table::new("posts", ID, &[ID, TITLE, BODY]);
        const PLAIN: SearchIndex = SearchIndex::new("posts", &T).fields(&[TITLE, BODY]);
        let engine = MemoryEngine::new();
        let doc = |id: i64, title: &str, body: &str| {
            let mut values = serde_json::Map::new();
            values.insert("title".into(), title.into());
            values.insert("body".into(), body.into());
            SearchDoc { id: id.into(), values }
        };
        engine
            .upsert(&PLAIN, &[doc(1, "Notes", "about rust"), doc(2, "Rust", "notes")])
            .await
            .unwrap();
        let ids = |hits: SearchHits| hits.ids;
        assert_eq!(
            ids(engine.search(&PLAIN, &query("rust notes")).await.unwrap()).len(),
            2,
            "words in different fields"
        );
        let title_first = PLAIN.weights(&[(TITLE, 3)]);
        assert_eq!(ids(engine.search(&title_first, &query("rust")).await.unwrap()), [Value::from(2), Value::from(1)]);
        let body_first = PLAIN.weights(&[(BODY, 3)]);
        assert_eq!(ids(engine.search(&body_first, &query("rust")).await.unwrap()), [Value::from(1), Value::from(2)]);
    }

    #[tokio::test]
    async fn rebuild_swaps_and_down_fails() {
        let engine = MemoryEngine::new();
        engine.upsert(&INDEX, &[doc(1, 7, "old")]).await.unwrap();
        let target = engine.begin_rebuild(&INDEX).await.unwrap();
        engine
            .rebuild_upsert(&INDEX, &target, &[doc(2, 7, "new")])
            .await
            .unwrap();
        assert_eq!(engine.ids(&INDEX), vec![Value::from(1)], "searches use the old index meanwhile");
        engine.finish_rebuild(&INDEX, &target).await.unwrap();
        assert_eq!(engine.ids(&INDEX), vec![Value::from(2)]);

        engine.set_available(false);
        assert!(matches!(engine.search(&INDEX, &query("new")).await, Err(SearchError::Unavailable(_))));
    }
}
