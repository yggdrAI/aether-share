//! Names from another device are not to be trusted. What comes out of here is one harmless name that is valid on
//! Linux, Windows and Android alike, so a folder can travel on from there.
use crate::proto::Item;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

const RESERVED: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
const MAX: usize = 240; // bytes; leaves room for " (12)" within the usual 255

pub fn clean(name: &str) -> String {
    let mut s: String = name
        .nfc()
        .filter(|c| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'))
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    s = s.trim_start().trim_end_matches([' ', '.']).to_string();
    let base = s.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let numbered = base.strip_prefix("COM").or(base.strip_prefix("LPT")).is_some_and(|n| n.chars().count() == 1 && n.chars().all(|c| c.is_ascii_digit() || "¹²³".contains(c)));
    if s.is_empty() || RESERVED.contains(&base.as_str()) || numbered {
        s.insert(0, '_');
    }
    if s.len() > MAX {
        let (stem, ext) = split(&s);
        let ext = if ext.len() <= 32 { ext } else { "" };
        s = format!("{}{ext}", cut(stem, MAX - ext.len()));
    }
    s
}

fn cut(s: &str, max: usize) -> &str {
    let mut n = max.min(s.len());
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    &s[..n]
}

/// "a.tar.gz" -> ("a.tar", ".gz"), ".bashrc" -> (".bashrc", "")
fn split(s: &str) -> (&str, &str) {
    match s.rfind('.') {
        Some(i) if i > 0 => s.split_at(i),
        _ => (s, ""),
    }
}

/// "photo.jpg", 2 -> "photo (2).jpg"
pub fn numbered(name: &str, n: u32) -> String {
    let (stem, ext) = split(name);
    if n == 0 { name.to_string() } else { format!("{stem} ({n}){ext}") }
}

/// Clean relative paths for all items. Two that become the same, also when only case differs, are told apart.
pub fn plan(items: &[Item]) -> Vec<Vec<String>> {
    let mut used = HashSet::new();
    items
        .iter()
        .map(|i| {
            let mut p: Vec<String> = i.path.iter().map(|n| clean(n)).collect();
            let last = p.pop().unwrap_or_else(|| "_".into());
            let key = |p: &[String], l: &str| format!("{}/{l}", p.join("/")).to_lowercase();
            let name = (0..).map(|n| numbered(&last, n)).find(|l| used.insert(key(&p, l))).unwrap_or(last);
            p.push(name);
            p
        })
        .collect()
}

pub fn join(base: &Path, parts: &[String]) -> PathBuf {
    parts.iter().fold(base.to_path_buf(), |p, n| p.join(n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::Kind;
    #[test]
    fn hostile_names_are_harmless() {
        for n in [
            "..",
            ".",
            "",
            "/",
            "../../etc/passwd",
            "..\\..\\x",
            "C:\\x",
            "a:stream",
            "\0",
            "CON",
            "con.txt",
            "COM1",
            "lpt9.log",
            "nul ",
            " ",
            "a. . .",
            "\u{202e}gpj.exe",
            "/etc/passwd",
            "NUL.tar.gz",
        ] {
            let c = clean(n);
            let p = Path::new(&c);
            assert!(!c.is_empty() && c != "." && c != ".." && !c.contains(['/', '\\', ':', '\0', '\u{202e}']), "{n:?} -> {c:?}");
            assert_eq!(p.components().count(), 1);
            assert!(!c.ends_with(['.', ' ']) && !["CON", "NUL", "COM1", "LPT9"].contains(&c.split('.').next().unwrap()), "{c}");
            assert_eq!(clean(&c), c, "stable");
        }
    }
    #[test]
    fn good_names_stay() {
        for n in ["photo.jpg", ".bashrc", "Müller – Straße.pdf", "日本語.txt", "a b (1).tar.gz", "🎉.png", "COMET.txt"] {
            assert_eq!(clean(n), n);
        }
        let long = clean(&format!("{}.jpeg", "é".repeat(300)));
        assert!(long.len() <= MAX && long.ends_with(".jpeg"));
    }
    #[test]
    fn same_names_are_told_apart() {
        let i = |p: &[&str]| Item { path: p.iter().map(|s| s.to_string()).collect(), kind: Kind::File, size: 0, modified: None };
        let p = plan(&[i(&["d", "a.txt"]), i(&["d", "A.txt"]), i(&["d", "a?.txt"]), i(&["d", "a*.txt"])]);
        assert_eq!(p.iter().map(|p| p.join("/")).collect::<Vec<_>>(), ["d/a.txt", "d/A (1).txt", "d/a_.txt", "d/a_ (1).txt"]);
    }
}
