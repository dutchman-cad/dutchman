//! Fails when the server has a route that `docs/web.md` does not list with its method.
#![allow(clippy::unwrap_used)]

const SOURCE: &str = include_str!("../../src/lib.rs");
const DOCS: &str = include_str!("../../../../docs/web.md");

/// Every `.route("<path>", <method>(` in the router, as `METHOD path` in the docs' notation.
fn routes() -> Vec<String> {
    let router = SOURCE.split("pub fn router").nth(1).unwrap();
    let router = router.split("pub fn base_path").next().unwrap();
    let mut found = Vec::new();
    for part in router.split(".route(").skip(1) {
        let path = part.split(',').next().unwrap().trim();
        let path = path
            .strip_prefix("&at(")
            .and_then(|p| p.strip_suffix(')'))
            .unwrap_or(path);
        let Some(path) = path.strip_prefix('"').and_then(|p| p.strip_suffix('"')) else {
            continue;
        };
        let rest = part.split(',').nth(1).unwrap_or("").trim();
        let method = if rest.starts_with("get(") {
            "GET"
        } else if rest.starts_with("post(") {
            "POST"
        } else {
            continue;
        };
        let path = path.replace("{*path}", "<path>").replace("{job}", "<job>");
        found.push(format!("{method} {path}"));
    }
    found
}

#[test]
fn every_route_is_documented_with_its_method() {
    let routes = routes();
    assert!(routes.len() >= 8, "found only {routes:?}");
    let missing: Vec<&String> = routes
        .iter()
        .filter(|route| !DOCS.contains(&format!("`{route}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/web.md does not list these routes as `METHOD path`: {missing:?}"
    );
}
