//! sfile: SFilE core prototype. One multicall binary; daemon and watcher come later.
//!
//! Command format:  sfile <ops> <target> <expression>
//!
//!   sfile s  <root>                 scan <root>, print the set tree with member counts
//!   sfile sq <root> '<expr>'        scan <root>, print the files in the set expression
//!   sfile f  [<cache>] '<query>'    fuzzy find in the latest scan's cache
//!
//! `s` and `sq` scan and then write the cache; `f` reads it, so a find never
//! rescans. `sq` prints every match (no cap) so it composes with standard tools:
//!   sfile sq -0 ~/stuff '.jpg & y:2003' | xargs -0 ls -l
//! The 20-item rule is a presentation rule: `f` shows at most 20 results.
//! Always quote the expression as one argument: the shell would otherwise
//! interpret `&`, `|`, `(`, `*` and `<` before sfile ever sees them.

mod basics;
mod cache;
mod expr;
mod fuzzy;
mod glob;
mod scan;
mod sets;

use sets::Engine;
use std::env;
use std::io::{self, Write};
use std::path::Path;

const USAGE: &str = "usage:
  sfile s  <root>                scan <root>, print the set tree with member counts
  sfile sq <root> '<expr>'       scan <root>, print the files in the set expression
  sfile f  [<cache>] '<query>'   fuzzy find (top 20) in the latest scan's cache
options for sq:  -0  NUL-separated paths    --count  print only the number of matches
expressions:     &  and    |  or    -  subtract    ( )     -- quote them as ONE argument
terms:           .ext   key:value   name:glob   glob*   word   \"quoted name\"
cache:           $SFILE_CACHE, else ~/.cache/sfile/latest.sfc";

fn main() {
    let args: Vec<String> = env::args().collect();
    std::process::exit(run(&args));
}

fn run(args: &[String]) -> i32 {
    match args.get(1).map(String::as_str) {
        Some("s") => cmd_s(&args[2..]),
        Some("sq") => cmd_sq(&args[2..]),
        Some("f") => cmd_f(&args[2..]),
        Some("version" | "--version") => {
            println!("sfile {}", env!("CARGO_PKG_VERSION"));
            0
        }
        _ => usage(),
    }
}

fn usage() -> i32 {
    eprintln!("{USAGE}");
    2
}

/// Scan `root`, build the engine, and leave the cache behind for `f`.
fn scan_and_cache(root: &str) -> Option<(Vec<scan::Item>, Engine)> {
    let rootp = Path::new(root);
    let items = match scan::scan(rootp) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("sfile: {root}: {e}");
            return None;
        }
    };
    let eng = scan::build_engine(rootp, &items);
    let paths: Vec<String> = items.iter().map(|i| i.path.clone()).collect();
    if let Err(e) = cache::save(&cache::default_path(), root, &paths, &eng) {
        eprintln!("sfile: warning: could not write the cache: {e}");
    }
    Some((items, eng))
}

fn cmd_s(a: &[String]) -> i32 {
    if a.len() != 1 {
        return usage();
    }
    let Some((_, eng)) = scan_and_cache(&a[0]) else { return 1 };
    print_tree(&eng);
    0
}

fn cmd_sq(a: &[String]) -> i32 {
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
        return usage();
    }
    let Some((items, eng)) = scan_and_cache(pos[0]) else { return 1 };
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
        let _ = w.write_all(items[id as usize].path.as_bytes());
        let _ = w.write_all(if nul { b"\0" } else { b"\n" });
    }
    0
}

fn cmd_f(a: &[String]) -> i32 {
    let (path, query) = match a {
        [q] => (cache::default_path(), q),
        [c, q] => (Path::new(c).to_path_buf(), q),
        _ => return usage(),
    };
    let cache = match cache::load(&path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("sfile: no usable cache at {} ({e}); run `sfile s <root>` first", path.display());
            return 1;
        }
    };
    let age = cache::now_secs().saturating_sub(cache.saved_at);
    if age > 3600 {
        eprintln!("sfile: note: cache of {} is {}h old; rescan with `sfile s {}`", cache.root, age / 3600, cache.root);
    }
    let found = match cache.engine.find(query) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("sfile: {e}");
            return 1;
        }
    };
    // Say how each fuzzy word was read, so a surprising result can be explained.
    for w in &found.words {
        let sets = cache.engine.explain_word(w);
        if sets.is_empty() {
            eprintln!("f: {w} -> file names");
        } else {
            eprintln!("f: {w} -> sets {} (+ file names unless it is an exact set)", sets.join(", "));
        }
    }
    let mut ranked: Vec<(u32, i32)> = found
        .hits
        .iter()
        .map(|id| {
            let name = cache.engine.name(id).unwrap_or("");
            (id, found.words.iter().filter_map(|w| fuzzy::score(w, name)).sum::<i32>())
        })
        .collect();
    ranked.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let total = ranked.len();
    for (id, _) in ranked.into_iter().take(20) {
        println!("{}", cache.paths[id as usize]);
    }
    if total > 20 {
        eprintln!("f: showing 20 of {total}; narrow the query to see the rest");
    }
    0
}

fn print_tree(eng: &Engine) {
    let count = |n: &str| eng.members(n).map_or(0, |m| m.len());
    let (mut dirs, mut types, mut years, mut exts) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for n in eng.names() {
        if let Some(label) = n.strip_prefix("dir:") {
            dirs.push((n, label));
        } else if n.starts_with("y:") {
            years.push(n);
        } else if n.starts_with('.') {
            exts.push(n);
        } else if !n.contains(':') {
            types.push(n);
        }
    }
    dirs.sort_by(|a, b| a.1.split('/').cmp(b.1.split('/')));
    println!("folders");
    for (n, label) in dirs {
        if label == "." {
            println!("{:>8}  .", count(n));
        } else {
            let depth = label.matches('/').count() + 1;
            let leaf = label.rsplit('/').next().unwrap_or(label);
            println!("{:>8}  {}{}", count(n), "  ".repeat(depth), leaf);
        }
    }
    for (title, group) in [("types", types), ("years", years), ("extensions", exts)] {
        println!("{title}");
        for n in group {
            println!("{:>8}  {}", count(n), n);
        }
    }
}
