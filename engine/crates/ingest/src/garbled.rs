//! Verbatim port of parse_pdfs.py garbled-text detection.

use fancy_regex::Regex;

const SUS_RANGES: &[(u32, u32)] = &[
    (0x2190, 0x21FF),
    (0x2460, 0x24FF),
    (0x2500, 0x257F),
    (0x2580, 0x25FF),
    (0x2600, 0x26FF),
    (0x2700, 0x27BF),
    (0x1D400, 0x1D7FF),
    (0x1F100, 0x1F1FF),
    (0xE000, 0xF8FF),
];

fn is_sus_char(c: char) -> bool {
    let o = c as u32;
    c == '\u{fffd}'
        || (o < 32 && !matches!(c, '\n' | '\r' | '\t'))
        || SUS_RANGES.iter().any(|(lo, hi)| o >= *lo && o <= *hi)
}

pub fn garbage_ratio(text: &str) -> f64 {
    if text.is_empty() {
        return 0.0;
    }
    let re = Regex::new(r"/(?:uni[0-9A-Fa-f]{4}|[A-Za-z]{1,4}\d{1,4})").unwrap();
    let glyph_tokens = re.find_iter(text).flatten().count();
    let stripped = re.replace_all(text, " ");
    let mut good = 0usize;
    let mut sus = 0usize;
    for c in stripped.chars() {
        if is_sus_char(c) {
            sus += 1;
        } else if c.is_alphanumeric() {
            good += 1;
        }
    }
    let bad = sus + glyph_tokens;
    let total = good + bad;
    if total == 0 {
        0.0
    } else {
        bad as f64 / total as f64
    }
}

pub fn sections_text(sections: &[crate::chunk::Section], title: Option<&str>, cap: usize) -> String {
    let mut parts: Vec<String> = vec![title.unwrap_or("").to_string()];
    parts.extend(sections.iter().map(|s| s.text.clone()));
    let joined: String = parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ");
    joined.chars().take(cap).collect()
}

pub fn is_garbled(sections: &[crate::chunk::Section], title: Option<&str>) -> bool {
    let sample = sections_text(sections, title, 40000);
    if sample.chars().count() < 80 {
        return false;
    }
    garbage_ratio(&sample) >= 0.25
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_text_zero_ratio() {
        assert_eq!(garbage_ratio("Normal scientific text about nanobubbles."), 0.0);
    }

    #[test]
    fn glyph_soup_detected() {
        let soup = "/a114 /g3 ▼▲●◆ /uni0041 ".repeat(10);
        assert!(garbage_ratio(&soup) > 0.25);
    }
}