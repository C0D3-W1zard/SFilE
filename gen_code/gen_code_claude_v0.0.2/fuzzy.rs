//! Small fuzzy matcher for name search: case-insensitive subsequence match,
//! rewarding consecutive runs and word starts, mildly preferring short names.
//! Greedy leftmost matching, which is not optimal for scoring; good enough for
//! the prototype and replaceable behind this one function.

pub fn score(query: &str, cand: &str) -> Option<i32> {
    let q: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if q.is_empty() {
        return Some(0);
    }
    let c: Vec<char> = cand.chars().collect();
    let (mut qi, mut s) = (0usize, 0i32);
    let mut prev: Option<usize> = None;
    for (i, &ch) in c.iter().enumerate() {
        if qi == q.len() {
            break;
        }
        if ch.to_lowercase().next() == Some(q[qi]) {
            s += 10;
            if prev.map_or(false, |p| p + 1 == i) {
                s += 15;
            }
            if i == 0 || !c[i - 1].is_alphanumeric() {
                s += 8;
            }
            prev = Some(i);
            qi += 1;
        } else if prev.is_some() {
            s -= 1;
        }
    }
    (qi == q.len()).then(|| s - c.len() as i32 / 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subsequence_matches_and_misses() {
        assert!(score("rprt", "report.pdf").is_some());
        assert!(score("xyz", "report.pdf").is_none());
        assert_eq!(score("", "anything"), Some(0));
    }

    #[test]
    fn case_insensitive() {
        assert!(score("REP", "report.pdf").is_some());
        assert!(score("rep", "REPORT.PDF").is_some());
    }

    #[test]
    fn consecutive_and_word_start_rank_higher() {
        assert!(score("rep", "report.pdf") > score("rep", "a_random_epub.txt"));
    }
}
