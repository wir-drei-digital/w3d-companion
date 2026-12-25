# The manifest `icm.toml`

A workspace names its CLIs in one file, `icm.toml`. `w3d` and the window read it to show each tool with
version, update and sign-in, and to install, update and sign in. It lies at the root of the workspace, or at
`_system/icm.toml`; the one at the root counts first.

The file is optional. A workspace without it has the name of its folder and no tools, and `w3d status` and the
window say so in one sentence. `w3d install` and `w3d update` then have nothing to do (exit 0); with a
named tool they, `w3d login` and `w3d logout` end with exit 1 and start nothing. Only where nobody chose
a folder, in a sandbox of the cloud, does `w3d whoami` look for the file to find the workspace.

Without `[icm] version`, or without a manifest, the version is the first line of the file `VERSION` at
the root of the workspace (never `_system/VERSION`): up to 64 letters, digits, `.`, `-`, `+` or `_`. Anything
else counts as no version.

A manifest that is there but cannot be used is an error, never «no tools»: broken TOML, a newer `schema`, a
folder of that name, a link that leads nowhere, or a file you may not read.

The JSON schema lies in [`schema/icm.schema.json`](../schema/icm.schema.json). Editors and agents can
check a manifest against it; `w3d` itself reads more generously (see «Generous reading» below).

## An example

```toml
schema = 1

[icm]
name = "Muster Bau"
version = "1.2.0"

[tool.bexio]
title = "bexio"
description = "Buchhaltung: Kontakte, Rechnungen, Belege"
bin = "bexio"
version = "0.1.0"
source = { type = "github-release", repo = "wir-drei-digital/bexio-cli" }
auth = { type = "browser" }

[tool.twentycrm]
title = "Twenty CRM"
description = "Kunden und Kontakte"
bin = "twentycrm"
version = "0.1.0"
source = { type = "github-release", repo = "wir-drei-digital/twenty-crm-cli" }
auth = { type = "key", field = "API-Schlüssel", key = "api-key" }
configure = { "base-url" = "https://crm.example.ch" }

[tool.icm-pim]
title = "Mail und Kalender"
bin = "icm-pim"
source = { type = "icm" }
auth = { type = "none" }
```

A complete file: [`examples/muster-icm/icm.toml`](../examples/muster-icm/icm.toml) (each kind of
tool).

## Fields

| Field | Meaning |
|---|---|
| `schema` | The version of this format. Today `1`. A newer number is refused with the sentence that the app is too old. Without it, `w3d` reads schema 1 and says so as a hint |
| `[icm] name` | Shown at the top of the window and in `w3d status` |
| `[icm] version` | The version of the workspace, shown next to its name. It wins over the file `VERSION`; leave it out when the workspace has one |
| `[tool.<id>]` | One tool. The `<id>` is what `w3d install <id>` and `w3d login <id>` take |
| `title` | Name in the list. Without it, the id |
| `description` | One line under the name |
| `bin` | Name of the program, a plain file name. On Windows `.exe` is added |
| `version` | The version this workspace is tested with. Without it, the newest release is the target, asked at most every six hours per tool; without network the last answer counts |
| `source.type` | `github-release`: `w3d` installs it from GitHub. `icm`: the workspace brings it itself; `w3d` and the window only show it and never start it |
| `source.repo` | `owner/name` on GitHub, for `github-release`. Only the owner `wir-drei-digital` is accepted |
| `source.project` | The name in the release files, if it is not `bin` |
| `auth.type` | `browser`, `key` or `none` |
| `auth.field` | For `key`: the label of the field in the window, such as «API-Schlüssel» |
| `auth.key` | For `key`: the setting that takes the key, such as `api-key`. `w3d` runs `<bin> config set api-key` with the key on standard input |
| `configure` | Settings without a secret, as a table of setting and value: `{ "base-url" = "https://crm.example.ch" }`. After each install `w3d` runs `<bin> config set <setting> <value>` for each, in the order written, the value as one argument of its own (never through a shell) |

A setting (in `auth.key` and in `configure`) is made of lowercase letters, digits, `.`, `_` and `-`,
starts with a letter or digit and has at most 64 characters. A value is one line of at most 2048
characters, does not start with `-` and holds no control character (no line break, tab, NUL, and
no U+2028 or U+2029). Anything else makes the tool unreadable with its reason.

`auth.status`, `auth.login`, `auth.logout` and `auth.set` are no longer read. A manifest that still
has them gets the hint «… wird nicht mehr gelesen», and the fixed commands apply.

## What the CLI has to do

Our CLIs follow one pattern, and `w3d` relies on it:

- **Releases** on GitHub with tag `v<version>`, files `<project>_<version>_<os>_<arch>.tar.gz`
  (Windows `.zip`) with `<os>` in `darwin`, `linux`, `windows` and `<arch>` in `amd64`, `arm64`, and a
  `checksums.txt` with SHA-256. Without a matching checksum nothing is installed. Exactly the project
  name counts: `m365` never takes `m365-proxyonly_…`.
- **`<bin> version`** names the version in its first line (`twentycrm 0.1.0 (tested against Twenty 1.2)`).
- **The commands are fixed.** `w3d` calls exactly `<bin> version`, `<bin> auth status`,
  `<bin> auth login`, `<bin> auth logout`, `<bin> config set <setting> <value>` and
  `<bin> config set <auth.key>`. A CLI that needs another
  command cannot be driven by `w3d`; the manifest has no way to name one.
- **`<bin> config set <setting> <value>`** takes a plain setting such as `base-url` as an argument.
- **`<bin> config set <auth.key>`** reads the key from standard input when no value follows on the
  command line.
- **`<bin> auth status`** prints one line of JSON, with exit 0 also when signed out, without network
  and without a secret. Signed in means `"signed_in": true`, or a `mode` other than `none` with
  `missing` empty or absent.
- **A key** comes on standard input of `config set <auth.key>`, never as an argument. `w3d` takes the key on one
  line only, so a JSON key has to be on a single line. If the CLI repeats the key in its answer,
  `w3d` blacks it out.

## Generous reading

- An unknown field is a hint in the status, not an error.
- A tool with an unreadable entry (no `bin`, a version that is no version) stays in the list with
  its reason and without buttons. The other tools stay usable.
- Only a file that is no TOML as a whole, or a `schema` newer than the app, is refused.

## What a manifest may do, and what not

A manifest is untrusted input: it can come with any workspace. So `w3d` and the window hold to
these rules, whatever the file says.

- **A manifest names settings and values, never arguments.** The commands are fixed in `w3d`
  (`version`, `auth status`, `auth login`, `auth logout`, `config set <setting>`). The only text of
  a manifest that reaches a command line is a checked setting name and, for `configure`, its value
  as the one argument after it. A value never starts with `-` and holds no control character, so
  it cannot pass as an option or break a line; it is never handed to a shell. A key goes on standard
  input only. Without this, `bin = "m365"` with `auth.status = ["mail", "send", …]` could send mail on a
  status read.
- **Commands run only on our programs.** These commands run only on a program that lies in `~/.icm/bin` (Windows `%USERPROFILE%\.icm\bin`) or in the old folder of the workspaces
  (`~/Library/Application Support/icm/` on a Mac). There is no search across the path: a `bin` that
  lies anywhere else, or a link in one of these folders, counts as not installed, and nothing of it
  is started. `bin` is never `w3d` itself.
- **Releases only from us.** `github-release` takes only the owner `wir-drei-digital`. A tool with
  another owner shows as «nicht lesbar» with its reason and gets no buttons.
- **`source.type = "icm"` is shown, never started.** Such a tool shows as «vom Workspace mitgebracht».
  If it names a sign-in, the row says «Die Anmeldung prüft der Workspace selbst.» `w3d` neither asks for
  its version nor for its sign-in.
- **Never older in front of newer.** An installed version newer than `version` shows as «neuer als
  die geprüfte Version …» and is never downgraded on its own. The same holds for a newer program in
  the old folder of the workspaces: `install` and `install --all` do not put an older copy in front of it. Only
  `w3d install <id> --pinned` sets the version of the manifest on purpose.
- **One sign-in in the browser at a time.** A second one is refused with a sentence while one runs.

## Where things go

- Programs go to `~/.icm/bin` (Windows `%USERPROFILE%\.icm\bin`). `w3d` puts this folder in front of
  the path: on Mac and Linux with one marked line appended to the profile of the shell, on Windows in
  the path of the user. It says what it did and never adds it twice.
- A program in the old folder of the workspaces works where it is and shows as «funktioniert (alter
  Ordner der Workspaces)». «Nach ~/.icm/bin holen» (or `w3d install <id>`) puts a copy into `~/.icm/bin`; the
  old folder is never touched.
