//! Looking for words in a list that arrives a page at a time.
use crate::session_list::plain;

/// Pages one search may ask for by itself before the reader says to go on.
const REACH: u8 = 8;
/// Enough rows to fill the list on any screen.
const ENOUGH: usize = 16;

#[derive(Default)]
pub struct Sift {
    words: Vec<String>,
    left: u8,
}
impl Sift {
    pub fn look_for(&mut self, query: &str) {
        self.words = plain(query).split_whitespace().map(str::to_owned).collect();
        self.left = REACH;
    }
    pub fn keeps(&self, fields: &[&str]) -> bool {
        self.words.is_empty() || {
            let said = plain(&fields.join(" "));
            self.words.iter().all(|word| said.contains(word))
        }
    }
    /// Whether to fetch another page for the little that was found.
    pub fn further(&mut self, found: usize, narrowed: bool) -> bool {
        let go = (narrowed || !self.words.is_empty()) && found < ENOUGH && self.left > 0;
        if go {
            self.left -= 1;
        }
        go
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn it_finds_words_in_any_order_and_stops_asking() {
        let mut sift = Sift::default();
        assert!(sift.keeps(&["Đọc tệp"]) && !sift.further(0, false));
        sift.look_for("loi  fish");
        assert!(sift.keeps(&["Fish Sort", "Lỗi 429"]));
        assert!(!sift.keeps(&["Fish Sort", "200"]));
        assert!(!sift.further(ENOUGH, true));
        assert_eq!(
            (0..50).filter(|_| sift.further(0, false)).count(),
            REACH as usize
        );
        sift.look_for("fish");
        assert!(sift.further(0, false));
    }
}
