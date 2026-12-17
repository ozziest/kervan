//! The text rules shared by `MemoryEngine` and highlighting: what a word is, and when two
//! words are close enough to match with typo tolerance.

/// Lowercased words: runs of letters and digits.
pub(crate) fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// OpenSearch's `fuzziness: AUTO`: 0 edits up to 2 letters, 1 up to 5, else 2.
pub(crate) fn close(a: &str, b: &str) -> bool {
    let allowed = match b.chars().count() {
        0..=2 => 0,
        3..=5 => 1,
        _ => 2,
    };
    allowed > 0 && distance(a, b) <= allowed
}

/// Edit distance in characters, a swap of two neighbours counting as one edit (OpenSearch's
/// default `fuzzy_transpositions`).
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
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
