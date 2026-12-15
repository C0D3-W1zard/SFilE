//! Basics provider: classification from name, extension and mtime only.
//! It never reads file content. Content-aware work belongs to the optional
//! deep-search module.

pub fn type_of(ext: &str) -> &'static str {
    match ext {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "svg" | "heic" => "images",
        "pdf" | "doc" | "docx" | "odt" | "txt" | "md" | "rtf" | "epub" => "docs",
        "mp3" | "flac" | "ogg" | "wav" | "m4a" | "opus" => "audio",
        "mp4" | "mkv" | "webm" | "avi" | "mov" => "video",
        "zip" | "tar" | "gz" | "xz" | "zst" | "7z" | "rar" | "bz2" => "archives",
        "rs" | "py" | "c" | "h" | "cpp" | "js" | "ts" | "go" | "java" | "sh" | "lua" | "toml"
        | "json" | "yaml" | "yml" => "code",
        _ => "other",
    }
}

pub const ALIASES: &[(&str, &str)] = &[
    ("img", "images"),
    ("pic", "images"),
    ("doc", "docs"),
    ("vid", "video"),
    ("music", "audio"),
    ("src", "code"),
    ("zip", "archives"),
];

/// Calendar year (UTC) of a unix timestamp. Days-to-civil algorithm, so no
/// date library is needed.
pub fn year_from_unix(secs: i64) -> i32 {
    let z = secs.div_euclid(86_400) + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn years_at_boundaries() {
        assert_eq!(year_from_unix(0), 1970);
        assert_eq!(year_from_unix(1_041_379_199), 2002);
        assert_eq!(year_from_unix(1_041_379_200), 2003);
        assert_eq!(year_from_unix(1_072_915_199), 2003);
        assert_eq!(year_from_unix(1_072_915_200), 2004);
        assert_eq!(year_from_unix(-1), 1969);
    }

    #[test]
    fn types() {
        assert_eq!(type_of("jpg"), "images");
        assert_eq!(type_of("pdf"), "docs");
        assert_eq!(type_of("weird"), "other");
        assert_eq!(type_of(""), "other");
    }
}
