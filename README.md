# w3d-companion

The open-source companion of wirdrei.digital for your own machine: the command `w3d` and a small
window for a workspace: a folder that an AI agent works in (commands, files and JSON call it `icm`).
A workspace can name its command line tools in an [`icm.toml`](#the-manifest). For these CLIs the
companion shows which version is installed, whether an update waits and whether the tool is signed in,
and it installs, updates and signs in with one click or one command. It also connects the machine to
the cloud.

Two faces on one core:

- **`w3d`**, the command for agents and the terminal.
- **The window** (Tauri 2 with Svelte), for a person without a terminal. It shows nothing the
  command does not know: every button calls one method of the core.

Status: alpha. Commands and file formats can still change. The [release](#install) holds only the
command `w3d`, for macOS with an Apple chip and for Linux, and it is not signed. The window you
[build](#build) yourself for now.

The companion is open source under the Apache License 2.0. The cloud it can connect to (the Hub of
the wirdrei.digital Business Platform) is a separate, closed product; nothing here lets you host
it yourself. The companion works without a cloud.

## Layout

```
crates/core/   manifest, status, install, sign-in, cloud. No output, no window.
               Every effect outside (HTTP, programs, sign-in, home) goes through a trait.
crates/cli/    the program w3d
app/           the window: src/ (Svelte), src-tauri/ (Tauri commands over the core)
schema/        icm.schema.json
examples/      muster-icm (each kind of tool)
docs/          manifest.md, screens/
release/       build of the release archives (Containerfile for Linux, script, README)
```

## Install

The [releases](https://github.com/wir-drei-digital/w3d-companion/releases) hold the command `w3d`,
one archive per system, and a `checksums.txt`:

| System | Archive |
|---|---|
| macOS with an Apple chip | `w3d_<version>_darwin_arm64.tar.gz` |
| Linux on Intel or AMD | `w3d_<version>_linux_amd64.tar.gz` |
| Linux on ARM | `w3d_<version>_linux_arm64.tar.gz` |

There is none for a Mac with an Intel chip or for Windows yet, and none of the window; build those
yourself (see [Build](#build)). Download the archive for your system and `checksums.txt` into one
folder, check it and put `w3d` on your path:

```sh
shasum -a 256 -c --ignore-missing checksums.txt    # macOS
sha256sum -c --ignore-missing checksums.txt        # Linux
tar -xzf w3d_<version>_<os>_<arch>.tar.gz          # gives the single file w3d
mkdir -p ~/.icm/bin && mv w3d ~/.icm/bin/          # or any folder on your path
~/.icm/bin/w3d version
```

To call it as plain `w3d`, put `~/.icm/bin` on your path (for zsh:
`echo 'export PATH="$HOME/.icm/bin:$PATH"' >> ~/.zshrc`). The app does that for you when it starts.

The Linux programs are static and run on any distribution. The macOS programs are not signed: one
downloaded in a browser is stopped on the first start until you allow it under System Settings,
Privacy & Security. How the archives are made: [`release/README.md`](release/README.md).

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
| `w3d workspace use <folder>` | remembers the workspace in this folder; without an [`icm.toml`](#the-manifest) it has no tools |
| `w3d status [--json]` | workspace, cloud and per tool: installed, version, target, update, sign-in, hints |
| `w3d install <tool>` or `--all` `[--pinned]` | fetches the release, checks the checksum, puts the program into `~/.icm/bin`, runs `configure` |
| `w3d update <tool>` or `--all` | the same to the target version, never down |
| `w3d login <tool>` | `browser`: starts the sign-in of the CLI. `key`: reads the key from standard input (`pbpaste \| w3d login twentycrm`) |
| `w3d logout <tool>` | signs out |
| `w3d cloud connect <address>` | opens the cloud in the browser; you confirm «Diesen Laptop verbinden?» and the browser comes back to `w3d` on 127.0.0.1 |
| `w3d cloud connect --code <address>` | connects with a code you confirm in the cloud, for a machine without a browser; the cloud then names neither you nor the workspaces |
| `w3d cloud status [--json]` | the connection: address, person, this machine's name, browser or code |
| `w3d cloud disconnect` | signs this machine out at the cloud and forgets the token; says so when the cloud cannot be reached |
| `w3d cloud workspaces [--json]` | the workspaces of the cloud, with the HTTPS remote of each one's git |
| `w3d cloud fetch <workspace> <folder> [--json]` | clones the workspace from its own git remote into an empty or new folder and makes it the current workspace (see [Fetching a workspace](#fetching-a-workspace)) |
| `w3d mail folders\|list\|search\|read\|mark\|draft\|send` | the mailbox of the sandbox, through the Hub; `send` sends where the Hub allows it and leaves a draft otherwise |
| `w3d contacts [--json]` | whom the sandbox can reach, with ID and way |
| `w3d message list\|read\|send\|reply` | messages to people and agents, the inbox of the sandbox; `send` and `reply` take files with `--file`, up to 10 (20 MB together) |
| `w3d trigger list\|create\|pause\|resume\|end` | triggers that start the agent of the sandbox at set times, on a mail or on a message (see [Triggers](#triggers)) |
| `w3d app create\|fetch\|list\|dev\|migration\|check\|look\|publish\|status\|back\|off\|access\|logs` | small web apps the agent builds in its sandbox and publishes for the company (see [Apps](#apps)) |
| `w3d whoami [--json] [--offline]` | where `w3d` runs, for whom, with which cloud and which workspace |
| `w3d version` | the version, the same line as `w3d --version`; touches nothing |

`--json` prints one line of JSON. Exit codes: `0` done, `1` refused or failed (reason on stderr),
`2` wrong call, `3` the Hub cannot be reached or the access of the sandbox is missing or broken. The
scripts of an app (`w3d app dev`, `migration`, `check`, `look`) end with their own code.
The settings lie in `<config dir>/w3d/config.json` (on a Mac `~/Library/Application Support/w3d/`);
the sign-in at the cloud (its refresh token) lies in the keychain on macOS and Windows and in a file on
Linux. The access token of the cloud lives only in memory; the git of a workspace from the cloud gets one
when it asks. An empty `cloud.lock` beside the settings lets only one program renew the sign-in at a
time.

On Linux the sign-in lies in `~/.config/w3d/sign-in.json` (or under `$XDG_CONFIG_HOME`), as plain text.
The file has mode 0600 and its folder 0700, so no other user of the machine can read it. Root can, and so
can every program that runs as you and whoever gets hold of a backup of your home. `w3d` refuses a file
that is a link, belongs to someone else or is open to others, and a folder that belongs to someone else or
that others may write in. Then run `w3d cloud disconnect` and connect again: it deletes the file and says
that the cloud still knows this machine. There is no switch between file and keychain, and
no fallback from one to the other.

If your network or your cloud uses certificates of its own, name them in a PEM file with
`SSL_CERT_FILE=/path/to/certs.pem`. `w3d` and the window trust them in addition to the built-in
roots, never instead of them, and a file without a certificate stops every call over the network
with a sentence. `git` does not read this variable; its own setting is `http.sslCAInfo`.

### Sandbox and device

`w3d` knows where it runs by the place, not by a file: it is in a **sandbox** (a pod of the cloud)
when `HUB_DIR` is set or the folder `/var/wb` exists, and on a **device** otherwise.

- In a sandbox `mail`, `contacts`, `message`, `trigger` and `app` call the tools of the Hub at
  `POST {url}/pod/v1/tools/{name}` with the key from the access file of the pod (`$HUB_DIR/access.json`,
  by default `/var/wb/hub/access.json`). The call follows no redirect and waits 120 s at most, `message read` 60 s.
  When a message with files gets no answer, `w3d` asks once more without them whether the Hub refuses the key or
  the run, 15 s at most. A message without an answer may have arrived all the same, or still
  be on its way: look with `w3d message list --sent` a few minutes later, before you send it again. (While a run of a
  trigger works in the sandbox, the Hub refuses that list.)
  `message send --file` and `message reply --file` hand over the content of the files, whatever the agent
  may read; a link is followed, a folder, a device or a file
  that changes while it is read is refused.
  Content from outside (mails, messages, names, instructions of triggers, logs of apps) comes framed as untrusted. A missing or broken
  access file is exit 3, never a fall-back to the sign-in of a device.
- In a sandbox the local commands do not hold: `cloud …` as well as `install`, `update`, `login` and
  `logout` answer with a sentence and exit 1, write nothing and never ask for the stored sign-in. `status`,
  `workspace use` and `whoami` hold everywhere.
- On a device `mail`, `contacts`, `message` and `trigger` are refused for now, and so is all of `app` that
  asks the Hub. The scripts of an app run wherever its repository and `bun` are.

`whoami` has a local part that needs no network and a cloud part. In a sandbox the local part is
the access file and the workspace whose folder holds the current folder (searched upward for `icm.toml`
or `_system/icm.toml`, the only mark there, so a workspace without a manifest is not found); the Hub names the kind (`run`, `person`, `agent`), the sandbox, the person or
agent account and the harness. On a device the local part is the name of the machine and the workspace
chosen with `workspace use`; the connection names the kind (`app` signed in in the browser, `runner`
connected by code, `none` without sign-in) and the person. A cloud that cannot be reached is one
line and exit 0; `--offline` asks nothing over the network. With `--json` one line:

```json
{"environment":"sandbox","kind":"run","cloud":{"origin":"https://hub.example.com","state":"connected"},"person":null,"agent":{"name":"Akten"},"sandbox":{"id":"sbx_1","name":"Akten"},"device":null,"icm":{"name":"muster","version":"1.2.0","path":"/var/wb/home/icm/muster"},"harness":"opencode"}
```

`cloud.state` is `connected`, `not_connected`, `unreachable`, `revoked`, `expired`, or `null` when
`--offline` did not ask. Fields that do not apply are `null`.

### Fetching a workspace

`w3d cloud fetch` clones only a workspace from the list of the cloud, with the `git` of the system, only
over `https://` and with the remote after `--`. Where the workspace lies decides who signs in:

- **In the connected cloud.** The cloud at `https://cloud.example.com` serves its workspaces at
  `https://git.cloud.example.com/<icm>.git`. For exactly this host `w3d` hands git the app's own
  token, so there is no password to type, and plain `git pull` and `git push` work in the clone
  afterwards. This needs a sign-in in the browser; a connection by code gets no token for git.
- **On any other server** your own sign-in there counts (credential helper, SSH agent, browser prompt
  of the git host). `w3d` has no part in it and proxies nothing. From the window git runs with
  `GIT_TERMINAL_PROMPT=0`.

For a workspace of the cloud these lines stand in `.git/config` of the clone, and nothing in your global
git config:

```ini
[credential "https://git.cloud.example.com"]
	helper =
	helper = !'/path/to/w3d' cloud git-credential --cloud 'https://cloud.example.com'
	username = w3d
[http "https://git.cloud.example.com"]
	followRedirects = false
[user]
	email = <account>@git.cloud.example.com
	name = <your name>
```

- The empty `helper` drops, for this host, every credential helper from the git config of the system
  and from yours, so none of them stores the token. One you give for a single call, with `git -c` or
  through the environment, comes after it, and git shows it the token too.
- The second `helper` asks `w3d` each time git needs a sign-in: it renews the connection of this
  machine and gives git a token that holds for 15 minutes. `w3d` writes the token to no file and no
  argument.
- For any other host, name or port the helper says nothing. What git asks it to store it ignores.
  The `username` is the same for everyone and keeps a `credential.username` of yours out of it.
- `followRedirects = false` keeps git at this host: git follows a redirect before it signs in, so your
  own credential helper would sign you in at whatever server the redirect names, and a clone or push
  would go there. A more specific setting of yours wins over this line, such as
  `http.https://git.cloud.example.com/icm_1.git.followRedirects=true`.
- The cloud takes only commits with the address of your account. When it does not name that address,
  the `[user]` lines are missing, and `w3d` says that your own changes will be refused for now. A
  name or address that a git template of yours put there stays; with another address `w3d` says that
  the cloud refuses your changes.
- The line names the `w3d` that fetched the workspace (the window names `~/.icm/bin/w3d`). If you move the
  program, change the line.
- **How it ends:** `w3d cloud disconnect` on this machine, or ending the device in the cloud. After
  that the helper has no token to give and says how to connect again. The files of the clone stay.
- **What it does not protect against:** any program that runs as you can ask the helper for such a
  token, as with every credential helper of git.

### Triggers

A trigger starts the agent without a person: at set times, when a mail comes or when a message
comes. The Hub decides what is allowed and says why it refuses.

```sh
w3d trigger list
w3d trigger create --name "Morning mail" --schedule "werktags um 7" --instruction-file task.md
w3d trigger create --name "Quotes" --mail --from anna@example.com --subject Offerte \
  --result reply --instruction-file task.md
echo "Check the receipts." | w3d trigger create --name "Receipts" --message \
  --from <sandbox> --instruction-file -
w3d trigger pause <id>
w3d trigger resume <id>          # works off what came in while it was paused; --discard drops it
w3d trigger end <id>             # for good
```

- `create` needs a `--name`, an `--instruction-file` (`-` reads standard input) and exactly one of
  `--schedule`, `--mail` and `--message`. The schedule is a phrase in German. The trigger is active
  at once.
- `--from` says who starts it; repeat it for more.
  - With `--mail` it takes an address. In the sandbox of a person at least one is needed. In the
    sandbox of an agent the admin keeps the list of senders, and the Hub refuses `--from`.
  - With `--message` it takes a sandbox (its ID or a name only one has). Without `--from` only an
    answer to a message this sandbox sent starts the trigger, no other message does.
- `--subject` goes only with `--mail`. `--project` names the project when the sandbox has several.
- `--result` says where the result goes: `workbench` (a notice, the default), `mail_owner` (a mail
  to the own mailbox), `reply` (only with `--mail`) or `message_back` (only with `--message`).
- When the project already has a trigger of that name, `create` makes none, says so and shows the
  existing one (exit 0, `"created": false` with `--json`). To change a trigger, end it and create it
  anew.
- Name, project, time and instruction of a trigger stand inside `<trigger-content trusted="false">`:
  a session that read a prepared mail may have written them.

### Apps

An app is a repository of its own with an `app.toml` (`name`, `title`), web pages and a database. The Hub
builds a published commit, runs it and lets people in with the sign-in they have.

```sh
w3d app create holidays --title "Ferien"   # the app in the Hub, its repository in ~/apps/holidays
w3d app fetch holidays                     # the repository of an app that exists already
w3d app list
cd ~/apps/holidays && bun install
w3d app dev                                # these four run `bun run <the same>` in the repository
w3d app migration "Telefonnummer"
w3d app check
w3d app look / --as bert --built           # --as niemand: without a sign-in
w3d app publish                            # check, push, publish, wait until it is live
w3d app status [<name>] [--version <n>]    # with --version also the output of its build
w3d app back [<name>] <n> [--confirm]      # an earlier version again, the data stays
w3d app logs [<name>] [--since 1h] [--errors]
w3d app off [<name>]
w3d app access [<name>] public             # everybody on the internet, without a sign-in; back: private
```

- Inside the repository the name is optional: it comes from the `app.toml` found from the current folder
  upwards.
- `create` and `fetch` never go over a folder that is there. They write into the config of the clone who
  commits (`user.name` and `user.email` as the Hub names them), because the Hub takes only commits with that
  address. `fetch` does so for a clone made by hand too, and changes nothing else in it. Did the clone of a
  `create` fail, a second `create` or a `fetch` goes on from there.
- `dev`, `migration`, `check` and `look` pass all arguments on. The script takes the place of `w3d`, so its
  output, its exit code and every signal are its own.
- `publish` wants everything committed on `main`. It runs `check` first and stops when that is not good, then
  pushes exactly the commit it checked and publishes it. It says the number of the version at once and
  follows it for at most ten minutes: exit 0 once it is live, 1 with the reason and the end of the output
  when it failed, 4 when it is still on its way at the end. `--no-wait` ends with the number. Run again
  while the same commit is on its way, it makes no second version and waits for that one. `back` follows
  in the same way.
- When a migration lies between today and the earlier version, the Hub refuses `back` and names it.
  `--confirm` goes back anyway; ask the person first.
- `access public` counts at once, without a new version. Which pages are open then, the Hub reads from the code
  of the live version: the command and `status` show how many as a note, `--json` names them under `pages`. Ask
  the person first. `list` says which apps are public.
- With `--json` standard output holds the answer of the Hub alone, one line, also when a version failed.
  What is said on the way goes to standard error.
- Titles, messages of commits, output and logs stand inside `<app-content trusted="false">`: the code of an
  app wrote them, and a log can repeat what a visitor typed.

## The manifest

A workspace names its CLIs in `icm.toml` at its root or under `_system/`. How to write one:
[`docs/manifest.md`](docs/manifest.md). The file is optional: a workspace without it is chosen, fetched and
shown like any other, under the name of its folder and without tools, and `w3d` says so in one
sentence. It is read anew on each call, so a `git pull` that brings one is enough. A file that is there
but broken is an error.

A manifest is untrusted input, so it can only ask for what these rules allow
([details](docs/manifest.md#what-a-manifest-may-do-and-what-not)):

- A manifest names settings and values, never arguments of a command. `w3d` calls only fixed
  commands: `version`, `auth status`, `auth login`, `auth logout`, `config set <setting> <value>`
  with the value as one argument, and `config set <auth.key>` with the key on standard input. The
  setting name and the value are checked (a value never starts with `-` and holds no control
  character); `auth.status`, `auth.set` and the like are no longer read.
- These commands run only on a plain program (no link) in `~/.icm/bin` or in the old folder of the workspaces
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

No test touches the network, a real CLI, the keychain or the real home. The tests of `w3d app` start the
`git` of the machine against a folder, and a stand-in for `bun`. The tests of
fetching a workspace start the `git` and the `openssl` of the machine, with a home and a config of their
own and a cloud on 127.0.0.1. Run them with a plain `cargo test`: it also builds the small program
they use as the helper (`crates/core/examples/credential_child.rs`). The core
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

- No sync of a workspace with the cloud by itself (you run `git pull` and `git push`), no messages and no apps from a
  device, no service in the background.
- A machine connected by code sees no list of workspaces and fetches none (the code gives a runner token,
  which `GET /api/icms` and the git of the cloud refuse).
- Sign-in at the cloud goes through the browser (loopback with PKCE, `/connect/device`). It has
  not been run end to end against a real cloud yet.
- Neither the app nor `w3d` updates itself. The app has no installer to download yet, and nothing is
  signed (macOS and Windows warn on the first start).
- Tools in Python (`icm-pim`, `board`, `stacks`) are not installed; they show as «vom Workspace
  mitgebracht», without buttons.
- One workspace at a time. The config has room for more.
- One account per tool, the default account of the CLI. A tool takes one key in the window.
- Not checked yet: a build and run on Windows (the core has tests for its paths and names there),
  sign-in of `m365` and `bexio` through the app with a real account.

## Licence

Apache License 2.0, see [`LICENSE`](LICENSE). The licence covers the code. The name
wirdrei.digital, the figure Widi and the icon made from it are marks of wirdrei.digital and are not
licensed for other products. The fonts in `app/src/fonts/` keep their own licence (SIL Open Font
License 1.1).
