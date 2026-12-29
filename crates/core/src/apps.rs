//! `w3d app`: the apps an agent builds in its sandbox and publishes through the
//! Hub. The tools of the Hub know the app and its versions; `git` moves the
//! code; the scripts of the repository of the app (`bun run check`) judge it.
use crate::fetch::{check_remote, find_git};
use crate::frame::{self, one_line, plain};
use crate::hub::{HubError, ODD};
use crate::ports::{printable, Command, Ended, Output, Script};
use crate::tools::{at, get, list_or_falsy, plain_of, truthy, word, Odd, Shown};
use crate::App;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How a version on its way is followed.
#[derive(Debug, Clone, Copy)]
pub struct Follow {
    pub every: Duration,
    pub limit: Duration,
}

impl Default for Follow {
    fn default() -> Self {
        Follow {
            every: Duration::from_secs(2),
            limit: Duration::from_secs(10 * 60),
        }
    }
}

/// One command, as parsed. Where the name of the app is missing it comes from
/// the `app.toml` of the repository the call stands in.
#[derive(Debug, Clone)]
pub enum Request {
    Create {
        name: String,
        title: String,
    },
    Fetch {
        name: String,
    },
    List,
    Publish {
        name: Option<String>,
        /// Follow the version until it is live or failed.
        wait: bool,
    },
    Status {
        name: Option<String>,
        /// Only this version, with its output.
        version: Option<u32>,
    },
    Back {
        name: Option<String>,
        version: u32,
        /// The person agreed although a migration lies between.
        confirm: bool,
        wait: bool,
    },
    Off {
        name: Option<String>,
    },
    Access {
        name: Option<String>,
        /// `public` or `private`.
        access: String,
    },
    Logs {
        name: Option<String>,
        since: Option<String>,
        errors: bool,
    },
}

/// Why a command ends early: its exit code and the sentence for standard error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    pub code: u8,
    pub sentence: String,
}

impl Stop {
    /// Refused or failed.
    fn failed(sentence: impl Into<String>) -> Stop {
        Stop {
            code: 1,
            sentence: sentence.into(),
        }
    }

    /// A wrong call.
    fn wrong(sentence: impl Into<String>) -> Stop {
        Stop {
            code: 2,
            sentence: sentence.into(),
        }
    }

    /// The same end, with a word on how far it came.
    fn and(mut self, more: &str) -> Stop {
        self.sentence.push(' ');
        self.sentence.push_str(more);
        self
    }
}

impl From<HubError> for Stop {
    fn from(error: HubError) -> Stop {
        Stop {
            code: error.exit_code(),
            sentence: printable(&error.message().replace('\n', " ")),
        }
    }
}

impl From<Odd> for Stop {
    fn from(_: Odd) -> Stop {
        HubError::Unreachable(ODD.into()).into()
    }
}

/// Where a command writes. With `json` standard output holds the answer alone,
/// so what is said on the way goes to standard error.
struct Screen<'a> {
    json: bool,
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
}

impl Screen<'_> {
    /// A step on the way, there at once: the reader may stop waiting.
    fn say(&mut self, line: &str) {
        let to = if self.json {
            &mut self.err
        } else {
            &mut self.out
        };
        let _ = writeln!(to, "{line}");
        let _ = to.flush();
    }

    /// The answer: the data as one line of JSON, or its text.
    fn answer(&mut self, data: &Value, text: impl FnOnce(&Value) -> Shown) -> Result<(), Stop> {
        let text = if self.json {
            data.to_string()
        } else {
            text(data)?
        };
        let _ = writeln!(self.out, "{text}");
        let _ = self.out.flush();
        Ok(())
    }
}

/// The repository of an app on this machine.
struct Here {
    root: PathBuf,
    name: String,
}

const NOT_HERE: &str = "Hier ist kein Repository einer App: Von diesem Ordner aufwärts liegt keine app.toml. Geh zuerst in das Repository, es liegt meist unter ~/apps/<name>.";
const NO_GIT: &str = "Auf diesem Rechner fehlt git.";
pub const NO_BUN: &str =
    "Das Programm bun lässt sich nicht starten. In einer Sandbox kommt es mit dem Image.";

/// Whether this is a name the Hub gives an app. Only such a name becomes a folder.
fn proper_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    (2..=30).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

fn interrupted(signal: i32) -> Stop {
    Stop {
        // As a shell says it: 130 after Ctrl-C.
        code: u8::try_from(128 + signal).unwrap_or(1),
        sentence: "Abgebrochen.".into(),
    }
}

impl App {
    /// The whole command. Exit 0 done, 1 refused or failed, 2 wrong call, 3 the
    /// Hub not reachable or the access broken, 4 the version is still on its way.
    pub fn app_command(
        &self,
        request: &Request,
        json: bool,
        out: &mut dyn Write,
        err: &mut dyn Write,
    ) -> u8 {
        let mut screen = Screen { json, out, err };
        match self.app_request(request, &mut screen) {
            Ok(()) => 0,
            Err(stop) => {
                let _ = writeln!(screen.err, "{}", stop.sentence);
                stop.code
            }
        }
    }

    fn app_request(&self, request: &Request, screen: &mut Screen) -> Result<(), Stop> {
        match request {
            Request::Create { name, title } => self.app_create(name, title, screen),
            Request::Fetch { name } => self.app_fetch(name, screen),
            Request::List => {
                let data = self.hub_tool("app_list", json!({}))?;
                screen.answer(&data, show_list)
            }
            Request::Publish { name, wait } => self.app_publish(name.as_deref(), *wait, screen),
            Request::Status { name, version } => {
                let name = self.app_named(name)?;
                let data =
                    self.hub_tool("app_status", json!({ "app": name, "version": version }))?;
                screen.answer(&data, |data| show_status(data, version.is_some()))
            }
            Request::Back {
                name,
                version,
                confirm,
                wait,
            } => {
                let name = self.app_named(name)?;
                let data = self.hub_tool(
                    "app_back",
                    json!({ "app": name, "version": version, "confirm": confirm.then_some(true) }),
                )?;
                if !wait {
                    return screen.answer(&data, |_| Ok(started_again(*version)));
                }
                screen.say(&started_again(*version));
                self.app_follow(&name, *version, screen)
            }
            Request::Off { name } => {
                let name = self.app_named(name)?;
                let data = self.hub_tool("app_off", json!({ "app": name }))?;
                screen.answer(&data, |data| {
                    let name = plain_of(at(at(data, "app")?, "name")?);
                    Ok(format!(
                        "Die App «{name}» ist ausgeschaltet. Ihre Daten bleiben."
                    ))
                })
            }
            Request::Access { name, access } => {
                let name = self.app_named(name)?;
                let data = self.hub_tool("app_access", json!({ "app": name, "access": access }))?;
                screen.answer(&data, show_access)
            }
            Request::Logs {
                name,
                since,
                errors,
            } => {
                if since.as_deref().is_some_and(|since| !is_span(since)) {
                    return Err(Stop::wrong(
                        "--since ist eine Zahl mit m, h oder d, etwa 30m, 1h oder 2d.",
                    ));
                }
                let name = self.app_named(name)?;
                let data = self.hub_tool(
                    "app_logs",
                    json!({ "app": name, "since": since, "errors": errors.then_some(true) }),
                )?;
                screen.answer(&data, show_logs)
            }
        }
    }

    // ------------------------------------------------------ the repository

    fn app_create(&self, name: &str, title: &str, screen: &mut Screen) -> Result<(), Stop> {
        // Before the Hub makes an app: its code would have no place here.
        if proper_name(name) && self.app_folder(name).symlink_metadata().is_ok() {
            return Err(Stop::failed(format!(
                "Unter {} liegt schon etwas, angelegt ist nichts. Gibt es die App schon, holst du sie mit: w3d app fetch {name}",
                shown(&self.app_folder(name))
            )));
        }
        self.ready_for_a_clone()
            .map_err(|stop| stop.and("Angelegt ist nichts."))?;
        let data = self.hub_tool("app_create", json!({ "name": name, "title": title }))?;
        let created = at(&data, "created")?.as_bool().ok_or(Odd)?;
        let name = app_name(at(&data, "app")?)?;
        screen.say(&if created {
            format!("Die App «{name}» ist angelegt.")
        } else {
            format!("Die App «{name}» gibt es schon, angelegt ist nichts.")
        });
        let folder = self.bring(&data).map_err(|stop| Stop {
            sentence: format!(
                "{} Die App gibt es, nur ihr Repository liegt noch nicht hier. Hol es mit: w3d app fetch {name}",
                stop.sentence
            ),
            ..stop
        })?;
        self.brought(data, &folder, screen)
    }

    fn app_fetch(&self, name: &str, screen: &mut Screen) -> Result<(), Stop> {
        let data = self.hub_tool("app_status", json!({ "app": name }))?;
        let folder = self.bring(&data)?;
        self.brought(data, &folder, screen)
    }

    fn brought(&self, mut data: Value, folder: &Path, screen: &mut Screen) -> Result<(), Stop> {
        data["folder"] = json!(folder.to_string_lossy());
        screen.answer(&data, |_| {
            let folder = shown(folder);
            Ok(format!(
                "Das Repository liegt in {folder}. Geh dorthin, lies AGENTS.md und mach einmal: bun install"
            ))
        })
    }

    /// Whether git is there and `~/apps` takes a folder. Leaves nothing behind.
    fn ready_for_a_clone(&self) -> Result<(), Stop> {
        self.git_program()?;
        let apps = self.env.home().join("apps");
        let there = apps.is_dir();
        std::fs::create_dir_all(&apps).map_err(|e| unwritable(&apps, &e))?;
        let tried = tempfile::Builder::new().prefix(".w3d-").tempdir_in(&apps);
        let tried = tried.and_then(|folder| folder.close());
        if !there {
            let _ = std::fs::remove_dir(&apps);
        }
        tried.map_err(|e| unwritable(&apps, &e))
    }

    fn app_folder(&self, name: &str) -> PathBuf {
        self.env.home().join("apps").join(name)
    }

    /// The repository of the app in `data` (`app_create`, `app_status`) at
    /// `~/apps/<name>`, with the identity its commits need: the Hub takes only
    /// commits with the address of who pushes. A clone that is there stays as it
    /// is but for the identity; anything else there is never touched.
    fn bring(&self, data: &Value) -> Result<PathBuf, Stop> {
        let app = at(data, "app")?;
        let name = app_name(app)?;
        let repository = text(app, "repository")?;
        let repository = check_remote(repository).map_err(|_| Odd)?;
        let person = one_line(text(data, "author_name")?);
        let address = text(data, "author_email")?;
        if !address.contains('@') || address.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(Odd.into());
        }
        let folder = self.app_folder(&name);
        match folder.symlink_metadata() {
            Ok(_) => {
                if self.origin(&folder)?.as_deref() != Some(repository.as_str()) {
                    return Err(Stop::failed(format!(
                        "Unter {} liegt etwas anderes als das Repository dieser App. Ich rühre es nicht an.",
                        shown(&folder)
                    )));
                }
                self.sign_as(&folder, &person, address)?;
                return Ok(folder);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(unwritable(&folder, &e)),
        }

        // Beside its place first: what is there under the name is whole.
        let apps = self.env.home().join("apps");
        std::fs::create_dir_all(&apps).map_err(|e| unwritable(&apps, &e))?;
        let beside = tempfile::Builder::new()
            .prefix(".w3d-")
            .tempdir_in(&apps)
            .map_err(|e| unwritable(&apps, &e))?;
        let clone = beside.path().join(&name);
        let ended = self.git_attended(
            &apps,
            vec![
                "clone".into(),
                "--".into(),
                repository.into(),
                clone.clone().into(),
            ],
        )?;
        if ended.code != Some(0) {
            return Err(Stop::failed(format!(
                "git konnte das Repository von «{name}» nicht holen, der Grund steht darüber."
            )));
        }
        self.sign_as(&clone, &person, address)?;
        std::fs::rename(&clone, &folder).map_err(|e| unwritable(&folder, &e))?;
        Ok(folder)
    }

    /// The address a clone was made from, as it is written there; `None` for
    /// anything that is no clone.
    fn origin(&self, root: &Path) -> Result<Option<String>, Stop> {
        let config = root.join(".git").join("config");
        if !config.is_file() {
            return Ok(None);
        }
        let config = utf8(&config)?;
        let output = self.git(
            root,
            &["config", "--file", config, "--get", "remote.origin.url"],
        )?;
        Ok(output
            .success()
            .then(|| output.stdout.trim_end_matches(['\r', '\n']).to_string()))
    }

    fn sign_as(&self, root: &Path, person: &str, address: &str) -> Result<(), Stop> {
        let config = root.join(".git").join("config");
        let config = utf8(&config)?;
        for (key, value) in [("user.name", person), ("user.email", address)] {
            let written = self.git(
                root,
                &[
                    "config",
                    "--file",
                    config,
                    "--replace-all",
                    "--",
                    key,
                    value,
                ],
            )?;
            if !written.success() {
                return Err(Stop::failed(format!(
                    "git konnte in {} nicht eintragen, von wem deine Commits sind.",
                    shown(root)
                )));
            }
        }
        Ok(())
    }

    /// One short question to git.
    fn git(&self, root: &Path, args: &[&str]) -> Result<Output, Stop> {
        let mut all = vec!["-C".to_string(), utf8(root)?.to_string()];
        all.extend(args.iter().map(|a| a.to_string()));
        self.runner
            .run(&Command {
                program: self.git_program()?,
                args: all,
                stdin: None,
                stream: false,
                on_line: None,
                timeout: self.command_timeout,
                cancel: None,
                env: Vec::new(),
            })
            .map_err(|e| Stop::failed(format!("git antwortet nicht: {}", printable(&e))))
    }

    /// A git that goes over the network: it speaks to the person itself, and
    /// asks nobody for a password, the way out of the sandbox signs it in.
    fn git_attended(&self, dir: &Path, args: Vec<OsString>) -> Result<Ended, Stop> {
        self.attended(
            &Script {
                program: self.git_program()?,
                args,
                dir: dir.to_path_buf(),
                env: vec![
                    ("GIT_TERMINAL_PROMPT".into(), "0".into()),
                    ("GIT_ASKPASS".into(), String::new()),
                ],
            },
            NO_GIT,
        )
    }

    fn attended(&self, script: &Script, missing: &str) -> Result<Ended, Stop> {
        let ended = self
            .runner
            .attend(script)
            .map_err(|_| Stop::failed(missing))?;
        match ended.signal {
            Some(signal) => Err(interrupted(signal)),
            None => Ok(ended),
        }
    }

    fn git_program(&self) -> Result<PathBuf, Stop> {
        find_git(self.env.as_ref()).ok_or_else(|| Stop::failed(NO_GIT))
    }

    // ---------------------------------------------- the app of this folder

    /// The nearest folder upwards with an `app.toml`.
    fn app_root(&self) -> Result<PathBuf, Stop> {
        let here = self.env.current_dir().unwrap_or_default();
        here.ancestors()
            .find(|dir| !dir.as_os_str().is_empty() && dir.join("app.toml").is_file())
            .map(Path::to_path_buf)
            .ok_or_else(|| Stop::wrong(NOT_HERE))
    }

    fn app_here(&self) -> Result<Here, Stop> {
        let root = self.app_root()?;
        let name = std::fs::read_to_string(root.join("app.toml"))
            .ok()
            .and_then(|text| toml::from_str::<toml::Table>(&text).ok())
            .and_then(|table| table.get("name")?.as_str().map(str::to_string))
            .filter(|name| proper_name(name))
            .ok_or_else(|| {
                Stop::failed(format!(
                    "In {} steht kein gültiger Name der App: name = \"…\", wie im Hub.",
                    shown(&root.join("app.toml"))
                ))
            })?;
        Ok(Here { root, name })
    }

    fn app_named(&self, name: &Option<String>) -> Result<String, Stop> {
        match name {
            Some(name) => Ok(name.clone()),
            None => Ok(self.app_here()?.name),
        }
    }

    /// `bun run <name>` with all arguments, in the repository of the app.
    pub fn app_script(&self, name: &str, args: &[OsString]) -> Result<Script, Stop> {
        let root = self.app_root()?;
        // Without them each script ends in an error that does not say why.
        if name != "migration" && !root.join("node_modules").is_dir() {
            return Err(Stop::failed(format!(
                "In {} fehlen die Pakete der App. Mach dort zuerst: bun install",
                shown(&root)
            )));
        }
        let mut all: Vec<OsString> = vec!["run".into(), name.into()];
        all.extend(args.iter().cloned());
        Ok(Script {
            program: "bun".into(),
            args: all,
            dir: root,
            env: Vec::new(),
        })
    }

    /// The commit to publish: all of it committed, on `main`.
    fn committed(&self, root: &Path) -> Result<String, Stop> {
        let ask = |args: &[&str]| -> Result<Option<String>, Stop> {
            let output = self.git(root, args)?;
            Ok(output
                .success()
                .then(|| output.stdout.trim_end_matches(['\r', '\n']).to_string()))
        };
        if ask(&["rev-parse", "--show-prefix"])?.as_deref() != Some("") {
            return Err(Stop::failed(format!(
                "{} liegt nicht zuoberst in einem Repository von git.",
                shown(&root.join("app.toml"))
            )));
        }
        if ask(&["branch", "--show-current"])?.as_deref() != Some("main") {
            return Err(Stop::failed(
                "Veröffentlicht wird nur von main. Wechsle dorthin und hol deine Änderung herein.",
            ));
        }
        let open = ask(&[
            "--no-optional-locks",
            "-c",
            "core.quotePath=false",
            "status",
            "--porcelain",
            "--untracked-files=normal",
        ])?
        .ok_or_else(|| Stop::failed("git status antwortet nicht wie erwartet."))?;
        if !open.is_empty() {
            let files: Vec<String> = open
                .lines()
                .take(5)
                .map(|line| printable(line.get(3..).unwrap_or(line)))
                .collect();
            let more = if open.lines().count() > files.len() {
                " und weitere"
            } else {
                ""
            };
            return Err(Stop::failed(format!(
                "Nicht alles ist committet: {}{more}. Mach zuerst einen Commit, veröffentlicht ist nichts.",
                files.join(", ")
            )));
        }
        ask(&["rev-parse", "--verify", "HEAD"])?
            .filter(|id| id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| Stop::failed("In diesem Repository gibt es noch keinen Commit."))
    }

    // --------------------------------------------------------- the versions

    /// Checks, pushes and publishes exactly one commit: the one that was there
    /// when the check began.
    fn app_publish(
        &self,
        given: Option<&str>,
        wait: bool,
        screen: &mut Screen,
    ) -> Result<(), Stop> {
        let Here { root, name } = self.app_here()?;
        if let Some(given) = given.filter(|given| *given != name) {
            return Err(Stop::wrong(format!(
                "Hier liegt die App «{name}», nicht «{}». Geh in das Repository der App, die du veröffentlichen willst.",
                printable(given)
            )));
        }
        let commit = self.committed(&root)?;
        // Before the check, which takes a while: the Hub knows this app, and
        // this is its repository.
        let known = self.hub_tool("app_status", json!({ "app": name }))?;
        let repository = text(at(&known, "app")?, "repository")?;
        if self.origin(&root)?.as_deref() != Some(repository) {
            return Err(Stop::failed(format!(
                "Dieses Repository gehört nicht zur App «{name}». Ihres holst du mit: w3d app fetch {name}"
            )));
        }
        // A publish that was broken off here goes on in the Hub: once more
        // would be refused, or make the same version twice.
        if let Some(version) = on_its_way(&known, &commit)? {
            let sentence =
                format!("Version {version} von «{name}» mit diesem Commit ist schon unterwegs.");
            if !wait {
                let data = json!({ "version": version });
                return screen.answer(&data, |_| Ok(sentence));
            }
            screen.say(&sentence);
            return self.app_follow(&name, version, screen);
        }

        let check = self.app_script("check", &[])?;
        screen.say("Zuerst die Prüfung: w3d app check");
        if self.attended(&check, NO_BUN)?.code != Some(0) {
            return Err(Stop::failed(
                "Die Prüfung ist nicht gut, was fehlt, steht darüber. Veröffentlicht ist nichts.",
            ));
        }
        if self.committed(&root)? != commit {
            return Err(Stop::failed(
                "Während der Prüfung kam ein Commit dazu. Veröffentlicht ist nichts, fang nochmals an.",
            ));
        }
        let pushed = self.git_attended(
            &root,
            vec![
                "push".into(),
                "origin".into(),
                format!("{commit}:refs/heads/main").into(),
            ],
        )?;
        if pushed.code != Some(0) {
            return Err(Stop::failed(
                "git push ist gescheitert, der Grund steht darüber. Veröffentlicht ist nichts. Hat jemand anderes gepusht, hol es zuerst mit: git pull --rebase",
            ));
        }
        let (data, version) = self
            .hub_tool("app_publish", json!({ "app": name, "commit": commit }))
            .map_err(Stop::from)
            .and_then(|data| {
                let version = number(at(&data, "version")?)?;
                Ok((data, version))
            })
            .map_err(|stop| {
                let more = if stop.code == 3 {
                    "Der Commit ist gepusht. Ob die Version schon unterwegs ist, zeigt: w3d app status"
                } else {
                    "Der Commit ist gepusht, veröffentlicht ist er nicht."
                };
                stop.and(more)
            })?;
        let sentence = format!("Version {version} von «{name}» ist unterwegs.");
        if !wait {
            return screen.answer(&data, |_| Ok(sentence));
        }
        screen.say(&sentence);
        self.app_follow(&name, version, screen)
    }

    /// Looks at a version until it is live or failed. A Hub that is away for a
    /// moment (it restarts) does not end this, the limit does.
    fn app_follow(&self, name: &str, version: u32, screen: &mut Screen) -> Result<(), Stop> {
        let more =
            format!("Version {version} ist angenommen. Wie es steht, zeigt: w3d app status {name}");
        let started = Instant::now();
        let mut said = String::new();
        loop {
            let last = self.hub_tool("app_status", json!({ "app": name, "version": version }));
            match &last {
                Ok(data) => {
                    let now = version_now(data, version).map_err(|e| Stop::from(e).and(&more))?;
                    match now {
                        Now::Live => return screen.answer(data, |data| show_live(data, version)),
                        Now::Failed => {
                            let row = one_version(data, version)?;
                            if screen.json {
                                screen.answer(data, |_| Ok(String::new()))?;
                            } else {
                                let _ = writeln!(screen.err, "{}", show_output(row, OUTPUT_END)?);
                            }
                            return Err(Stop::failed(show_failure(data, row, version)?));
                        }
                        Now::OnItsWay(state) if state != said => {
                            screen.say(&format!("Version {version}: {state}."));
                            said = state;
                        }
                        Now::OnItsWay(_) => {}
                    }
                }
                Err(error) if error.exit_code() == 3 => {}
                Err(error) => return Err(Stop::from(error.clone()).and(&more)),
            }
            if started.elapsed() + self.follow.every > self.follow.limit {
                let data = last.map_err(|error| Stop::from(error).and(&more))?;
                if screen.json {
                    screen.answer(&data, |_| Ok(String::new()))?;
                }
                return Err(Stop {
                    code: ON_ITS_WAY,
                    sentence: format!(
                        "Version {version} ist noch unterwegs, ich warte nicht länger. Wie es steht, zeigt: w3d app status {name}"
                    ),
                });
            }
            std::thread::sleep(self.follow.every);
        }
    }
}

/// The exit code of a wait that ended before the version did.
const ON_ITS_WAY: u8 = 4;

/// How a version stands, as whoever waits for it sees it.
enum Now {
    Live,
    Failed,
    OnItsWay(String),
}

fn version_now(data: &Value, version: u32) -> Result<Now, Odd> {
    let row = one_version(data, version)?;
    let state = at(row, "state")?;
    Ok(match plain_of(state).as_str() {
        "live" => Now::Live,
        "failed" => Now::Failed,
        // One that went live before is replaced again when it does not start;
        // without a failure a newer one took its place.
        "replaced" if truthy(get(row, "failure")?) => Now::Failed,
        "replaced" => Now::Live,
        _ => Now::OnItsWay(version_state(state)),
    })
}

/// The number of the newest version, when it is this commit and neither live nor
/// over.
fn on_its_way(status: &Value, commit: &str) -> Result<Option<u32>, Odd> {
    let Some(newest) = versions(status)?.first() else {
        return Ok(None);
    };
    let version = number(at(newest, "number")?)?;
    let same = at(newest, "commit")?.as_str() == Some(commit);
    let goes = matches!(version_now(status, version)?, Now::OnItsWay(_));
    Ok((same && goes).then_some(version))
}

fn started_again(version: u32) -> String {
    format!("Version {version} startet wieder. Die Daten bleiben, wie sie sind.")
}

fn unwritable(path: &Path, error: &std::io::Error) -> Stop {
    Stop::failed(format!("{} geht nicht: {error}", shown(path)))
}

fn shown(path: &Path) -> String {
    printable(&path.display().to_string())
}

fn utf8(path: &Path) -> Result<&str, Stop> {
    path.to_str().ok_or_else(|| {
        Stop::failed(format!(
            "Der Ordner {} hat Zeichen im Namen, die git nicht sicher bekommt.",
            shown(path)
        ))
    })
}

/// `30m`, `1h`, `2d`.
fn is_span(text: &str) -> bool {
    let digits = text.trim_end_matches(['m', 'h', 'd']);
    text.len() == digits.len() + 1
        && (1..=4).contains(&digits.len())
        && digits.bytes().all(|b| b.is_ascii_digit())
}

// ------------------------------------------------------------ how it shows

/// How much of the output of a version `publish` and `back` show.
const OUTPUT_END: usize = 60;

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, Odd> {
    at(value, key)?.as_str().ok_or(Odd)
}

fn number(value: &Value) -> Result<u32, Odd> {
    value.as_u64().and_then(|n| n.try_into().ok()).ok_or(Odd)
}

fn app_name(app: &Value) -> Result<String, Odd> {
    let name = text(app, "name")?;
    if proper_name(name) {
        Ok(name.to_string())
    } else {
        Err(Odd)
    }
}

fn versions(data: &Value) -> Result<&[Value], Odd> {
    at(data, "versions")?
        .as_array()
        .map(Vec::as_slice)
        .ok_or(Odd)
}

fn one_version(data: &Value, version: u32) -> Result<&Value, Odd> {
    versions(data)?
        .iter()
        .find(|row| row.get("number").and_then(Value::as_u64) == Some(version.into()))
        .ok_or(Odd)
}

fn version_state(state: &Value) -> String {
    word(
        state,
        &[
            ("queued", "wartet"),
            ("building", "wird gebaut"),
            ("rehearsing", "Migrationen werden an einer Kopie geprobt"),
            ("migrating", "Migrationen laufen"),
            ("starting", "startet"),
            ("live", "live"),
            ("failed", "gescheitert"),
            ("replaced", "abgelöst"),
        ],
    )
}

fn app_state(app: &Value) -> Result<String, Odd> {
    let by_admin = get(app, "off_by")?.as_str() == Some("admin");
    let state = at(app, "state")?;
    if by_admin && state.as_str() == Some("off") {
        return Ok("von einem Admin ausgeschaltet".into());
    }
    Ok(word(
        state,
        &[
            ("new", "noch nie live"),
            ("running", "läuft"),
            ("off", "ausgeschaltet"),
            ("failed", "abgestürzt"),
        ],
    ))
}

/// Nothing from a Hub that does not know the setting yet.
fn is_public(app: &Value) -> Result<Option<bool>, Odd> {
    Ok(get(app, "access")?
        .as_str()
        .map(|access| access == "public"))
}

fn show_access(data: &Value) -> Shown {
    let app = at(data, "app")?;
    let name = plain_of(at(app, "name")?);
    let address = plain_of(at(app, "address")?);
    // What is open says the Hub, which reads the code of the app. One before that says nothing of it.
    let note = get(app, "note")?;
    let open = if truthy(note) {
        plain_of(note)
    } else {
        "Welche Seiten ohne Anmeldung offen sind, bestimmt der Code der App.".into()
    };
    Ok(if is_public(app)?.ok_or(Odd)? {
        format!("Die App «{name}» ist öffentlich: {address}\n{open}")
    } else {
        format!("Die App «{name}» ist privat: {address}\nNur wer Zugang hat, kann sie öffnen.")
    })
}

/// Free text an agent wrote, one line for each label. Nothing without any.
fn written(lines: &[(String, &Value)]) -> Option<String> {
    let lines: Vec<String> = lines
        .iter()
        .filter_map(|(label, value)| Some(format!("{label}: {}", one_line(value.as_str()?))))
        .collect();
    (!lines.is_empty()).then(|| frame::untrusted(&lines.join("\n"), frame::APP))
}

fn show_list(data: &Value) -> Shown {
    let apps = at(data, "apps")?.as_array().ok_or(Odd)?;
    if apps.is_empty() {
        return Ok("Keine Apps.".into());
    }
    let mut lines = Vec::new();
    let mut titles = Vec::new();
    for app in apps {
        let name = plain_of(at(app, "name")?);
        let mut parts = vec![name.clone(), app_state(app)?];
        if is_public(app)? == Some(true) {
            parts.push("öffentlich".into());
        }
        let live = get(app, "live")?;
        if truthy(live) {
            parts.push(format!("live ist Version {}", number(at(live, "number")?)?));
        }
        parts.push(plain_of(at(app, "address")?));
        lines.push(parts.join(" | "));
        titles.push((name, get(app, "title")?));
    }
    lines.extend(written(&titles));
    Ok(lines.join("\n"))
}

/// The app, then its versions, the newest first. What the Hub vouches for (ids,
/// states, times, its own sentences) stands outside the frame.
fn show_status(data: &Value, with_output: bool) -> Shown {
    let app = at(data, "app")?;
    let mut lines = vec![format!(
        "{} | {} | {}",
        plain_of(at(app, "name")?),
        app_state(app)?,
        plain_of(at(app, "address")?)
    )];
    let reason = get(app, "reason")?;
    if truthy(reason) {
        lines.push(format!("Grund: {}", plain_of(reason)));
    }
    let note = get(app, "note")?;
    if truthy(note) {
        lines.push(format!("Hinweis: {}", plain_of(note)));
    }
    if let Some(public) = is_public(app)? {
        lines.push(if public {
            "Zugang: öffentlich".into()
        } else {
            "Zugang: privat".into()
        });
    }
    lines.push(format!("Kennung: {}", plain_of(at(app, "id")?)));
    lines.push(format!("Repository: {}", plain_of(at(app, "repository")?)));
    let live = get(app, "live")?;
    lines.push(if truthy(live) {
        format!(
            "Live: Version {}, Commit {}, seit {}",
            number(at(live, "number")?)?,
            plain_of(at(live, "commit")?),
            plain_of(get(live, "live_at")?)
        )
    } else {
        "Live: keine Version".into()
    });
    let mut free = vec![("Titel".to_string(), get(app, "title")?)];
    let rows = versions(data)?;
    if rows.is_empty() {
        lines.push("Noch keine Version. Veröffentlichen: w3d app publish".into());
    } else {
        lines.push("Versionen:".into());
    }
    for row in rows {
        let number = number(at(row, "number")?)?;
        let commit: String = plain_of(at(row, "commit")?).chars().take(12).collect();
        lines.push(format!(
            "  {number} | {} | {commit} | {}",
            version_state(at(row, "state")?),
            plain_of(get(row, "published_at")?)
        ));
        let failure = get(row, "failure")?;
        if truthy(failure) {
            lines.push(format!("    Grund: {}", plain_of(failure)));
            if !with_output {
                lines.push(format!(
                    "    Ausgabe: w3d app status {} --version {number}",
                    plain_of(at(app, "name")?)
                ));
            }
        }
        free.push((format!("Version {number}"), get(row, "subject")?));
    }
    lines.extend(written(&free));
    if with_output {
        for row in rows {
            lines.push(show_output(row, usize::MAX)?);
        }
    }
    Ok(lines.join("\n"))
}

/// The end of what the build and the migrations printed: code of the app wrote it.
fn show_output(row: &Value, most: usize) -> Shown {
    let output = get(row, "output")?.as_str().unwrap_or_default();
    let all: Vec<String> = output
        .lines()
        .map(|line| one_line(&printable(line)))
        .collect();
    if output.trim().is_empty() {
        return Ok("Eine Ausgabe gibt es nicht.".into());
    }
    let end = &all[all.len().saturating_sub(most)..];
    let head = if end.len() < all.len() {
        format!(
            "Das Ende der Ausgabe, {} von {} Zeilen:",
            end.len(),
            all.len()
        )
    } else {
        "Die Ausgabe:".into()
    };
    Ok(format!(
        "{head}\n{}",
        frame::untrusted(&end.join("\n"), frame::APP)
    ))
}

fn show_live(data: &Value, version: u32) -> Shown {
    let app = at(data, "app")?;
    if at(one_version(data, version)?, "state")?.as_str() != Some("live") {
        return Ok(format!(
            "Version {version} war live, inzwischen hat eine neuere sie abgelöst."
        ));
    }
    Ok(format!(
        "Version {version} ist live: {}",
        plain_of(at(app, "address")?)
    ))
}

fn show_failure(data: &Value, row: &Value, version: u32) -> Shown {
    let app = at(data, "app")?;
    let live = get(app, "live")?;
    let rest = if truthy(live) && at(app, "state")?.as_str() == Some("running") {
        format!("Version {} läuft weiter.", number(at(live, "number")?)?)
    } else {
        "Es läuft keine Version.".into()
    };
    let failure = get(row, "failure")?;
    let failure = if truthy(failure) {
        plain(failure.as_str().ok_or(Odd)?)
    } else {
        "Einen Grund nennt der Hub nicht.".into()
    };
    Ok(format!(
        "Version {version} ist gescheitert. {failure} {rest}"
    ))
}

/// What the app printed: it may repeat what a visitor typed.
fn show_logs(data: &Value) -> Shown {
    at(data, "lines")?;
    let mut lines = Vec::new();
    for line in list_or_falsy(data, "lines")? {
        let version = get(line, "version")?;
        let version = if truthy(version) {
            format!(" | Version {}", number(version)?)
        } else {
            String::new()
        };
        lines.push(format!(
            "{}{version} | {}",
            plain_of(at(line, "at")?),
            one_line(&printable(text(line, "text")?))
        ));
    }
    if lines.is_empty() {
        return Ok("Keine Zeilen.".into());
    }
    let framed = frame::untrusted(&lines.join("\n"), frame::APP);
    Ok(if truthy(get(data, "truncated")?) {
        format!(
            "Nur die neusten {} Zeilen, es gab mehr:\n{framed}",
            lines.len()
        )
    } else {
        framed
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_name_of_the_hub_becomes_a_folder() {
        for good in ["ferien", "a1", "a-b-3", &"a".repeat(30)] {
            assert!(proper_name(good), "{good}");
        }
        let long = "a".repeat(31);
        for bad in [
            "", "a", "Ferien", "1a", "-a", "../x", "a/b", ".a", "a b", "ä1", "a\n", &long,
        ] {
            assert!(!proper_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_span_is_a_number_and_one_letter() {
        for good in ["1h", "30m", "2d", "9999m"] {
            assert!(is_span(good), "{good}");
        }
        for bad in ["", "h", "1", "1hh", "1w", "-1h", "1 h", "12345m", "1h30m"] {
            assert!(!is_span(bad), "{bad}");
        }
    }
}
