//! The language of the texts. The source contains the English texts, and each other language has
//! a table that is sorted by the English text.

mod de;
mod es;
mod fr;

use std::fmt::Display;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Globalization::*;

type Table = &'static [(&'static str, &'static str)];
struct Lang {
    code: &'static str,
    name: &'static str,
    /// The names for Windows, with a preferred region.
    tags: &'static str,
    texts: Table,
    keys: Table,
}

/// The first language is the language of the source and the choice for unknown languages.
const ALL: [Lang; 4] = [
    Lang { code: "en", name: "English", tags: "en-US\0en-GB\0\0", texts: &[], keys: &[] },
    Lang { code: "de", name: "Deutsch", tags: "de-DE\0\0", texts: de::TEXTS, keys: de::KEYS },
    Lang { code: "fr", name: "Français", tags: "fr-FR\0fr-CA\0\0", texts: fr::TEXTS, keys: fr::KEYS },
    Lang { code: "es", name: "Español", tags: "es-ES\0es-MX\0\0", texts: es::TEXTS, keys: es::KEYS },
];
const UNKNOWN: usize = usize::MAX;
static NOW: AtomicUsize = AtomicUsize::new(if cfg!(test) { 0 } else { UNKNOWN });

/// The languages for the settings: (code, name).
pub fn list() -> impl Iterator<Item = (&'static str, &'static str)> {
    ALL.iter().map(|l| (l.code, l.name))
}

/// Selects a language. An empty or unknown code selects the display language of Windows.
pub fn set(code: &str) {
    let own = ALL.iter().position(|l| l.code == code);
    NOW.store(own.unwrap_or_else(system), Relaxed);
    // The dialogs and the error texts of Windows use the same language, if it is installed.
    let tags: Option<Vec<u16>> = own.map(|i| ALL[i].tags.encode_utf16().collect());
    unsafe {
        let _ = SetProcessPreferredUILanguages(MUI_LANGUAGE_NAME, tags.as_ref().map_or(PCWSTR::null(), |t| PCWSTR(t.as_ptr())), None);
    }
}

/// The first language of the Windows user that has a table.
fn system() -> usize {
    let (mut n, mut len) = (0, 0);
    let mut buf = [0u16; 512];
    unsafe {
        let _ = GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut n, None, &mut len);
        if len as usize > buf.len() || GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut n, Some(PWSTR(buf.as_mut_ptr())), &mut len).is_err() {
            return 0;
        }
    }
    let list = String::from_utf16_lossy(&buf[..len as usize]);
    list.split('\0').find_map(|t| ALL.iter().position(|l| t.split('-').next() == Some(l.code))).unwrap_or(0)
}

fn now() -> &'static Lang {
    if NOW.load(Relaxed) == UNKNOWN {
        set(&crate::settings::get().language);
    }
    &ALL[NOW.load(Relaxed)]
}

fn find(t: Table, s: &str) -> Option<&'static str> {
    t.binary_search_by(|e| e.0.cmp(s)).ok().map(|i| t[i].1)
}

/// Marks an English text in a constant table. `tr` translates it at the place of its use.
pub const fn en(s: &'static str) -> &'static str {
    s
}

/// The text in the current language.
pub fn tr(s: &'static str) -> &'static str {
    find(now().texts, s).unwrap_or(s)
}

/// Puts values into a text. `{0}` is the place of the first value.
pub fn fill(s: &str, values: &[&dyn Display]) -> String {
    let mut out = String::new();
    let mut parts = s.split('{');
    out += parts.next().unwrap_or("");
    for p in parts {
        match p.split_once('}').and_then(|(n, rest)| Some((values.get(n.parse::<usize>().ok()?)?, rest))) {
            Some((v, rest)) => out += &format!("{v}{rest}"),
            None => out += &format!("{{{p}"),
        }
    }
    out
}
/// Translates a text and puts values into it: `trf!("{0} moved", name)`.
macro_rules! trf {
    ($s:literal, $($v:expr),+) => { $crate::lang::fill($crate::lang::tr($s), &[$(&$v),+]) };
}

/// The names on the keyboard for a shortcut such as `Ctrl+Shift+4`.
pub fn keys(s: &str) -> String {
    let t = now().keys;
    if t.is_empty() {
        return s.to_string();
    }
    s.split('+').map(|k| find(t, k).unwrap_or(k)).collect::<Vec<_>>().join("+")
}

/// A number with the decimal sign of the language.
pub fn number(v: f64, digits: usize) -> String {
    let s = format!("{v:.digits$}");
    if now().texts.is_empty() {
        s
    } else {
        s.replace('.', ",")
    }
}

/// A percentage. Most languages have a space before the sign.
pub fn percent(v: f32) -> String {
    if now().texts.is_empty() {
        format!("{v:.0}%")
    } else {
        format!("{v:.0}\u{a0}%")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    fn sources(dir: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                sources(&p, out);
            } else if !p.ends_with("lang.rs") {
                out.push(std::fs::read_to_string(&p).unwrap());
            }
        }
    }
    /// Reads a string literal after its first quote.
    fn literal(s: &str) -> String {
        let (mut out, mut it) = (String::new(), s.chars());
        loop {
            match it.next().unwrap() {
                '"' => return out,
                '\\' => match it.next().unwrap() {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    c => out.push(c),
                },
                c => out.push(c),
            }
        }
    }
    fn marks(s: &str) -> Vec<String> {
        let mut v: Vec<String> = s.split('{').skip(1).map(|p| p.split('}').next().unwrap().to_string()).collect();
        v.extend(s.matches(['\t', '\n']).map(String::from));
        v.sort();
        v
    }

    #[test]
    fn each_text_has_a_translation() {
        let mut files = vec![];
        sources(Path::new("src"), &mut files);
        let mut texts = BTreeSet::new();
        for s in &files {
            for start in ["tr(\"", "trf!(\"", "en(\""] {
                for (i, _) in s.match_indices(start) {
                    let before = s[..i].chars().next_back().unwrap_or(' ');
                    if !before.is_alphanumeric() && before != '_' && before != '.' {
                        texts.insert(literal(&s[i + start.len()..]));
                    }
                }
            }
        }
        assert!(texts.len() > 700, "{}", texts.len());
        let mut kept = BTreeSet::new();
        for l in &ALL[1..] {
            for t in [l.texts, l.keys] {
                assert!(t.windows(2).all(|w| w[0].0 < w[1].0), "{} is not sorted", l.code);
            }
            for (k, v) in l.texts {
                assert!(texts.remove(*k), "{}: {k:?} is not in the source", l.code);
                kept.insert(k.to_string());
                assert_eq!(marks(k), marks(v), "{}: {k:?}", l.code);
            }
            assert!(texts.is_empty(), "{}: no translation for {texts:?}", l.code);
            texts.append(&mut kept);
        }
    }

    #[test]
    fn values_and_keys() {
        assert_eq!(fill("{1} of {0} {x}", &[&2, &"{0}"]), "{0} of 2 {x}");
        assert_eq!(keys("Ctrl+Shift+4"), "Ctrl+Shift+4");
        let de = |s: &str| s.split('+').map(|k| find(de::KEYS, k).unwrap_or(k)).collect::<Vec<_>>().join("+");
        assert_eq!((de("Ctrl+Shift+4"), de("Ctrl++")), ("Strg+Umschalt+4".into(), "Strg++".into()));
    }
}
