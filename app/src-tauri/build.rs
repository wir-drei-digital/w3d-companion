//! The app carries `w3d` as the external binary `w3d-cli` (not `w3d`: Tauri
//! copies it next to the app in `target/`, where it would overwrite the `w3d`
//! of the workspace). `npm run sidecar` builds it into `binaries/`; `tauri build` runs that first. A plain `cargo build`, `clippy`
//! or `test` of the workspace has not, so an empty stand-in takes its place
//! there; at runtime an empty `w3d` is never copied (see `place.rs`). In the
//! same way the page (`../dist`, from `npm run build`) may not be built yet;
//! an empty folder lets the workspace compile and test without npm.
fn main() {
    std::fs::create_dir_all("../dist").expect("folder of the page");
    let target = std::env::var("TARGET").expect("cargo sets TARGET");
    let ext = if target.contains("windows") {
        ".exe"
    } else {
        ""
    };
    let sidecar = std::path::Path::new("binaries").join(format!("w3d-cli-{target}{ext}"));
    if !sidecar.exists() {
        std::fs::create_dir_all("binaries").expect("binaries folder");
        std::fs::write(&sidecar, b"").expect("stand-in for w3d");
    }
    tauri_build::build()
}
