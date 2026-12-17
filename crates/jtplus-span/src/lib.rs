//! Byte offsets into JT+ source. Spans are plain data, so later stages
//! never borrow the source text.

#![forbid(unsafe_code)]

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub const fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }

    pub fn merge(self, other: Self) -> Self {
        Self {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }
}

/// Line starts, in bytes, for turning a [`Span`] into a line and column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineMap {
    line_starts: Vec<u32>,
}

impl LineMap {
    pub fn new(source: &str) -> Self {
        let mut line_starts = vec![0];
        for (index, byte) in source.bytes().enumerate() {
            if byte == b'\n' {
                line_starts.push((index + 1) as u32);
            }
        }
        Self { line_starts }
    }

    /// 1-based line and column for `offset`.
    pub fn line_col(&self, offset: u32) -> (u32, u32) {
        let index = match self.line_starts.binary_search(&offset) {
            Ok(found) => found,
            Err(next) => next.saturating_sub(1),
        };
        let index = index.min(self.line_starts.len().saturating_sub(1));
        let start = self.line_starts[index];
        (index as u32 + 1, offset.saturating_sub(start) + 1)
    }

    pub fn line_text<'a>(&self, source: &'a str, line: u32) -> &'a str {
        let start = self
            .line_starts
            .get(line.saturating_sub(1) as usize)
            .copied()
            .unwrap_or(0) as usize;
        if start >= source.len() {
            return "";
        }
        let rest = &source[start..];
        let len = rest.find(['\n', '\r']).unwrap_or(rest.len());
        &rest[..len]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_columns_are_one_based() {
        let map = LineMap::new("ab\nc");
        assert_eq!(map.line_col(0), (1, 1));
        assert_eq!(map.line_col(2), (1, 3));
        assert_eq!(map.line_col(3), (2, 1));
        assert_eq!(map.line_text("ab\nc", 1), "ab");
        assert_eq!(map.line_text("ab\nc", 2), "c");
    }
}
