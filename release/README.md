# Release archives

`release/build` writes the archives of `w3d` into `dist/` (ignored by git), named after the rule in
[`docs/manifest.md`](../docs/manifest.md#what-the-cli-has-to-do):

```
dist/w3d_<version>_darwin_arm64.tar.gz
dist/w3d_<version>_darwin_amd64.tar.gz   only when the Rust target is installed
dist/w3d_<version>_linux_arm64.tar.gz    static (musl)
dist/w3d_<version>_linux_amd64.tar.gz    static (musl)
dist/checksums.txt                       SHA-256 of every archive of this version in dist/
```

The version comes from `[workspace.package]` in `Cargo.toml`. Each archive holds exactly one
entry, the program `w3d` at its root with mode 0755, owner 0/0 without names, the time of the last
commit (or `SOURCE_DATE_EPOCH`) and gzip without name or time, so the same commit gives the same
archive. The binaries are stripped: the release builds set `CARGO_PROFILE_RELEASE_STRIP=true`, the
`Cargo.toml` profile stays as it is for the app. The macOS build also maps the paths of the build
machine (`$CARGO_HOME`, the Rust sysroot, the repo) to `/cargo`, `/rustc` and `/src` with
`--remap-path-prefix` (through `CARGO_ENCODED_RUSTFLAGS`), so no home folder ends up in the
program; the Linux build runs in the container, where the paths say nothing about anyone.

`checksums.txt` covers only the archives written in this run; an older archive left in `dist/`
is not listed.

## Use

```sh
release/build                 # everything this machine can: macOS on a Mac, Linux when BuildKit is there
release/build --only macos    # only macOS (on a Mac)
release/build --only linux    # only Linux (BuildKit required, else exit 1)
release/build --check         # builds nothing, see below
```

The script works from any folder. It never installs anything: no `rustup target add`, no download
besides what the build itself fetches (crates from `Cargo.lock`, and inside the container the Debian
packages and the Rust targets of the pinned image).

Exit codes: `0` done, `1` failed (the reason on stderr), `2` wrong call.

### Linux

Linux builds in `release/Containerfile` through a BuildKit that you provide. The script knows
nothing of Docker or of any particular machine; it runs

```sh
"$BUILDCTL" build --frontend dockerfile.v0 \
  --local context=<repo> --local dockerfile=<repo>/release \
  --opt filename=Containerfile --opt platform=linux/arm64 \
  --output type=local,dest=<temporary folder>
```

- `BUILDCTL` is the program to run, by default `buildctl` on the path. For anything special (other
  flags, a remote over SSH) point it at a small wrapper script that takes the same arguments.
- `BUILDKIT_HOST` is read by `buildctl` itself; the script passes it on untouched.

```sh
BUILDKIT_HOST=tcp://127.0.0.1:1234 release/build --only linux
BUILDCTL=/path/to/my-buildctl-wrapper release/build --only linux
```

**The Containerfile expects an arm64 builder.** It builds `aarch64-unknown-linux-musl` natively with
`musl-gcc` and `x86_64-unknown-linux-musl` with Debian's cross compiler `x86_64-linux-gnu-gcc`. The
base image is pinned by digest (Rust 1.92.0 on Debian bookworm). The final stage is `scratch` with
only `/linux_arm64/w3d` and `/linux_amd64/w3d`. `release/Containerfile.dockerignore` keeps
`target/`, `app/node_modules/`, `dist/` and `.git` out of the build context.

Without BuildKit a plain `release/build` says that it skips Linux and goes on with macOS.

### macOS

Only on a Mac, with the Rust that is installed:
`cargo build -p w3d-cli --release --locked --target <triple>` for `aarch64-apple-darwin` and
`x86_64-apple-darwin`. A target whose standard library is not installed is skipped with a sentence;
for the Intel archive run `rustup target add x86_64-apple-darwin` beforehand. The binaries are
neither signed nor notarized.

### `--check`

Builds nothing. It checks that every archive name the script would write matches
`^w3d_[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?_(darwin|linux)_(amd64|arm64)\.tar\.gz$` (the same
function names the archives when building), and that `Cargo.toml`, `app/package.json` and
`app/src-tauri/tauri.conf.json` name the same version. A mismatch is exit 1 with a sentence naming
the file; otherwise one line starting with `OK:`. The test `crates/cli/tests/release.rs` runs it.

## Publishing

Not done by this script. A release on GitHub gets the tag `v<version>` and the files from `dist/`,
`checksums.txt` included.
