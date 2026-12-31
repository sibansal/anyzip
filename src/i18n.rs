//! Translation using 7-Zip's own language files. A file such as `Lang/fr.txt`
//! lists strings by numeric ID; `en.ttt` beside it gives the English text for
//! the same IDs, so UI strings are matched by their English wording.

use std::collections::HashMap;
use std::path::Path;
use std::sync::RwLock;

static TABLE: RwLock<Option<HashMap<String, String>>> = RwLock::new(None);

/// Removes Windows accelerator marks and shortcut hints.
fn normalize(s: &str) -> String {
    let s = s.split("\\t").next().unwrap_or(s);
    s.replace('&', "")
        .trim_end_matches([':', '.'])
        .trim()
        .to_string()
}

/// A number line sets the next ID; each other line is the string for the next ID.
pub fn parse(text: &str) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    let mut id = 0u32;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim_end_matches('\r');
        if line.starts_with(';') {
            continue;
        }
        if let Ok(n) = line.trim().parse::<u32>() {
            id = n;
            continue;
        }
        if !line.is_empty() {
            map.insert(id, line.to_string());
        }
        id += 1;
    }
    map
}

pub fn load(language_file: &str) -> Result<(), String> {
    let mut table = TABLE.write().unwrap_or_else(|e| e.into_inner());
    *table = None;
    if language_file.is_empty() {
        return Ok(());
    }
    let path = Path::new(language_file);
    let english = path.with_file_name("en.ttt");
    let read = |p: &Path| {
        std::fs::read_to_string(p).map_err(|e| format!("Cannot read {}: {e}", p.display()))
    };
    let english = parse(&read(&english)?);
    let translated = parse(&read(path)?);
    *table = Some(
        english
            .into_iter()
            .filter_map(|(id, en)| Some((normalize(&en), normalize(translated.get(&id)?))))
            .collect(),
    );
    Ok(())
}

/// The translation of an English UI string, or the string itself.
pub fn tr(english: &str) -> String {
    let table = TABLE.read().unwrap_or_else(|e| e.into_inner());
    let Some(t) = table.as_ref().and_then(|t| t.get(&normalize(english))) else {
        return english.to_string();
    };
    let suffix = if english.ends_with("...") {
        "..."
    } else if english.ends_with(':') {
        ":"
    } else {
        ""
    };
    format!("{t}{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_advance_from_number_lines() {
        let m = parse("\u{feff};!@Lang2@!UTF-8!\n401\nOK\nCancel\n\n404\n&Yes\n");
        assert_eq!(m[&401], "OK");
        assert_eq!(m[&402], "Cancel");
        assert_eq!(m[&404], "&Yes");
    }
}
