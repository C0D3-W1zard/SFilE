//! Set engine. One mechanism for every kind of set:
//!
//!     members(S) = (source(S) ∪ pinned(S)) − excluded(S)
//!
//! `source` is either a provider-supplied bitmap or an expression over other
//! sets. QSets are just query results that are never stored; an LSet is a named
//! set that is kept. Pins and exclusions survive redefining the source, which
//! is what lets a user remove a file from an auto-set without it coming back.
//!
//! Two evaluation modes share one evaluator:
//! - exact (`query`): a bare word must be a set name or alias;
//! - find (`find`): a bare word is fuzzy. It means "the set with this name, if
//!   there is one; otherwise every set whose name contains the word, plus every
//!   file whose name fuzzy-matches". Terms that are plain sets are evaluated
//!   first and narrow the scope, so fuzzy name matching only looks at the files
//!   that are left.

use crate::expr::{parse, Expr};
use crate::{fuzzy, glob};
use roaring::RoaringBitmap;
use std::collections::HashMap;
use std::fmt;

#[derive(Debug, PartialEq)]
pub enum Error {
    Parse(String),
    UnknownSet(String),
    Cycle(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Parse(m) => write!(f, "parse error: {m}"),
            Error::UnknownSet(n) => write!(f, "unknown set: {n}"),
            Error::Cycle(n) => write!(f, "set definitions form a cycle at: {n}"),
        }
    }
}

pub enum Source {
    Empty,
    Expr(Expr),
    Bitmap(RoaringBitmap),
}

pub struct SetDef {
    pub source: Source,
    pub pinned: RoaringBitmap,
    pub excluded: RoaringBitmap,
}

impl SetDef {
    fn new(source: Source) -> Self {
        SetDef { source, pinned: RoaringBitmap::new(), excluded: RoaringBitmap::new() }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Exact,
    Find,
}

/// Result of a find: the matching items and the fuzzy words used (for ranking).
pub struct Found {
    pub hits: RoaringBitmap,
    pub words: Vec<String>,
}

#[derive(Default)]
pub struct Engine {
    sets: HashMap<String, SetDef>,
    aliases: HashMap<String, String>,
    /// Lowercased file name per item id, for globs and fuzzy name matching.
    names: Vec<String>,
}

fn has_word(e: &Expr) -> bool {
    match e {
        Expr::Word(_) => true,
        Expr::And(a, b) | Expr::Or(a, b) | Expr::Sub(a, b) => has_word(a) || has_word(b),
        _ => false,
    }
}

fn collect_words(e: &Expr, out: &mut Vec<String>) {
    match e {
        Expr::Word(w) => out.push(w.clone()),
        Expr::And(a, b) | Expr::Or(a, b) | Expr::Sub(a, b) => {
            collect_words(a, out);
            collect_words(b, out);
        }
        _ => {}
    }
}

impl Engine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a set or replace its source, keeping its pins and exclusions.
    pub fn define(&mut self, name: &str, src: Source) {
        match self.sets.get_mut(&name.to_lowercase()) {
            Some(def) => def.source = src,
            None => {
                self.sets.insert(name.to_lowercase(), SetDef::new(src));
            }
        }
    }

    pub fn define_query(&mut self, name: &str, expr: &str) -> Result<(), Error> {
        let e = parse(expr).map_err(Error::Parse)?;
        self.define(name, Source::Expr(e));
        Ok(())
    }

    pub fn alias(&mut self, alias: &str, target: &str) {
        self.aliases.insert(alias.to_lowercase(), target.to_lowercase());
    }

    pub fn has(&self, name: &str) -> bool {
        self.resolve(name).is_some()
    }

    pub fn names(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self.sets.keys().map(String::as_str).collect();
        v.sort_unstable();
        v
    }

    /// File names (any case) by item id; stored lowercased.
    pub fn set_names(&mut self, names: Vec<String>) {
        self.names = names.into_iter().map(|n| n.to_lowercase()).collect();
    }

    pub fn name(&self, id: u32) -> Option<&str> {
        self.names.get(id as usize).map(String::as_str)
    }

    /// Every set with its computed members, sorted by name (for the cache).
    pub fn export_sets(&self) -> Vec<(String, RoaringBitmap)> {
        self.names()
            .into_iter()
            .filter_map(|n| self.members(n).ok().map(|m| (n.to_string(), m)))
            .collect()
    }

    pub fn export_aliases(&self) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> =
            self.aliases.iter().map(|(a, t)| (a.clone(), t.clone())).collect();
        v.sort_unstable();
        v
    }

    /// Pinning an item also lifts any exclusion of it.
    pub fn pin(&mut self, set: &str, id: u32) -> Result<(), Error> {
        let def = self.def_mut(set)?;
        def.excluded.remove(id);
        def.pinned.insert(id);
        Ok(())
    }

    /// Excluding an item also removes any pin of it.
    pub fn exclude(&mut self, set: &str, id: u32) -> Result<(), Error> {
        let def = self.def_mut(set)?;
        def.pinned.remove(id);
        def.excluded.insert(id);
        Ok(())
    }

    pub fn members(&self, name: &str) -> Result<RoaringBitmap, Error> {
        self.members_of(name, &mut Vec::new())
    }

    /// Exact evaluation: bare words must be set names or aliases.
    pub fn query(&self, expr: &str) -> Result<RoaringBitmap, Error> {
        let e = parse(expr).map_err(Error::Parse)?;
        self.eval(&e, None, Mode::Exact, &mut Vec::new())
    }

    /// Find evaluation: bare words are fuzzy (see the module docs).
    pub fn find(&self, expr: &str) -> Result<Found, Error> {
        let e = parse(expr).map_err(Error::Parse)?;
        let hits = self.eval(&e, None, Mode::Find, &mut Vec::new())?;
        let mut words = Vec::new();
        collect_words(&e, &mut words);
        Ok(Found { hits, words })
    }

    /// Which sets a bare word resolves to in find mode: the exact set or
    /// alias if there is one, otherwise every set whose name contains it.
    pub fn explain_word(&self, word: &str) -> Vec<String> {
        match self.resolve(word) {
            Some(k) => vec![k.to_string()],
            None => self.soft_sets(word).into_iter().map(str::to_string).collect(),
        }
    }

    fn resolve(&self, name: &str) -> Option<&str> {
        let n = name.to_lowercase();
        if let Some((k, _)) = self.sets.get_key_value(&n) {
            return Some(k.as_str());
        }
        let target = self.aliases.get(&n)?;
        self.sets.get_key_value(target).map(|(k, _)| k.as_str())
    }

    fn def_mut(&mut self, name: &str) -> Result<&mut SetDef, Error> {
        let key = self
            .resolve(name)
            .map(str::to_string)
            .ok_or_else(|| Error::UnknownSet(name.to_string()))?;
        Ok(self.sets.get_mut(&key).expect("resolved key exists"))
    }

    /// Sets whose name (the part after `key:` if there is one) contains `word`.
    fn soft_sets(&self, word: &str) -> Vec<&str> {
        let w = word.to_lowercase();
        let mut v: Vec<&str> = self
            .sets
            .keys()
            .map(String::as_str)
            .filter(|k| k.split_once(':').map_or(*k, |(_, val)| val).contains(&w))
            .collect();
        v.sort_unstable();
        v
    }

    fn members_of(&self, name: &str, stack: &mut Vec<String>) -> Result<RoaringBitmap, Error> {
        let key = self.resolve(name).ok_or_else(|| Error::UnknownSet(name.to_string()))?;
        if stack.iter().any(|s| s == key) {
            return Err(Error::Cycle(key.to_string()));
        }
        let def = &self.sets[key];
        stack.push(key.to_string());
        let mut out = match &def.source {
            Source::Empty => RoaringBitmap::new(),
            // stored definitions are always exact, whatever mode the caller is in
            Source::Expr(e) => self.eval(e, None, Mode::Exact, stack)?,
            Source::Bitmap(b) => b.clone(),
        };
        stack.pop();
        out |= &def.pinned;
        out -= &def.excluded;
        Ok(out)
    }

    fn glob(&self, pat: &str, scope: Option<&RoaringBitmap>) -> RoaringBitmap {
        let pat = glob::compile(pat);
        let mut out = RoaringBitmap::new();
        match scope {
            Some(s) => {
                for id in s.iter() {
                    if self.names.get(id as usize).map_or(false, |n| glob::is_match(&pat, n)) {
                        out.insert(id);
                    }
                }
            }
            None => {
                for (i, n) in self.names.iter().enumerate() {
                    if glob::is_match(&pat, n) {
                        out.insert(i as u32);
                    }
                }
            }
        }
        out
    }

    fn find_word(
        &self,
        word: &str,
        scope: Option<&RoaringBitmap>,
        stack: &mut Vec<String>,
    ) -> Result<RoaringBitmap, Error> {
        if self.resolve(word).is_some() {
            return self.members_of(word, stack);
        }
        let mut out = RoaringBitmap::new();
        for key in self.soft_sets(word) {
            out |= self.members_of(key, stack)?;
        }
        let matches = |id: u32| {
            self.names.get(id as usize).map_or(false, |n| fuzzy::score(word, n).is_some())
        };
        match scope {
            Some(s) => {
                for id in s.iter() {
                    if matches(id) {
                        out.insert(id);
                    }
                }
            }
            None => {
                for id in 0..self.names.len() as u32 {
                    if matches(id) {
                        out.insert(id);
                    }
                }
            }
        }
        Ok(out)
    }

    fn eval(
        &self,
        e: &Expr,
        scope: Option<&RoaringBitmap>,
        mode: Mode,
        stack: &mut Vec<String>,
    ) -> Result<RoaringBitmap, Error> {
        let out = match e {
            Expr::Set(n) => self.members_of(n, stack)?,
            Expr::Word(w) => match mode {
                Mode::Exact => self.members_of(w, stack)?,
                Mode::Find => self.find_word(w, scope, stack)?,
            },
            Expr::Glob(p) => self.glob(p, scope),
            Expr::And(a, b) => {
                // Evaluate the side without fuzzy words first, so fuzzy matching
                // only has to look at what that side left.
                let (first, second) =
                    if mode == Mode::Find && has_word(a) && !has_word(b) { (b, a) } else { (a, b) };
                let x = self.eval(first, scope, mode, stack)?;
                let y = self.eval(second, Some(&x), mode, stack)?;
                x & y
            }
            Expr::Or(a, b) => self.eval(a, scope, mode, stack)? | self.eval(b, scope, mode, stack)?,
            Expr::Sub(a, b) => {
                let x = self.eval(a, scope, mode, stack)?;
                let y = self.eval(b, Some(&x), mode, stack)?;
                x - y
            }
        };
        Ok(match scope {
            Some(s) => out & s,
            None => out,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bm(v: &[u32]) -> RoaringBitmap {
        v.iter().copied().collect()
    }
    fn ids(b: RoaringBitmap) -> Vec<u32> {
        b.iter().collect()
    }
    fn engine() -> Engine {
        let mut e = Engine::new();
        e.define("images", Source::Bitmap(bm(&[1, 2, 3, 4])));
        e.define("y2003", Source::Bitmap(bm(&[2, 3, 9])));
        e.define("family", Source::Bitmap(bm(&[3, 4])));
        e
    }

    #[test]
    fn intersection() {
        assert_eq!(ids(engine().query("images & y2003").unwrap()), vec![2, 3]);
    }

    #[test]
    fn union_and_subtract() {
        assert_eq!(ids(engine().query("images | y2003 - family").unwrap()), vec![1, 2, 9]);
    }

    #[test]
    fn pins_add_and_exclusions_remove() {
        let mut e = engine();
        e.pin("family", 9).unwrap();
        e.exclude("family", 3).unwrap();
        assert_eq!(ids(e.members("family").unwrap()), vec![4, 9]);
    }

    #[test]
    fn pin_and_exclude_override_each_other() {
        let mut e = engine();
        e.exclude("family", 3).unwrap();
        e.pin("family", 3).unwrap();
        assert!(e.members("family").unwrap().contains(3));
        e.exclude("family", 3).unwrap();
        assert!(!e.members("family").unwrap().contains(3));
    }

    #[test]
    fn exclusions_survive_redefinition() {
        let mut e = engine();
        e.exclude("images", 1).unwrap();
        e.define("images", Source::Bitmap(bm(&[1, 2, 5])));
        assert_eq!(ids(e.members("images").unwrap()), vec![2, 5]);
    }

    #[test]
    fn sets_contain_sets() {
        let mut e = engine();
        e.define_query("memories", "images & y2003").unwrap();
        e.define_query("keepers", "memories | family").unwrap();
        assert_eq!(ids(e.members("keepers").unwrap()), vec![2, 3, 4]);
    }

    #[test]
    fn cycles_are_detected_not_followed() {
        let mut e = Engine::new();
        e.define_query("a", "b").unwrap();
        e.define_query("b", "a").unwrap();
        assert_eq!(e.members("a"), Err(Error::Cycle("a".into())));
    }

    #[test]
    fn aliases_and_case() {
        let mut e = engine();
        e.alias("img", "images");
        assert_eq!(ids(e.query("IMG & y2003").unwrap()), vec![2, 3]);
    }

    #[test]
    fn unknown_set_is_an_error() {
        assert_eq!(engine().query("nope"), Err(Error::UnknownSet("nope".into())));
    }

    // ---- find mode and globs -------------------------------------------

    fn find_engine() -> Engine {
        let mut e = Engine::new();
        e.set_names(
            ["Report.pdf", "figure1.png", "config.toml", "notes.txt", "l_fig.pdf"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
        );
        e.define(".pdf", Source::Bitmap(bm(&[0, 4])));
        e.define(".png", Source::Bitmap(bm(&[1])));
        e.define("y:2007", Source::Bitmap(bm(&[0, 1, 4])));
        e.define("docs", Source::Bitmap(bm(&[0, 3, 4])));
        e.define("dir:figures", Source::Bitmap(bm(&[1, 4])));
        e
    }

    #[test]
    fn globs_match_names_case_insensitively() {
        let e = find_engine();
        assert_eq!(ids(e.query("name:*.pdf").unwrap()), vec![0, 4]);
        assert_eq!(ids(e.query("l*").unwrap()), vec![4]);
        assert_eq!(ids(e.query("name:report.pdf").unwrap()), vec![0]);
        assert_eq!(ids(e.query("*fig*").unwrap()), vec![1, 2, 4]);
    }

    #[test]
    fn the_agreed_example_shape_works() {
        let e = find_engine();
        assert_eq!(ids(e.query("(.png | .pdf) & y:2007 & *fig*").unwrap()), vec![1, 4]);
        assert_eq!(ids(e.query("(.png | .pdf) & y:2007 & l*").unwrap()), vec![4]);
    }

    #[test]
    fn exact_mode_rejects_unknown_bare_words() {
        assert_eq!(find_engine().query("fig"), Err(Error::UnknownSet("fig".into())));
    }

    #[test]
    fn find_exact_set_wins() {
        let f = find_engine().find("docs").unwrap();
        assert_eq!(ids(f.hits), vec![0, 3, 4]);
    }

    #[test]
    fn find_matches_sets_by_name_part_and_file_names() {
        // `pdf` is not a set name, but `.pdf` contains it; names add fuzzy hits
        let f = find_engine().find("pdf").unwrap();
        assert_eq!(ids(f.hits), vec![0, 4]);
        // `2007` matches the year set by its value part
        let f = find_engine().find("2007").unwrap();
        assert_eq!(ids(f.hits), vec![0, 1, 4]);
    }

    #[test]
    fn find_falls_back_to_fuzzy_names() {
        let f = find_engine().find("fgr").unwrap();
        assert_eq!(ids(f.hits), vec![1]);
    }

    #[test]
    fn find_narrows_by_sets_first_and_order_does_not_matter() {
        let e = find_engine();
        let a = e.find(".pdf & fig").unwrap();
        let b = e.find("fig & .pdf").unwrap();
        assert_eq!(ids(a.hits), vec![4]);
        assert_eq!(ids(b.hits), vec![4]);
        assert_eq!(a.words, vec!["fig".to_string()]);
    }

    #[test]
    fn explain_word_reports_resolution() {
        let e = find_engine();
        assert_eq!(e.explain_word("docs"), vec!["docs".to_string()]);
        assert_eq!(e.explain_word("2007"), vec!["y:2007".to_string()]);
        assert!(e.explain_word("zzz").is_empty());
    }
}
