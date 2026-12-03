//! Fitting text into a box: greedy word wrap, then auto-shrink in 6% steps down to a floor,
//! then truncation. The result says which of the two happened, which is what measured lint reports.
use os_genui::Measure;
use crate::page::Fitted;

pub struct Style {
    pub size: f32,
    /// Smallest size auto-shrink may reach.
    pub min: f32,
    pub weight: u16,
    pub mono: bool,
    pub max_lines: usize,
}

impl Style {
    pub fn new(size: f32, weight: u16, mono: bool, max_lines: usize) -> Self {
        Self { size, min: (size * 0.7).round(), weight, mono, max_lines }
    }
    pub fn fixed(mut self) -> Self {
        self.min = self.size;
        self
    }
}

/// Wraps `text` into lines no wider than `width` at `size`. A single word wider than the box is
/// broken by characters so nothing ever overflows the rect.
pub fn wrap(m: &dyn Measure, text: &str, size: f32, weight: u16, mono: bool, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split_whitespace() {
            let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if m.advance(&candidate, size, weight, mono) <= width {
                line = candidate;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            if m.advance(word, size, weight, mono) <= width {
                line = word.to_string();
            } else {
                for ch in word.chars() {
                    let next = format!("{line}{ch}");
                    if !line.is_empty() && m.advance(&next, size, weight, mono) > width {
                        lines.push(std::mem::take(&mut line));
                        line.push(ch);
                    } else {
                        line = next;
                    }
                }
            }
        }
        if !line.is_empty() || lines.is_empty() {
            lines.push(line);
        }
    }
    lines
}

/// Fits `text` into `width` x `height`, shrinking and then truncating if it has to.
pub fn fit(m: &dyn Measure, text: &str, st: &Style, width: f32, height: f32) -> Fitted {
    let mut size = st.size;
    loop {
        let line_h = m.line_height(size);
        let allowed = st.max_lines.min(((height + 0.5) / line_h).floor().max(1.0) as usize);
        let lines = wrap(m, text, size, st.weight, st.mono, width);
        if lines.len() <= allowed {
            return Fitted { lines, size, want: st.size, line_h, weight: st.weight, mono: st.mono, truncated: false };
        }
        let next = (size * 0.94).floor();
        if next < st.min || next >= size {
            let mut kept: Vec<String> = lines.into_iter().take(allowed).collect();
            if let Some(last) = kept.last_mut() {
                *last = ellipsize(m, last, size, st.weight, st.mono, width);
            }
            return Fitted { lines: kept, size, want: st.size, line_h, weight: st.weight, mono: st.mono, truncated: true };
        }
        size = next;
    }
}

fn ellipsize(m: &dyn Measure, line: &str, size: f32, weight: u16, mono: bool, width: f32) -> String {
    let mut s: String = line.trim_end().to_string();
    loop {
        let candidate = format!("{s}…");
        if s.is_empty() || m.advance(&candidate, size, weight, mono) <= width {
            return candidate;
        }
        s.pop();
    }
}

impl Fitted {
    pub fn height(&self) -> f32 {
        self.lines.len() as f32 * self.line_h
    }
    pub fn shrunk(&self) -> bool {
        self.size < self.want
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_genui::FixedMeasure;

    #[test]
    fn short_text_keeps_its_size() {
        let f = fit(&FixedMeasure::default(), "Q4 plan", &Style::new(88.0, 600, false, 2), 1200.0, 300.0);
        assert_eq!(f.size, 88.0);
        assert_eq!(f.lines, vec!["Q4 plan"]);
        assert!(!f.truncated && !f.shrunk());
    }

    #[test]
    fn long_text_shrinks_before_it_truncates() {
        // 30 chars at 100 px = 1650 px: two lines at 100 do not fit one allowed line, shrinking does.
        let f = fit(&FixedMeasure::default(), "aaaaaaaaaaaaaa bbbbbbbbbbbbbbb", &Style::new(100.0, 400, false, 1), 1400.0, 200.0);
        assert!(f.shrunk());
        assert!(!f.truncated);
        assert_eq!(f.lines.len(), 1);
    }

    #[test]
    fn text_that_cannot_fit_is_truncated_with_an_ellipsis() {
        let text = "word ".repeat(80);
        let f = fit(&FixedMeasure::default(), &text, &Style::new(36.0, 400, false, 2), 600.0, 200.0);
        assert!(f.truncated);
        assert_eq!(f.lines.len(), 2);
        assert!(f.lines[1].ends_with('…'));
        assert!(f.lines.iter().all(|l| FixedMeasure::default().advance(l, f.size, 400, false) <= 600.0));
    }

    #[test]
    fn a_word_wider_than_the_box_is_broken() {
        let lines = wrap(&FixedMeasure::default(), "abcdefghij", 10.0, 400, false, 30.0);
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|l| FixedMeasure::default().advance(l, 10.0, 400, false) <= 30.0));
    }
}
