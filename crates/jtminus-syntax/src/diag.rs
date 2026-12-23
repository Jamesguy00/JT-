//! Formatted diagnostics with a source snippet.

use crate::span::{LineMap, Span};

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
    /// One concrete change that would fix the error. The message stays the
    /// reason; this line tells a new reader what to try next.
    pub help: String,
    /// Stable catalog id, such as `E0101`. `jtminus explain` prints it.
    pub code: &'static str,
}

impl Diagnostic {
    pub fn error(span: Span, message: impl Into<String>) -> Self {
        let message = message.into();
        let help = hint(&message);
        let code = code_for(&message);
        Self {
            severity: Severity::Error,
            span,
            message,
            help,
            code,
        }
    }

    pub fn warning(span: Span, message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            severity: Severity::Warning,
            span,
            message,
            help: "Use the name, or remove the binding.".to_string(),
            code: "W0001",
        }
    }
}

/// Catalog id for a diagnostic message.
pub fn code_for(message: &str) -> &'static str {
    if message.starts_with("expected") || message.contains("unterminated") {
        "E0001"
    } else if message.starts_with("undefined variable") {
        "E0101"
    } else if message.starts_with("type error") {
        "E0201"
    } else if message.contains("division by zero") {
        "E0301"
    } else if message.contains("overflow") {
        "E0302"
    } else if message.contains("index") {
        "E0303"
    } else if message.starts_with("could not read") || message.contains("import cycle") {
        "E0401"
    } else if message.contains("never used") {
        "W0001"
    } else {
        "E0900"
    }
}

/// A longer explanation for one catalog id.
pub fn explain(code: &str) -> Option<&'static str> {
    Some(match code {
        "E0001" => {
            "E0001 is a syntax error. A sentence ends with `.`, and a block ends with `.name`. Check the highlighted token, then the token just before it."
        }
        "E0101" => {
            "E0101 means the name is not in scope. Declare it with `hold`, or open the file that shares it. Spelling matters."
        }
        "E0201" => {
            "E0201 is a type error. The value's type does not match the type this place needs. Change the value, or change the annotation."
        }
        "E0301" => "E0301 is division by zero. The right side of `/` or `%` must not be 0.",
        "E0302" => "E0302 is integer overflow. A `whole` stays inside 64 bits. Use a smaller number, or split the work.",
        "E0303" => "E0303 is an index error. The index must be inside the list, the text, or the bytes.",
        "E0401" => "E0401 means a file could not be opened. Check the path, and check that two files do not open each other.",
        "W0001" => "W0001 means a `hold` name is never used. Use the name, or remove the binding.",
        "E0900" => "E0900 is an error that does not have a more specific code yet. Read the message and the help line.",
        _ => return None,
    })
}

/// A fix sentence for a diagnostic message. The message text itself stays stable.
pub fn hint(message: &str) -> String {
    let message = message.trim();
    if let Some(help) = syntax_hint(message) {
        return help;
    }
    if let Some(help) = name_hint(message) {
        return help;
    }
    if let Some(help) = type_hint(message) {
        return help;
    }
    if let Some(help) = runtime_hint(message) {
        return help;
    }
    "Change the highlighted code so it follows the rule in the message.".to_string()
}

fn syntax_hint(message: &str) -> Option<String> {
    let help = match message {
        "expected `.`" | "expected `.` after expression" => {
            "End the sentence with `.`, as in `show 1.`."
        }
        "expected `(`" => "Open the list with `(`.",
        "expected `)`" => "Close the list with `)`.",
        "expected `]`" => "Close the brackets with `]`.",
        "expected `=`" => "Write `=` between the name and the value, as in `hold n = 1.`.",
        "expected `:`" => "Write `:` between the name and its type, as in `n: whole`.",
        "expected `>`" => "Close the type parameters with `>`, as in `Box <T>`.",
        "expected `,`" => "Separate the items with `,`.",
        "expected `of`" => "Write `of` before the payload, as in `got of 1`.",
        "expected `to`" => "Write `to` between the key and value types, as in `table of text to whole`.",
        "expected `in`" => {
            "Write `in` between the name and the collection, as in `each n in items.`."
        }
        "expected binding name" => "Write a name after `hold`, as in `hold n = 1.`.",
        "expected task name" => "Write a name after `task`, as in `task hello (). show 1. .hello`.",
        "expected parameter name" => "Name the parameter, as in `task add (left, right). left .add`.",
        "expected type parameter" => "Name the type parameter, as in `task id <T> (x: T) T.`.",
        "expected type" => "Write a type such as `whole`, `text`, `list of whole`, or a form name.",
        "expected field name" => "Write the field name, as in `point's x` or `slot value: whole.`.",
        "expected variant name" => "Write the arm, as in `got of 1` or `Shape's Circle of 3`.",
        "expected form name" => "Name the form, as in `form Point. slot x: whole. .Point`.",
        "expected choice name" => "Name the choice, as in `choice Color. arm Red. .Color`.",
        "expected method name" => "Name the task, as in `task get (self) whole.`.",
        "expected assignment target" => "Write the variable you want to update, as in `redo n = 1.`.",
        "expected expression" => "Write a value here: a number, a string, a name, or a call.",
        "expected statement" => {
            "Write `hold`, `ask`, `repeat`, `each`, `yield`, or a call followed by `.`."
        }
        "expected pattern" => "Write a pattern such as `n`, `_`, `yes`, or `got of x`.",
        "expected index or slice" => "Write an index such as `[0]` or a slice such as `[1..3]`.",
        "expected a string path" => "Quote the file, as in `open \"other.jtm\".`.",
        "expected identifier" => "Write a name made of letters, digits, and `_`.",
        "tasks must be at the top level" => {
            "Move this `task` to the top of the file, or write a closure: `hold f = task (). 1 .task`."
        }
        "forms and choices must be at the top level" => {
            "Move the `form` or `choice` to the top of the file, outside any task."
        }
        "opens must be at the top level" => {
            "Move `open` to the top of the file, before other sentences."
        }
        "self does not take a type" => {
            "Write `self` with no type. The struct is the type of `self`."
        }
        "match must have at least one arm" => "Add an arm, such as `_ => 0`.",
        "unterminated string" => "Close the string with `\"`.",
        "unterminated interpolation" => {
            "Close the `{ ... }` hole, then close the string with `\"`."
        }
        _ => return None,
    };
    Some(help.to_string())
}

fn name_hint(message: &str) -> Option<String> {
    if message == "a test takes no arguments" {
        return Some(
            "Remove the parameters. A test is `task test_name (). assert(yes). .test_name`."
                .to_string(),
        );
    }
    if let Some(name) = quoted_after(message, "undefined variable ") {
        return Some(format!(
            "Declare it first with `hold {name} = ...`, or check the spelling."
        ));
    }
    if let Some(name) = quoted_after(message, "duplicate binding ") {
        return Some(format!(
            "Use a different name, or remove the extra declaration of `{name}`."
        ));
    }
    if let Some(name) = quoted_after(message, "duplicate field ") {
        return Some(format!(
            "Keep one field named `{name}` and delete the other."
        ));
    }
    if let Some(name) = quoted_after(message, "duplicate type parameter ") {
        return Some(format!(
            "Give each type parameter its own name. Rename one `{name}`."
        ));
    }
    if message == "yield outside of a task" {
        return Some(
            "Put `yield` inside a task, or delete it and leave the value as the result."
                .to_string(),
        );
    }
    if message == "leave outside of a loop" {
        return Some("Put `leave` inside a `repeat` or `each`, or delete it.".to_string());
    }
    if message == "skip outside of a loop" {
        return Some("Put `skip` inside a `repeat` or `each`, or delete it.".to_string());
    }
    if message.contains(" is not a function") {
        return Some(
            "Call a task, a closure, or a built-in such as `show`. A form or choice name is a type."
                .to_string(),
        );
    }
    if message.starts_with("cannot use method ") {
        return Some("Call the task with `()`, as in `value's area()`.".to_string());
    }
    if message.starts_with("cannot use ") && message.contains(" as a value") {
        return Some(
            "Call it with `(...)`. To pass a named task, wrap it: `hold f = task (x). name(x) .task`."
                .to_string(),
        );
    }
    if message.starts_with("cannot assign to ") {
        return Some(
            "Only a `hold` binding can be updated. Declare one with `hold`, then `redo` that name."
                .to_string(),
        );
    }
    if message.starts_with("unknown type ") {
        return Some(
            "Use `whole`, `real`, `flag`, `text`, `none`, `list of T`, `task(...) R`, `maybe of T`, `outcome of T, E`, or a form or choice declared above this line."
                .to_string(),
        );
    }
    if message.starts_with("unknown ") || message.starts_with("missing field") {
        return Some(
            "Check the spelling, and declare the type or field before this line.".to_string(),
        );
    }
    if message.starts_with("cannot call field ") {
        return Some(
            "Read the field without `()`, or call a method that exists on this value.".to_string(),
        );
    }
    if message.contains("expects ") && message.contains(" found ") {
        return Some("Pass the number of arguments the function or method asks for.".to_string());
    }
    if message.starts_with("requires type arguments")
        || message.contains(" requires type arguments")
    {
        return Some("Write the type arguments, as in `Box<int>` or `id<int>(1)`.".to_string());
    }
    None
}

fn type_hint(message: &str) -> Option<String> {
    if !message.starts_with("type error:")
        && !message.starts_with("cannot use `or back`")
        && !message.starts_with("cannot infer")
        && !message.starts_with("non-exhaustive")
    {
        return None;
    }
    if let Some(rest) = message.strip_prefix("type error: cannot add ") {
        return Some(format!(
            "`+` adds two numbers or joins two strings. Make both sides numbers, or both sides strings. This expression is {rest}."
        ));
    }
    if message.starts_with("type error: cannot order ") {
        return Some(
            "Order two numbers, or two strings. `\"a\" < \"b\"` compares strings by Unicode scalar value."
                .to_string(),
        );
    }
    if message.contains("empty table needs a type") {
        return Some(
            "Write the table type on the binding, as in `hold m: table of text to whole = table[].`."
                .to_string(),
        );
    }
    if message.starts_with("type error: cannot ") && message.contains(" and ") {
        return Some(
            "Make both sides the same kind of value. Numbers mix only `whole` and `real`. `&&` and `||` need `flag`."
                .to_string(),
        );
    }
    if let Some(rest) = message.strip_prefix("type error: expected ") {
        return Some(format!(
            "Change the value to the expected type, or change the annotation to the type you actually have. This spot is {rest}."
        ));
    }
    if message.contains("cannot take the length") {
        return Some(
            "`len` accepts a list such as `list[1, 2]` or text such as `\"hi\"`.".to_string(),
        );
    }
    if message.contains("cannot push onto") {
        return Some(
            "`push` takes a list first and the new element second, as in `push(items, 1)`."
                .to_string(),
        );
    }
    if message.contains("cannot join") {
        return Some(
            "`join` takes an array of strings and a separator, as in `join(parts, \",\")`."
                .to_string(),
        );
    }
    if message.contains("as a map") || message.contains("needs a map") {
        return Some(
            "Start from `table[]` and add entries with `put(scores, key, value)`.".to_string(),
        );
    }
    if message.contains("cannot convert") && message.contains("to whole") {
        return Some(
            "`whole` accepts a `whole`, a `real`, or a decimal string such as `\"42\"`."
                .to_string(),
        );
    }
    if message.contains("expected a number") || message.contains("cannot negate") {
        return Some("Pass a `whole` or a `real`.".to_string());
    }
    if message.contains("expects flag") || message.contains("cannot assert") {
        return Some("Use a condition that is `yes` or `no`, such as `n > 0`.".to_string());
    }
    if message.contains("cannot index")
        || message.contains("cannot slice")
        || message.contains("assign to index")
    {
        return Some(
            "Index or slice an array or a string, as in `items[0]` or `\"hi\"[0..1]`.".to_string(),
        );
    }
    if message.contains("cannot iterate") {
        return Some("`each` walks a list, text, a table, or a range such as `0..n`.".to_string());
    }
    if message.contains("cannot call") {
        return Some(
            "Call a task value, as in `hold f = task (x). x + 1 .task`. Then `f(1)`.".to_string(),
        );
    }
    if message.contains("cannot read field")
        || message.contains("cannot assign field")
        || message.contains("expected a struct")
    {
        return Some(
            "Use a form value, then name a slot that form declares, as in `point's x`.".to_string(),
        );
    }
    if message.starts_with("cannot use `or back`") {
        return Some(
            "`or back` belongs in a task that returns `maybe` or `outcome`, and the value must be that same type."
                .to_string(),
        );
    }
    if message.starts_with("cannot infer element type") {
        return Some(
            "Give the empty list a type, as in `hold items: list of whole = list[].`, or put a value in it."
                .to_string(),
        );
    }
    if message.starts_with("non-exhaustive") {
        return Some("Add a case for the missing arm, or finish with `case _.`.".to_string());
    }
    Some("Change the highlighted expression so its type matches the surrounding code.".to_string())
}

fn runtime_hint(message: &str) -> Option<String> {
    let help = match message {
        "division by zero" => "Check the divisor before dividing, as in `ask n != 0. 1 / n else. 0 .ask`.",
        "remainder by zero" => "Check the divisor before using `%`.",
        "integer overflow" => "Use a smaller number, or a `real` when the result does not need to be an exact `whole`.",
        "index out of bounds" => "Use an index from `0` up to `len(value) - 1`, and keep a slice's end inside that length.",
        "call stack overflow" => "Stop the recursion with a base case, or rewrite the loop with `while`.",
        "assertion failed" => "The condition was false. Fix the value, or remove the `assert` if this case is allowed.",
        "invalid integer" => "Pass a decimal integer such as `\"42\"` or `\"-7\"`, with no extra letters.",
        _ if message.starts_with("could not read") => {
            "Check the file name and that `open` uses a path relative to the file that contains it."
        }
        _ if message.starts_with("import cycle") => {
            "Remove one of the opens so the files do not load each other."
        }
        _ if message.starts_with("error in ") => {
            "Fix the error in the imported file. The lines below show that file's message."
        }
        _ => return None,
    };
    Some(help.to_string())
}

fn quoted_after<'a>(message: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = message.strip_prefix(prefix)?;
    let rest = rest.strip_prefix('`')?;
    let end = rest.find('`')?;
    Some(&rest[..end])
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
            Severity::Warning => "warning",
        };
        out.push_str(label);
        out.push('[');
        out.push_str(diagnostic.code);
        out.push_str("]: ");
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
        out.push_str(&format!("   = help: {}\n", diagnostic.help));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_at_the_offending_span() {
        let source = "hold x = 1.\nshow nope.\n";
        let start = source.find("nope").unwrap() as u32;
        let rendered = render(
            "bad.jtm",
            source,
            &[Diagnostic::error(
                Span::new(start, start + 4),
                "undefined variable `nope`",
            )],
        );
        assert!(rendered.contains("error[E0101]: undefined variable `nope`"));
        assert!(rendered.contains("--> bad.jtm:2:6"));
        assert!(rendered.contains("^^^^"));
        assert!(rendered.contains("show nope."));
        assert!(rendered.contains("= help: Declare it first with `hold nope = ...`"));
    }

    #[test]
    fn hints_cover_the_usual_beginner_mistakes() {
        assert!(hint("expected `.`").contains("`.`"));
        assert!(hint("type error: cannot add T and int").contains("numbers"));
        assert!(hint("division by zero").contains("divisor"));
        assert!(hint("something new").contains("highlighted"));
    }
}
