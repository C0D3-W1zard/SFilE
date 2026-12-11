//! Set engine. One mechanism for every kind of set:
//!
//!     members(S) = (source(S) ∪ pinned(S)) − excluded(S)
//!
//! `source` is either a provider-supplied bitmap or an expression over other
//! sets. QSets are just query results that are never stored; an LSet is a named
//! set that is kept. Pins and exclusions survive redefining the source, which
//! is what lets a user remove a file from an auto-set without it coming back.

use crate::expr::{parse, Expr};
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

#[derive(Default)]
pub struct Engine {
    sets: HashMap<String, SetDef>,
    aliases: HashMap<String, String>,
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

    pub fn query(&self, expr: &str) -> Result<RoaringBitmap, Error> {
        let e = parse(expr).map_err(Error::Parse)?;
        self.eval(&e, &mut Vec::new())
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

    fn members_of(&self, name: &str, stack: &mut Vec<String>) -> Result<RoaringBitmap, Error> {
        let key = self.resolve(name).ok_or_else(|| Error::UnknownSet(name.to_string()))?;
        if stack.iter().any(|s| s == key) {
            return Err(Error::Cycle(key.to_string()));
        }
        let def = &self.sets[key];
        stack.push(key.to_string());
        let mut out = match &def.source {
            Source::Empty => RoaringBitmap::new(),
            Source::Expr(e) => self.eval(e, stack)?,
            Source::Bitmap(b) => b.clone(),
        };
        stack.pop();
        out |= &def.pinned;
        out -= &def.excluded;
        Ok(out)
    }

    fn eval(&self, e: &Expr, stack: &mut Vec<String>) -> Result<RoaringBitmap, Error> {
        Ok(match e {
            Expr::Name(n) => self.members_of(n, stack)?,
            Expr::And(a, b) => self.eval(a, stack)? & self.eval(b, stack)?,
            Expr::Or(a, b) => self.eval(a, stack)? | self.eval(b, stack)?,
            Expr::Sub(a, b) => self.eval(a, stack)? - self.eval(b, stack)?,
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
}