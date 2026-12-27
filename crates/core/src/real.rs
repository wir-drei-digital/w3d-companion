//! The real implementations of the ports. The tests never use these against
//! the real home, network, keychain or CLIs of the person.
use crate::ports::{
    printable, Browser, Command, Ended, Env, Http, HttpRequest, HttpResponse, LineSink, Method, Os,
    Output, Runner, Script, Secrets,
};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

pub struct RealEnv;

impl Env for RealEnv {
    fn home(&self) -> PathBuf {
        windows_folder("USERPROFILE")
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn config_dir(&self) -> PathBuf {
        windows_folder("APPDATA")
            .or_else(dirs::config_dir)
            .unwrap_or_else(|| self.home().join(".config"))
    }

    fn os(&self) -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Linux
        }
    }

    fn arch(&self) -> String {
        match std::env::consts::ARCH {
            "aarch64" => "arm64".into(),
            "x86_64" => "amd64".into(),
            other => other.into(),
        }
    }

    fn path(&self) -> Vec<PathBuf> {
        std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default()
    }

    fn now(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    fn shell_profile(&self) -> Option<PathBuf> {
        if cfg!(windows) {
            return None;
        }
        let shell = std::env::var("SHELL").unwrap_or_default();
        let home = self.home();
        Some(if shell.ends_with("zsh") {
            home.join(".zprofile")
        } else if shell.ends_with("bash") {
            if cfg!(target_os = "macos") {
                home.join(".bash_profile")
            } else {
                home.join(".bashrc")
            }
        } else {
            home.join(".profile")
        })
    }

    fn known_program_dirs(&self) -> Vec<PathBuf> {
        let dirs: &[&str] = if cfg!(windows) {
            &[
                r"C:\Program Files\Git\cmd",
                r"C:\Program Files (x86)\Git\cmd",
            ]
        } else if cfg!(target_os = "macos") {
            &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"]
        } else {
            &["/usr/local/bin", "/usr/bin", "/bin"]
        };
        dirs.iter().map(PathBuf::from).collect()
    }

    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn dir_exists(&self, path: &std::path::Path) -> bool {
        path.is_dir()
    }

    fn current_dir(&self) -> Option<PathBuf> {
        std::env::current_dir().ok()
    }

    #[cfg(unix)]
    fn host_name(&self) -> Option<String> {
        let mut buffer = [0u8; 256];
        // SAFETY: the buffer is valid for its whole length; gethostname writes
        // at most that many bytes.
        let done = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) };
        if done != 0 {
            return None;
        }
        let end = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
        Some(String::from_utf8_lossy(&buffer[..end]).into_owned())
    }

    #[cfg(windows)]
    fn host_name(&self) -> Option<String> {
        std::env::var("COMPUTERNAME").ok()
    }

    #[cfg(windows)]
    fn user_path(&self) -> Result<Vec<String>, String> {
        let value = windows_path::read()?;
        Ok(value
            .map(|(text, _)| text)
            .unwrap_or_default()
            .split(';')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect())
    }

    #[cfg(not(windows))]
    fn user_path(&self) -> Result<Vec<String>, String> {
        Err("Den Pfad des Benutzers gibt es nur unter Windows.".into())
    }

    #[cfg(windows)]
    fn set_user_path(&self, entries: &[String]) -> Result<(), String> {
        windows_path::write(&entries.join(";"))
    }

    #[cfg(not(windows))]
    fn set_user_path(&self, _entries: &[String]) -> Result<(), String> {
        Err("Den Pfad des Benutzers gibt es nur unter Windows.".into())
    }
}

/// The folder a variable names on Windows, where `dirs` asks the system and
/// passes over the environment. So `HOME` on Unix and `USERPROFILE` here give
/// `w3d` another home, as they do for git. `None` everywhere else.
fn windows_folder(variable: &str) -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
}

/// The value of the user `Path` in the registry, without the registry: how it
/// is decoded and encoded, which type goes back and what a failed read means.
/// Kept apart from `windows_path` so the rules are tested on every system.
pub mod user_path_value {
    /// The registry type of the value: `REG_SZ` or `REG_EXPAND_SZ`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Kind {
        Plain,
        Expand,
    }

    /// UTF-16LE up to the first NUL.
    pub fn decode(bytes: &[u8]) -> String {
        let wide: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&c| c != 0)
            .collect();
        String::from_utf16_lossy(&wide)
    }

    /// UTF-16LE with the closing NUL.
    pub fn encode(text: &str) -> Vec<u8> {
        text.encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(|c| c.to_le_bytes())
            .collect()
    }

    /// The type to write back: the one the value had, so a `REG_EXPAND_SZ`
    /// with `%USERPROFILE%` stays one. A new value is `REG_EXPAND_SZ`, as
    /// Windows itself writes it.
    pub fn kind_to_write(previous: Option<Kind>) -> Kind {
        previous.unwrap_or(Kind::Expand)
    }

    /// A read of the value: its bytes and type (`None` for a type other than
    /// the two string types). Only a missing value counts as empty; any other
    /// failure stops, so a path that could not be read is never overwritten.
    pub fn interpret(
        read: Result<(Vec<u8>, Option<Kind>), std::io::Error>,
    ) -> Result<Option<(String, Kind)>, String> {
        match read {
            Ok((bytes, Some(kind))) => Ok(Some((decode(&bytes), kind))),
            Ok((_, None)) => Err(
                "Der Pfad des Benutzers hat einen unerwarteten Typ und bleibt, wie er ist.".into(),
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("Der Pfad des Benutzers ist nicht lesbar: {e}")),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_type_of_the_value_is_kept() {
            assert_eq!(kind_to_write(Some(Kind::Expand)), Kind::Expand);
            assert_eq!(kind_to_write(Some(Kind::Plain)), Kind::Plain);
            assert_eq!(kind_to_write(None), Kind::Expand);
        }

        #[test]
        fn a_value_with_variables_reads_back_unchanged() {
            let text = "%USERPROFILE%\\AppData\\Local\\Programs;C:\\Tools";
            let read = interpret(Ok((encode(text), Some(Kind::Expand)))).unwrap();
            assert_eq!(read, Some((text.to_string(), Kind::Expand)));
        }

        #[test]
        fn a_failed_read_stops_instead_of_counting_as_empty() {
            let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
            assert!(interpret(Err(denied)).is_err());
            let missing = std::io::Error::from(std::io::ErrorKind::NotFound);
            assert_eq!(interpret(Err(missing)).unwrap(), None);
            assert!(interpret(Ok((vec![1, 2, 3, 4], None))).is_err());
        }
    }
}

/// The `Path` of the user in `HKCU\Environment`, read and written raw with the
/// rules of `user_path_value`.
#[cfg(windows)]
mod windows_path {
    use super::user_path_value::{encode, interpret, kind_to_write, Kind};
    use winreg::enums::{RegType, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
    use winreg::{RegKey, RegValue};

    fn key(write: bool) -> Result<RegKey, String> {
        let flags = if write {
            KEY_READ | KEY_WRITE
        } else {
            KEY_READ
        };
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags("Environment", flags)
            .map_err(|e| format!("Der Pfad des Benutzers ist nicht lesbar: {e}"))
    }

    /// `None` when there is no `Path` yet.
    pub fn read() -> Result<Option<(String, Kind)>, String> {
        interpret(key(false)?.get_raw_value("Path").map(|value| {
            let kind = match value.vtype {
                RegType::REG_SZ => Some(Kind::Plain),
                RegType::REG_EXPAND_SZ => Some(Kind::Expand),
                _ => None,
            };
            (value.bytes, kind)
        }))
    }

    pub fn write(text: &str) -> Result<(), String> {
        let vtype = match kind_to_write(read()?.map(|(_, kind)| kind)) {
            Kind::Plain => RegType::REG_SZ,
            Kind::Expand => RegType::REG_EXPAND_SZ,
        };
        key(true)?
            .set_raw_value(
                "Path",
                &RegValue {
                    bytes: encode(text),
                    vtype,
                },
            )
            .map_err(|e| e.to_string())?;
        broadcast();
        Ok(())
    }

    /// Tells open programs (Explorer) that the environment changed.
    fn broadcast() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
        };
        let name: Vec<u16> = "Environment"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut result = 0usize;
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                name.as_ptr() as isize,
                SMTO_ABORTIFHUNG,
                5000,
                &mut result,
            );
        }
    }
}

/// The browser of the system: `open` on the Mac, the URL handler of Windows,
/// `xdg-open` on Linux. Takes only `http` and `https` addresses.
pub struct SystemBrowser;

/// How long the opener may take to say it failed.
const OPENER_WAIT: Duration = Duration::from_secs(5);

impl Browser for SystemBrowser {
    fn open(&self, url: &str) -> Result<(), String> {
        let parsed = url::Url::parse(url).map_err(|e| e.to_string())?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err("nur http und https".into());
        }
        let mut command = if cfg!(target_os = "macos") {
            std::process::Command::new("/usr/bin/open")
        } else if cfg!(windows) {
            let mut c = std::process::Command::new("rundll32");
            c.arg("url.dll,FileProtocolHandler");
            c
        } else {
            std::process::Command::new("xdg-open")
        };
        let mut child = command
            .arg(parsed.as_str())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let started = std::time::Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(status)) => return Err(format!("der Öffner endete mit {status}")),
                Ok(None) if started.elapsed() < OPENER_WAIT => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                // Still running (some openers stay with the browser): it
                // started, and a thread waits for it.
                Ok(None) => {
                    std::thread::spawn(move || child.wait());
                    return Ok(());
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

/// From here on Ctrl-C, a closed terminal and a SIGTERM no longer end this
/// process. For the credential helper: they reach it together with the git that
/// started it. As a rule it ends by itself: its input ends with git, and the
/// wait for the lock and each request have a time limit. The keychain has none
/// (a prompt of the system may stay open), nor has the lookup of a name.
#[cfg(unix)]
pub fn ignore_interrupts() {
    // SAFETY: SIG_IGN runs no code of ours in a signal handler.
    unsafe {
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
        libc::signal(libc::SIGTERM, libc::SIG_IGN);
    }
}

#[cfg(not(unix))]
pub fn ignore_interrupts() {}

/// How long one HTTP exchange may take in all, a download included.
pub const DOWNLOAD_DEADLINE: Duration = Duration::from_secs(10 * 60);

/// How long the output of a program is still read after it ended. A child of
/// the program that keeps the pipes open does not hold up the answer longer.
const READER_GRACE: Duration = Duration::from_secs(2);

/// Blocking HTTPS with ureq. Follows no redirect; the core does that. Trusts
/// the built-in roots, and the certificates of one more file if it is given.
#[derive(Default)]
pub struct UreqHttp {
    extra_certs: Option<PathBuf>,
    /// Made with the first request: a file that is of no use only stops what
    /// needs the network.
    agent: std::sync::OnceLock<Result<ureq::Agent, String>>,
}

/// The variable that names a PEM file with certificates to trust as well.
pub const CERT_FILE: &str = "SSL_CERT_FILE";

impl UreqHttp {
    /// With the file `SSL_CERT_FILE` names, if it names one.
    pub fn from_env() -> Self {
        Self::trusting(
            std::env::var_os(CERT_FILE)
                .filter(|file| !file.is_empty())
                .map(PathBuf::from),
        )
    }

    /// Trusts the certificates in this PEM file in addition to the built-in
    /// roots, never instead of them.
    pub fn trusting(extra_certs: Option<PathBuf>) -> Self {
        UreqHttp {
            extra_certs,
            ..UreqHttp::default()
        }
    }

    fn agent(&self) -> Result<&ureq::Agent, String> {
        self.agent
            .get_or_init(|| {
                let mut builder = ureq::AgentBuilder::new()
                    .redirects(0)
                    .timeout_connect(Duration::from_secs(15))
                    .timeout_read(Duration::from_secs(60))
                    // The whole exchange, body included: a download that
                    // trickles in ends here instead of hanging.
                    .timeout(DOWNLOAD_DEADLINE)
                    .user_agent(concat!("w3d/", env!("CARGO_PKG_VERSION")));
                if let Some(file) = &self.extra_certs {
                    builder = builder.tls_config(std::sync::Arc::new(tls_config(file)?));
                }
                Ok(builder.build())
            })
            .as_ref()
            .map_err(Clone::clone)
    }
}

/// The TLS settings of ureq with the certificates of `file` as well.
fn tls_config(file: &std::path::Path) -> Result<rustls::ClientConfig, String> {
    use rustls::version::{TLS12, TLS13};
    let provider = rustls::crypto::ring::default_provider();
    Ok(rustls::ClientConfig::builder_with_provider(provider.into())
        .with_protocol_versions(&[&TLS12, &TLS13])
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots_with(file)?)
        .with_no_client_auth())
}

/// The built-in roots and the certificates in `file`. A file that is not
/// readable, is damaged or gives no certificate is an error. In a file with
/// many (the bundle of a system) one of a kind rustls does not know is passed
/// over.
fn roots_with(file: &std::path::Path) -> Result<rustls::RootCertStore, String> {
    use rustls::pki_types::{pem::PemObject, CertificateDer};
    let useless = |why: String| {
        format!(
            "Die Datei {}, die {CERT_FILE} nennt, {why}. Berichtige {CERT_FILE} oder lösche die Variable.",
            file.display()
        )
    };
    let pem = std::fs::read(file).map_err(|e| useless(format!("ist nicht lesbar ({e})")))?;
    let certs: Vec<CertificateDer> = CertificateDer::pem_slice_iter(&pem)
        .collect::<Result<_, _>>()
        .map_err(|e| useless(format!("ist beschädigt ({})", printable(&e.to_string()))))?;
    let mut roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    match roots.add_parsable_certificates(certs) {
        (0, _) => Err(useless("enthält kein brauchbares Zertifikat".into())),
        _ => Ok(roots),
    }
}

impl Http for UreqHttp {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let method = match request.method {
            Method::Get => "GET",
            Method::Post => "POST",
        };
        let mut call = self.agent()?.request(method, &request.url);
        if let Some(timeout) = request.timeout {
            call = call.timeout(timeout);
        }
        for (name, value) in &request.headers {
            call = call.set(name, value);
        }
        let answer = match &request.body {
            Some(body) => call.send_bytes(body),
            None => call.call(),
        };
        let response = match answer {
            Ok(response) => response,
            Err(ureq::Error::Status(_, response)) => response,
            Err(ureq::Error::Transport(e)) => return Err(e.to_string()),
        };
        Ok(HttpResponse {
            status: response.status(),
            location: response.header("location").map(str::to_string),
            body: Box::new(response.into_reader()),
        })
    }

    fn ready(&self) -> Result<(), String> {
        self.agent().map(|_| ())
    }
}

fn command_of(script: &Script) -> std::process::Command {
    let mut command = std::process::Command::new(&script.program);
    command
        .args(&script.args)
        .envs(script.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&script.dir);
    command
}

/// Makes this process the script: its output, its exit code and every signal
/// are the script's own from here on. Comes back only when it did not start.
#[cfg(unix)]
pub fn become_script(script: &Script) -> Result<u8, String> {
    use std::os::unix::process::CommandExt;
    Err(command_of(script).exec().to_string())
}

/// Without `exec`: runs the script and gives its exit code.
#[cfg(not(unix))]
pub fn become_script(script: &Script) -> Result<u8, String> {
    let status = command_of(script).status().map_err(|e| e.to_string())?;
    Ok(status
        .code()
        .and_then(|c| u8::try_from(c).ok())
        .unwrap_or(1))
}

/// Signals for `w3d` that reach the child it waits for.
#[cfg(unix)]
mod passing_on {
    use crate::ports::Ended;
    use std::sync::atomic::{AtomicI32, Ordering::SeqCst};
    use std::sync::Mutex;

    const SIGNALS: [libc::c_int; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];

    /// The child to pass a signal on to, 0 for none.
    static CHILD: AtomicI32 = AtomicI32::new(0);
    /// The last signal that came, 0 for none.
    static CAUGHT: AtomicI32 = AtomicI32::new(0);
    /// One child at a time.
    static TURN: Mutex<()> = Mutex::new(());

    /// Only what a signal handler may do: atomics and `kill`.
    extern "C" fn pass_on(signal: libc::c_int) {
        CAUGHT.store(signal, SeqCst);
        send(CHILD.load(SeqCst), signal);
    }

    fn send(child: i32, signal: libc::c_int) {
        if child > 0 {
            // SAFETY: a plain system call; the child is not reaped while its
            // number stands in `CHILD`, so it belongs to nobody else.
            unsafe { libc::kill(child, signal) };
        }
    }

    /// Catches the signals until it is dropped.
    struct Catching(Vec<(libc::c_int, libc::sigaction)>);

    impl Catching {
        fn start() -> Catching {
            let mut before = Vec::new();
            for signal in SIGNALS {
                // SAFETY: both structs are whole, and the handler does only
                // what is allowed in one.
                unsafe {
                    let mut old: libc::sigaction = std::mem::zeroed();
                    // Ignored from outside (`nohup`): it stays ignored.
                    if libc::sigaction(signal, std::ptr::null(), &mut old) != 0
                        || old.sa_sigaction == libc::SIG_IGN
                    {
                        continue;
                    }
                    let mut new: libc::sigaction = std::mem::zeroed();
                    new.sa_sigaction = pass_on as *const () as libc::sighandler_t;
                    new.sa_flags = libc::SA_RESTART;
                    libc::sigemptyset(&mut new.sa_mask);
                    if libc::sigaction(signal, &new, std::ptr::null_mut()) == 0 {
                        before.push((signal, old));
                    }
                }
            }
            Catching(before)
        }
    }

    impl Drop for Catching {
        fn drop(&mut self) {
            for (signal, old) in &self.0 {
                // SAFETY: what stood there before.
                unsafe { libc::sigaction(*signal, old, std::ptr::null_mut()) };
            }
        }
    }

    pub fn to_the_end(command: &mut std::process::Command) -> std::io::Result<Ended> {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        CAUGHT.store(0, SeqCst);
        let _catching = Catching::start();
        let mut child = command.spawn()?;
        let id = child.id();
        CHILD.store(id as i32, SeqCst);
        // One that came before the child had its number.
        send(id as i32, CAUGHT.load(SeqCst));
        wait_unreaped(id);
        CHILD.store(0, SeqCst);
        let status = child.wait()?;
        Ok(Ended {
            code: status.code(),
            signal: Some(CAUGHT.load(SeqCst)).filter(|s| *s != 0),
        })
    }

    /// Until the child ended, without taking its number away.
    fn wait_unreaped(id: u32) {
        loop {
            // SAFETY: `info` is a whole struct the call fills.
            let done = unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                libc::waitid(
                    libc::P_PID,
                    id as libc::id_t,
                    &mut info,
                    libc::WEXITED | libc::WNOWAIT,
                )
            };
            let again = std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted;
            if done == 0 || !again {
                return;
            }
        }
    }
}

#[cfg(not(unix))]
mod passing_on {
    use crate::ports::Ended;

    /// Ctrl-C reaches both here: they share the console.
    pub fn to_the_end(command: &mut std::process::Command) -> std::io::Result<Ended> {
        let status = command.status()?;
        Ok(Ended {
            code: status.code(),
            signal: None,
        })
    }
}

/// Started from the window, a program of the terminal would open a black console
/// window on Windows. From a terminal it keeps that one, so git may ask there.
#[cfg(windows)]
fn quiet(mut command: std::process::Command) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::{Console::GetConsoleWindow, Threading::CREATE_NO_WINDOW};
    // SAFETY: a plain system call without arguments.
    if unsafe { GetConsoleWindow() }.is_null() {
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg(not(windows))]
fn quiet(command: std::process::Command) -> std::process::Command {
    command
}

/// Starts programs. A secret goes to standard input and never into an argument.
pub struct ProcessRunner;

impl Runner for ProcessRunner {
    fn attend(&self, script: &Script) -> Result<Ended, String> {
        let mut command = command_of(script);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::from(std::io::stderr()));
        passing_on::to_the_end(&mut command).map_err(|e| e.to_string())
    }

    fn run(&self, command: &Command) -> Result<Output, String> {
        let mut child = quiet(std::process::Command::new(&command.program))
            .args(&command.args)
            .envs(command.env.iter().map(|(k, v)| (k, v)))
            .stdin(if command.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let sink = command.stream.then(|| command.on_line.clone());
        let out = child.stdout.take().map(|s| collect(s, sink.clone()));
        let err = child.stderr.take().map(|s| collect(s, sink.clone()));
        if let Some(secret) = &command.stdin {
            if let Some(mut stdin) = child.stdin.take() {
                // A program that ends without reading is no reason to fail here.
                let _ = stdin.write_all(secret.expose().as_bytes());
                let _ = stdin.write_all(b"\n");
            }
        }
        let started = std::time::Instant::now();
        let cancelled = || {
            command
                .cancel
                .as_ref()
                .is_some_and(|c| c.load(std::sync::atomic::Ordering::SeqCst))
        };
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            let stop = if cancelled() {
                Some(format!("{} wurde abgebrochen.", command.program.display()))
            } else if started.elapsed() >= command.timeout {
                Some(format!(
                    "{} hat nach {} s nicht geantwortet und wurde beendet.",
                    command.program.display(),
                    command.timeout.as_secs_f32()
                ))
            } else {
                None
            };
            if let Some(reason) = stop {
                let _ = child.kill();
                let _ = child.wait();
                // The readers are left alone: a child of the program may
                // still hold the pipes open.
                return Err(reason);
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let deadline = std::time::Instant::now() + READER_GRACE;
        Ok(Output {
            code: status.code(),
            stdout: out.map(|r| r.finish(deadline)).unwrap_or_default(),
            stderr: err.map(|r| r.finish(deadline)).unwrap_or_default(),
        })
    }
}

/// The output of one pipe, read in a thread of its own.
struct Collected {
    text: std::sync::Arc<std::sync::Mutex<String>>,
    done: std::sync::mpsc::Receiver<()>,
}

impl Collected {
    /// What was read: all of it, or what arrived by `deadline` when the pipe
    /// stays open (a child of the program still holds it).
    fn finish(self, deadline: std::time::Instant) -> String {
        let wait = deadline.saturating_duration_since(std::time::Instant::now());
        let _ = self.done.recv_timeout(wait);
        let text = self.text.lock().map(|t| t.clone()).unwrap_or_default();
        text
    }
}

/// Reads a pipe to the end. With a sink (`Some`) each line is also shown while
/// the program runs: to the sink if there is one, else on standard error.
fn collect<R: Read + Send + 'static>(reader: R, stream: Option<Option<LineSink>>) -> Collected {
    let text = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let (tx, done) = std::sync::mpsc::channel();
    let shared = text.clone();
    std::thread::spawn(move || {
        let mut reader = std::io::BufReader::new(reader);
        let mut line = Vec::new();
        while let Ok(n) = std::io::BufRead::read_until(&mut reader, b'\n', &mut line) {
            if n == 0 {
                break;
            }
            let piece = String::from_utf8_lossy(&line).into_owned();
            match &stream {
                Some(Some(sink)) => {
                    let shown = printable(piece.trim_end_matches(['\r', '\n']));
                    if !shown.trim().is_empty() {
                        sink.send(&shown);
                    }
                }
                Some(None) => {
                    let _ = std::io::stderr().write_all(piece.as_bytes());
                }
                None => {}
            }
            if let Ok(mut all) = shared.lock() {
                all.push_str(&piece);
            }
            line.clear();
        }
        let _ = tx.send(());
    });
    Collected { text, done }
}

/// Where this system keeps the sign-in at the cloud: macOS and Windows in the
/// keychain, Linux in a file only this user can read. None of them falls back
/// to another one.
pub fn system_secrets() -> Box<dyn Secrets> {
    #[cfg(any(target_os = "macos", windows))]
    return Box::new(crate::keychain::KeyringSecrets);
    #[cfg(target_os = "linux")]
    return Box::new(crate::sign_in_file::SignInFile::new(crate::config::dir(
        &RealEnv,
    )));
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    return Box::new(NoSecrets);
}

/// A system without a store: it says so instead of forgetting in silence.
#[cfg(any(test, not(any(target_os = "macos", windows, target_os = "linux"))))]
struct NoSecrets;

#[cfg(any(test, not(any(target_os = "macos", windows, target_os = "linux"))))]
impl NoSecrets {
    fn none<T>() -> Result<T, String> {
        Err("w3d kann auf diesem System keine Anmeldung speichern, darum lässt sich der Rechner nicht mit einer Cloud verbinden.".into())
    }
}

#[cfg(any(test, not(any(target_os = "macos", windows, target_os = "linux"))))]
impl Secrets for NoSecrets {
    fn get(&self, _: &str, _: &str) -> Result<Option<crate::Secret>, String> {
        Self::none()
    }
    fn set(&self, _: &str, _: &str, _: &crate::Secret) -> Result<(), String> {
        Self::none()
    }
    fn delete(&self, _: &str, _: &str) -> Result<(), String> {
        Self::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;

    #[test]
    fn a_system_without_a_store_says_so() {
        let sentences = [
            NoSecrets.get("s", "a").unwrap_err(),
            NoSecrets
                .set("s", "a", &crate::Secret::new("made-up"))
                .unwrap_err(),
            NoSecrets.delete("s", "a").unwrap_err(),
        ];
        for sentence in sentences {
            assert!(sentence.contains("keine Anmeldung speichern"), "{sentence}");
            assert!(!sentence.contains("made-up"), "{sentence}");
        }
    }

    /// The real client against a listener on this machine that answers 307:
    /// the redirect comes back as it is and is not followed.
    #[test]
    fn the_real_client_follows_no_redirect() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let answer = |stream: std::net::TcpStream| {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                let mut stream = stream;
                let _ = stream.write_all(
                    format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: http://127.0.0.1:{port}/elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .as_bytes(),
                );
                first
            };
            let mut requests = vec![answer(listener.accept().unwrap().0)];
            // A second request within half a second would be the redirect followed.
            listener.set_nonblocking(true).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_millis(500);
            while std::time::Instant::now() < deadline {
                if let Ok((stream, _)) = listener.accept() {
                    stream.set_nonblocking(false).unwrap();
                    requests.push(answer(stream));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            requests
        });
        let response = UreqHttp::default()
            .send(&HttpRequest::get(format!("http://127.0.0.1:{port}/start")))
            .unwrap();
        assert_eq!(response.status, 307);
        assert_eq!(
            response.location.as_deref(),
            Some(format!("http://127.0.0.1:{port}/elsewhere").as_str())
        );
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 1, "{requests:?}");
        assert!(requests[0].starts_with("GET /start "), "{requests:?}");
    }

    #[cfg(unix)]
    #[test]
    fn the_built_in_roots_stay_beside_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let made = std::process::Command::new("openssl")
            .current_dir(dir.path())
            .args(["req", "-x509", "-newkey", "ec", "-pkeyopt"])
            .args(["ec_paramgen_curve:prime256v1", "-nodes", "-days", "2"])
            .args(["-subj", "/CN=Test", "-keyout", "key.pem", "-out", "ca.pem"])
            .output()
            .expect("the tests need openssl");
        assert!(made.status.success());
        let built_in = webpki_roots::TLS_SERVER_ROOTS;
        assert!(built_in.len() > 50);
        let roots = roots_with(&dir.path().join("ca.pem")).unwrap().roots;
        assert_eq!(roots.len(), built_in.len() + 1);
        assert!(built_in.iter().all(|root| roots.contains(root)));
    }

    /// A child of the program that keeps the pipe open does not hold up the
    /// answer: what arrived counts once the program ended.
    #[cfg(unix)]
    #[test]
    fn a_grandchild_holding_the_pipe_does_not_hold_up_the_answer() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("prog");
        std::fs::write(&script, "#!/bin/sh\necho hi\nsleep 8 &\nexit 0\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let started = std::time::Instant::now();
        let output = ProcessRunner
            .run(&Command {
                program: script,
                args: Vec::new(),
                stdin: None,
                stream: false,
                on_line: None,
                timeout: Duration::from_secs(20),
                cancel: None,
                env: Vec::new(),
            })
            .unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(output.stdout, "hi\n");
    }
}
