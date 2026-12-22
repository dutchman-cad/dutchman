// Shared by the CLI unit and subprocess contract tests.
pub fn documented_exit_codes() -> std::collections::BTreeMap<u8, &'static str> {
    let docs = include_str!("../../../../docs/command-line.md");
    let section = docs.split("| Exit | Meaning |").nth(1).unwrap();
    let section = section.split("\n## ").next().unwrap();
    let mut codes = std::collections::BTreeMap::new();
    for line in section.lines().filter(|line| line.starts_with('|')) {
        let mut cells = line.split('|').skip(1).map(str::trim);
        if let Ok(code) = cells.next().unwrap().parse::<u8>() {
            let meaning = cells.next().unwrap();
            assert!(!meaning.is_empty(), "exit {code} needs a meaning");
            assert!(
                codes.insert(code, meaning).is_none(),
                "duplicate exit {code}"
            );
        }
    }
    assert!(!codes.is_empty(), "exit-code table was not found");
    codes
}
