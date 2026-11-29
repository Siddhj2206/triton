//! Small fuzzy matcher for launcher search: higher scores are better matches.

const PREFIX: i32 = 1000;
const WORD: i32 = 800;
const SUBSTRING: i32 = 600;
const SCATTERED: i32 = 200;
const BOUNDARY_BONUS: i32 = 30;
const ADJACENT_BONUS: i32 = 15;
const GAP_PENALTY: i32 = 2;

fn is_boundary(text: &[char], index: usize) -> bool {
    index == 0
        || !text[index - 1].is_alphanumeric()
        || (text[index - 1].is_lowercase() && text[index].is_uppercase())
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Match `needle` against `haystack`, ignoring case. Characters must appear in
/// order; a scattered match has to start a word.
pub(crate) fn score(needle: &str, haystack: &str) -> Option<i32> {
    let needle: Vec<char> = needle.chars().map(lower).collect();
    let text: Vec<char> = haystack.chars().collect();
    let folded: Vec<char> = text.iter().copied().map(lower).collect();
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > folded.len() {
        return None;
    }
    // Shorter names are closer matches for the same query.
    let length = i32::try_from(folded.len()).unwrap_or(i32::MAX).min(100);

    let mut best: Option<i32> = None;
    for (start, window) in folded.windows(needle.len()).enumerate() {
        if window != needle {
            continue;
        }
        let base = if start == 0 {
            PREFIX
        } else if is_boundary(&text, start) {
            WORD
        } else {
            SUBSTRING
        };
        best = best.max(Some(base - length));
    }
    if best.is_some() {
        return best;
    }

    let mut total = SCATTERED;
    let mut from = 0;
    let mut previous: Option<usize> = None;
    for (n, wanted) in needle.iter().enumerate() {
        let next = (from..folded.len()).find(|&i| folded[i] == *wanted)?;
        // Prefer the next word start over an earlier letter inside a word.
        let found = (from..folded.len())
            .find(|&i| folded[i] == *wanted && is_boundary(&text, i))
            .filter(|&b| {
                let mut rest = needle[n + 1..].iter();
                let mut at = b + 1;
                rest.all(|c| {
                    let hit = (at..folded.len()).find(|&i| folded[i] == *c);
                    at = hit.map_or(at, |i| i + 1);
                    hit.is_some()
                })
            })
            .filter(|_| previous.is_none_or(|p| next != p + 1))
            .unwrap_or(next);
        if n == 0 && !is_boundary(&text, found) {
            return None;
        }
        if is_boundary(&text, found) {
            total += BOUNDARY_BONUS;
        }
        match previous {
            Some(p) if p + 1 == found => total += ADJACENT_BONUS,
            Some(p) => {
                total -= GAP_PENALTY * i32::try_from(found - p - 1).unwrap_or(i32::MAX).min(20);
            }
            None => {}
        }
        previous = Some(found);
        from = found + 1;
    }
    Some(total - length)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rank<'a>(query: &str, names: &[&'a str]) -> Vec<&'a str> {
        let mut scored: Vec<(i32, &str)> = names
            .iter()
            .filter_map(|n| score(query, n).map(|s| (s, *n)))
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
        scored.into_iter().map(|(_, n)| n).collect()
    }

    #[test]
    fn prefix_beats_word_beats_inside_beats_scattered() {
        assert_eq!(
            rank(
                "fi",
                &["Configure", "Disk Files", "Files", "Font Inspector", "Mail"]
            ),
            ["Files", "Disk Files", "Configure", "Font Inspector"]
        );
    }

    #[test]
    fn initials_match_and_order_matters() {
        assert!(score("vsc", "Visual Studio Code").is_some());
        assert!(score("ff", "Firefox").is_some());
        assert_eq!(score("xof", "Firefox"), None);
        assert_eq!(score("ile", "Mail"), None);
        assert_eq!(score("longer than it", "short"), None);
    }

    #[test]
    fn a_scattered_match_must_start_a_word() {
        assert_eq!(score("rfx", "Firefox"), None);
    }
}
