//! Command palette (Ctrl+Shift+P): type a few letters of any command or
//! folder and press Enter.

pub struct Palette {
    pub query: String,
    pub sel: usize,
    pub focus: bool,
}

impl Palette {
    pub fn new() -> Self {
        Self { query: String::new(), sel: 0, focus: true }
    }
}

/// True when every word of the query appears in the label, in any order.
pub fn matches(query: &str, label: &str) -> bool {
    let label = label.to_lowercase();
    query.to_lowercase().split_whitespace().all(|w| label.contains(w))
}

#[cfg(test)]
mod tests {
    #[test]
    fn words_match_in_any_order() {
        assert!(super::matches("fold new", "New folder"));
        assert!(super::matches("", "Anything"));
        assert!(!super::matches("delete", "New folder"));
    }
}
