# cli Specification

## Purpose
The `cicada` command line and terminal UI: how it finds its server, what commands it has, and how it shows results.

## Requirements

### Requirement: The CLI finds its server from flags, environment and a config file

The server URL SHALL be `--server`, else `CICADA_SERVER`, else the `server` of the chosen context. The context SHALL
be `--context`, else `CICADA_CONTEXT`, else the config file's `current-context`. A named context that the file does
not have SHALL be an error. A blank `CICADA_SERVER` or `CICADA_CONTEXT` SHALL count as unset; a non-blank one, and
the flags `--server` and `--context`, SHALL be used as given.

#### Scenario: A flag wins over the environment and the file

- **WHEN** the file's current context has server `http://a`, `CICADA_SERVER` is `http://b` and `--server http://c` is
  given
- **THEN** the command talks to `http://c`

#### Scenario: An unknown context

- **WHEN** `--context nope` is given and the file has no context `nope`
- **THEN** the command fails with exit code 1 and a message naming `nope`, and sends no request

#### Scenario: No server anywhere

- **WHEN** no flag, no environment variable and no config file gives a server
- **THEN** the command fails with exit code 1 and says how to set one

#### Scenario: A blank server variable

- **WHEN** `CICADA_SERVER` is `"  "` and the current context gives the server `http://ctx`
- **THEN** the command talks to `http://ctx`

#### Scenario: A blank context variable

- **WHEN** `CICADA_CONTEXT` is `"  "` and the config file's current context is `dev`
- **THEN** the command uses the context `dev`

### Requirement: The CLI sends the configured credentials

The bearer token SHALL be `--token`, else `CICADA_TOKEN`, else the context's `token`, each trimmed; a token that is
blank after trimming SHALL count as none, so that the next source applies. It SHALL be sent as
`Authorization: Bearer <token>`. The context's `headers` SHALL be sent with every request. `config set-context` SHALL
store the token of `--token` trimmed, and no token when it is blank.

#### Scenario: A token from the context

- **WHEN** the current context has `token = "t1"` and no `--token` or `CICADA_TOKEN` is given
- **THEN** every request carries `Authorization: Bearer t1`

#### Scenario: A blank token variable

- **WHEN** `CICADA_TOKEN` is `"  "` and the current context has `token = "t1"`
- **THEN** every request carries `Authorization: Bearer t1`

#### Scenario: A blank token flag

- **WHEN** `--token ""` is given and `CICADA_TOKEN` is `t2`
- **THEN** every request carries `Authorization: Bearer t2`

#### Scenario: A blank token and no other

- **WHEN** `CICADA_TOKEN` is `"  "`, no `--token` is given and the context gives no token and no headers
- **THEN** the requests carry no `Authorization` header

#### Scenario: A token with whitespace at its ends

- **WHEN** `CICADA_TOKEN` is `" ab\n"`
- **THEN** every request carries `Authorization: Bearer ab`

#### Scenario: A blank token stored by set-context

- **WHEN** `config set-context dev --server http://dev --token "  "` runs
- **THEN** the context `dev` in the config file has no token

### Requirement: The CLI reads its config file from a fixed path

The config file SHALL be `$CICADA_CONFIG`, else `$XDG_CONFIG_HOME/cicada/config.toml`, else
`$HOME/.config/cicada/config.toml`. A missing file SHALL count as an empty one. On Unix, a command that writes the
file SHALL leave it with mode 0600. A command that writes a path that is a symlink SHALL write the file the link
points to and leave the link as it is.

#### Scenario: XDG config home

- **WHEN** `CICADA_CONFIG` is unset and `XDG_CONFIG_HOME` is `/x`
- **THEN** the file read is `/x/cicada/config.toml`

#### Scenario: The file stays private

- **WHEN** on Unix `cicada config set-context` writes the file, which existed with mode 0644
- **THEN** the file has mode 0600 afterwards, and a reader that opened the old file before reads only the old text

#### Scenario: A path that is a symlink

- **WHEN** the config path is a symlink to a file elsewhere and `cicada config set-context` writes it
- **THEN** the path is still a symlink, and the file it points to holds the new text with mode 0600

#### Scenario: A relative link, and one whose target is not there

- **WHEN** the config path is a symlink with a relative target that does not exist yet, and `cicada config
  set-context` writes it
- **THEN** the target is created in the folder the link names, relative to the link, and the path is still a
  symlink

### Requirement: The CLI has kubectl-style commands for every API operation

The binary SHALL offer, verb first, a command for each operation of the actor API (`get`, `describe`, `create`,
`delete`, `send`, `cancel`, `retry`, `deliver-now`, `pause`, `resume`, `purge`, `stats`, `health`) and `config`
commands that list, show, choose and set contexts. A missing item SHALL fail with exit code 1 and a message naming it.
An error response SHALL fail with exit code 1 and print the problem's title and detail.

#### Scenario: Send, then read the message

- **WHEN** `cicada send account/acme:7 --type Deposit --payload '{"amount":5}'` succeeds and the message is handled
- **THEN** it prints the message id, and `cicada get message <id>` shows status `done`

#### Scenario: A missing actor

- **WHEN** `cicada get actor account/nobody:1` is run and the actor does not exist
- **THEN** it fails with exit code 1 and a message naming `account/nobody:1`

### Requirement: The CLI prints tables, JSON or YAML

`get` SHALL print a table with a header row by default, more columns with `-o wide`, the API's JSON view with
`-o json` and the same as YAML with `-o yaml`. `describe` SHALL print YAML unless `-o json` is given. A listing SHALL
print one page of `--limit` items (default 100); `--all` SHALL follow the cursor to the last page.

#### Scenario: JSON is the API view

- **WHEN** `cicada get actor account/acme:7 -o json` is run
- **THEN** it prints the JSON that `GET /actors/account/acme:7` returns, pretty-printed

### Requirement: The TUI browses the system

`cicada tui` SHALL show actors, pending messages, outcomes, running turns, nodes and types, refresh the shown screen
every 2 s, filter its rows as the user types, sort them by a column, and drill down from a row to an overview of the
actor, message, node or type, from which Esc goes back.

#### Scenario: Switch view

- **WHEN** the user types `:outcomes failed` and Enter
- **THEN** the TUI shows the failed outcomes and keeps refreshing them

#### Scenario: Drill down and back

- **WHEN** the user presses Enter on a running turn, then Esc
- **THEN** the TUI shows the overview of the turn's actor, then the turns again

### Requirement: The TUI shows the state of the system at a glance

The TUI SHALL show in its header the context, the server, the nodes by health, the number of actors, pending messages
and running turns, and how long the oldest due message has waited, and SHALL colour status values by meaning.

#### Scenario: A failed outcome stands out

- **WHEN** the outcomes include a failed message
- **THEN** its row is drawn in red

### Requirement: The TUI acts only after confirmation

The TUI SHALL run delete, cancel, retry, pause/resume, purge and deliver-now on the selected item only after the user
confirms.

#### Scenario: Confirm before acting

- **WHEN** the user selects a pending message, presses `c` and then `y`
- **THEN** the message is cancelled; pressing `n` or `Esc` instead cancels nothing

### Requirement: The TUI never waits on HTTP

HTTP requests SHALL run outside the drawing loop, so the screen keeps answering keys while a request is slow. A result
for a view the user has left SHALL be dropped. The terminal SHALL be restored on exit, on error and on panic.

#### Scenario: A slow node

- **WHEN** the node takes longer than a refresh to answer
- **THEN** the TUI still switches views and moves the selection, and shows the rows once they arrive

### Requirement: The terminal UI is a feature of the build

The command `tui` SHALL exist only in a binary built with the feature `tui` of `cicada-app`, which is off by
default. A binary built without it SHALL NOT depend on the libraries of the terminal UI.

#### Scenario: Built without the feature

- **WHEN** a binary built without the feature is run with `tui`
- **THEN** the command line refuses the command as one it does not know

#### Scenario: Built with the feature

- **WHEN** a binary built with the feature is run with `tui`
- **THEN** the terminal UI starts

### Requirement: Node displays show optional machine details

Standard node tables SHALL add HOSTNAME after ID. Wide output SHALL retain HOSTED and add VERSION and LABEL.
Absent metadata SHALL use the existing `-` marker. The TUI SHALL use the shared node columns, including wide details.
Node JSON/YAML output SHALL follow the API view, with absent metadata omitted.

#### Scenario: Node list and detail output

- **WHEN** get nodes is run in standard or wide mode
- **THEN** its columns show the specified details and missing-value markers
- **WHEN** a node is described or printed as JSON/YAML
- **THEN** hostname, cicadaVersion and label follow the optional API fields

#### Scenario: TUI node view

- **WHEN** the nodes screen loads a row with details or one from an old server
- **THEN** its standard grid shows the hostname or `-`, and wide mode exposes version and label
- **AND** the existing selection, filtering and node detail navigation remain available

#### Scenario: Control characters in display metadata

- **WHEN** a hostname or label contains a newline, carriage return, tab or another Unicode control character
- **THEN** table and TUI metadata cells show `\n`, `\r`, `\t` or `\u{hex}` respectively, preserving printable Unicode
- **AND** the stored value and its JSON/YAML value remain unchanged

### Requirement: A config file error never quotes the file

An error about a config file that does not parse SHALL name the file and, where known, the line and column, and SHALL
contain no part of the file's text, in any of its printed forms (plain, alternate and debug).

#### Scenario: An unquoted token

- **WHEN** the config file holds `token = s3cret`
- **THEN** the error names the file, the line and the column, and none of its printed forms contains `s3cret`

#### Scenario: A value of the wrong type

- **WHEN** the config file holds `headers = "s3cret"`
- **THEN** the error names the file and contains no `s3cret` in any printed form

### Requirement: The command line prints an actor's tree

`cicada get tree` SHALL print an actor and every actor under it by walking the children route, with the labels that
differ from each parent's, and SHALL stop at its limit with a line that says so.

#### Scenario: A tree of three levels

- **WHEN** an actor has two children and one of them has a child, each child with one label of its own
- **THEN** `get tree` prints four lines in address order under their parents, each child with only its own label

#### Scenario: The limit

- **WHEN** an actor has 10 children and the tree is printed with `--max 5`
- **THEN** five actors are printed, then a line that the walk stopped at 5 actors, and the command exits 0

#### Scenario: From the root

- **WHEN** `get tree --root --max 3` names a grandchild whose grandparent has 5 children
- **THEN** the tree starts at the top actor, holds the path to the grandchild and marks it

#### Scenario: An absent actor

- **WHEN** the named actor does not exist
- **THEN** the command fails with exit 1 as `get actor` does

#### Scenario: A gone child

- **WHEN** a child listed by its parent is deleted before its labels are read
- **THEN** it is printed with `(gone)`, and `gone: true` in JSON

#### Scenario: JSON

- **WHEN** the tree is printed with `-o json`
- **THEN** it is one nested object whose `children` hold the children in address order
