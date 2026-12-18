//! Player sessions from the sampled lists of online players.

use std::collections::BTreeSet;

/// Who came and who went between two samples.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Diff {
    pub joined: Vec<String>,
    pub left: Vec<String>,
}

/// Compares the players with an open session (`open`) with the players
/// online now. Both are treated as sets; the result is sorted.
pub fn diff(open: &[String], online: &[String]) -> Diff {
    let open: BTreeSet<&String> = open.iter().collect();
    let online: BTreeSet<&String> = online.iter().collect();
    Diff {
        joined: online.difference(&open).map(|n| (*n).clone()).collect(),
        left: open.difference(&online).map(|n| (*n).clone()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn joins_and_leaves() {
        let d = diff(&names(&["Alex", "Steve"]), &names(&["Steve", "Zoe", "Bob"]));
        assert_eq!(d.joined, names(&["Bob", "Zoe"]));
        assert_eq!(d.left, names(&["Alex"]));
    }

    #[test]
    fn nothing_changed() {
        assert_eq!(diff(&names(&["A1x"]), &names(&["A1x"])), Diff::default());
        assert_eq!(diff(&[], &[]), Diff::default());
    }

    #[test]
    fn duplicates_count_once() {
        let d = diff(&names(&["Alex", "Alex"]), &names(&["Zoe", "Zoe"]));
        assert_eq!(d.joined, names(&["Zoe"]));
        assert_eq!(d.left, names(&["Alex"]));
    }

    #[test]
    fn everybody_leaves() {
        let d = diff(&names(&["Alex", "Zoe"]), &[]);
        assert!(d.joined.is_empty());
        assert_eq!(d.left, names(&["Alex", "Zoe"]));
    }
}
