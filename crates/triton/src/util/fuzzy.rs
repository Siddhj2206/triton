//! How well a query matches a name, in tiers; usage decides within them.

const EXACT: i32 = 10_000;
const PREFIX: i32 = 5_000;
const WORD: i32 = 3_000;
const SUBSTRING: i32 = 1_500;
const SCATTERED: i32 = 100;
const EXTRA_WORD: i32 = 700;
const EXTRA_SUBSTRING: i32 = 400;

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || "-_.;".contains(c))
}

/// Letters in order from the first one on, so "ffx" finds Firefox.
fn scattered(query: &str, name: &str) -> bool {
    let mut letters = name.chars();
    query.chars().count() >= 2
        && name.chars().next() == query.chars().next()
        && query.chars().all(|wanted| letters.any(|c| c == wanted))
}

/// Match `query` against a `name` and its less important `extra` words,
/// ignoring case. Higher is better; an empty query matches everything.
pub(crate) fn score(query: &str, name: &str, extra: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(1);
    }
    let query = query.to_lowercase();
    let name = name.to_lowercase();
    let extra = extra.to_lowercase();
    [
        (name == query, EXACT),
        (name.starts_with(&query), PREFIX),
        (words(&name).any(|w| w.starts_with(&query)), WORD),
        (name.contains(&query), SUBSTRING),
        (words(&extra).any(|w| w.starts_with(&query)), EXTRA_WORD),
        (extra.contains(&query), EXTRA_SUBSTRING),
        (scattered(&query, &name), SCATTERED),
    ]
    .into_iter()
    .find_map(|(hit, score)| hit.then_some(score))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers_run_from_exact_to_scattered() {
        let name = |q| score(q, "Disk Files", "storage manager");
        assert_eq!(name("disk files"), Some(EXACT));
        assert_eq!(name("dis"), Some(PREFIX));
        assert_eq!(name("fil"), Some(WORD));
        assert_eq!(name("isk"), Some(SUBSTRING));
        assert_eq!(name("man"), Some(EXTRA_WORD));
        assert_eq!(name("rage"), Some(EXTRA_SUBSTRING));
        assert_eq!(name("dkf"), Some(SCATTERED));
        assert_eq!(name("kfl"), None);
        assert_eq!(name(""), Some(1));
    }
}
