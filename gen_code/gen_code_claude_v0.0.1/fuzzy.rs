//! Small fuzzy matcher for basic name search: case-insensitive subsequence
//! match, rewarding consecutive runs and word starts, mildly preferring short
//! names. Greedy leftmost matching, which is not optimal for scoring; good
//! enough for the prototype and replaceable behind this one function.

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

/// Best `k` matches as (id, score), highest score first, ties by id.
pub fn top<'a>(query: &str, items: impl Iterator<Item = (u32, &'a str)>, k: usize) -> Vec<(u32, i32)> {
    let mut hits: Vec<(u32, i32)> = items.filter_map(|(id, n)| score(query, n).map(|s| (id, s))).collect();
    hits.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    hits.truncate(k);
    hits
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
        let names = ["a_random_epub.txt", "report.pdf"];
        let hits = top("rep", names.iter().enumerate().map(|(i, n)| (i as u32, *n)), 10);
        assert_eq!(hits[0].0, 1);
    }

    #[test]
    fn top_truncates() {
        let names = ["aa", "ab", "ac", "ad"];
        let hits = top("a", names.iter().enumerate().map(|(i, n)| (i as u32, *n)), 2);
        assert_eq!(hits.len(), 2);
    }
}