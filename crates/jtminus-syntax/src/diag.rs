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
    /// One concrete change that would fix the error. The message stays the
    /// reason; this line tells a new reader what to try next.
    pub help: String,
}

impl Diagnostic {
    pub fn error(span: Span, message: impl Into<String>) -> Self {
        let message = message.into();
        let help = hint(&message);
        Self {
            severity: Severity::Error,
            span,
            message,
            help,
        }
    }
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
        "expected `;`" | "expected `;` after expression" => {
            "End the statement with `;`, as in `print(1);`."
        }
        "expected `{`" => "Open the body with `{`.",
        "expected `}`" => "Close this block with `}`.",
        "expected `(`" => "Open the list with `(`.",
        "expected `)`" => "Close the list with `)`.",
        "expected `]`" => "Close the brackets with `]`.",
        "expected `=`" => "Write `=` between the name and the value, as in `let n = 1;`.",
        "expected `=>`" => "Write `=>` between the pattern and its result, as in `_ => 0`.",
        "expected `:`" => "Write `:` between the name and its type, as in `n: int`.",
        "expected `->`" => "Write `->` before the return type, as in `fn f() -> int`.",
        "expected `>`" => "Close the type arguments with `>`, as in `Box<int>`.",
        "expected `,`" => "Separate the items with `,`.",
        "expected `.`" => "Write `.` before the field or method name.",
        "expected `::`" => "Write `::` between the type and the variant, as in `Option::Some(1)`.",
        "expected `in`" => {
            "Write `in` between the name and the collection, as in `for n in items {`."
        }
        "expected binding name" => "Write a name after `let`, as in `let n = 1;`.",
        "expected function name" => "Write a name after `fn`, as in `fn hello() { print(1); }`.",
        "expected parameter name" => "Name the parameter, as in `fn add(left, right) { left }`.",
        "expected type parameter" => "Name the type parameter, as in `fn id<T>(x: T) -> T { x }`.",
        "expected type" => "Write a type such as `int`, `str`, `[int]`, or a struct name.",
        "expected field name" => "Write the field name, as in `point.x` or `Box { value: 1 }`.",
        "expected variant name" => "Write the variant, as in `Option::Some(1)`.",
        "expected struct name" => "Name the struct, as in `struct Point { x: int }`.",
        "expected enum name" => "Name the enum, as in `enum Color { Red, Blue }`.",
        "expected method name" => "Name the method, as in `fn get(self) -> int { self.x }`.",
        "expected assignment target" => "Write the variable you want to update, as in `n = 1;`.",
        "expected expression" => "Write a value here: a number, a string, a name, or a call.",
        "expected statement" => {
            "Write `let`, `if`, `while`, `for`, `return`, or a call followed by `;`."
        }
        "expected pattern" => "Write a pattern such as `n`, `_`, `true`, or `Option::Some(x)`.",
        "expected index or slice" => "Write an index such as `[0]` or a slice such as `[1..3]`.",
        "expected a string path" => "Quote the file, as in `import \"other.jtm\";`.",
        "expected identifier" => "Write a name made of letters, digits, and `_`.",
        "functions must be at the top level" => {
            "Move this `fn` to the top of the file, or write a closure: `let f = fn() { 1 };`."
        }
        "structs and enums must be at the top level" => {
            "Move the `struct` or `enum` to the top of the file, outside any function."
        }
        "imports must be at the top level" => {
            "Move `import` to the top of the file, before other statements."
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
            "Remove the parameters. A test is `fn test_name() { assert(true); }`.".to_string(),
        );
    }
    if let Some(name) = quoted_after(message, "undefined variable ") {
        return Some(format!(
            "Declare it first with `let {name} = ...;`, or check the spelling."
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
    if message == "return outside of a function" {
        return Some(
            "Put `return` inside a function, or delete it and leave the value as the result."
                .to_string(),
        );
    }
    if message == "break outside of a loop" {
        return Some("Put `break` inside a `while` or `for`, or delete it.".to_string());
    }
    if message == "continue outside of a loop" {
        return Some("Put `continue` inside a `while` or `for`, or delete it.".to_string());
    }
    if message.contains(" is not a function") {
        return Some(
            "Call a function, a closure, or a built-in such as `print`. A struct or enum name is a type."
                .to_string(),
        );
    }
    if message.starts_with("cannot use method ") {
        return Some("Call the method with `()`, as in `value.area()`.".to_string());
    }
    if message.starts_with("cannot use ") && message.contains(" as a value") {
        return Some(
            "Call it with `(...)`. To pass a named function, wrap it: `let f = fn(x) { name(x) };`."
                .to_string(),
        );
    }
    if message.starts_with("cannot assign to ") {
        return Some(
            "Only a `let` binding can be updated. Declare one with `let`, then assign to that name."
                .to_string(),
        );
    }
    if message.starts_with("unknown type ") {
        return Some(
            "Use `int`, `float`, `bool`, `str`, `unit`, `[T]`, `fn(...) -> R`, `Option<T>`, `Result<T, E>`, or a struct or enum declared above this line."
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
        && !message.starts_with("cannot use ?")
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
    if message.contains("empty map needs a type") {
        return Some(
            "Write the map type on the binding, as in `let m: Map<str, int> = map{};`.".to_string(),
        );
    }
    if message.starts_with("type error: cannot ") && message.contains(" and ") {
        return Some(
            "Make both sides the same kind of value. Numbers mix only `int` and `float`. `&&` and `||` need `bool`."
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
            "`len` accepts an array such as `[1, 2]` or a string such as `\"hi\"`.".to_string(),
        );
    }
    if message.contains("cannot push onto") {
        return Some(
            "`push` takes an array first and the new element second, as in `push(items, 1)`."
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
            "Start from `map()` and add entries with `insert(scores, key, value)`.".to_string(),
        );
    }
    if message.contains("cannot convert") && message.contains("to int") {
        return Some(
            "`int` accepts an `int`, a `float`, or a decimal string such as `\"42\"`.".to_string(),
        );
    }
    if message.contains("expected a number") || message.contains("cannot negate") {
        return Some("Pass an `int` or a `float`.".to_string());
    }
    if message.contains("expects bool") || message.contains("cannot assert") {
        return Some("Use a condition that is `true` or `false`, such as `n > 0`.".to_string());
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
        return Some("`for` walks an array, a string, or a range such as `0..n`.".to_string());
    }
    if message.contains("cannot call") {
        return Some("Call a function value, as in `let f = fn(x) { x + 1 }; f(1)`.".to_string());
    }
    if message.contains("cannot read field")
        || message.contains("cannot assign field")
        || message.contains("expected a struct")
    {
        return Some(
            "Use a struct value, then name a field that struct declares, as in `point.x`."
                .to_string(),
        );
    }
    if message.starts_with("cannot use ?") {
        return Some(
            "`?` belongs in a function that returns `Option` or `Result`, and the value must be that same type."
                .to_string(),
        );
    }
    if message.starts_with("cannot infer element type") {
        return Some(
            "Give the empty array a type, as in `let items: [int] = [];`, or put a value in it."
                .to_string(),
        );
    }
    if message.starts_with("non-exhaustive") {
        return Some("Add an arm for the missing case, or finish with `_ => value`.".to_string());
    }
    Some("Change the highlighted expression so its type matches the surrounding code.".to_string())
}

fn runtime_hint(message: &str) -> Option<String> {
    let help = match message {
        "division by zero" => "Check the divisor before dividing, as in `if n != 0 { 1 / n } else { 0 }`.",
        "remainder by zero" => "Check the divisor before using `%`.",
        "integer overflow" => "Use a smaller number, or a `float` when the result does not need to be an exact `int`.",
        "index out of bounds" => "Use an index from `0` up to `len(value) - 1`, and keep a slice's end inside that length.",
        "call stack overflow" => "Stop the recursion with a base case, or rewrite the loop with `while`.",
        "assertion failed" => "The condition was false. Fix the value, or remove the `assert` if this case is allowed.",
        "invalid integer" => "Pass a decimal integer such as `\"42\"` or `\"-7\"`, with no extra letters.",
        _ if message.starts_with("could not read") => {
            "Check the file name and that `import` uses a path relative to the file that contains it."
        }
        _ if message.starts_with("import cycle") => {
            "Remove one of the imports so the files do not load each other."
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
        out.push_str(&format!("   = help: {}\n", diagnostic.help));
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
            "bad.jtm",
            source,
            &[Diagnostic::error(
                Span::new(start, start + 4),
                "undefined variable `nope`",
            )],
        );
        assert!(rendered.contains("error: undefined variable `nope`"));
        assert!(rendered.contains("--> bad.jtm:2:7"));
        assert!(rendered.contains("^^^^"));
        assert!(rendered.contains("print(nope);"));
        assert!(rendered.contains("= help: Declare it first with `let nope = ...;`"));
    }

    #[test]
    fn hints_cover_the_usual_beginner_mistakes() {
        assert!(hint("expected `;` after expression").contains("`;`"));
        assert!(hint("type error: cannot add T and int").contains("numbers"));
        assert!(hint("division by zero").contains("divisor"));
        assert!(hint("something new").contains("highlighted"));
    }
}
