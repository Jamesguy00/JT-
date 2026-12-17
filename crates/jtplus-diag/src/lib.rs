//! Source diagnostics with a line, a column, and a caret.

#![forbid(unsafe_code)]

use jtplus_span::{LineMap, Span};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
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

    pub fn warning(span: Span, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            span,
            message: message.into(),
        }
    }
}

pub fn render(filename: &str, source: &str, diagnostics: &[Diagnostic]) -> String {
    let lines = LineMap::new(source);
    let mut out = String::new();
    for diagnostic in diagnostics {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&render_one(filename, source, &lines, diagnostic));
    }
    out
}

fn render_one(filename: &str, source: &str, lines: &LineMap, diagnostic: &Diagnostic) -> String {
    let eof = source.len() as u32;
    let start = diagnostic.span.start.min(eof);
    let end = diagnostic.span.end.min(eof).max(start);
    let (line, col) = lines.line_col(start);
    let text = lines.line_text(source, line);
    let (end_line, end_col) = lines.line_col(end);
    let caret_at = (col as usize).saturating_sub(1).min(text.len());
    let caret_end = if end_line == line {
        (end_col as usize).saturating_sub(1).max(caret_at + 1)
    } else {
        text.len().max(caret_at + 1)
    };
    let caret_len = caret_end.saturating_sub(caret_at).max(1);
    let label = match diagnostic.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };
    let number = line.to_string();
    let pad = " ".repeat(number.len());
    let spaces = " ".repeat(caret_at);
    let carets = "^".repeat(caret_len);
    format!(
        "{label}: {message}\n --> {filename}:{line}:{col}\n{pad} |\n{number} | {text}\n{pad} | {spaces}{carets}\n",
        message = diagnostic.message,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn underlines_the_offending_token() {
        let source = "fn main() {\n  print(nope);\n}\n";
        let start = source.find("nope").expect("token") as u32;
        let span = Span::new(start, start + 4);
        let rendered = render(
            "bad.jt",
            source,
            &[Diagnostic::error(span, "undefined variable `nope`")],
        );
        assert!(rendered.contains("error: undefined variable `nope`"));
        assert!(rendered.contains("--> bad.jt:2:9"));
        assert!(rendered.contains("print(nope);"));
        assert!(rendered.contains("^^^^"));
    }

    #[test]
    fn warnings_use_their_label() {
        let rendered = render(
            "w.jt",
            "x\n",
            &[Diagnostic::warning(Span::new(0, 1), "unused")],
        );
        assert!(rendered.starts_with("warning: unused\n"));
    }
}
