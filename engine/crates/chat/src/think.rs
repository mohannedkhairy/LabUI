//! Think-stream filter — verbatim port of rag_routes._filter_think_stream:
//! removes <think>…</think> spans, tolerant of tags split across tokens.

pub struct ThinkFilter {
    buf: String,
    in_think: bool,
}

const OPEN: &str = "<think>";
const CLOSE: &str = "</think>";

impl ThinkFilter {
    pub fn new() -> Self {
        Self { buf: String::new(), in_think: false }
    }

    /// Feed one token; returns the safe-to-emit text (may be empty).
    /// Holdback is in CHARS like Python (byte slicing would panic on
    /// multibyte characters at the cut boundary).
    pub fn push(&mut self, tok: &str) -> String {
        self.buf += tok;
        let mut out = String::new();
        while !self.buf.is_empty() {
            if !self.in_think {
                match self.buf.find(OPEN) {
                    None => {
                        let keep = OPEN.chars().count() - 1;
                        let n = self.buf.chars().count();
                        if n > keep {
                            let cut = self.buf.char_indices().nth(n - keep).unwrap().0;
                            out += &self.buf[..cut];
                            self.buf = self.buf[cut..].to_string();
                        }
                        break;
                    }
                    Some(idx) => {
                        out += &self.buf[..idx];
                        self.buf = self.buf[idx + OPEN.len()..].to_string();
                        self.in_think = true;
                    }
                }
            } else {
                match self.buf.find(CLOSE) {
                    None => {
                        let keep = CLOSE.chars().count() - 1;
                        let n = self.buf.chars().count();
                        if n > keep {
                            let cut = self.buf.char_indices().nth(n - keep).unwrap().0;
                            self.buf = self.buf[cut..].to_string();
                        }
                        break;
                    }
                    Some(idx) => {
                        self.buf = self.buf[idx + CLOSE.len()..].to_string();
                        self.in_think = false;
                    }
                }
            }
        }
        out
    }

    /// Flush at end of stream (Python yields leftover buf when not in_think).
    pub fn finish(&mut self) -> String {
        if !self.buf.is_empty() && !self.in_think {
            std::mem::take(&mut self.buf)
        } else {
            String::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_tags_across_tokens_are_removed() {
        let mut f = ThinkFilter::new();
        let mut out = String::new();
        for tok in ["Hello ", "<thi", "nk>secret", "</think>", " world"] {
            out += &f.push(tok);
        }
        out += &f.finish();
        assert_eq!(out, "Hello  world");
    }

    #[test]
    fn multibyte_chars_at_holdback_boundary_do_not_panic() {
        let mut f = ThinkFilter::new();
        let mut out = String::new();
        for tok in ["Charge ⁺", " accumulates", " at the interface"] {
            out += &f.push(tok);
        }
        out += &f.finish();
        assert_eq!(out, "Charge ⁺ accumulates at the interface");
    }

    #[test]
    fn plain_text_passes_through_with_holdback() {
        let mut f = ThinkFilter::new();
        let mut out = String::new();
        for tok in ["a", "b", "c"] {
            out += &f.push(tok);
        }
        out += &f.finish();
        assert_eq!(out, "abc");
    }
}