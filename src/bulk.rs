//! Renaming many files at once: find and replace, or numbering.

use std::path::PathBuf;

use crate::winshell;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Replace,
    Number,
}

pub struct Item {
    pub dir: PathBuf,
    pub name: String,
    pub is_dir: bool,
}

pub struct BulkRename {
    pub items: Vec<Item>,
    pub mode: Mode,
    pub find: String,
    pub replace: String,
    pub pattern: String,
    pub start: u32,
    pub error: Option<String>,
    pub focus: bool,
}

impl BulkRename {
    pub fn new(items: Vec<Item>) -> Self {
        let pattern = items
            .first()
            .map(|i| winshell::split_ext(&i.name, i.is_dir).0.trim_end_matches(|c: char| c.is_ascii_digit() || c == ' ').to_owned())
            .map(|base| format!("{base} ###"))
            .unwrap_or_else(|| "File ###".to_owned());
        Self { items, mode: Mode::Replace, find: String::new(), replace: String::new(), pattern, start: 1, error: None, focus: true }
    }

    /// The new name for every item (extensions are always kept).
    pub fn new_names(&self) -> Vec<String> {
        self.items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let (stem, ext) = winshell::split_ext(&it.name, it.is_dir);
                let new_stem = match self.mode {
                    Mode::Replace if self.find.is_empty() => stem.to_owned(),
                    Mode::Replace => stem.replace(&self.find, &self.replace),
                    Mode::Number => {
                        let n = self.start as usize + i;
                        let hashes = self.pattern.chars().filter(|&c| c == '#').count();
                        if hashes == 0 {
                            format!("{} ({n})", self.pattern.trim())
                        } else {
                            // Replace the run of # with the number, padded to its length.
                            let num = format!("{n:0hashes$}");
                            let first = self.pattern.find('#').unwrap_or(0);
                            let mut s = self.pattern.replace('#', "");
                            s.insert_str(first.min(s.len()), &num);
                            s
                        }
                    }
                };
                format!("{}{ext}", new_stem.trim())
            })
            .collect()
    }

    /// Checks the new names; returns a message for the first problem.
    pub fn problem(&self) -> Option<String> {
        let names = self.new_names();
        let mut seen = std::collections::HashSet::new();
        for (it, new) in self.items.iter().zip(&names) {
            if let Err(e) = winshell::validate_name(new) {
                return Some(format!("\"{new}\": {e}"));
            }
            let key = (it.dir.clone(), new.to_lowercase());
            if !seen.insert(key) {
                return Some(format!("Two items would both be called \"{new}\""));
            }
        }
        None
    }

    /// Renames everything. Returns (dir, old, new) for each rename that
    /// worked, and the errors.
    pub fn apply(&self) -> (Vec<(PathBuf, String, String)>, Vec<String>) {
        let names = self.new_names();
        let mut done = Vec::new();
        let mut errors = Vec::new();
        // Rename to temporary names first, so swaps like a->b, b->a work.
        let mut staged = Vec::new();
        for (i, (it, new)) in self.items.iter().zip(&names).enumerate() {
            if *new == it.name {
                continue;
            }
            let tmp = format!(".lwk-rename-{}-{i}", std::process::id());
            match std::fs::rename(it.dir.join(&it.name), it.dir.join(&tmp)) {
                Ok(()) => staged.push((it, tmp, new.clone())),
                Err(e) => errors.push(format!("{}: {e}", it.name)),
            }
        }
        for (it, tmp, new) in staged {
            let target = it.dir.join(&new);
            let result = if target.exists() {
                Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "a file with that name already exists"))
            } else {
                std::fs::rename(it.dir.join(&tmp), &target)
            };
            match result {
                Ok(()) => done.push((it.dir.clone(), it.name.clone(), new)),
                Err(e) => {
                    // Put the original name back.
                    let _ = std::fs::rename(it.dir.join(&tmp), it.dir.join(&it.name));
                    errors.push(format!("{} -> {new}: {e}", it.name));
                }
            }
        }
        (done, errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(names: &[&str]) -> Vec<Item> {
        names.iter().map(|n| Item { dir: PathBuf::from("C:\\x"), name: (*n).to_owned(), is_dir: false }).collect()
    }

    #[test]
    fn replace_keeps_extensions() {
        let mut b = BulkRename::new(items(&["IMG_1.jpg", "IMG_2.jpg"]));
        b.find = "IMG_".into();
        b.replace = "Trip ".into();
        assert_eq!(b.new_names(), ["Trip 1.jpg", "Trip 2.jpg"]);
        b.find = "jpg".into();
        assert_eq!(b.new_names(), ["IMG_1.jpg", "IMG_2.jpg"]);
    }

    #[test]
    fn numbering_pads_like_the_pattern() {
        let mut b = BulkRename::new(items(&["a.png", "b.png", "c.png"]));
        b.mode = Mode::Number;
        b.pattern = "Holiday ###".into();
        assert_eq!(b.new_names(), ["Holiday 001.png", "Holiday 002.png", "Holiday 003.png"]);
        b.pattern = "Shot".into();
        b.start = 5;
        assert_eq!(b.new_names(), ["Shot (5).png", "Shot (6).png", "Shot (7).png"]);
    }

    #[test]
    fn duplicate_names_are_caught() {
        let mut b = BulkRename::new(items(&["a1.txt", "a2.txt"]));
        b.find = "1".into();
        b.replace = "2".into();
        assert!(b.problem().is_some());
    }
}
