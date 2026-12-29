//! Output buffer with a hard size limit, so amplifying input stays bounded.

const MAX_TEXT_BYTES: usize = 4 << 20;

#[derive(Default)]
pub(super) struct TextSink(String);

impl TextSink {
    pub(super) fn push(&mut self, text: &str) {
        let room = MAX_TEXT_BYTES - self.0.len();
        self.0.push_str(crate::text::truncate_bytes(text, room));
    }

    pub(super) fn is_full(&self) -> bool {
        // Truncation at a character boundary can leave up to three bytes free.
        self.0.len() + 4 > MAX_TEXT_BYTES
    }

    /// Ends the current line, if there is one.
    pub(super) fn end_line(&mut self) {
        if !self.0.is_empty() && !self.0.ends_with('\n') {
            self.push("\n");
        }
    }

    pub(super) fn finish(self) -> String {
        let lines: Vec<&str> = self
            .0
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.is_empty())
            .collect();
        lines.join("\n")
    }
}
