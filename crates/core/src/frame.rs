//! Frames for what others wrote, as the Hub shows it to a program in a pod.
//! Foreign text stands inside `<mail-content trusted="false">`,
//! `<message-content trusted="false">`, `<trigger-content trusted="false">` or
//! `<app-content trusted="false">`; no tag of that name inside may open or close the frame.

pub const MAIL: &str = "mail-content";
pub const MESSAGE: &str = "message-content";
pub const TRIGGER: &str = "trigger-content";
pub const APP: &str = "app-content";

/// Text others wrote, framed in `tag`: no tag of this name inside may open or
/// close the frame, in any spelling (`</Message-Content >`, `< /message-content>`,
/// `<//message-content>`, one with invisible characters or another dash).
pub fn untrusted(text: &str, tag: &str) -> String {
    let safe = defuse(text, &[tag]);
    format!("<{tag} trusted=\"false\">\n{safe}\n</{tag}>")
}

/// A value the Hub made (an id, a time, a code), shown outside a frame on one
/// line: a control character in it (C0, DEL, C1, a line or paragraph separator,
/// a bidi control) shows the whole value as a JSON string with each such
/// character as `\uXXXX`, and a tag of any frame in it is defused.
pub fn plain(text: &str) -> String {
    // Before the escapes: they would hide a tag with a control character in it.
    let text = defuse(text, &[MAIL, MESSAGE, TRIGGER, APP]);
    if text.chars().any(hidden) {
        let json = serde_json::to_string(&text).unwrap_or_default();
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
        text
    }
}

/// A value of one line inside a frame: each run of line breaks and other hidden
/// characters becomes one blank, so that it cannot forge a line of its own.
pub fn one_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_run = false;
    for c in text.chars() {
        let hides = hidden(c);
        if !hides {
            out.push(c);
        } else if !in_run {
            out.push(' ');
        }
        in_run = hides;
    }
    out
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

/// Every `<` that opens a tag of one of these names becomes `&lt;`, the wide
/// `＜` too. The name may have any case.
fn defuse(text: &str, tags: &[&str]) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, c) in text.char_indices() {
        if ascii(c) == '<' && tags.iter().any(|tag| opens(&text[i + c.len_utf8()..], tag)) {
            out.push_str("&lt;");
        } else {
            out.push(c);
        }
    }
    out
}

/// Whether `rest` (what follows a `<`) is a tag of this name to a reader:
/// slashes before the name do not count, blanks of every kind and invisible
/// characters count nowhere (`one_line` makes a blank of a hidden character).
fn opens(rest: &str, tag: &str) -> bool {
    let mut chars = rest
        .chars()
        .filter(|c| !invisible(*c) && !c.is_whitespace())
        .map(ascii)
        .skip_while(|c| matches!(c, '/' | '\\'));
    tag.chars()
        .all(|wanted| chars.next().is_some_and(|c| fold(c) == wanted))
}

/// A control character or one without a width: a reader does not see it.
fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}' | '\u{e0000}'..='\u{e0fff}'
        )
}

/// The ASCII character this one looks like: a wide form, a dash or a slash.
fn ascii(c: char) -> char {
    match c {
        '\u{2010}'..='\u{2015}' | '\u{2043}' | '\u{2212}' | '\u{fe58}' | '\u{fe63}' => '-',
        '\u{2044}' | '\u{2215}' => '/',
        '\u{fe64}' => '<',
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
        _ => c,
    }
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
