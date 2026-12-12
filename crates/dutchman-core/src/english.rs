//! English presentation of lists. Translated text uses the locale's own list rules.

/// The word before the final item in an English list.
#[derive(Clone, Copy, Debug)]
pub enum Conjunction {
    And,
    Or,
}

/// Join an English list, using a serial comma for three or more items.
pub fn join_list<S: AsRef<str>>(items: &[S], conjunction: Conjunction) -> String {
    let word = match conjunction {
        Conjunction::And => "and",
        Conjunction::Or => "or",
    };
    match items {
        [] => String::new(),
        [one] => one.as_ref().to_owned(),
        [first, last] => format!("{} {word} {}", first.as_ref(), last.as_ref()),
        [rest @ .., last] => {
            let prefix = rest
                .iter()
                .map(AsRef::as_ref)
                .collect::<Vec<_>>()
                .join(", ");
            format!("{prefix}, {word} {}", last.as_ref())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_lists() {
        for (conjunction, word) in [(Conjunction::And, "and"), (Conjunction::Or, "or")] {
            assert_eq!(join_list::<&str>(&[], conjunction), "");
            assert_eq!(join_list(&["a"], conjunction), "a");
            assert_eq!(join_list(&["a", "b"], conjunction), format!("a {word} b"));
            assert_eq!(
                join_list(&["a", "b", "c"], conjunction),
                format!("a, b, {word} c")
            );
            assert_eq!(
                join_list(&["a", "b", "c", "d"], conjunction),
                format!("a, b, c, {word} d")
            );
        }
    }
}
