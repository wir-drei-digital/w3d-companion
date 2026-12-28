//! `w3d mail`, `w3d contacts`, `w3d message` and `w3d trigger`: the switches,
//! turned into a request of the core. Checks, the call and the text live in `w3d_core::tools`.
use clap::{Args, Subcommand};
use w3d_core::tools::{Compose, Filters, NewTrigger, Request};

#[derive(Subcommand)]
pub enum MailCmd {
    /// Die Ordner des Postfachs.
    Folders {
        /// Die Antwort des Hubs als JSON, eine Zeile.
        #[arg(long)]
        json: bool,
    },
    /// Die neusten Mails eines Ordners.
    List {
        #[command(flatten)]
        filters: FilterArgs,
    },
    /// Mails mit diesem Text.
    Search {
        /// Der Suchtext.
        query: String,
        #[command(flatten)]
        filters: FilterArgs,
    },
    /// Eine Mail ganz lesen.
    Read {
        /// Die Kennung aus mail list.
        #[arg(value_name = "REF")]
        reference: String,
        #[arg(long)]
        json: bool,
    },
    /// Eine Mail als gelesen oder markiert setzen.
    Mark {
        /// Die Kennung aus mail list.
        #[arg(value_name = "REF")]
        reference: String,
        /// Gelesen.
        #[arg(long, conflicts_with = "unseen")]
        seen: bool,
        /// Ungelesen.
        #[arg(long)]
        unseen: bool,
        /// Markiert.
        #[arg(long, conflicts_with = "unflagged")]
        flagged: bool,
        /// Nicht markiert.
        #[arg(long)]
        unflagged: bool,
        #[arg(long)]
        json: bool,
    },
    /// Einen Entwurf ablegen, gesendet wird nichts.
    Draft {
        #[command(flatten)]
        compose: ComposeArgs,
    },
    /// Senden, wo es erlaubt ist, sonst ein Entwurf.
    Send {
        #[command(flatten)]
        compose: ComposeArgs,
        /// Einen Entwurf mit dieser Kennung senden.
        #[arg(long)]
        draft: Option<String>,
    },
}

#[derive(Args)]
pub struct FilterArgs {
    /// Ordner, sonst der Posteingang.
    #[arg(long)]
    folder: Option<String>,
    /// Höchstens so viele Mails.
    #[arg(long)]
    limit: Option<i64>,
    /// Nur ungelesene.
    #[arg(long)]
    unread: bool,
    /// Nur von dieser Adresse oder diesem Namen.
    #[arg(long = "from", value_name = "FROM")]
    sender: Option<String>,
    /// Ab diesem Tag, JJJJ-MM-TT.
    #[arg(long)]
    since: Option<String>,
    /// Vor diesem Tag, JJJJ-MM-TT.
    #[arg(long)]
    before: Option<String>,
    /// Die Antwort des Hubs als JSON, eine Zeile.
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub struct ComposeArgs {
    /// Empfänger, mehrere mit Komma.
    #[arg(long)]
    to: Option<String>,
    /// Kopie an.
    #[arg(long)]
    cc: Option<String>,
    /// Blindkopie an.
    #[arg(long)]
    bcc: Option<String>,
    /// Betreff.
    #[arg(long)]
    subject: Option<String>,
    /// Datei mit dem Text, - für die Eingabe.
    #[arg(long)]
    body_file: Option<String>,
    /// Kennung der Mail, auf die du antwortest.
    #[arg(long)]
    reply_to: Option<String>,
    /// Mit --reply-to: an alle.
    #[arg(long)]
    reply_all: bool,
    /// Mit --reply-to: die Mail zitiert darunter.
    #[arg(long)]
    quote: bool,
    /// Die Antwort des Hubs als JSON, eine Zeile.
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
pub enum MessageCmd {
    /// Die neusten Nachrichten im Eingang.
    List {
        /// Nur ungelesene.
        #[arg(long)]
        unread: bool,
        /// Was diese Sandbox geschickt hat.
        #[arg(long)]
        sent: bool,
        /// Höchstens so viele Nachrichten, bis 100.
        #[arg(long)]
        limit: Option<i64>,
        #[arg(long)]
        json: bool,
    },
    /// Eine Nachricht ganz lesen, mit den Pfaden ihrer Dateien.
    Read {
        /// Die ID aus message list.
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Eine Nachricht schicken.
    Send {
        /// Die ID der Sandbox (sbx_…) oder ein Name, den nur eine trägt.
        #[arg(long)]
        to: String,
        #[command(flatten)]
        text: TextArgs,
    },
    /// Auf eine Nachricht antworten, an ihren Absender.
    Reply {
        /// Die ID der Nachricht, auf die du antwortest.
        id: String,
        #[command(flatten)]
        text: TextArgs,
    },
}

#[derive(Args)]
pub struct TextArgs {
    /// Datei mit dem Text, - für die Eingabe.
    #[arg(long)]
    text_file: String,
    /// Eine Datei mitschicken, mehrmals für mehrere: bis zehn, zusammen 20 MB.
    /// Beim Empfänger heisst sie wie hier, ohne den Ordner.
    #[arg(long)]
    file: Vec<String>,
    /// Die Antwort des Hubs als JSON, eine Zeile.
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
pub enum TriggerCmd {
    /// Deine Auslöser in dieser Sandbox, mit ID, Zustand und den nächsten Zeiten.
    List {
        /// Die Antwort des Hubs als JSON, eine Zeile.
        #[arg(long)]
        json: bool,
    },
    /// Einen Auslöser anlegen. Er ist sofort aktiv.
    /// Nenne genau eines: --schedule, --mail oder --message.
    Create {
        #[command(flatten)]
        new: NewTriggerArgs,
    },
    /// Einen Auslöser pausieren.
    Pause {
        /// Die ID aus trigger list.
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Einen Auslöser fortsetzen, den w3d trigger pausiert hat.
    Resume {
        /// Die ID aus trigger list.
        id: String,
        /// Verwerfen, was in der Pause kam, statt es nachzuarbeiten.
        #[arg(long)]
        discard: bool,
        #[arg(long)]
        json: bool,
    },
    /// Einen Auslöser für immer beenden.
    End {
        /// Die ID aus trigger list.
        id: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args)]
pub struct NewTriggerArgs {
    /// Name. Gibt es ihn im Projekt schon, entsteht kein zweiter Auslöser.
    #[arg(long)]
    name: String,
    /// Zu festen Zeiten, etwa «werktags um 7» oder «jeden Montag um 8».
    #[arg(long, value_name = "TEXT")]
    schedule: Option<String>,
    /// Wenn eine Mail kommt. In der Sandbox einer Person braucht es --from.
    #[arg(long)]
    mail: bool,
    /// Wenn eine Nachricht kommt. Ohne --from startet ihn nur eine Antwort auf
    /// eine Nachricht dieser Sandbox.
    #[arg(long)]
    message: bool,
    /// Wer ihn startet: bei --mail eine Adresse, bei --message die ID der
    /// Sandbox (sbx_…) oder ein Name, den nur eine trägt. Mehrmals für mehrere.
    /// In der Sandbox eines Agenten führt der Admin die Liste der Absender von
    /// Mails: Dort lehnt der Hub --from mit --mail ab.
    #[arg(long)]
    from: Vec<String>,
    /// Bei --mail: nur mit diesem Wort im Betreff.
    #[arg(long)]
    subject: Option<String>,
    /// Name des Projekts, nötig, wenn die Sandbox mehrere hat.
    #[arg(long)]
    project: Option<String>,
    /// Wohin das Ergebnis geht: workbench (Hinweis, die Vorgabe), mail_owner
    /// (Mail ins eigene Postfach), reply (nur mit --mail) oder message_back
    /// (nur mit --message).
    #[arg(long)]
    result: Option<String>,
    /// Datei mit der Anweisung an den Agenten, - für die Eingabe.
    #[arg(long)]
    instruction_file: String,
    /// Die Antwort des Hubs als JSON, eine Zeile.
    #[arg(long)]
    json: bool,
}

fn switch(on: bool, off: bool) -> Option<bool> {
    match (on, off) {
        (true, _) => Some(true),
        (_, true) => Some(false),
        _ => None,
    }
}

impl FilterArgs {
    fn split(self) -> (Filters, bool) {
        (
            Filters {
                folder: self.folder,
                limit: self.limit,
                unread: self.unread,
                from: self.sender,
                since: self.since,
                before: self.before,
            },
            self.json,
        )
    }
}

impl ComposeArgs {
    fn split(self) -> (Compose, bool) {
        (
            Compose {
                to: self.to,
                cc: self.cc,
                bcc: self.bcc,
                subject: self.subject,
                body_file: self.body_file,
                reply_to: self.reply_to,
                reply_all: self.reply_all,
                quote: self.quote,
            },
            self.json,
        )
    }
}

/// The request and whether it asks for JSON.
pub fn mail(command: MailCmd) -> (Request, bool) {
    match command {
        MailCmd::Folders { json } => (Request::MailFolders, json),
        MailCmd::List { filters } => {
            let (filters, json) = filters.split();
            (Request::MailList(filters), json)
        }
        MailCmd::Search { query, filters } => {
            let (filters, json) = filters.split();
            (Request::MailSearch { query, filters }, json)
        }
        MailCmd::Read { reference, json } => (Request::MailRead { reference }, json),
        MailCmd::Mark {
            reference,
            seen,
            unseen,
            flagged,
            unflagged,
            json,
        } => (
            Request::MailMark {
                reference,
                seen: switch(seen, unseen),
                flagged: switch(flagged, unflagged),
            },
            json,
        ),
        MailCmd::Draft { compose } => {
            let (compose, json) = compose.split();
            (Request::MailDraft(compose), json)
        }
        MailCmd::Send { compose, draft } => {
            let (compose, json) = compose.split();
            (Request::MailSend { compose, draft }, json)
        }
    }
}

pub fn message(command: MessageCmd) -> (Request, bool) {
    match command {
        MessageCmd::List {
            unread,
            sent,
            limit,
            json,
        } => (
            Request::MessageList {
                unread,
                sent,
                limit,
            },
            json,
        ),
        MessageCmd::Read { id, json } => (Request::MessageRead { id }, json),
        MessageCmd::Send { to, text } => (
            Request::MessageSend {
                to,
                text_file: text.text_file,
                files: text.file,
            },
            text.json,
        ),
        MessageCmd::Reply { id, text } => (
            Request::MessageReply {
                id,
                text_file: text.text_file,
                files: text.file,
            },
            text.json,
        ),
    }
}

pub fn trigger(command: TriggerCmd) -> (Request, bool) {
    match command {
        TriggerCmd::List { json } => (Request::TriggerList, json),
        TriggerCmd::Create { new } => (
            Request::TriggerCreate(NewTrigger {
                name: new.name,
                schedule: new.schedule,
                mail: new.mail,
                message: new.message,
                from: new.from,
                subject: new.subject,
                project: new.project,
                result: new.result,
                instruction_file: new.instruction_file,
            }),
            new.json,
        ),
        TriggerCmd::Pause { id, json } => (Request::TriggerPause { id }, json),
        TriggerCmd::Resume { id, discard, json } => (Request::TriggerResume { id, discard }, json),
        TriggerCmd::End { id, json } => (Request::TriggerEnd { id }, json),
    }
}
