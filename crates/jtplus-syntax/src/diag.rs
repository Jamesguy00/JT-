//! Formatted diagnostics with a source snippet.

use crate::span::{LineMap, Span};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub span: Span,
    pub message: String,
}

impl Diagnostic {
    pub fn error(span: Span, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            span,
            message: message.into(),
        }
    }
}

pub fn render(filename: &str, source: &str, diagnostics: &[Diagnostic]) -> String {
    let map = LineMap::new(source);
    let mut out = String::new();
    for diagnostic in diagnostics {
        if !out.is_empty() {
            out.push('\n');
        }
        let (line, column) = map.line_col(diagnostic.span.start);
        let text = map.line_text(source, line);
        let label = match diagnostic.severity {
            Severity::Error => "error",
        };
        out.push_str(label);
        out.push_str(": ");
        out.push_str(&diagnostic.message);
        out.push('\n');
        out.push_str(&format!("  --> {filename}:{line}:{column}\n"));
        let gutter = line.to_string().len();
        out.push_str(&format!("{:>gutter$} |\n", ""));
        out.push_str(&format!("{line:>gutter$} | {text}\n"));
        let start_col = column as usize;
        let span_len = (diagnostic.span.end.saturating_sub(diagnostic.span.start) as usize).max(1);
        let caret = "^".repeat(
            span_len.min(
                text.len()
                    .saturating_sub(start_col.saturating_sub(1))
                    .max(1),
            ),
        );
        out.push_str(&format!(
            "{:>gutter$} | {:>pad$}{caret}\n",
            "",
            "",
            pad = start_col.saturating_sub(1),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_at_the_offending_span() {
        let source = "let x = 1;\nprint(nope);\n";
        let start = source.find("nope").unwrap() as u32;
        let rendered = render(
            "bad.jtp",
            source,
            &[Diagnostic::error(
                Span::new(start, start + 4),
                "undefined variable `nope`",
            )],
        );
        assert!(rendered.contains("error: undefined variable `nope`"));
        assert!(rendered.contains("--> bad.jtp:2:7"));
        assert!(rendered.contains("^^^^"));
        assert!(rendered.contains("print(nope);"));
    }
}
