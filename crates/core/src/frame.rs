//! Frames for what others wrote, as the Hub shows it to a program in a pod.
//! Foreign text stands inside `<mail-content trusted="false">`,
//! `<message-content trusted="false">` or `<trigger-content trusted="false">`;
//! no tag of that name inside may open or close the frame.

pub const MAIL: &str = "mail-content";
pub const MESSAGE: &str = "message-content";
pub const TRIGGER: &str = "trigger-content";

/// Text others wrote, framed in `tag`: no tag of this name inside may open or
/// close the frame, in any spelling (`</Message-Content >`, `< /message-content>`).
pub fn untrusted(text: &str, tag: &str) -> String {
    let safe = defuse(text, &[tag]);
    format!("<{tag} trusted=\"false\">\n{safe}\n</{tag}>")
}

/// A value the Hub made (an id, a time, a code), shown outside a frame on one
/// line: a control character in it (C0, DEL, C1, a line or paragraph separator,
/// a bidi control) shows the whole value as a JSON string with each such
/// character as `\uXXXX`, and a tag of any frame in it is defused.
pub fn plain(text: &str) -> String {
    let escaped = if text.chars().any(hidden) {
        let json = serde_json::to_string(text).unwrap_or_default();
        // serde escapes C0 only: the rest of the hidden characters by hand.
        let mut out = String::with_capacity(json.len());
        for c in json.chars() {
            if hidden(c) {
                out.push_str(&format!("\\u{:04x}", c as u32));
            } else {
                out.push(c);
            }
        }
        out
    } else {
        text.to_string()
    };
    defuse(&escaped, &[MAIL, MESSAGE, TRIGGER])
}

/// A character that moves the cursor, steers a terminal or turns the reading
/// direction: control characters, U+2028, U+2029 and the bidi controls.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{2028}' | '\u{2029}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

/// Every `<` that opens a tag of one of these names becomes `&lt;`: spaces and
/// a slash may stand between, the name may have any case.
fn defuse(text: &str, tags: &[&str]) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, c) in text.char_indices() {
        if c == '<' && tags.iter().any(|tag| opens(&text[i + 1..], tag)) {
            out.push_str("&lt;");
        } else {
            out.push(c);
        }
    }
    out
}

/// Whether `rest` (what follows a `<`) is `\s*/?\s*` and then `tag`.
fn opens(rest: &str, tag: &str) -> bool {
    let rest = rest.trim_start_matches(space);
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let mut chars = rest.trim_start_matches(space).chars();
    tag.chars()
        .all(|wanted| chars.next().is_some_and(|c| fold(c) == wanted))
}

/// Whitespace as a regular expression of Python sees it.
fn space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// One character in lower case, with the spellings a case-blind match of
/// Python also takes (`ſ` for `s`, `ı` and `İ` for `i`, the Kelvin sign for `k`).
fn fold(c: char) -> char {
    match c {
        '\u{17f}' => 's',
        '\u{131}' | '\u{130}' => 'i',
        _ => {
            let mut lower = c.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(l), None) => l,
                _ => c,
            }
        }
    }
}
