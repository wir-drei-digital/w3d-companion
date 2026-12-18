# w3d-companion

The open-source companion of wirdrei.digital for your own machine: the command `w3d` and a small
window for an ICM (a workspace of folders that an AI agent works in). For the CLIs of an ICM it shows which version is
installed, whether an update waits and whether the tool is signed in, and it installs, updates and
signs in with one click or one command. It also connects the machine to the cloud.

Two faces on one core:

- **`w3d`**, the command for agents and the terminal.
- **The window** (Tauri 2 with Svelte), for a person without a terminal. It shows nothing the
  command does not know: every button calls one method of the core.

Status: alpha. Commands and file formats can still change, and the installers are not signed yet.

The companion is open source under the Apache License 2.0. The cloud it can connect to (the Hub of
the wirdrei.digital Business Platform) is a separate, closed product; nothing here lets you host
it yourself. The companion works without a cloud.

## Layout

```
crates/core/   manifest, status, install, sign-in, cloud. No output, no window.
               Every effect outside (HTTP, programs, keychain, home) goes through a trait.
crates/cli/    the program w3d
app/           the window: src/ (Svelte), src-tauri/ (Tauri commands over the core)
schema/        icm.schema.json
examples/      muster-icm (each kind of tool)
docs/          manifest.md, screens/
```

## Build

Needs Rust 1.92 and Node 25. Nothing else is installed on the machine.

```sh
cargo build -p w3d-cli            # the program: target/debug/w3d
cd app && npm ci
npm run tauri build -- --debug    # the app: target/debug/bundle/macos/w3d-companion.app
```

The app carries `w3d` (as `w3d-cli` inside the bundle; `npm run sidecar` builds it before each
`tauri build`). On start it copies it to `~/.icm/bin/w3d`, unless the same or a newer program
already lies there, and puts `~/.icm/bin` in the path. The window says once what it did.

## Commands

| Command | What |
|---|---|
| `w3d icm use <folder>` | remembers the ICM in this folder (it needs an `icm.toml`) |
| `w3d status [--json]` | ICM, cloud and per tool: installed, version, target, update, sign-in, hints |
| `w3d install <tool>` or `--all` `[--pinned]` | fetches the release, checks the checksum, puts the program into `~/.icm/bin`, runs `configure` |
| `w3d update <tool>` or `--all` | the same to the target version, never down |
| `w3d login <tool>` | `browser`: starts the sign-in of the CLI. `key`: reads the key from standard input (`pbpaste \| w3d login twentycrm`) |
| `w3d logout <tool>` | signs out |
| `w3d cloud connect <address>` | opens the cloud in the browser; you confirm «Diesen Laptop verbinden?» and the browser comes back to `w3d` on 127.0.0.1 |
| `w3d cloud connect --code <address>` | connects with a code you confirm in the cloud, for a machine without a browser; the cloud then names neither you nor the ICMs |
| `w3d cloud status [--json]` | the connection: address, person, this machine's name, browser or code |
| `w3d cloud disconnect` | signs this machine out at the cloud and forgets the token; says so when the cloud cannot be reached |
| `w3d cloud icms [--json]` | the ICMs of the cloud, with the HTTPS remote of each one's git |
| `w3d cloud fetch <icm> <folder> [--json]` | clones the ICM from its own git remote into an empty or new folder and makes it the current ICM |

`--json` prints one line of JSON. Exit codes: `0` done, `1` failed (reason on stderr), `2` wrong call.
The settings lie in `<config dir>/w3d/config.json` (on a Mac `~/Library/Application Support/w3d/`);
the token of the cloud only in the keychain, never in a file. The access token of the cloud lives only
in memory.

## The manifest

An ICM names its CLIs in `icm.toml` at its root or under `_system/`. How to write one:
[`docs/manifest.md`](docs/manifest.md).

A manifest is untrusted input, so it can only ask for what these rules allow
([details](docs/manifest.md#what-a-manifest-may-do-and-what-not)):

- A manifest names settings and values, never arguments of a command. `w3d` calls only fixed
  commands: `version`, `auth status`, `auth login`, `auth logout`, `config set <setting> <value>`
  with the value as one argument, and `config set <auth.key>` with the key on standard input. The
  setting name and the value are checked (a value never starts with `-` and holds no control
  character); `auth.status`, `auth.set` and the like are no longer read.
- These commands run only on a plain program (no link) in `~/.icm/bin` or in the old ICM folder
  (`~/Library/Application Support/icm/`), never on `w3d` itself. There is no search across the
  path.
- `github-release` is fetched only from the owner `wir-drei-digital`.
- A tool with `source.type = "icm"` is shown, never started.
- An older version never goes in front of a newer one, unless `--pinned`. The app does not replace a
  newer `w3d` in `~/.icm/bin` with its own copy either.
- One sign-in in the browser at a time.

## Tests

```sh
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cd app && npm test && npm run build
```

No test touches the network, a real CLI, the keychain, the real home or the real path. The core
runs against fakes of its traits and a small test program (`crates/core/tests/fixtures/fakecli`);
the page runs against a fake backend (`app/src/lib/fake.ts`).

`npm run screens` in `app/` renders the page with the fake backend in a headless browser and writes
the pictures in [`docs/screens/`](docs/screens/), light and dark.

`app/src/lib/core-shapes.json` holds one sample of each JSON shape the core gives the page. The
Rust test `app/src-tauri/tests/shapes.rs` keeps it current (`W3D_WRITE_SHAPES=1` writes it anew),
and `app/src/shapes.test.ts` checks it against `app/src/lib/types.ts`.

## Look

The window follows the design system of wirdrei.digital (as built on the website): a sand page with white tiles, ink text, orange as the one accent, radii of
8px and 999px, no shadows, and the on-dark values of the same system for the dark scheme. All
values are tokens at the top of `app/src/app.css`; the components use only the role tokens.

- **Fonts** lie in the bundle under `app/src/fonts/` and are never fetched: Schibsted Grotesk
  (400, 500, 600; licence in `OFL-Schibsted.txt`) for titles
  and text, JetBrains Mono 400 (SIL Open Font License 1.1) for commands,
  versions and paths.
- **The icon** is Widi's head from the front on an ink plate. `app/src-tauri/icons/source/widi-head.png`
  is cut from the pixel figure of Widi, the mascot of wirdrei.digital. `make_icon.py` beside it sets it on the plate (`icon-source.png`, pixels enlarged
  threefold with nearest neighbour) and writes the head alone on a clear ground
  (`icon-source-bare.png`). `npm run tauri -- icon src-tauri/icons/source/icon-source.png` makes
  the sizes for macOS, Windows and Linux.

## What the first slice does not do

- No sync of an ICM with the cloud, no messages, no service in the background.
- Fetching an ICM works against the ICM's own git remote with the system's `git` and the person's
  own sign-in there (credential helper, SSH agent, browser prompt of the git host); `w3d` never
  asks for, stores or passes on a git password or token, and proxies nothing. Only a remote from
  the Hub's list is cloned, only over `https://`, with the remote after `--`. From the window git
  runs with `GIT_TERMINAL_PROMPT=0`. The list itself stays empty with a hint until the Hub gives a
  laptop a token of the person (the device code gives a runner token, which `GET /api/icms`
  refuses).
- Sign-in at the cloud goes through the browser (loopback with PKCE, `/connect/device`). It has
  not been run end to end against a real cloud yet.
- The app does not update itself, and the installers are not signed (macOS and Windows warn on the
  first start).
- Tools in Python (`icm-pim`, `board`, `stacks`) are not installed; they show as «vom ICM
  mitgebracht», without buttons.
- One ICM at a time. The config has room for more.
- One account per tool, the default account of the CLI. A tool takes one key in the window.
- Not checked yet: a build and run on Windows (the core has tests for its paths and names there),
  sign-in of `m365` and `bexio` through the app with a real account.

## Licence

Apache License 2.0, see [`LICENSE`](LICENSE). The licence covers the code. The name
wirdrei.digital, the figure Widi and the icon made from it are marks of wirdrei.digital and are not
licensed for other products. The fonts in `app/src/fonts/` keep their own licence (SIL Open Font
License 1.1).
