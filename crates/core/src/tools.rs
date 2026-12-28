//! The commands `mail`, `contacts`, `message` and `trigger`: their arguments for
//! the tools of the Hub and their answer as text, the first three as the program
//! `hub` showed it.
use crate::frame::{self, plain, MAIL, MESSAGE, TRIGGER};
use crate::hub::{self, Environment, FilePart, HubError, ODD};
use crate::ports::{printable, Env};
use crate::App;
use serde_json::{json, Map, Value};
use std::fs::{File, Metadata};
use std::io::Read;
use std::path::Path;

/// The most `w3d` reads of the files of one message. What a message may hold
/// the Hub decides and says; this only keeps a huge file out of the memory. It
/// lies above the limit of the Hub (20 MB) and below the 64 MB up to which the
/// Hub reads on before it refuses, so that its sentence arrives.
const MAX_READ: u64 = 32 * 1024 * 1024;
/// What the Hub says above its own limit.
const TOO_BIG: &str = "Die Dateien sind zu gross: höchstens 20 MB zusammen.";

/// The filters of `mail list` and `mail search`.
#[derive(Debug, Clone, Default)]
pub struct Filters {
    pub folder: Option<String>,
    pub limit: Option<i64>,
    pub unread: bool,
    pub from: Option<String>,
    pub since: Option<String>,
    pub before: Option<String>,
}

/// The switches of `mail draft` and `mail send`.
#[derive(Debug, Clone, Default)]
pub struct Compose {
    pub to: Option<String>,
    pub cc: Option<String>,
    pub bcc: Option<String>,
    pub subject: Option<String>,
    /// A file with the text, `-` for standard input.
    pub body_file: Option<String>,
    pub reply_to: Option<String>,
    pub reply_all: bool,
    pub quote: bool,
}

/// The switches of `trigger create`: exactly one of `schedule`, `mail` and
/// `message` says what starts it.
#[derive(Debug, Clone, Default)]
pub struct NewTrigger {
    pub name: String,
    pub schedule: Option<String>,
    pub mail: bool,
    pub message: bool,
    /// Addresses with `mail`, sandboxes with `message`.
    pub from: Vec<String>,
    pub subject: Option<String>,
    pub project: Option<String>,
    /// One of `RESULTS`; the Hub decides when it is missing.
    pub result: Option<String>,
    /// A file with the instruction, `-` for standard input.
    pub instruction_file: String,
}

/// Where the result of a run may go.
const RESULTS: [&str; 4] = ["workbench", "mail_owner", "reply", "message_back"];

/// One command, as parsed.
#[derive(Debug, Clone)]
pub enum Request {
    MailFolders,
    MailList(Filters),
    MailSearch {
        query: String,
        filters: Filters,
    },
    MailRead {
        reference: String,
    },
    MailMark {
        reference: String,
        seen: Option<bool>,
        flagged: Option<bool>,
    },
    MailDraft(Compose),
    MailSend {
        compose: Compose,
        draft: Option<String>,
    },
    Contacts,
    MessageList {
        unread: bool,
        sent: bool,
        limit: Option<i64>,
    },
    MessageRead {
        id: String,
    },
    MessageSend {
        to: String,
        text_file: String,
        files: Vec<String>,
    },
    MessageReply {
        id: String,
        text_file: String,
        files: Vec<String>,
    },
    TriggerList,
    TriggerCreate(NewTrigger),
    TriggerPause {
        id: String,
    },
    TriggerResume {
        id: String,
        /// Drop what waited instead of working it off.
        discard: bool,
    },
    TriggerEnd {
        id: String,
    },
}

/// What a command printed and its exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub code: u8,
    pub stdout: String,
    pub stderr: String,
}

impl Request {
    /// The paths of the files that go along, as typed.
    fn files(&self) -> &[String] {
        match self {
            Request::MessageSend { files, .. } | Request::MessageReply { files, .. } => files,
            _ => &[],
        }
    }
}

/// Where the text of `--body-file`, `--text-file` and `--instruction-file`
/// comes from.
enum Texts<'a> {
    Read(&'a mut dyn Read),
    /// On a device nothing goes out: no file and no standard input is read.
    Skip,
}

/// The tool and its arguments, without the files; `Err` is a wrong call (exit 2)
/// with its sentence.
fn build(request: &Request, stdin: &mut Texts) -> Result<(&'static str, Value), String> {
    Ok(match request {
        Request::MailFolders => ("list_folders", json!({})),
        Request::MailList(filters) => ("list_mail", filter_args(filters, Map::new())),
        Request::MailSearch { query, filters } => {
            let mut first = Map::new();
            first.insert("query".into(), json!(query));
            ("search_mail", filter_args(filters, first))
        }
        Request::MailRead { reference } => ("read_mail", json!({ "ref": reference })),
        Request::MailMark {
            reference,
            seen,
            flagged,
        } => {
            if seen.is_none() && flagged.is_none() {
                return Err(
                    "Nenne, was sich ändert: --seen, --unseen, --flagged oder --unflagged.".into(),
                );
            }
            (
                "mark_mail",
                json!({ "ref": reference, "seen": seen, "flagged": flagged }),
            )
        }
        Request::MailDraft(compose) => {
            if compose.body_file.is_none() {
                return Err("Es fehlt --body-file.".into());
            }
            ("create_draft", composed(compose, stdin)?)
        }
        Request::MailSend { compose, draft } => match draft.as_deref().filter(|d| !d.is_empty()) {
            Some(draft) => {
                let given = new_mail_flags(compose);
                if !given.is_empty() {
                    return Err(format!(
                        "Mit --draft gelten nicht: {}. Der Entwurf hat seinen Inhalt schon.",
                        given.join(", ")
                    ));
                }
                ("send_mail", json!({ "draft": draft }))
            }
            None => {
                if compose.body_file.is_none() {
                    return Err("Es fehlt --draft oder --body-file.".into());
                }
                ("send_mail", composed(compose, stdin)?)
            }
        },
        Request::Contacts => ("contacts", json!({})),
        Request::MessageList {
            unread,
            sent,
            limit,
        } => (
            "list_messages",
            json!({ "unread": unread.then_some(true), "sent": sent.then_some(true), "limit": limit }),
        ),
        Request::MessageRead { id } => ("read_message", json!({ "id": id })),
        Request::MessageSend { to, text_file, .. } => {
            let text = text_of(text_file, stdin)?;
            ("send_message", json!({ "to": to, "text": text }))
        }
        Request::MessageReply { id, text_file, .. } => {
            let text = text_of(text_file, stdin)?;
            ("send_message", json!({ "in_reply_to": id, "text": text }))
        }
        Request::TriggerList => ("list_triggers", json!({})),
        Request::TriggerCreate(new) => ("create_trigger", new_trigger(new, stdin)?),
        Request::TriggerPause { id } => ("pause_trigger", json!({ "id": id })),
        Request::TriggerResume { id, discard } => {
            let mode = if *discard { "discard" } else { "catch_up" };
            ("resume_trigger", json!({ "id": id, "mode": mode }))
        }
        Request::TriggerEnd { id } => ("end_trigger", json!({ "id": id })),
    })
}

/// The arguments of a new trigger, only those given. The instruction is read last.
fn new_trigger(new: &NewTrigger, stdin: &mut Texts) -> Result<Value, String> {
    let source = match (&new.schedule, new.mail, new.message) {
        (Some(_), false, false) => "time",
        (None, true, false) => "mail",
        (None, false, true) => "message",
        _ => return Err("Nenne genau eines: --schedule, --mail oder --message.".into()),
    };
    if !new.from.is_empty() && source == "time" {
        return Err("--from gilt nur mit --mail oder --message.".into());
    }
    if new.subject.is_some() && source != "mail" {
        return Err("--subject gilt nur mit --mail.".into());
    }
    match new.result.as_deref() {
        Some("reply") if source != "mail" => {
            return Err("--result reply gilt nur mit --mail.".into())
        }
        Some("message_back") if source != "message" => {
            return Err("--result message_back gilt nur mit --message.".into())
        }
        Some(result) if !RESULTS.contains(&result) => {
            return Err("--result kennt workbench, mail_owner, reply und message_back.".into())
        }
        _ => {}
    }
    // An empty filter (an unset variable of the shell) must not go out as none:
    // the trigger would start for more than was meant.
    let given = [
        ("--name", Some(&new.name)),
        ("--schedule", new.schedule.as_ref()),
        ("--subject", new.subject.as_ref()),
        ("--project", new.project.as_ref()),
    ];
    let from = new.from.iter().map(|from| ("--from", Some(from)));
    for (flag, value) in given.into_iter().chain(from) {
        if value.is_some_and(|v| v.trim().is_empty()) {
            return Err(format!("{flag} ist leer."));
        }
    }
    let instruction = text_of(&new.instruction_file, stdin)?;
    // On a device nothing was read: its own refusal follows.
    if matches!(stdin, Texts::Read(_)) && instruction.trim().is_empty() {
        return Err("Die Anweisung ist leer.".into());
    }
    let mut args = Map::new();
    args.insert("name".into(), json!(new.name));
    args.insert("source".into(), json!(source));
    if !new.from.is_empty() {
        args.insert("from".into(), json!(new.from));
    }
    for (key, value) in [
        ("schedule", &new.schedule),
        ("subject", &new.subject),
        ("project", &new.project),
        ("result_to", &new.result),
    ] {
        if let Some(value) = value {
            args.insert(key.into(), json!(value));
        }
    }
    args.insert("instruction".into(), json!(instruction));
    Ok(Value::Object(args))
}

fn filter_args(filters: &Filters, mut args: Map<String, Value>) -> Value {
    args.insert("folder".into(), json!(filters.folder));
    args.insert("limit".into(), json!(filters.limit));
    args.insert("unread".into(), json!(filters.unread.then_some(true)));
    args.insert("from".into(), json!(filters.from));
    args.insert("since".into(), json!(filters.since));
    args.insert("before".into(), json!(filters.before));
    Value::Object(args)
}

/// The arguments of a new mail or a reply.
fn composed(compose: &Compose, stdin: &mut Texts) -> Result<Value, String> {
    for (flag, on) in [
        ("--reply-all", compose.reply_all),
        ("--quote", compose.quote),
    ] {
        if on && compose.reply_to.as_deref().is_none_or(str::is_empty) {
            return Err(format!(
                "{flag} gilt nur mit --reply-to: Nenne die Mail, auf die du antwortest."
            ));
        }
    }
    let mut args = json!({
        "to": compose.to,
        "cc": compose.cc,
        "bcc": compose.bcc,
        "subject": compose.subject,
    });
    if let Some(reply_to) = compose.reply_to.as_deref().filter(|r| !r.is_empty()) {
        args["reply_to"] = json!(reply_to);
        args["reply_all"] = json!(compose.reply_all.then_some(true));
        // `false` goes out: the Hub quotes unless `quote` is exactly false.
        args["quote"] = json!(compose.quote);
    }
    if let Some(path) = &compose.body_file {
        args["body"] = json!(text_of(path, stdin)?);
    }
    Ok(args)
}

/// The switches of a new mail that a send of a draft does not take.
fn new_mail_flags(compose: &Compose) -> Vec<&'static str> {
    let text = |value: &Option<String>| value.as_deref().is_some_and(|v| !v.is_empty());
    [
        ("--to", text(&compose.to)),
        ("--cc", text(&compose.cc)),
        ("--bcc", text(&compose.bcc)),
        ("--subject", text(&compose.subject)),
        ("--body-file", text(&compose.body_file)),
        ("--reply-to", text(&compose.reply_to)),
        ("--reply-all", compose.reply_all),
        ("--quote", compose.quote),
    ]
    .into_iter()
    .filter(|(_, given)| *given)
    .map(|(flag, _)| flag)
    .collect()
}

/// The text of a file, `-` for standard input.
fn text_of(path: &str, stdin: &mut Texts) -> Result<String, String> {
    let stdin = match stdin {
        Texts::Read(stdin) => stdin,
        Texts::Skip => return Ok(String::new()),
    };
    let mut text = String::new();
    let read = if path == "-" {
        stdin.read_to_string(&mut text).map(|_| ())
    } else {
        std::fs::read_to_string(path).map(|t| text = t)
    };
    read.map_err(|_| format!("Die Datei {path} ist nicht lesbar."))?;
    Ok(text)
}

/// The files behind `paths`, whole. A link is followed; the name that goes out
/// is the last part of the path as typed. What the Hub can refuse (number,
/// size, names) it refuses itself.
fn read_files(env: &dyn Env, paths: &[String]) -> Result<Vec<FilePart>, String> {
    let mut left = MAX_READ;
    let mut files = Vec::new();
    for typed in paths {
        let shown = printable(typed);
        let unreadable = |_: std::io::Error| unreadable(&shown);
        let path = match env.current_dir() {
            Some(dir) => dir.join(typed),
            None => typed.into(),
        };
        // Before it is opened: opening a device can already do something.
        if !std::fs::metadata(&path).map_err(unreadable)?.is_file() {
            return Err(no_file(&shown));
        }
        let name = match Path::new(typed).file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => return Err(no_file(&shown)),
        };
        // It would end the line that carries the name to the Hub.
        if name.contains(['\r', '\n']) {
            return Err(format!(
                "Im Namen der Datei «{shown}» steht ein Zeilenumbruch. Benenne sie um."
            ));
        }
        let file = open_at_once(&path).map_err(unreadable)?;
        let found = file.metadata().map_err(unreadable)?;
        let bytes = read_open(&file, &found, left, &shown)?;
        left -= bytes.len() as u64;
        files.push(FilePart { name, bytes });
    }
    Ok(files)
}

fn unreadable(shown: &str) -> String {
    format!("Die Datei {shown} ist nicht lesbar.")
}

fn no_file(shown: &str) -> String {
    format!("«{shown}» ist keine gewöhnliche Datei und geht nicht mit.")
}

/// All of the open `file`, at most `left` bytes. `found` is what it was when it
/// was opened: a FIFO may have taken the place of the file that was looked at,
/// and what somebody writes to meanwhile would go out cut or mixed.
fn read_open(file: &File, found: &Metadata, left: u64, shown: &str) -> Result<Vec<u8>, String> {
    if !found.is_file() {
        return Err(no_file(shown));
    }
    let mut bytes = Vec::new();
    if found.len() <= left {
        // The file may grow meanwhile: one byte more than allowed tells.
        file.take(left + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| unreadable(shown))?;
    }
    if found.len().max(bytes.len() as u64) > left {
        return Err(TOO_BIG.into());
    }
    // Not the number of bytes read: files in /proc say they have none.
    let now = file.metadata().map_err(|_| unreadable(shown))?;
    if now.len() != found.len() || now.modified().ok() != found.modified().ok() {
        return Err(format!(
            "Die Datei {shown} hat sich beim Lesen geändert. Schick sie, wenn niemand mehr in sie schreibt."
        ));
    }
    Ok(bytes)
}

/// Opens for reading and never waits: a FIFO without a writer would hold up a
/// plain open for ever.
fn open_at_once(path: &Path) -> std::io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
    options.open(path)
}

/// The data of the answer as text; `Err` when the data does not fit (exit 3).
pub fn render(request: &Request, data: &Value) -> Result<String, HubError> {
    let shown = match request {
        Request::MailFolders => show_folders(data),
        Request::MailList(_) => show_mails(data, "Keine Mails."),
        Request::MailSearch { .. } => show_mails(data, "Keine Mail gefunden."),
        Request::MailRead { .. } => show_mail(data),
        Request::MailMark { .. } => Ok(format!("Zustand der Mail: {}.", state_words(data))),
        Request::MailDraft(_) | Request::MailSend { .. } => show_written(data),
        Request::Contacts => show_contacts(data),
        Request::MessageList { unread, sent, .. } => {
            let empty = if *sent {
                "Nichts gesendet."
            } else if *unread {
                "Keine ungelesenen Nachrichten."
            } else {
                "Keine Nachrichten."
            };
            show_messages(data, empty)
        }
        Request::MessageRead { .. } => show_read(data),
        Request::MessageSend { .. } | Request::MessageReply { .. } => show_message(data),
        Request::TriggerList => show_triggers(data),
        Request::TriggerCreate(_) => show_created(data),
        Request::TriggerPause { .. } => show_changed(data, "Auslöser pausiert."),
        Request::TriggerResume { .. } => show_changed(data, "Auslöser fortgesetzt."),
        Request::TriggerEnd { .. } => show_changed(data, "Auslöser beendet."),
    };
    shown.map_err(|Odd| HubError::Unreachable(ODD.into()))
}

impl App {
    /// The whole command: check, call, show. Exit 0 done, 1 refused by the
    /// Hub, 2 wrong call, 3 the Hub not reachable or the access broken.
    pub fn hub_command(&self, request: &Request, json: bool, stdin: &mut dyn Read) -> Done {
        let failed = |code: u8, sentence: &str| Done {
            code,
            stdout: String::new(),
            stderr: format!("{sentence}\n"),
        };
        // On a device the call is refused anyway: read no file and no input.
        let (mut texts, paths) = match hub::environment(self.env.as_ref()) {
            Environment::Device => (Texts::Skip, &[][..]),
            Environment::Sandbox => (Texts::Read(stdin), request.files()),
        };
        let (name, args) = match build(request, &mut texts) {
            Ok(call) => call,
            Err(sentence) => return failed(2, &sentence),
        };
        let files = match read_files(self.env.as_ref(), paths) {
            Ok(files) => files,
            Err(sentence) => return failed(2, &sentence),
        };
        let data = match self.hub_tool_with_files(name, args, files) {
            Ok(data) => data,
            // The sentence may come from the Hub: no control character reaches
            // the terminal.
            Err(error) => {
                let sentence = printable(&error.message().replace('\n', " "));
                return failed(error.exit_code(), &sentence);
            }
        };
        let text = if json {
            Ok(data.to_string())
        } else {
            render(request, &data)
        };
        match text {
            Ok(text) => Done {
                code: 0,
                stdout: format!("{text}\n"),
                stderr: String::new(),
            },
            Err(error) => failed(error.exit_code(), error.message()),
        }
    }
}

// ------------------------------------------------------------ how it shows

/// The data does not fit what it shows.
pub(crate) struct Odd;

pub(crate) type Shown = Result<String, Odd>;

const NULL: Value = Value::Null;

/// `value` as `str()` of Python shows it.
fn py_str(value: &Value) -> String {
    match value {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Whether Python takes `value` as true.
pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `value.get(key)`: `None` of Python when missing; a value that is no
/// object does not fit.
pub(crate) fn get<'a>(value: &'a Value, key: &str) -> Result<&'a Value, Odd> {
    match value {
        Value::Object(map) => Ok(map.get(key).unwrap_or(&NULL)),
        _ => Err(Odd),
    }
}

/// `value[key]`: missing does not fit.
pub(crate) fn at<'a>(value: &'a Value, key: &str) -> Result<&'a Value, Odd> {
    value.as_object().and_then(|m| m.get(key)).ok_or(Odd)
}

/// `value.get(key, [])`: a list, empty when missing.
fn list_or_empty<'a>(value: &'a Value, key: &str) -> Result<&'a [Value], Odd> {
    match get(value, key)? {
        Value::Array(items) => Ok(items),
        Value::Null if value.get(key).is_none() => Ok(&[]),
        _ => Err(Odd),
    }
}

/// `value.get(key) or []`.
pub(crate) fn list_or_falsy<'a>(value: &'a Value, key: &str) -> Result<&'a [Value], Odd> {
    match get(value, key)? {
        Value::Array(items) => Ok(items),
        other if !truthy(other) => Ok(&[]),
        _ => Err(Odd),
    }
}

/// `", ".join(value.get(key) or [])`: only text joins.
fn joined(value: &Value, key: &str) -> Result<String, Odd> {
    joined_with(value, key, str::to_string)
}

/// Addresses outside a frame, each through `plain`: in a reply to all they
/// come from the original mail, written by others. The Python showed them raw.
fn addresses(value: &Value, key: &str) -> Result<String, Odd> {
    joined_with(value, key, plain)
}

fn joined_with(value: &Value, key: &str, show: fn(&str) -> String) -> Result<String, Odd> {
    let items = list_or_falsy(value, key)?;
    let texts: Option<Vec<String>> = items.iter().map(|v| v.as_str().map(show)).collect();
    Ok(texts.ok_or(Odd)?.join(", "))
}

/// `len()` of a list of the Hub.
fn count(value: &Value) -> usize {
    match value {
        Value::Array(a) => a.len(),
        Value::Object(o) => o.len(),
        Value::String(s) => s.chars().count(),
        _ => 0,
    }
}

pub(crate) fn plain_of(value: &Value) -> String {
    plain(&py_str(value))
}

fn framed(text: &str) -> String {
    frame::untrusted(text, MESSAGE)
}

fn role(name: &str) -> Option<&'static str> {
    Some(match name {
        "inbox" => "Posteingang",
        "drafts" => "Entwürfe",
        "sent" => "Gesendet",
        "trash" => "Papierkorb",
        "archive" => "Archiv",
        "junk" => "Spam",
        _ => return None,
    })
}

fn held(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "run" => "Ein Lauf eines Auslösers sendet nicht selbst.",
        "not_personal" => "Gesendet wird nur aus der persönlichen Sandbox.",
        "switch_off" => {
            "Senden ist nicht freigeschaltet: Die Person schaltet es in «Mein Konto» frei."
        }
        "agent_account" => "Ein Agentenkonto sendet noch nicht.",
        _ => return None,
    })
}

fn state_words(mail: &Value) -> String {
    let flag = |key: &str| mail.get(key).is_some_and(truthy);
    let mut words = vec![if flag("seen") { "gelesen" } else { "ungelesen" }];
    if flag("answered") {
        words.push("beantwortet");
    }
    if flag("flagged") {
        words.push("markiert");
    }
    words.join(", ")
}

fn kb(size: &Value) -> i64 {
    match size.as_i64() {
        Some(size) => (size.saturating_add(1023).div_euclid(1024)).max(1),
        None => 1,
    }
}

fn show_folders(data: &Value) -> Shown {
    let mut lines = Vec::new();
    for folder in list_or_empty(data, "folders")? {
        let name = py_str(at(folder, "name")?);
        let role = get(folder, "role")?.as_str().and_then(role);
        lines.push(match role {
            Some(role) => format!("{name} ({role})"),
            None => name,
        });
    }
    Ok(if lines.is_empty() {
        "Keine Ordner.".into()
    } else {
        frame::untrusted(&lines.join("\n"), MAIL)
    })
}

fn show_mails(data: &Value, empty: &str) -> Shown {
    let mut lines = Vec::new();
    for mail in list_or_empty(data, "mails")? {
        lines.push(format!(
            "{} | {} | {} | {} | {} KB | {}",
            py_str(get(mail, "ref")?),
            py_str(get(mail, "date")?),
            py_str(get(mail, "from")?),
            py_str(get(mail, "subject")?),
            kb(get(mail, "size")?),
            state_words(mail)
        ));
    }
    Ok(if lines.is_empty() {
        empty.into()
    } else {
        frame::untrusted(&lines.join("\n"), MAIL)
    })
}

fn show_mail(data: &Value) -> Shown {
    let mut attachments = Vec::new();
    for attachment in list_or_falsy(data, "attachments")? {
        attachments.push(format!(
            "{} ({} Bytes)",
            py_str(get(attachment, "name")?),
            py_str(get(attachment, "size")?)
        ));
    }
    let text = |key: &str| -> Result<Option<String>, Odd> {
        Ok(match get(data, key)? {
            Value::Null => None,
            value => Some(py_str(value)),
        })
    };
    let head = [
        ("Kennung", text("ref")?),
        ("Von", text("from")?),
        ("An", Some(joined(data, "to")?)),
        ("Cc", Some(joined(data, "cc")?)),
        ("Datum", text("date")?),
        ("Betreff", text("subject")?),
        ("Message-ID", text("message_id")?),
        (
            "Zustand",
            get(data, "seen")?.is_boolean().then(|| state_words(data)),
        ),
        (
            "Automatisch",
            truthy(get(data, "auto")?).then(|| "ja".into()),
        ),
        ("Anhänge", Some(attachments.join(", "))),
    ];
    let lines: Vec<String> = head
        .into_iter()
        .filter_map(|(label, value)| {
            value
                .filter(|v| !v.is_empty())
                .map(|v| format!("{label}: {v}"))
        })
        .collect();
    let body = get(data, "text")?;
    let body = if truthy(body) {
        py_str(body)
    } else {
        String::new()
    };
    Ok(frame::untrusted(
        &format!("{}\n\n{body}", lines.join("\n")),
        MAIL,
    ))
}

fn recipients(data: &Value) -> Result<String, Odd> {
    let mut parts = Vec::new();
    for (label, key) in [("An", "to"), ("Cc", "cc"), ("Bcc", "bcc")] {
        let values = addresses(data, key)?;
        if !values.is_empty() {
            parts.push(format!("{label}: {values}"));
        }
    }
    Ok(format!("{}.", parts.join(". ")))
}

fn show_written(data: &Value) -> Shown {
    if get(data, "status")?.as_str() == Some("sent") {
        let copy = if truthy(get(data, "copy")?) {
            " Eine Kopie liegt im Ordner Gesendet."
        } else {
            " Die Kopie im Ordner Gesendet liess sich nicht ablegen."
        };
        return Ok(format!(
            "Gesendet an {}.{copy}",
            addresses(data, "recipients")?
        ));
    }
    let reason = get(data, "reason")?.as_str().and_then(held);
    Ok(match reason {
        Some(reason) => format!(
            "Als Entwurf abgelegt, gesendet ist nichts. {reason} {}",
            recipients(data)?
        ),
        None => format!(
            "Entwurf abgelegt. Gesendet ist nichts. {}",
            recipients(data)?
        ),
    })
}

fn show_contacts(data: &Value) -> Shown {
    let mut lines = Vec::new();
    for contact in list_or_empty(data, "contacts")? {
        let kind = if get(contact, "kind")?.as_str() == Some("agent") {
            "Agent"
        } else {
            "Person"
        };
        let head = if get(contact, "way")?.as_str() == Some("send_message") {
            // The id is the address: two sandboxes may share a name, never an id.
            let id = plain_of(get(contact, "id")?);
            let run = if truthy(get(contact, "starts_run")?) {
                "startet dort einen Lauf"
            } else {
                "kommt dort in den Eingang"
            };
            format!("{kind} {id}, w3d message send --to {id}, {run}:")
        } else if truthy(get(contact, "draft")?) {
            format!("{kind}, w3d mail send, als Entwurf: Eine Person schickt ihn ab:")
        } else {
            format!("{kind}, w3d mail send, geht direkt raus:")
        };
        // Name and description are written by others: framed.
        let mut written = vec![py_str(get(contact, "name")?)];
        let description = get(contact, "description")?;
        if truthy(description) {
            written.push(py_str(description));
        }
        lines.push(head);
        lines.push(framed(&written.join("\n")));
    }
    Ok(if lines.is_empty() {
        "Niemand erreichbar.".into()
    } else {
        lines.join("\n")
    })
}

fn files_word(count: usize) -> String {
    if count == 1 {
        "1 Datei".into()
    } else {
        format!("{count} Dateien")
    }
}

/// What became of a message, as its sender or its target sees it.
fn delivery(message: &Value) -> Result<String, Odd> {
    if get(message, "box")?.as_str() == Some("sent") {
        let refused = get(message, "refused")?;
        return Ok(if truthy(refused) {
            format!("nicht zugestellt ({})", plain_of(refused))
        } else {
            "zugestellt".into()
        });
    }
    Ok(if truthy(get(message, "started_run")?) {
        "Lauf gestartet".into()
    } else {
        "liegt im Eingang".into()
    })
}

/// The line of a message the Hub vouches for: ids, time and state, no word of others.
fn head_of(message: &Value) -> Result<String, Odd> {
    let mut parts = if get(message, "box")?.as_str() == Some("sent") {
        vec![
            format!("an {}", plain_of(at(at(message, "to")?, "id")?)),
            delivery(message)?,
        ]
    } else {
        vec![
            format!("von {}", plain_of(at(at(message, "from")?, "id")?)),
            if truthy(get(message, "read")?) {
                "gelesen".into()
            } else {
                "ungelesen".into()
            },
            delivery(message)?,
        ]
    };
    let in_reply_to = get(message, "in_reply_to")?;
    if truthy(in_reply_to) {
        parts.push(format!("Antwort auf {}", plain_of(in_reply_to)));
    }
    let files = get(message, "files")?;
    if truthy(files) {
        parts.push(files_word(count(files)));
    }
    let mut all = vec![plain_of(get(message, "id")?), plain_of(get(message, "at")?)];
    all.extend(parts);
    Ok(all.join(" | "))
}

fn show_messages(data: &Value, empty: &str) -> Shown {
    let messages = match at(data, "messages")? {
        Value::Array(items) => items,
        _ => return Err(Odd),
    };
    let mut blocks = Vec::new();
    for message in messages {
        let name = if get(message, "box")?.as_str() == Some("sent") {
            format!("An: {}", py_str(at(at(message, "to")?, "name")?))
        } else {
            format!("Von: {}", py_str(at(at(message, "from")?, "name")?))
        };
        blocks.push(head_of(message)?);
        let first = get(message, "first_line")?;
        let first = if truthy(first) {
            py_str(first)
        } else {
            String::new()
        };
        blocks.push(framed(&format!("{name}\n{first}")));
    }
    Ok(if blocks.is_empty() {
        empty.into()
    } else {
        blocks.join("\n")
    })
}

fn origin_of(chain: &Value) -> Result<String, Odd> {
    let steps = match chain {
        Value::Array(steps) => steps.as_slice(),
        other if !truthy(other) => &[],
        _ => return Err(Odd),
    };
    let mut out = Vec::new();
    for step in steps {
        out.push(match get(step, "kind")?.as_str() {
            Some("mail") => {
                let verified = if truthy(get(step, "verified")?) {
                    ""
                } else {
                    " (Absender nicht bestätigt)"
                };
                format!("Mail von {}{verified}", py_str(get(step, "from")?))
            }
            Some("time") => "Zeitplan".into(),
            Some("sandbox") => format!("«{}»", py_str(get(step, "name")?)),
            _ => "unbekannt".into(),
        });
    }
    Ok(out.join(" → "))
}

fn show_read(data: &Value) -> Shown {
    let sent = get(data, "box")?.as_str() == Some("sent");
    let mut parts = vec![
        format!(
            "von {} an {}",
            plain_of(at(at(data, "from")?, "id")?),
            plain_of(at(at(data, "to")?, "id")?)
        ),
        delivery(data)?,
    ];
    let in_reply_to = get(data, "in_reply_to")?;
    if truthy(in_reply_to) {
        parts.push(format!("Antwort auf {}", plain_of(in_reply_to)));
    }
    let id = plain_of(get(data, "id")?);
    let mut head = vec![format!("Nachricht {id}"), plain_of(get(data, "at")?)];
    head.extend(parts);
    let mut lines = vec![head.join(" | ")];
    let paths = list_or_falsy(data, "paths")?;
    if !paths.is_empty() {
        // Outside the frame only what the Hub made: the folder and the count.
        // The names are the sender's, so the paths stand inside the frame.
        lines.push(format!("Dateien unter /inbox/{id}/: {}", paths.len()));
    }
    // The Hub says itself why the files of the message are not there.
    let files_error = get(data, "files_error")?;
    if truthy(files_error) {
        lines.push(plain_of(files_error));
    }
    let mut written = vec![
        format!("Von: {}", py_str(at(at(data, "from")?, "name")?)),
        format!("An: {}", py_str(at(at(data, "to")?, "name")?)),
    ];
    let origin = origin_of(get(data, "origin")?)?;
    if !origin.is_empty() {
        written.push(format!("Herkunft: {origin}"));
    }
    if !paths.is_empty() {
        written.push("Dateien:".into());
        written.extend(paths.iter().map(py_str));
    }
    let files = list_or_falsy(data, "files")?;
    if !files.is_empty() && paths.is_empty() {
        let place = if sent {
            "beim Empfänger"
        } else {
            "noch nicht in /inbox"
        };
        let names: Vec<String> = files.iter().map(py_str).collect();
        written.push(format!("Dateien ({place}): {}", names.join(", ")));
    }
    let text = get(data, "text")?;
    let text = if truthy(text) {
        py_str(text)
    } else {
        String::new()
    };
    lines.push(framed(&format!("{}\n\n{text}", written.join("\n"))));
    Ok(lines.join("\n"))
}

fn show_message(data: &Value) -> Shown {
    let run = if truthy(get(data, "started_run")?) {
        "Sie hat dort einen Lauf gestartet."
    } else {
        "Sie liegt dort im Eingang."
    };
    let head = format!(
        "Nachricht {} an {} geschickt. {run}",
        plain_of(get(data, "id")?),
        plain_of(get(data, "to")?)
    );
    Ok(format!(
        "{head}\n{}",
        framed(&format!("An: {}", py_str(get(data, "name")?)))
    ))
}

/// A code of the Hub in words; one `w3d` does not know yet shows as it is.
pub(crate) fn word(code: &Value, known: &[(&str, &str)]) -> String {
    known
        .iter()
        .find(|(name, _)| code.as_str() == Some(name))
        .map_or_else(|| plain_of(code), |(_, word)| word.to_string())
}

fn trigger_state(trigger: &Value) -> Result<String, Odd> {
    let status = word(
        get(trigger, "status")?,
        &[
            ("active", "aktiv"),
            ("paused", "pausiert"),
            ("ended", "beendet"),
        ],
    );
    let reason = get(trigger, "paused_reason")?;
    if !truthy(reason) {
        return Ok(status);
    }
    let reason = word(
        reason,
        &[
            ("by_tool", "mit w3d trigger"),
            ("by_person", "von einem Menschen"),
            ("by_admin", "im Cockpit"),
            ("too_many_runs", "zu viele Läufe in einer Stunde"),
            ("too_many_events", "zu viele Ereignisse warten"),
        ],
    );
    Ok(format!("{status} ({reason})"))
}

/// One trigger: outside the frame what the Hub vouches for (id, codes, times),
/// inside it every free text, each on one line, since a session that read a
/// prepared mail may have written it.
fn trigger_block(trigger: &Value) -> Shown {
    let mut head = vec![plain_of(at(trigger, "id")?)];
    let source = get(trigger, "source")?;
    if truthy(source) {
        head.push(word(
            source,
            &[
                ("time", "nach Zeitplan"),
                ("mail", "bei einer Mail"),
                ("message", "bei einer Nachricht"),
            ],
        ));
    }
    if truthy(get(trigger, "status")?) {
        head.push(trigger_state(trigger)?);
    }
    let result = get(trigger, "result_to")?;
    if truthy(result) {
        let result = word(
            result,
            &[
                ("workbench", "als Hinweis"),
                ("mail_owner", "als Mail ins eigene Postfach"),
                ("reply", "als Antwort auf die Mail"),
                ("message_back", "als Antwort auf die Nachricht"),
            ],
        );
        head.push(format!("Ergebnis {result}"));
    }
    let created_via = get(trigger, "created_via")?;
    if truthy(created_via) {
        let by = word(
            created_via,
            &[
                ("tool", "in einer Sitzung"),
                ("person", "von einem Menschen"),
            ],
        );
        head.push(format!("{by} angelegt"));
    }
    let mut lines = vec![head.join(" | ")];
    let next = list_or_falsy(trigger, "next")?;
    if !next.is_empty() {
        let times: Vec<String> = next.iter().map(plain_of).collect();
        lines.push(format!("Nächste Läufe: {}", times.join(", ")));
    }
    let mut written = Vec::new();
    for (label, key) in [
        ("Name", "name"),
        ("Projekt", "project"),
        ("Wann", "when"),
        ("Anweisung", "instruction"),
    ] {
        let value = get(trigger, key)?;
        if truthy(value) {
            written.push(format!("{label}: {}", frame::one_line(&py_str(value))));
        }
    }
    lines.push(frame::untrusted(&written.join("\n"), TRIGGER));
    Ok(lines.join("\n"))
}

fn show_triggers(data: &Value) -> Shown {
    let triggers = at(data, "triggers")?.as_array().ok_or(Odd)?;
    if triggers.is_empty() {
        return Ok("Keine Auslöser.".into());
    }
    let blocks: Result<Vec<String>, Odd> = triggers.iter().map(trigger_block).collect();
    Ok(blocks?.join("\n"))
}

fn show_created(data: &Value) -> Shown {
    let created = at(data, "created")?.as_bool().ok_or(Odd)?;
    show_changed(
        data,
        if created {
            "Auslöser angelegt."
        } else {
            "Gibt es schon, angelegt ist nichts."
        },
    )
}

fn show_changed(data: &Value, sentence: &str) -> Shown {
    Ok(format!(
        "{sentence}\n{}",
        trigger_block(at(data, "trigger")?)?
    ))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// The look before would refuse it: this is the FIFO that takes the place
    /// of a file after that look.
    #[test]
    fn a_fifo_nobody_writes_to_is_opened_without_waiting_and_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fifo");
        let name = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        // SAFETY: `name` is a C string that lives through the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(open_at_once(&path).unwrap()));
        let file = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the open waited");
        assert_eq!(
            read_open(&file, &file.metadata().unwrap(), 9, "fifo").unwrap_err(),
            "«fifo» ist keine gewöhnliche Datei und geht nicht mit."
        );
    }

    #[test]
    fn a_file_somebody_writes_to_while_it_is_read_does_not_go_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        let changed =
            "Die Datei a.txt hat sich beim Lesen geändert. Schick sie, wenn niemand mehr in sie schreibt.";
        // Opened with six bytes and nine allowed, then it holds `content`.
        let read = |content: &str| {
            std::fs::write(&path, "sechs!").unwrap();
            let file = open_at_once(&path).unwrap();
            let found = file.metadata().unwrap();
            if content != "sechs!" {
                std::fs::write(&path, content).unwrap();
            }
            read_open(&file, &found, 9, "a.txt")
        };
        assert_eq!(read("sechs!").unwrap(), b"sechs!");
        assert_eq!(read("vier").unwrap_err(), changed);
        assert_eq!(read("").unwrap_err(), changed);
        assert_eq!(read("neun Byte").unwrap_err(), changed);
        assert_eq!(read("zehn Bytes").unwrap_err(), TOO_BIG);
    }

    #[test]
    fn a_file_written_anew_with_the_same_length_does_not_go_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "sechs!").unwrap();
        let file = open_at_once(&path).unwrap();
        let found = file.metadata().unwrap();
        let later = found.modified().unwrap() + std::time::Duration::from_secs(1);
        let writer = File::options().write(true).open(&path).unwrap();
        writer.set_modified(later).unwrap();
        let sentence = read_open(&file, &found, 9, "a.txt").unwrap_err();
        assert!(sentence.contains("beim Lesen geändert"), "{sentence}");
    }
}
