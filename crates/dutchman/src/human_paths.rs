//! Shorten home paths only in human-readable output. JSON keeps usable local paths.

/// Replace the current home directory with `~`, including paths embedded in notes.
pub fn text(value: &str) -> String {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    match home.and_then(|home| home.into_string().ok()) {
        Some(home) => shorten(value, &home),
        None => value.to_owned(),
    }
}

fn shorten(value: &str, home: &str) -> String {
    let home = home.trim_end_matches(['/', '\\']);
    if home.is_empty() {
        return value.to_owned();
    }
    let mut out = String::new();
    let mut offset = 0;
    for (start, _) in value.match_indices(home) {
        let end = start + home.len();
        let before = value.get(..start).and_then(|s| s.chars().next_back());
        let after = value.get(end..).and_then(|s| s.chars().next());
        let boundary = |c: char| c.is_whitespace() || "\"'`()[]{}:,;".contains(c);
        if before.is_none_or(boundary)
            && after.is_none_or(|c| c == '/' || c == '\\' || boundary(c))
        {
            if let Some(prefix) = value.get(offset..start) {
                out.push_str(prefix);
            }
            out.push('~');
            offset = end;
        }
    }
    if let Some(rest) = value.get(offset..) {
        out.push_str(rest);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::shorten;

    #[test]
    fn shorten_home_paths_at_boundaries() {
        let home = "/synthetic/home/person";
        assert_eq!(
            shorten("/synthetic/home/person/a -> /synthetic/home/person/b", home),
            "~/a -> ~/b"
        );
        assert_eq!(shorten("relative/a", home), "relative/a");
        for other in [
            "/synthetic/home/person-other/a",
            "/other/synthetic/home/person/a",
        ] {
            assert_eq!(shorten(other, home), other);
        }
        assert_eq!(shorten(home, home), "~");
        assert_eq!(
            shorten("C:\\Users\\person\\a", "C:\\Users\\person"),
            "~\\a"
        );
    }
}
