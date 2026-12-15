//! sfile: SFilE core prototype. One multicall binary; daemon and watcher come later.
//!
//!   sfile q [-0] [--count] <root> <expr>   print real paths of a set expression
//!   sfile sets <root>                      list sets with member counts
//!   sfile find <root> <text...>            fuzzy name search (top 20)
//!
//! `q` prints every path (no cap) so it composes with standard tools:
//!   sfile q -0 ~/stuff 'img & y2003' | xargs -0 ls -l
//! The 20-item rule is a presentation rule for views, not for the pipe.

mod basics;
mod expr;
mod fuzzy;
mod scan;
mod sets;

use std::env;
use std::io::{self, Write};
use std::path::Path;

const USAGE: &str = "usage:
  sfile q [-0] [--count] <root> <expr>
  sfile sets <root>
  sfile find <root> <text...>
expr: names with & (and) | (or) - (subtract) and ( ), e.g.  img & y2003 - dir:trash";

fn main() {
    let args: Vec<String> = env::args().collect();
    std::process::exit(run(&args));
}

fn run(args: &[String]) -> i32 {
    match args.get(1).map(String::as_str) {
        Some("q") => cmd_q(&args[2..]),
        Some("sets") => cmd_sets(&args[2..]),
        Some("find") => cmd_find(&args[2..]),
        Some("version" | "--version") => {
            println!("sfile {}", env!("CARGO_PKG_VERSION"));
            0
        }
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

fn load(root: &str) -> Option<(Vec<scan::Item>, sets::Engine)> {
    let root = Path::new(root);
    match scan::scan(root) {
        Ok(items) => {
            let eng = scan::build_engine(root, &items);
            Some((items, eng))
        }
        Err(e) => {
            eprintln!("sfile: {}: {e}", root.display());
            None
        }
    }
}

fn cmd_q(a: &[String]) -> i32 {
    let (mut nul, mut count) = (false, false);
    let mut pos: Vec<&String> = Vec::new();
    for s in a {
        match s.as_str() {
            "-0" => nul = true,
            "--count" => count = true,
            _ => pos.push(s),
        }
    }
    if pos.len() != 2 {
        eprintln!("{USAGE}");
        return 2;
    }
    let Some((items, eng)) = load(pos[0]) else { return 1 };
    let res = match eng.query(pos[1]) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("sfile: {e}");
            return 1;
        }
    };
    if count {
        println!("{}", res.len());
        return 0;
    }
    let out = io::stdout();
    let mut w = io::BufWriter::new(out.lock());
    for id in res.iter() {
        let p = items[id as usize].path.as_bytes();
        let _ = w.write_all(p);
        let _ = w.write_all(if nul { b"\0" } else { b"\n" });
    }
    0
}

fn cmd_sets(a: &[String]) -> i32 {
    if a.len() != 1 {
        eprintln!("{USAGE}");
        return 2;
    }
    let Some((_, eng)) = load(&a[0]) else { return 1 };
    for name in eng.names() {
        let n = eng.members(name).map_or(0, |m| m.len());
        println!("{n}\t{name}");
    }
    0
}

fn cmd_find(a: &[String]) -> i32 {
    if a.len() < 2 {
        eprintln!("{USAGE}");
        return 2;
    }
    let Some((items, _)) = load(&a[0]) else { return 1 };
    let q = a[1..].join(" ");
    let names = items.iter().enumerate().map(|(i, it)| (i as u32, it.name.as_str()));
    for (id, _) in fuzzy::top(&q, names, 20) {
        println!("{}", items[id as usize].path);
    }
    0
}