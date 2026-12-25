//! A person reads «Workspace», the code says ICM. This walks the lines of the
//! sources that are no comment and finds the word ICM in a text. The help of
//! the commands, which clap takes from comments, is tested in `src/main.rs`.
use std::path::{Path, PathBuf};

const FOLDERS: [&str; 4] = [
    "crates/cli/src",
    "crates/core/src",
    "app/src-tauri/src",
    "app/src",
];

/// Where the word stays although a person can see it: file, text, reason.
const ALLOWED: [(&str, &str, &str); 1] = [(
    "crates/core/src/path.rs",
    "# added by w3d: the CLIs of the ICM",
    "by this line w3d finds in the profile of the shell what it added before",
)];

fn files(folder: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if path.is_dir() {
            files(&path, out);
        } else if [".rs", ".ts", ".svelte"].iter().any(|e| name.ends_with(e))
            && !name.ends_with(".test.ts")
        {
            out.push(path);
        }
    }
}

/// Whether the line is a comment as a whole.
fn comment(line: &str) -> bool {
    ["//", "/*", "*", "<!--"]
        .iter()
        .any(|start| line.trim_start().starts_with(start))
}

/// Whether the word stands in the line, alone and not inside a name such as
/// `ICM_AUTH`, or the old name of a command does.
fn says_icm(line: &str) -> bool {
    line.contains("cloud icms")
        || line.contains("w3d icm")
        || line
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|word| word == "ICM" || word == "ICMs")
}

#[test]
fn no_text_for_a_person_says_icm() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = Vec::new();
    for folder in FOLDERS {
        let mut paths = Vec::new();
        files(&repo.join(folder), &mut paths);
        assert!(!paths.is_empty(), "nothing in {folder}");
        for path in paths {
            let text = std::fs::read_to_string(&path).unwrap();
            for (number, line) in text.lines().enumerate() {
                // The tests at the end of a file of Rust.
                if line == "mod tests {" {
                    break;
                }
                let code = line.split(" // ").next().unwrap_or_default();
                let allowed = ALLOWED
                    .iter()
                    .any(|(file, part, _)| path.ends_with(file) && line.contains(part));
                if !comment(line) && says_icm(code) && !allowed {
                    found.push(format!("{}:{}: {line}", path.display(), number + 1));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "a person reads «Workspace» here, not ICM:\n{}",
        found.join("\n")
    );
}

#[test]
fn the_search_tells_a_text_from_a_name() {
    assert!(says_icm("\"Das ICM.\""));
    assert!(says_icm("<h2>ICMs in deiner Cloud</h2>"));
    assert!(says_icm("alter ICM-Ordner"));
    assert!(says_icm("Wähle einen mit: w3d icm use <ordner>"));
    assert!(!says_icm("pub const ICM_AUTH: &str = \"icm.toml\";"));
    assert!(comment("    /// An ICM."));
    assert!(!comment("    \"Der Workspace\""));
}
