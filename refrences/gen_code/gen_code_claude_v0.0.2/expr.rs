//! Set expression language.
//!
//! Operators: `&` intersect, `|` union, `-` subtract, parentheses for grouping.
//! `&` binds tighter than `|` and `-`; those two are equal and left-associative.
//! Always pass an expression to the shell as ONE quoted argument.
//!
//! Terms (told apart by shape, lowercased, case-insensitive):
//!   .ext         extension set          .jpg
//!   key:value    named set or predicate y:2007  dir:photos  type:images
//!   name:glob    file-name glob         name:b*     name:"my file*"
//!   glob         bare word with * or ?  l*  *fig*
//!   word         set name or alias      images  img  (in `f` mode: fuzzy)
//!   "quoted"     exact set name with spaces
//! A hyphen inside a word is part of the word (`git/repo-x`); `-` is the
//! subtract operator only where a new token starts, so `a - b` and `a -b` work.

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// Exact set name (`.ext`, `key:value`, or a quoted name).
    Set(String),
    /// Bare word: an exact set/alias, or a fuzzy term in find mode.
    Word(String),
    /// File-name glob (`name:pat` or a bare token containing `*` / `?`).
    Glob(String),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Sub(Box<Expr>, Box<Expr>),
}

#[derive(Debug, PartialEq)]
enum Tok {
    Leaf(Expr),
    And,
    Or,
    Sub,
    Open,
    Close,
}

fn classify(tok: &str) -> Result<Expr, String> {
    if let Some(i) = tok.find(':') {
        let (key, val) = (&tok[..i], &tok[i + 1..]);
        if key.is_empty() || val.is_empty() {
            return Err(format!("incomplete term: {tok}"));
        }
        return Ok(if key == "name" { Expr::Glob(val.to_string()) } else { Expr::Set(tok.to_string()) });
    }
    if tok.starts_with('.') && tok.len() > 1 {
        return Ok(Expr::Set(tok.to_string()));
    }
    if tok.contains('*') || tok.contains('?') {
        return Ok(Expr::Glob(tok.to_string()));
    }
    Ok(Expr::Word(tok.to_string()))
}

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let mut it = s.chars().peekable();
    while let Some(&c) = it.peek() {
        match c {
            _ if c.is_whitespace() => {
                it.next();
            }
            '&' => {
                out.push(Tok::And);
                it.next();
            }
            '|' => {
                out.push(Tok::Or);
                it.next();
            }
            '-' => {
                out.push(Tok::Sub);
                it.next();
            }
            '(' => {
                out.push(Tok::Open);
                it.next();
            }
            ')' => {
                out.push(Tok::Close);
                it.next();
            }
            '"' | '\'' => {
                it.next();
                let mut text = String::new();
                let mut closed = false;
                for e in it.by_ref() {
                    if e == c {
                        closed = true;
                        break;
                    }
                    text.push(e);
                }
                if !closed {
                    return Err("unterminated quote".into());
                }
                out.push(Tok::Leaf(Expr::Set(text.to_lowercase())));
            }
            _ => {
                let mut tok = String::new();
                while let Some(&d) = it.peek() {
                    if d.is_whitespace() || matches!(d, '&' | '|' | '(' | ')') {
                        break;
                    }
                    if d == '"' || d == '\'' {
                        if !tok.ends_with(':') {
                            break; // a quote elsewhere starts a new token
                        }
                        it.next();
                        let mut closed = false;
                        for e in it.by_ref() {
                            if e == d {
                                closed = true;
                                break;
                            }
                            tok.push(e);
                        }
                        if !closed {
                            return Err("unterminated quote".into());
                        }
                        break;
                    }
                    tok.push(d);
                    it.next();
                }
                out.push(Tok::Leaf(classify(&tok.to_lowercase())?));
            }
        }
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn expr(&mut self) -> Result<Expr, String> {
        let mut left = self.term()?;
        loop {
            let is_or = match self.toks.get(self.pos) {
                Some(Tok::Or) => true,
                Some(Tok::Sub) => false,
                _ => break,
            };
            self.pos += 1;
            let right = self.term()?;
            left = if is_or {
                Expr::Or(Box::new(left), Box::new(right))
            } else {
                Expr::Sub(Box::new(left), Box::new(right))
            };
        }
        Ok(left)
    }

    fn term(&mut self) -> Result<Expr, String> {
        let mut left = self.factor()?;
        while matches!(self.toks.get(self.pos), Some(Tok::And)) {
            self.pos += 1;
            let right = self.factor()?;
            left = Expr::And(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn factor(&mut self) -> Result<Expr, String> {
        match self.toks.get(self.pos) {
            Some(Tok::Leaf(e)) => {
                let e = e.clone();
                self.pos += 1;
                Ok(e)
            }
            Some(Tok::Open) => {
                self.pos += 1;
                let e = self.expr()?;
                match self.toks.get(self.pos) {
                    Some(Tok::Close) => {
                        self.pos += 1;
                        Ok(e)
                    }
                    _ => Err("expected ')'".into()),
                }
            }
            Some(_) => Err("unexpected operator or ')'".into()),
            None => Err("unexpected end of expression".into()),
        }
    }
}

pub fn parse(s: &str) -> Result<Expr, String> {
    let toks = lex(s)?;
    if toks.is_empty() {
        return Err("empty expression".into());
    }
    let mut p = Parser { toks, pos: 0 };
    let e = p.expr()?;
    if p.pos != p.toks.len() {
        return Err("unexpected token after expression".into());
    }
    Ok(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Expr {
        Expr::Word(s.into())
    }
    fn set(s: &str) -> Expr {
        Expr::Set(s.into())
    }
    fn glob(s: &str) -> Expr {
        Expr::Glob(s.into())
    }
    fn b(e: Expr) -> Box<Expr> {
        Box::new(e)
    }

    #[test]
    fn and_binds_tighter_than_or() {
        assert_eq!(
            parse("a & b | c").unwrap(),
            Expr::Or(b(Expr::And(b(w("a")), b(w("b")))), b(w("c")))
        );
    }

    #[test]
    fn or_and_sub_are_left_associative() {
        assert_eq!(
            parse("a | b - c").unwrap(),
            Expr::Sub(b(Expr::Or(b(w("a")), b(w("b")))), b(w("c")))
        );
    }

    #[test]
    fn parentheses_group() {
        assert_eq!(
            parse("a & (b | c)").unwrap(),
            Expr::And(b(w("a")), b(Expr::Or(b(w("b")), b(w("c")))))
        );
    }

    #[test]
    fn hyphens_inside_words_are_kept() {
        assert_eq!(
            parse("git/repo-x & img").unwrap(),
            Expr::And(b(w("git/repo-x")), b(w("img")))
        );
    }

    #[test]
    fn subtract_at_token_start() {
        let want = Expr::Sub(b(w("a")), b(w("b")));
        assert_eq!(parse("a - b").unwrap(), want);
        assert_eq!(parse("a -b").unwrap(), want);
    }

    #[test]
    fn term_kinds() {
        assert_eq!(parse(".jpg").unwrap(), set(".jpg"));
        assert_eq!(parse("Y:2007").unwrap(), set("y:2007"));
        assert_eq!(parse("dir:photos/trip").unwrap(), set("dir:photos/trip"));
        assert_eq!(parse("name:b*").unwrap(), glob("b*"));
        assert_eq!(parse("l*").unwrap(), glob("l*"));
        assert_eq!(parse("*fig*").unwrap(), glob("*fig*"));
        assert_eq!(parse("fig").unwrap(), w("fig"));
    }

    #[test]
    fn quoting() {
        assert_eq!(parse("\"My Set\"").unwrap(), set("my set"));
        assert_eq!(parse("name:\"my file*\"").unwrap(), glob("my file*"));
        assert_eq!(parse("dir:\"my photos\"").unwrap(), set("dir:my photos"));
    }

    #[test]
    fn the_agreed_examples_parse() {
        assert_eq!(
            parse(".jpg & name:b*").unwrap(),
            Expr::And(b(set(".jpg")), b(glob("b*")))
        );
        let e = parse("(.img | .pdf) & y:2007 & l* & *fig*").unwrap();
        assert!(matches!(e, Expr::And(..)));
    }

    #[test]
    fn errors() {
        for bad in ["", "a &", "(a", "a b", "& a", ")", "\"open", "name:", ":x", "y:\"open"] {
            assert!(parse(bad).is_err(), "should fail: {bad:?}");
        }
    }
}
