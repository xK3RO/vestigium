//! Suggests names that look like a mistyped one.

const MOST: usize = 5;

/// Gives text like ` Did you mean SCORE?`, or nothing if no name is close.
pub fn did_you_mean(names: impl IntoIterator<Item = String>, wanted: &str) -> String {
    let mut close: Vec<(usize, String)> = names
        .into_iter()
        .filter_map(|name| Some((difference(&name, wanted)?, name)))
        .collect();
    close.sort();
    close.dedup();
    close.truncate(MOST);
    let close: Vec<String> = close.into_iter().map(|(_, name)| name).collect();
    if close.is_empty() {
        return String::new();
    }
    format!(" Did you mean {}?", close.join(" or "))
}

/// How different two names are, or None if they have little in common.
fn difference(name: &str, wanted: &str) -> Option<usize> {
    // `cart::checkout` is easy to write as `checkout`
    let last = name.rsplit("::").next().unwrap_or(name);
    let changes = edits(&name.to_lowercase(), &wanted.to_lowercase())
        .min(edits(&last.to_lowercase(), &wanted.to_lowercase()));
    let allowed = 1 + wanted.len() / 5;
    (changes <= allowed).then_some(changes)
}

/// The fewest letters to add, remove or replace (Levenshtein distance).
fn edits(from: &str, to: &str) -> usize {
    let to: Vec<char> = to.chars().collect();
    let mut row: Vec<usize> = (0..=to.len()).collect();
    for (i, a) in from.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, b) in to.iter().enumerate() {
            let replace = diagonal + usize::from(a != *b);
            diagonal = row[j + 1];
            row[j + 1] = replace.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[to.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_edits() {
        for (from, to, expected) in [
            ("", "", 0),
            ("abc", "", 3),
            ("total", "totl", 1),
            ("kitten", "sitting", 3),
        ] {
            assert_eq!(edits(from, to), expected, "{from} {to}");
            assert_eq!(edits(to, from), expected, "{to} {from}");
        }
    }

    #[test]
    fn suggests_only_close_names() {
        let suggest = |wanted| {
            let names = ["SHOP", "cart::checkout", "cart::take_discount", "SHOP"];
            did_you_mean(names.map(String::from), wanted)
        };
        assert_eq!(suggest("shop"), " Did you mean SHOP?");
        assert_eq!(suggest("checkout"), " Did you mean cart::checkout?");
        assert_eq!(suggest("cart::chekout"), " Did you mean cart::checkout?");
        assert_eq!(suggest("balance"), "");
    }
}
