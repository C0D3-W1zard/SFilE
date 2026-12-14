//! Prototype scanner and index builder. This stands in for the daemon's
//! watcher + store: it walks a tree once and builds an in-memory engine.
//!
//! Sets it creates:
//!   <type>        images, docs, audio, video, archives, code, other
//!                 (alias `type:<type>`, plus short aliases such as `img`)
//!   .<ext>        one set per extension seen
//!   y:<year>      by modification year
//!   dir:<path>    every folder, recursive; `dir:.` is the root
//!
//! Rules carried over from the design:
//! - symlinks are never items (LSet directories are symlink farms, so indexing
//!   them would double-count every member);
//! - noisy trees are collapsed: not descended into (see COLLAPSED);
//! - every folder is a set (`dir:<path relative to root>`, recursive; `dir:.`
//!   is the root), so no file is ever in zero sets.

use crate::basics::{self, ALIASES};
use crate::sets::{Engine, Source};
use roaring::RoaringBitmap;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

pub struct Item {
    pub path: String,
    pub name: String,
    pub ext: String,
    pub year: i32,
}

const COLLAPSED: &[&str] = &[".git", "node_modules", ".cache"];

pub fn scan(root: &Path) -> std::io::Result<Vec<Item>> {
    fs::metadata(root)?; // fail loudly if the root itself is unusable
    let mut items = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue }; // unreadable edge: skipped for now
        for ent in rd.flatten() {
            let Ok(ft) = ent.file_type() else { continue };
            let name = ent.file_name().to_string_lossy().into_owned();
            if ft.is_dir() {
                if !COLLAPSED.contains(&name.as_str()) {
                    stack.push(ent.path());
                }
            } else if ft.is_file() {
                let year = ent
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(1970, |d| basics::year_from_unix(d.as_secs() as i64));
                let ext = match name.rfind('.') {
                    Some(i) if i > 0 => name[i + 1..].to_lowercase(),
                    _ => String::new(),
                };
                items.push(Item { path: ent.path().to_string_lossy().into_owned(), name, ext, year });
            }
        }
    }
    items.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(items)
}

/// Item id = index into `items`.
pub fn build_engine(root: &Path, items: &[Item]) -> Engine {
    let mut maps: HashMap<String, RoaringBitmap> = HashMap::new();
    let mut types: BTreeSet<&'static str> = BTreeSet::new();
    for (i, it) in items.iter().enumerate() {
        let id = i as u32;
        let ty = basics::type_of(&it.ext);
        types.insert(ty);
        maps.entry(ty.to_string()).or_default().insert(id);
        maps.entry(format!("y:{}", it.year)).or_default().insert(id);
        if !it.ext.is_empty() {
            maps.entry(format!(".{}", it.ext)).or_default().insert(id);
        }
        let full = Path::new(&it.path);
        let rel = full.strip_prefix(root).unwrap_or(full);
        let mut dir = rel.parent();
        while let Some(d) = dir {
            let empty = d.as_os_str().is_empty();
            let label = if empty { ".".to_string() } else { d.to_string_lossy().to_lowercase() };
            maps.entry(format!("dir:{label}")).or_default().insert(id);
            if empty {
                break;
            }
            dir = d.parent();
        }
    }
    let mut e = Engine::new();
    for (name, bm) in maps {
        e.define(&name, Source::Bitmap(bm));
    }
    for &(a, t) in ALIASES {
        if e.has(t) {
            e.alias(a, t);
        }
    }
    for t in types {
        e.alias(&format!("type:{t}"), t);
    }
    e.set_names(items.iter().map(|i| i.name.clone()).collect());
    e
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn tmpdir(tag: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("sfile-test-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn scan_classify_and_query() {
        let root = tmpdir("scan");
        fs::create_dir_all(root.join("photos/trip")).unwrap();
        fs::create_dir_all(root.join("node_modules")).unwrap();
        fs::write(root.join("photos/a.JPG"), b"x").unwrap();
        fs::write(root.join("photos/trip/b.png"), b"x").unwrap();
        fs::write(root.join("notes.txt"), b"x").unwrap();
        fs::write(root.join("node_modules/skip.js"), b"x").unwrap();

        let items = scan(&root).unwrap();
        assert_eq!(items.len(), 3, "node_modules is collapsed");
        let e = build_engine(&root, &items);

        assert_eq!(e.query("img").unwrap().len(), 2);
        assert_eq!(e.query("type:images").unwrap().len(), 2);
        assert_eq!(e.query(".jpg").unwrap().len(), 1, "extension sets are case-insensitive");
        assert_eq!(e.query(".png | .txt").unwrap().len(), 2);
        assert_eq!(e.query("img & name:b*").unwrap().len(), 1);
        assert_eq!(e.query("img & dir:photos/trip").unwrap().len(), 1);
        assert_eq!(e.query("docs | img").unwrap().len(), 3);
        assert_eq!(e.query("dir:. - img").unwrap().len(), 1);
        assert_eq!(e.query("dir:photos").unwrap().len(), 2, "folder sets are recursive");

        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let y = basics::year_from_unix(now);
        assert_eq!(e.query(&format!("y:{y}")).unwrap().len(), 3);
        assert_eq!(e.query(&format!("(.jpg | .png) & y:{y} & dir:photos")).unwrap().len(), 2);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn symlinks_are_not_items() {
        let root = tmpdir("links");
        fs::write(root.join("real.txt"), b"x").unwrap();
        std::os::unix::fs::symlink(root.join("real.txt"), root.join("link.txt")).unwrap();
        let items = scan(&root).unwrap();
        assert_eq!(items.len(), 1);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn missing_root_is_an_error() {
        assert!(scan(Path::new("/definitely/not/here")).is_err());
    }
}
