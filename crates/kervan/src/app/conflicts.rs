//! Route conflicts are found before the routes reach axum, which panics on a conflict.

/// `routes`: (method, path) pairs in axum syntax. Returns one message per problem.
pub(crate) fn find_conflicts(routes: &[(String, String)]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut router = matchit::Router::new();
    let mut seen_paths: Vec<&str> = Vec::new();
    let mut seen_pairs: Vec<(&str, &str)> = Vec::new();

    for (method, path) in routes {
        if seen_pairs.contains(&(method.as_str(), path.as_str())) {
            problems.push(format!("duplicate route: {method} {path}"));
            continue;
        }
        seen_pairs.push((method, path));
        if seen_paths.contains(&path.as_str()) {
            continue; // same path, another method: fine
        }
        seen_paths.push(path);
        if let Err(e) = router.insert(path.as_str(), ()) {
            problems.push(format!("route conflict: {method} {path}: {e}"));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(m: &str, p: &str) -> (String, String) {
        (m.to_string(), p.to_string())
    }

    #[test]
    fn detects_duplicates_and_conflicts() {
        assert!(find_conflicts(&[r("GET", "/users"), r("POST", "/users"), r("GET", "/users/{id}")]).is_empty());
        assert_eq!(find_conflicts(&[r("GET", "/users"), r("GET", "/users")]).len(), 1);
        assert_eq!(find_conflicts(&[r("GET", "/users/{id}"), r("PUT", "/users/{user_id}")]).len(), 1);
        assert!(find_conflicts(&[r("GET", "/users/{id}"), r("GET", "/users/stats")]).is_empty(), "static beats param");
    }
}
