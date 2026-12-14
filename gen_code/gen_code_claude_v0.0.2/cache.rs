//! The scan cache: what `s` and `sq` leave behind for `f` to search.
//!
//! A single self-contained binary file: the root, when it was written, every
//! item's path (item id = position), every set with its members as a
//! serialized bitmap, and the aliases. Written atomically (temp file + rename)
//! so a reader never sees a half-written cache. This is the prototype's
//! stand-in for the daemon's in-memory index.

use crate::sets::{Engine, Source};
use roaring::RoaringBitmap;
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAGIC: &[u8] = b"SFC1";

pub struct Cache {
    pub root: String,
    pub saved_at: u64,
    pub paths: Vec<String>,
    pub engine: Engine,
}

/// `$SFILE_CACHE`, else `$XDG_CACHE_HOME/sfile/latest.sfc`, else `~/.cache/...`.
pub fn default_path() -> PathBuf {
    if let Some(p) = env::var_os("SFILE_CACHE") {
        return PathBuf::from(p);
    }
    let base = env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(env::temp_dir);
    base.join("sfile").join("latest.sfc")
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn put_u32(buf: &mut Vec<u8>, n: usize) {
    buf.extend_from_slice(&(n as u32).to_le_bytes());
}

fn put_str(buf: &mut Vec<u8>, s: &str) {
    put_u32(buf, s.len());
    buf.extend_from_slice(s.as_bytes());
}

pub fn save(path: &Path, root: &str, paths: &[String], eng: &Engine) -> io::Result<()> {
    let mut buf: Vec<u8> = Vec::new();
    buf.extend_from_slice(MAGIC);
    put_str(&mut buf, root);
    buf.extend_from_slice(&now_secs().to_le_bytes());
    put_u32(&mut buf, paths.len());
    for p in paths {
        put_str(&mut buf, p);
    }
    let sets = eng.export_sets();
    put_u32(&mut buf, sets.len());
    for (name, bm) in &sets {
        put_str(&mut buf, name);
        put_u32(&mut buf, bm.serialized_size());
        bm.serialize_into(&mut buf)?;
    }
    let aliases = eng.export_aliases();
    put_u32(&mut buf, aliases.len());
    for (a, t) in &aliases {
        put_str(&mut buf, a);
        put_str(&mut buf, t);
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, &buf)?;
    fs::rename(&tmp, path)
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.b.len())
            .ok_or_else(|| bad("cache is truncated"))?;
        let s = &self.b[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u32(&mut self) -> io::Result<usize> {
        let a: [u8; 4] = self.take(4)?.try_into().map_err(|_| bad("short"))?;
        Ok(u32::from_le_bytes(a) as usize)
    }
    fn u64(&mut self) -> io::Result<u64> {
        let a: [u8; 8] = self.take(8)?.try_into().map_err(|_| bad("short"))?;
        Ok(u64::from_le_bytes(a))
    }
    fn string(&mut self) -> io::Result<String> {
        let n = self.u32()?;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| bad("cache has invalid text"))
    }
}

pub fn load(path: &Path) -> io::Result<Cache> {
    let data = fs::read(path)?;
    let mut r = Reader { b: &data, pos: 0 };
    if r.take(4)? != MAGIC {
        return Err(bad("not an sfile cache"));
    }
    let root = r.string()?;
    let saved_at = r.u64()?;
    let n = r.u32()?;
    let mut paths = Vec::with_capacity(n.min(1 << 20));
    for _ in 0..n {
        paths.push(r.string()?);
    }
    let mut engine = Engine::new();
    for _ in 0..r.u32()? {
        let name = r.string()?;
        let len = r.u32()?;
        let bm = RoaringBitmap::deserialize_from(r.take(len)?)
            .map_err(|_| bad("cache has a corrupt set"))?;
        engine.define(&name, Source::Bitmap(bm));
    }
    for _ in 0..r.u32()? {
        let a = r.string()?;
        let t = r.string()?;
        engine.alias(&a, &t);
    }
    engine.set_names(
        paths
            .iter()
            .map(|p| {
                Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            })
            .collect(),
    );
    Ok(Cache { root, saved_at, paths, engine })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan;

    fn tmpdir(tag: &str) -> PathBuf {
        let p = env::temp_dir().join(format!("sfile-cache-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn round_trip_preserves_sets_names_and_aliases() {
        let root = tmpdir("rt");
        fs::create_dir_all(root.join("photos")).unwrap();
        fs::write(root.join("photos/Beach.JPG"), b"x").unwrap();
        fs::write(root.join("photos/b.png"), b"x").unwrap();
        fs::write(root.join("notes.txt"), b"x").unwrap();

        let items = scan::scan(&root).unwrap();
        let eng = scan::build_engine(&root, &items);
        let paths: Vec<String> = items.iter().map(|i| i.path.clone()).collect();
        let file = root.join("cache.sfc");
        save(&file, "/some/root", &paths, &eng).unwrap();

        let c = load(&file).unwrap();
        assert_eq!(c.root, "/some/root");
        assert_eq!(c.paths, paths);
        assert!(c.saved_at > 0);
        for q in ["img", ".jpg | .png", "dir:photos & name:b*", "docs"] {
            assert_eq!(c.engine.query(q).unwrap(), eng.query(q).unwrap(), "query {q}");
        }
        assert_eq!(c.engine.name(0), eng.name(0));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn damaged_caches_are_rejected_not_trusted() {
        let root = tmpdir("bad");
        let file = root.join("c.sfc");
        fs::write(&file, b"nope").unwrap();
        assert!(load(&file).is_err());
        fs::write(&file, b"SFC1\xff\xff\xff\xff").unwrap();
        assert!(load(&file).is_err());
        assert!(load(&root.join("missing.sfc")).is_err());
        fs::remove_dir_all(&root).ok();
    }
}
