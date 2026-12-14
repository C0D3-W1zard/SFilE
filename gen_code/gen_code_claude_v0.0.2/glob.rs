//! Tiny glob matcher: `*` matches any run of characters, `?` exactly one.
//! Matching is literal otherwise; callers lowercase both sides when they want
//! case-insensitive behaviour (the engine does).

pub fn compile(pat: &str) -> Vec<char> {
    pat.chars().collect()
}

pub fn is_match(pat: &[char], text: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while ti < t.len() {
        if pi < pat.len() && (pat[pi] == '?' || pat[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < pat.len() && pat[pi] == '*' {
        pi += 1;
    }
    pi == pat.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(p: &str, t: &str) -> bool {
        is_match(&compile(p), t)
    }

    #[test]
    fn literals_and_empty() {
        assert!(m("a.pdf", "a.pdf"));
        assert!(!m("a.pdf", "b.pdf"));
        assert!(m("", ""));
        assert!(!m("", "x"));
    }

    #[test]
    fn star() {
        assert!(m("*", "anything"));
        assert!(m("*", ""));
        assert!(m("*.pdf", "report.pdf"));
        assert!(!m("*.pdf", "report.pdfx"));
        assert!(m("l*", "lib.rs"));
        assert!(!m("l*", "alib"));
        assert!(m("*fig*", "config.toml"));
        assert!(m("a*b*c", "aXXbYYc"));
        assert!(!m("a*b*c", "aXXbYY"));
    }

    #[test]
    fn question_mark_is_one_char() {
        assert!(m("?at", "cat"));
        assert!(!m("?at", "at"));
        assert!(m("caf?", "café"));
    }
}
