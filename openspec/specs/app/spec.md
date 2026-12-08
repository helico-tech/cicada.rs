# app Specification

## Purpose
A set of actor types becomes a binary: `serve` runs a node with the HTTP API, `worker` runs a node without it, and
the operator commands talk to a node over HTTP. The store, the address and the settings of the node come from flags
and `CICADA_` variables, and a host adds its own layer, its work after the start and its observers.

## Requirements

### Requirement: A set of actors becomes a binary that serves

`App::new().host(actor).run()` SHALL give a binary whose command `serve` runs a node that hosts the actors, serves
the HTTP API at the root and a public `/ready`, and stops in good order.

#### Scenario: Serve, create and send

- **WHEN** a binary built from `App` with a counter type runs `serve` on a SQLite file, and a client creates a
  counter and sends it a message over HTTP
- **THEN** the message ends `done`, and `GET /ready` answers `200`

#### Scenario: Stopping

- **WHEN** the binary is told to stop while a turn runs
- **THEN** the node claims no more and the turn finishes within the grace period of the node; until then the API
  still answers and `GET /ready` answers `503`; then the HTTP server stops, the store is closed, and the command
  ends with exit code 0

#### Scenario: A request that stays open

- **WHEN** the binary is told to stop while a route of the host holds a request open
- **THEN** the node stops without waiting for that request, and the command ends within five seconds after it

#### Scenario: A stop while the store is waited for

- **WHEN** the binary is told to stop while it waits for its store
- **THEN** the command ends at once with exit code 0

#### Scenario: A stop during an operator command

- **WHEN** the stop that `run_with` was given completes while `get actors` waits for its answer
- **THEN** the command goes on and prints its answer

#### Scenario: A route of the host that clashes with the API

- **WHEN** the host merges a route that the API already has
- **THEN** the command fails before the node was started

#### Scenario: A stop while `on_start` runs

- **WHEN** the binary is told to stop while a function of `on_start` runs
- **THEN** the function is dropped, the node stops in good order, the store is closed, the command ends with exit
  code 0, and it never took a request

#### Scenario: The address it listens on

- **WHEN** the binary runs `serve --listen 127.0.0.1:0`
- **THEN** it writes one line `Listening on http://127.0.0.1:<port>` with the port it bound, and answers there

#### Scenario: The address is taken

- **WHEN** the binary runs `serve` on an address that another process listens on
- **THEN** the command fails with exit code 1 and an error that names the address, before a node was started and
  before `on_start` ran

#### Scenario: The node cannot start

- **WHEN** the binary runs `serve` on a store that holds another contract for one of its types
- **THEN** the command fails with the problem of the start, exit code 1, and nothing listens

### Requirement: A worker hosts types and serves nothing

The command `worker` SHALL host selected types through either a direct-store ActorSystem or an HTTP-backed Worker
and SHALL NOT listen on any address. HTTP mode SHALL work without a store feature or database access.

#### Scenario: A worker next to a serving node

- **WHEN** one binary runs `serve --types none` and another runs `worker` on the same store, and a client sends a
  message over HTTP to the first
- **THEN** the worker handles it

#### Scenario: A worker that hosts nothing

- **WHEN** the binary runs `worker --types none`
- **THEN** the command fails with exit code 2 and an error that says a worker must host a type

### Requirement: `--types` picks what a node hosts

`serve` and `worker` SHALL host every type of the binary unless `--types` or `CICADA_TYPES` names a list of them.
`serve` SHALL also accept `none`. A name that the binary does not host SHALL be an error that lists the hosted
types. `all` and `none` SHALL be keywords only when they are the whole value.

#### Scenario: A list

- **WHEN** a binary with the types `a` and `b` runs `worker --types a`
- **THEN** the node hosts `a` and not `b`

#### Scenario: None

- **WHEN** the binary runs `serve --types none`
- **THEN** it serves the HTTP API and claims no message

#### Scenario: A type the binary does not have

- **WHEN** the binary runs `serve --types a,nope`
- **THEN** the command fails, and the error names `nope` and lists `a` and `b`

#### Scenario: An empty name and a name twice

- **WHEN** the binary runs `worker --types a,,b`, and then `worker --types a,a`
- **THEN** the first fails with exit code 2, and the second hosts `a` once

#### Scenario: A type called `all`

- **WHEN** a binary with the types `all` and `b` runs `worker --types all,b`, and then `worker --types all`
- **THEN** both runs host both types

### Requirement: The store and the listen address come from flags or variables

`serve` and a direct-store `worker` SHALL take the store from `--store` or `CICADA_STORE`, and `serve` its address
from `--listen` or `CICADA_LISTEN`. A flag SHALL win over its variable, and a blank variable SHALL count as unset.
Without a store, serve SHALL fail and name both ways to give one. Worker SHALL select its store/HTTP mode before
resolving mode-specific settings; an HTTP worker SHALL not read or open a store.

#### Scenario: A SQLite file

- **WHEN** the binary runs `serve --store actors.db`
- **THEN** the node runs on the SQLite file `actors.db`

#### Scenario: PostgreSQL from a variable

- **WHEN** `CICADA_STORE` is a `postgres://` address and the binary runs `worker`
- **THEN** the node runs on that database, in the schema `public`

#### Scenario: A flag wins

- **WHEN** `CICADA_LISTEN` is `127.0.0.1:9000` and the binary runs `serve --listen 127.0.0.1:9100`
- **THEN** it listens on port 9100

#### Scenario: No store

- **WHEN** the binary runs `serve` without `--store` and without `CICADA_STORE`
- **THEN** the command fails, and the error names `--store` and `CICADA_STORE`

### Requirement: The value of the store says which store it is

A store that starts with `postgres://` or `postgresql://` SHALL be PostgreSQL, with the schema of `--store-schema`.
A value that starts with `sqlite:` SHALL be the SQLite file named after it. Another value that starts with
`postgres:` or `postgresql:`, or that holds `://`, SHALL be refused. Any other value SHALL be the path of a SQLite
file. A value that is not taken as a SQLite file SHALL NOT be printed, in an error or in a log line.

#### Scenario: An address of another kind

- **WHEN** the binary runs `serve --store postgress://user:secret@host/db`
- **THEN** the command fails, the error names the kinds of store it knows, and it does not hold `secret`

#### Scenario: A PostgreSQL address without its slashes

- **WHEN** the binary runs `serve --store postgres:db`
- **THEN** the command fails, and no file `postgres:db` is created

#### Scenario: A SQLite address

- **WHEN** the binary runs `serve --store sqlite:actors.db`, and then `serve --store sqlite://actors.db`
- **THEN** both runs use the SQLite file `actors.db`

#### Scenario: A backend that is not built in

- **WHEN** a binary built without the feature `postgres` runs `serve` with a `postgres://` store
- **THEN** the command fails with exit code 1, and the error says that the binary was built without PostgreSQL and
  names the feature

### Requirement: The retention and the pool of the store can be set

`--retention` SHALL set how long the store keeps outcomes, and `--store-pool-size` the connections of the node on
PostgreSQL, each with a variable `CICADA_…` of the same name. Without the second, the pool SHALL be the larger of
the default of the store and the concurrency of the node plus 4. A given pool below the concurrency plus 4 SHALL be
used as given; the node's own check warns about it.

#### Scenario: The retention

- **WHEN** the binary runs `serve --retention 1h`, and then `serve --retention 14d`
- **THEN** the store is opened with a retention of one hour, and then of fourteen days

#### Scenario: The pool

- **WHEN** the binary runs `serve --store-pool-size 5` with a PostgreSQL store, and then without the flag at a
  concurrency of 40
- **THEN** the store is opened with 5 connections, and then with 44

#### Scenario: A given pool that is too small

- **WHEN** the binary runs `serve --store-pool-size 5 --concurrency 16` with a PostgreSQL store
- **THEN** the store is opened with 5 connections, not raised to 20

#### Scenario: The default pool is large enough

- **WHEN** the binary runs `serve` with a PostgreSQL store at any concurrency, without `--store-pool-size` or
  `CICADA_STORE_POOL_SIZE`
- **THEN** the pool is at least the concurrency plus 4

### Requirement: `serve` listens on the loopback address by default

Without `--listen` and `CICADA_LISTEN`, `serve` SHALL listen on `127.0.0.1:8080`.

#### Scenario: The default address

- **WHEN** the binary reads the settings of `serve` with only a store
- **THEN** the address is `127.0.0.1:8080`

### Requirement: A store that is not there yet is waited for

On PostgreSQL, `serve` and `worker` SHALL try again while the store answers that it is unavailable, SHALL start no new
try after 60 seconds, and then fail.

#### Scenario: The database comes up late

- **WHEN** the binary runs `serve` and the database starts to answer after five seconds
- **THEN** the node starts

#### Scenario: The database stays away

- **WHEN** the database does not answer for 60 seconds
- **THEN** the command fails with an error that says the store is unavailable

### Requirement: The settings of the node come from flags, variables and the host

Node flags and their CICADA variables SHALL set NodeConfig for serve and direct-store workers: node-id,
node-label, concurrency, lease-ttl, heartbeat-interval, poll-interval, shutdown-grace-period, max-turn and
max-lost-claims. Precedence SHALL be flag, nonempty variable, host config, then library default. HTTP workers SHALL
map only applicable settings and refuse explicit settings they cannot honor as specified below.

#### Scenario: A variable over the host's value

- **WHEN** the host gave a `NodeConfig` with a concurrency of 4 and `CICADA_CONCURRENCY` is 8
- **THEN** the node runs at most 8 turns at once

#### Scenario: The host's value over the default

- **WHEN** the host gave a `NodeConfig` with a concurrency of 4 and neither the flag nor the variable is set
- **THEN** the node runs at most 4 turns at once

#### Scenario: The limit of lost claims is turned off

- **WHEN** the binary runs `serve --max-lost-claims off`
- **THEN** the node has no limit of lost claims

#### Scenario: A value that cannot be read

- **WHEN** a direct-store command reads `CICADA_LEASE_TTL` as `soon`
- **THEN** the command fails with exit code 2, and the error names `CICADA_LEASE_TTL`

#### Scenario: Label precedence

- **WHEN** a label is supplied by flag, variable and host config
- **THEN** --node-label wins, else CICADA_NODE_LABEL, else the host's label, else None
- **AND** an empty environment value is unset, while whitespace-only is invalid
- **AND** valid leading/trailing spaces are preserved from the variable as from the flag or host configuration
- **AND** invalid explicit values are usage errors (exit 2); invalid host config follows start validation (exit 1)

### Requirement: The host can change the HTTP side

`App::http` SHALL give the host the router of the API and the node, and SHALL serve the router the host returns.
`App` SHALL answer `/ready` itself, outside that router. Functions given in several calls SHALL apply in the order
of the calls.

#### Scenario: A layer of the host

- **WHEN** the host puts a layer on the API that refuses a request without a token
- **THEN** a request to the API without the token gets the layer's refusal, and `GET /ready` answers `200`

#### Scenario: A route of the host

- **WHEN** the host merges a route `/info` after its layer
- **THEN** `GET /info` answers without the token

#### Scenario: A route `/ready` of the host

- **WHEN** the host merges a route `/ready` of its own
- **THEN** the binary starts, and `GET /ready` gives the answer of `App`

### Requirement: The host can work after the start

`App::on_start` SHALL run the host's function once after the node started, with the node as an
`Arc<dyn ActorApi>`, in `serve` before it listens, in direct-store `worker`, and in `worker --server` after the worker
started. An error SHALL stop the node or worker and fail the command.

#### Scenario: An actor that must exist

- **WHEN** the host creates the actor `dead-letters/_` in `on_start`
- **THEN** the actor exists when the first request is served

#### Scenario: In a worker

- **WHEN** a binary with an `on_start` function runs a direct-store `worker`
- **THEN** the function runs once, after the node started

#### Scenario: The function fails

- **WHEN** the function returns an error
- **THEN** the command fails with that error, the node is stopped and nothing listens

### Requirement: The host's observers and node settings reach the node

An observer given to `App::observe` SHALL be told the turns of the node.

#### Scenario: An observer

- **WHEN** the host gave an observer and the node runs a turn
- **THEN** the observer is told its start and its end

### Requirement: The operator commands of the binary go over HTTP

A binary built from `App` SHALL have the operator commands of `cicada`, with the same rules for the server and the
token. They SHALL talk to a server over HTTP, also in a binary that can serve. The help and the hints SHALL name
the binary as it was called. `serve` SHALL refuse `--context`, `--server`, `--token` and `-o`. Worker SHALL accept
HTTP target/auth flags before or after the subcommand and SHALL refuse `-o`/`--output`; its store mode SHALL also
refuse an explicit `--token`. Existing operator behavior SHALL remain unchanged.

#### Scenario: A command of the host's binary

- **WHEN** a host's binary runs `get actors --server` with the address of a serving node
- **THEN** it lists the actors of that node

#### Scenario: No server

- **WHEN** it runs `get actors` with no server from a flag, a variable or a context
- **THEN** the command fails with exit code 1 and the hint of the spec `cli` on how to name a server

#### Scenario: The name in a hint

- **WHEN** a binary called `myapp` runs `get actors` with no server configured
- **THEN** the hint names `myapp config set-context`, not `cicada`

#### Scenario: The version

- **WHEN** the host gave `App::version("myapp 1.2.3")` and the binary runs `--version`
- **THEN** it prints `myapp 1.2.3`; without that call it prints `cicada-app` and the version of the crate

#### Scenario: An operator flag on `serve`

- **WHEN** the binary runs `serve --token secret`
- **THEN** the command fails before anything starts, and the error names the two ways to protect `serve`: the token
  check of `App::tokens` and a layer of the host in `App::http`

### Requirement: A binary without types has only the operator and host commands

A binary built from an `App` that hosts no type SHALL have neither `serve` nor `worker`: besides the operator
commands it SHALL have only the host's commands of `App::command`. `cicada-app` SHALL build the binary `cicada`, which
is such a binary, with no host command.

#### Scenario: An operator command of the plain binary

- **WHEN** `cicada get actors` is run against a node
- **THEN** it lists the actors of that node, as the spec `cli` says

#### Scenario: No serve without types

- **WHEN** `cicada serve --store actors.db` is run
- **THEN** the command line refuses `serve` as a command it does not know, with exit code 2

#### Scenario: The version of the plain binary

- **WHEN** `cicada --version` is run
- **THEN** it prints `cicada` and the version of the crate

#### Scenario: A host command without types

- **WHEN** an `App` without types adds the host command `run`, and the binary runs `run`
- **THEN** the host's `run` runs, and `serve` is still a command the binary does not know

### Requirement: A host can run the command on its own runtime

`App::run_with` SHALL run the command with the arguments, the environment, the output and the stop it is given. It
SHALL NOT end the process or set up logging. It SHALL write help and the version to its output and return without
an error, and SHALL say for an error whether the command line could not be used or the command failed.
`App::run_async` SHALL do what `run` does, on the runtime of its caller. `node_command` SHALL say whether arguments
would start a node.

#### Scenario: Help

- **WHEN** `run_with` gets the arguments `myapp --help`
- **THEN** it writes the help to its output, with the name `myapp`, and returns without an error

#### Scenario: A command line that cannot be read

- **WHEN** `run_with` gets the arguments `myapp serve --lease-ttl soon`
- **THEN** it returns the error of a command line that cannot be used, which `run` turns into exit code 2

#### Scenario: Whether a node runs

- **WHEN** a host asks `node_command` about `myapp serve --store a.db`, `myapp worker`, `myapp get actors`,
  `myapp --help`, `myapp --context serve get actors` and `myapp serve --help`
- **THEN** the answers are yes, yes, no, no, no and no

#### Scenario: A host with an async main

- **WHEN** a host calls `run_async` from its `#[tokio::main]` function with the arguments of `serve`
- **THEN** the node serves and stops on SIGTERM as with `run`, and the call returns the exit code

### Requirement: Worker mode is selected before mode-specific configuration

Explicit --store SHALL select store mode; --server or --context SHALL select HTTP mode. Combining those mode flags
SHALL be a usage error. Without mode flags, nonblank CICADA_STORE SHALL select store mode before HTTP target
variables; otherwise nonblank CICADA_SERVER or CICADA_CONTEXT SHALL select HTTP. Tokens and current-context alone
SHALL not select a mode. No selected mode SHALL fail with exit 2 and a store/server hint.

#### Scenario: Explicit selection overrides ambient settings

- **WHEN** worker has --server or --context and an invalid CICADA_STORE
- **THEN** it selects HTTP without parsing the store value
- **WHEN** worker has --store and ambient HTTP target/auth variables
- **THEN** it selects the store and ignores the HTTP variables/config file
- **WHEN** --store is combined with --server or --context, including flags before worker
- **THEN** it fails with exit 2 before opening a store or issuing an HTTP request

#### Scenario: Existing deployments with operator variables

- **WHEN** worker has no mode flag and both CICADA_STORE and CICADA_SERVER/CICADA_CONTEXT are set
- **THEN** it remains a direct-store worker
- **WHEN** only HTTP target variables select a mode
- **THEN** it selects HTTP
- **AND** whitespace-only mode variables count as unset, including during worker HTTP target resolution

#### Scenario: Context and token alone

- **WHEN** no mode selector is given but the config file has current-context or a token is set
- **THEN** worker fails with exit 2 rather than silently selecting that context's server
- **WHEN** --token is explicitly given in store mode
- **THEN** it fails with exit 2 naming the need for HTTP mode

#### Scenario: HTTP target resolution

- **WHEN** HTTP mode is selected
- **THEN** it loads the existing operator config and resolves server/token/context headers with existing precedence
- **AND** a context's token/headers may apply even when --server overrides its URL, as documented for operators
- **AND** a config read/resolve failure is exit 1
- **WHEN** store mode has a broken CICADA_CONFIG file
- **THEN** that file is not read and cannot fail the worker

### Requirement: HTTP worker startup waits for temporary unavailability and remains stoppable

After configuration, HTTP mode SHALL probe TurnSource::list_types, retrying only Unavailable after one second and
starting no probe at or after 60 seconds from the first attempt. Each probe SHALL use the client's 30s bound, so
the final in-flight attempt may finish after the retry horizon. Stop SHALL interrupt pending probes and waits.

#### Scenario: The server comes up late

- **WHEN** type listing is temporarily Unavailable and succeeds before the retry horizon
- **THEN** the App proceeds to Worker start/registration
- **AND** no handler runs merely because a probe succeeded

#### Scenario: Retry horizon

- **WHEN** the server remains Unavailable
- **THEN** the command fails with exit 1 without starting a probe at/after 60s, including after a retry sleep
- **AND** a probe begun before the horizon may finish later within its HTTP timeout
- **AND** documentation does not promise a strict 60s total startup bound
- **AND** the approximately 90s preflight bound does not include subsequent sequential contract registration or its
  possible conflict-diagnostic reads

#### Scenario: Permanent refusal or stop

- **WHEN** a probe returns Invalid or Fatal, such as authentication refusal or an unknown route
- **THEN** it fails with exit 1 without retrying for a minute
- **WHEN** stop arrives during a request or retry wait
- **THEN** the command stops waiting and returns success without starting a Worker

#### Scenario: Registration fails after successful preflight

- **WHEN** the subsequent Worker start fails, including a conflicting contract or temporary registration failure
- **THEN** the App stops the Worker for cleanup and fails with exit 1 and start diagnostics
- **AND** it does not retry by interpreting StartError text

### Requirement: HTTP worker lifecycle preserves Worker completion and failure semantics

The App SHALL share hosted actor definitions between ActorSystem and Worker without a core API change, build the
Worker with its settings/observers and run until stop or automatic Worker failure. Shutdown SHALL call Worker::stop
and retain its recorded error. The App SHALL never close the remote source or introduce another lease release policy.

#### Scenario: Stop during registration

- **WHEN** stop wins the race with Worker start
- **THEN** the App drops start and calls worker.stop, with no late dispatch
- **AND** any contract registration already persisted may remain

#### Scenario: A stopped worker and a failed worker

- **WHEN** a signal stops a healthy running Worker
- **THEN** it drains/cancels using its configured waits and exits 0
- **WHEN** Worker stops automatically with a recorded error
- **THEN** the command exits 1 with that error
- **WHEN** a signal races with an already-recorded automatic failure
- **THEN** the App checks stopped after cleanup and preserves exit 1 rather than masking the failure

#### Scenario: Uncooperative or finished work

- **WHEN** work outlives cooperative stop waits
- **THEN** App follows Worker's abandonment rules and does not release beneath running work
- **WHEN** a handler has already ended
- **THEN** App does not release or rerun it; completion/uncertainty retains the core Worker's rules
- **AND** HTTP worker creates no readiness listener or node-table membership

### Requirement: The App worker client preserves authentication and disables redirects

The internal worker-client constructor SHALL use existing context headers and sensitive bearer authentication,
disable redirects and add no retry of its own: the actor API adds none, and sends keep ActorClient's same-id retry
of three attempts. Its 30s total HTTP timeout SHALL coexist with ActorClient's 10s turn timeout. Existing operator
clients SHALL retain their behavior.

#### Scenario: Redirect refusal

- **WHEN** the server answers a lease call with 307
- **THEN** the client does not follow it or resend the POST, and Worker's Fatal handling stops the command with exit 1

#### Scenario: Credentials and diagnostics

- **WHEN** the host layer requires the resolved bearer token or context header
- **THEN** the worker sends it to type registration/listing and lease routes, and to the create, send and watch
  routes its start hooks and tasks call
- **AND** documented permissions include GET /types/{name}, used to obtain an existing contract after a conflict
- **AND** Target/settings Debug omits token/header values and hides URL passwords
- **AND** new App diagnostics do not intentionally print raw credentials or request headers

#### Scenario: Documentation and generated CLI

- **WHEN** CLI reference and examples are checked
- **THEN** docs/reference/cli.md matches the new worker help and a compiled app-guide example shows HTTP execution
- **AND** the guide states mode precedence, ignored/refused settings, how start hooks and tasks run, auth route
  coverage, timeouts and stop/error behavior

### Requirement: App-produced usage errors hide URL passwords

App-produced usage errors SHALL replace the password in recognized scheme://user:password@host text with ***,
including raw apostrophes, and SHALL process adjacent addresses separately. Redaction SHALL be idempotent and retain
exit code 2. This scoped scanner SHALL NOT promise arbitrary secret scrubbing, libpq/non-// forms, or credentials
truncated by whitespace, slash, question mark, hash, double quote or backtick. Ambiguous punctuation MAY be hidden.

#### Scenario: Apostrophe in a clap-rejected argument

- **WHEN** an App command rejects `postgres://u:S3'CRET@h/db` as an unexpected argument
- **THEN** its Usage error exits with code 2 and prints the address as `postgres://u:***@h/db`
- **AND** neither secret fragment appears elsewhere in the rendered error, and the application has not started

#### Scenario: Apostrophes in a settings error

- **WHEN** CICADA_LISTEN is `postgres://o'neil:S3'CRET@h/db` and settings reject it
- **THEN** the error retains the CICADA_LISTEN context and address `postgres://o'neil:***@h/db`
- **AND** no password fragment is printed and the application has not started

#### Scenario: Adjacent addresses

- **WHEN** a usage error contains `'a://u:p'q@h','b://v:r's@k'`
- **THEN** it prints `'a://u:***@h','b://v:***@k'`
- **WHEN** --types rejects `a://h,,b://u:secret@k` for an empty name
- **THEN** the error retains the first address and prints the second as `b://u:***@k`

#### Scenario: Credential characters and existing forms

- **WHEN** a recognized password contains sub-delimiters including apostrophe, percent escapes or Unicode
- **THEN** the whole password is replaced without decoding escapes or corrupting text
- **AND** an empty password is replaced, multiple at-signs use the last at-sign as today, and clear host/port/path context remains

#### Scenario: No password and repeated redaction

- **WHEN** diagnostic text contains ordinary text, user@host, host:port or bracketed IPv6 without a password
- **THEN** those forms remain unchanged
- **AND** applying redaction again to any already-redacted diagnostic produces the same output

#### Scenario: An incomplete authority

- **WHEN** a candidate authority has no at-sign
- **THEN** it is left unchanged because the scanner cannot distinguish a port from incomplete credentials
- **AND** the documented guarantee does not claim to hide such truncated input

### Requirement: HTTP workers refuse explicit node labels

An App worker over HTTP SHALL refuse --node-label because it has no node row. It SHALL ignore CICADA_NODE_LABEL and
the host's NodeConfig.label without validating them. This SHALL NOT change WorkerConfig or remote lease identity.

#### Scenario: Label flag in HTTP mode

- **WHEN** worker --server or --context selects HTTP execution with --node-label
- **THEN** it fails with exit 2 and a diagnostic explaining that a worker over HTTP has no node row

#### Scenario: Unused label cannot break HTTP execution

- **WHEN** HTTP execution has a malformed CICADA_NODE_LABEL or an invalid host label but no --node-label flag
- **THEN** it does not read or validate either label, and applicable worker settings still apply normally

### Requirement: A host's background task starts with its node

`App::task(name, f)` SHALL start `f` with the node as an `Arc<dyn ActorApi>` and a `Stopping` signal after every
`on_start` function has finished, in `serve` before it listens, in direct-store `worker` and in `worker --server`. Two
tasks with one name SHALL refuse the command with exit code 2.

#### Scenario: A worker over HTTP

- **WHEN** an `App` with a task runs `worker --server <url>`
- **THEN** the task starts after the worker started and every `on_start` function has finished, with an
  `HttpActorApi` whose `store_node()` is `None`

#### Scenario: After on_start

- **WHEN** an `App` has an `on_start` function that creates an actor and a task that reads it
- **THEN** the task starts after `on_start` has finished and finds the actor, and `serve` listens after the task
  started

#### Scenario: Store-only work in a task

- **WHEN** a task in `serve` takes `store_node()` of its argument
- **THEN** it gets the node, and can make calls that are not on the trait

### Requirement: Tasks and the node stop together

At a stop, the `Stopping` signal SHALL be set when the node's stop begins, and the tasks SHALL be waited for within the
node's shutdown grace period, then aborted with a warning; the store SHALL close after both. An error or panic of a
task after the stop SHALL be logged and SHALL not change the exit code.

#### Scenario: A stop

- **WHEN** a `worker` node with a task gets SIGTERM
- **THEN** the task sees `Stopping`, the node claims no more, the task returns, and the command ends with exit code 0

#### Scenario: A task that does not stop

- **WHEN** a task ignores `Stopping` at a stop
- **THEN** it is aborted after the node's shutdown grace period with a warning naming it, and the node stops

#### Scenario: An error after the stop

- **WHEN** a task returns `Err` after it saw `Stopping`
- **THEN** a warning names the task, and the command ends with exit code 0

### Requirement: The host chooses the node config after the types are known

`App::node_config_for` SHALL take a function that `serve` and `worker` call once, after every check of the flags, the
variables and the config file and before the wait for the store or the server, with the names of the types the run
hosts; its `NodeConfig` SHALL take the
place of the host's config, and the flags and their variables SHALL still override its fields. An error from the
function SHALL fail the command with exit code 1. The operator commands SHALL NOT call it.

#### Scenario: A node without the runner type

- **WHEN** the host's function returns the runner identity's node id only when the types hold the runner type, and the
  node starts with `--types` that leave it out
- **THEN** the node runs under the default node id and the function saw only the picked types

#### Scenario: A flag still wins

- **WHEN** the function returns a node id and the node starts with `--node-id other`
- **THEN** the node runs as `other`

#### Scenario: The function fails

- **WHEN** the function returns an error
- **THEN** the command exits with code 1 and prints the error, and the store is not opened

#### Scenario: A bad flag

- **WHEN** the node starts with a flag that cannot be used
- **THEN** the command exits with code 2 and the function is not called

#### Scenario: An operator command

- **WHEN** the binary runs `get actors`
- **THEN** the function is not called

#### Scenario: A check after the flags fails

- **WHEN** a worker over HTTP starts with an unknown `--context`, or a node with a store whose feature the binary was
  built without
- **THEN** the command exits with code 1 and the function is not called

### Requirement: Start-up code reaches the actors through one API

The core SHALL offer an object-safe trait `ActorApi` with `node_id`, `hosted_types`, create, send, watch and
`store_node`, which `ActorSystem` implements. An existing actor and a repeated send id SHALL be success; every
refusal SHALL be an `ActorApiError`. Typed create and send SHALL work on `dyn ActorApi`.

#### Scenario: Create twice

- **WHEN** start-up code creates an actor through the trait, and then creates it again
- **THEN** the first call answers that it created the actor and the second that it existed

#### Scenario: A send repeated with its id

- **WHEN** start-up code sends a message through the trait, and then sends it again with the same id
- **THEN** both succeed, and the second receipt says it is a duplicate

#### Scenario: A refusal is an error

- **WHEN** start-up code sends to an actor that does not exist, of a registered type
- **THEN** the call fails with `NoSuchInstance`, and a message of a type the actor does not take fails with `Invalid`

#### Scenario: Store-only work

- **WHEN** start-up code asks the trait of a node on the store for `store_node()`
- **THEN** it gets that node, with the same node id and hosted types as the trait reports

### Requirement: A refusal says what failed

An `ActorApiError` SHALL have one kind, by what failed and the same in every implementation: `NoSuchType`, the type is
not registered; `NoSuchInstance`, the target instance does not exist; `Invalid`, the request is malformed or refused
by a check; `Unavailable`, a temporary failure a retry can fix; `Fatal`, a failure a retry cannot fix that is not the
caller's input.

#### Scenario: An unregistered type

- **WHEN** start-up code creates an actor of a type no node registered
- **THEN** the call fails with `NoSuchType`

#### Scenario: An unreachable store

- **WHEN** start-up code creates an actor through a node whose store is closed
- **THEN** the call fails with `Unavailable`

#### Scenario: A corrupt row

- **WHEN** start-up code creates an actor that exists with stored state that cannot be read
- **THEN** the call fails with `Fatal`

### Requirement: A worker token reaches only what a worker needs

A `worker` token SHALL reach `GET /types`, `GET` and `PUT /types/{name}`, the four `/leases` routes, create, send and
`PUT /watches`, matched by method and matched route template. An `operator` token SHALL reach every route. `GET`
and `HEAD` on `/health` and `/ready` SHALL need no token. Every other route, and a request that matches no route,
SHALL need `operator`.

#### Scenario: A worker leases, creates, sends and watches

- **WHEN** a worker token registers a type, leases, creates an actor, sends to it and sets a watch
- **THEN** none of these requests is refused by the token check

#### Scenario: A worker token on an operator route

- **WHEN** a worker token calls `DELETE /actors/{type}/{key}` or `GET /actors`
- **THEN** the answer is `403` with problem type `urn:cicada:problem:forbidden`, and nothing is deleted

#### Scenario: A worker token on an unknown path

- **WHEN** a worker token calls a path that matches no route
- **THEN** the answer is `403` with problem type `urn:cicada:problem:forbidden`

#### Scenario: The method keeps a worker out under a prefix

- **WHEN** the host nests the API under `/api` and a worker token calls `GET /api/actors/{type}/{key}/messages`
- **THEN** the answer is `403`, although `POST` on that path is a worker route

#### Scenario: An operator token

- **WHEN** an operator token calls any route of the API
- **THEN** the token check lets it through

#### Scenario: Health without a token

- **WHEN** a request without a token asks `GET /health` or `GET /ready`
- **THEN** it gets the health answer

### Requirement: A request without a known token is unauthorized

When the check is on, a request with no or two `Authorization` headers, a scheme other than `Bearer`
(case-insensitive), a token under 32 characters or an unknown token SHALL get `401` with problem type
`urn:cicada:problem:unauthorized` and `WWW-Authenticate: Bearer realm="cicada"`, as problem+json. No `401` or `403`
detail and no log line SHALL hold the header or the token.

#### Scenario: No token

- **WHEN** a request without a token asks `PUT /actors/{type}/{key}`
- **THEN** the answer is `401 unauthorized` with `WWW-Authenticate`, and no actor is created

#### Scenario: An unknown token

- **WHEN** a request carries a bearer token whose hash is not among the tokens of `App::tokens`
- **THEN** the answer is `401 unauthorized`, and neither the body nor the log holds the token

#### Scenario: Two Authorization headers

- **WHEN** a request carries two `Authorization` headers, one of them with a known token
- **THEN** the answer is `401 unauthorized`

#### Scenario: The scheme in lower case

- **WHEN** a request carries `Authorization: bearer <known worker token>` on `POST /leases`
- **THEN** the token check lets it through

#### Scenario: A short token

- **WHEN** a request carries a bearer token of 31 characters, even one whose hash is among the tokens
- **THEN** the answer is `401 unauthorized`

### Requirement: A worker over HTTP runs the start hooks and tasks

`worker --server` SHALL run each `on_start` function, in order, with an `HttpActorApi` of its client and worker,
after the worker started, then the tasks with it and their `Stopping`. A hook error SHALL stop the worker and exit 1;
a stop during a hook SHALL exit 0. At a stop the worker and the tasks SHALL stop together within the grace period. A
task that ends early, or a worker that stops by itself during a hook or the tasks, SHALL stop the rest and exit 1.

#### Scenario: A hook that creates, sends and watches

- **WHEN** an `App` whose `on_start` creates an actor of a hosted type, sends it a message and sets a watch runs
  `worker --server` with a worker token
- **THEN** the hook runs after the worker registered its contracts, the actor exists, the message is handled and the
  watch is stored

#### Scenario: A task over HTTP

- **WHEN** an `App` with a task runs `worker --server` and gets SIGTERM
- **THEN** the task started after every `on_start` function, gets its `Stopping`, and the command exits with code 0

#### Scenario: A hook that fails

- **WHEN** an `on_start` function returns an error in `worker --server`
- **THEN** the worker is stopped and the command exits with code 1 and that error

#### Scenario: The worker stops by itself during a hook

- **WHEN** the server refuses the worker's leases with `403` while an `on_start` function waits
- **THEN** the hook is dropped and the command exits with code 1 and the worker's error

#### Scenario: The worker stops by itself during the tasks

- **WHEN** the server refuses the worker's leases with `403` while a task runs
- **THEN** the task gets its `Stopping` and the grace period, and the command exits with code 1

#### Scenario: Store-only work over HTTP

- **WHEN** a hook in `worker --server` asks its argument for `store_node()`
- **THEN** it gets `None`

### Requirement: HTTP workers take local execution settings and leave leases to the server

HTTP mode SHALL map node id, concurrency, poll interval, max turn and shutdown grace to WorkerConfig with flag over
environment over host over default precedence. Host shutdown_cancel_timeout SHALL be retained. Types and observers
SHALL reach the Worker. Store configuration and lease policy SHALL remain server-owned.

#### Scenario: Applicable settings

- **WHEN** --concurrency overrides CICADA_CONCURRENCY and the host's NodeConfig value
- **THEN** the Worker uses the flag's value, with equivalent precedence for id/poll/max-turn/grace
- **AND** the selected --types/CICADA_TYPES and every App observer are used
- **AND** --types none remains a usage error and node_command recognizes an HTTP worker invocation

#### Scenario: Explicit server settings

- **WHEN** HTTP mode includes --store-schema, --store-pool-size, --retention, --lease-ttl,
  --heartbeat-interval or --max-lost-claims
- **THEN** it fails with exit 2 naming the offending server-owned setting
- **AND** it does not silently accept a flag the remote worker cannot honor

#### Scenario: Ignored settings cannot break HTTP execution

- **WHEN** the corresponding environment variables contain malformed values, or host NodeConfig has invalid unused
  lease/heartbeat/sweep/claim-limit fields, or CICADA_LISTEN is invalid
- **THEN** HTTP mode does not read/validate those values
- **AND** applicable WorkerConfig validation still applies, with parse failures as exit 2 and start failures as exit 1

#### Scenario: No database dependency

- **WHEN** an HTTP worker has an invalid PostgreSQL address in CICADA_STORE, or a SQLite path that does not exist
- **THEN** it completes work through HTTP without opening that database or creating that file
- **AND** the HTTP execution path compiles without sqlite/postgres features of cicada-app

#### Scenario: Startup hooks run over HTTP

- **WHEN** the App has an on_start hook or a task and HTTP worker mode is selected
- **THEN** the command is not refused and runs them through an `HttpActorApi`
- **AND** App::http remains serve-only and does not create a listener for either worker mode

### Requirement: The host sees where `serve` listens

`App::http_with` SHALL work as `App::http` and SHALL also give each function an `HttpContext` with the address
`serve` is bound to and whether `serve` checks the tokens of `App::tokens`. Functions of `App::http` and
`App::http_with` SHALL apply in the order of the calls.

#### Scenario: Port 0

- **WHEN** `serve` starts with `--listen 127.0.0.1:0` and a function of `App::http_with` records its context
- **THEN** the recorded `listen` equals the address in `Listening on http://…`, and its port is not 0

#### Scenario: The token check

- **WHEN** `serve` starts with `--no-auth`, and again with `App::tokens`
- **THEN** the context's `token_check` is false the first time and true the second

#### Scenario: Both methods

- **WHEN** the host calls `App::http` with a route `/a` and then `App::http_with` with a refusing layer
- **THEN** `GET /a` gets the layer's refusal, as the layer wraps what came before it

### Requirement: A task that ends early stops the node

A task that ends, fails or panics before a stop SHALL stop the node in good order and fail the command with exit code
1 and an error that names the task. Every path that ends the command after the tasks started SHALL stop them before
the store closes.

#### Scenario: A task panics

- **WHEN** a `serve` node runs two tasks and one panics
- **THEN** the other task sees `Stopping`, the node stops, and the command fails with exit code 1 and an error naming
  the task that panicked

#### Scenario: A task returns early

- **WHEN** a task returns `Ok` while the node runs
- **THEN** the node stops, and the command fails with exit code 1 and an error saying the task ended before the stop

### Requirement: A closed output does not stop `serve`

When `serve` cannot write or flush `Listening on http://<address>`, it SHALL log a warning and go on serving. The
command SHALL still end with exit code 0 on a stop.

#### Scenario: The output fails

- **WHEN** `serve` runs with an output whose writes fail and a task
- **THEN** `GET /ready` answers `200`, the task has not seen `Stopping`, and the stop ends the command with `Ok`

#### Scenario: The binary's stdout is closed

- **WHEN** the sample binary runs `serve` with its stdout closed before the first line, and gets SIGTERM after
  `GET /ready` answered `200`
- **THEN** it ends with exit code 0

### Requirement: Logs never hold bollard's request bodies

`cicada_app::log_filter` SHALL combine the `EnvFilter` of its directives with a cap that refuses every event and span
of the target `bollard` or `bollard::…` more verbose than `info`, whatever the directives say. The logging of
`App::run` SHALL use it.

#### Scenario: Debug everywhere

- **WHEN** a layer uses `log_filter("debug")`
- **THEN** a `debug` event of another target reaches it, an `info` event of `bollard` reaches it, and a `debug` event
  of `bollard` does not

#### Scenario: Directives that ask for bollard

- **WHEN** a layer uses `log_filter("trace,bollard=trace,bollard::docker=trace")`, or `log_filter("[s]=trace")`
- **THEN** no `debug` or `trace` event of `bollard` or `bollard::docker` reaches it, also inside the span `s`

#### Scenario: A bad directive

- **WHEN** `log_filter` gets a directive that does not parse
- **THEN** it returns an error

#### Scenario: A record of the log crate

- **WHEN** a `debug` record of the `log` crate with target `bollard::docker` reaches a layer with `log_filter("debug")`
  through the `log` bridge
- **THEN** the layer does not get it, and an `info` record of that target reaches it

#### Scenario: The logging of `App::run`

- **WHEN** `RUST_LOG` is `debug`, or does not parse
- **THEN** the filter of `App::run`'s logging drops a `debug` event of `bollard`

### Requirement: Without tokens `serve` checks none and host layers keep working

Without tokens `serve` SHALL start only with `App::host_auth()` or `--no-auth` / `CICADA_NO_AUTH=true`, SHALL then
check no token and SHALL log so at start, as a warning with `--no-auth`. The token check SHALL wrap the API before
the functions of `App::http`, so a host's layers run first and routes a host merges are not checked.

#### Scenario: No auth by choice

- **WHEN** `serve` runs without tokens and with `--no-auth`
- **THEN** every route answers without a token, and the start log warns that the token check is off

#### Scenario: Beyond loopback without auth

- **WHEN** `serve` listens on `0.0.0.0:8080` without tokens and with `CICADA_NO_AUTH=true`
- **THEN** it logs a warning that the token check is off

#### Scenario: A host layer and a host route

- **WHEN** the host adds a refusing layer and, after it, a route `/info` through `App::http`, with `App::tokens` set
- **THEN** a request to the API gets the host layer's refusal first, and `GET /info` answers without a token

#### Scenario: A nested API

- **WHEN** the host nests the API under `/api` and a worker token calls `POST /api/leases`
- **THEN** the token check lets it through, and `DELETE /api/actors/{type}/{key}` is `403`

### Requirement: `serve` checks scoped bearer tokens from the host

`serve` SHALL take its tokens from `App::tokens` or `App::tokens_with`, lines `<scope> sha256:<hex>` (scopes
`worker` and `operator`, hex in either case), SHALL hash each presented bearer token with SHA-256 and compare it with
every stored hash in constant time. The last call of `App::tokens` or
`App::tokens_with` SHALL win. A bad line, or lines without a token, SHALL fail `serve` with exit code 2 before the
store opens, naming the method and the line but not its text.

#### Scenario: Good tokens

- **WHEN** the host gives `App::tokens` one worker and one operator hash and a comment line
- **THEN** `serve` logs that the token check is on with one token of each scope

#### Scenario: Upper-case hex

- **WHEN** a line of `App::tokens` holds its hash in upper-case hex
- **THEN** `serve` starts, and the token whose hash it is gets past the check

#### Scenario: A plain token pasted into the tokens

- **WHEN** a line of `App::tokens` holds a token without the `sha256:` prefix
- **THEN** `serve` fails with exit code 2, the error names `App::tokens` and the line number, and the token does not
  appear in it

#### Scenario: No token in the lines

- **WHEN** the host gives `App::tokens` only comments and blank lines
- **THEN** `serve` fails with exit code 2, and the error names `App::tokens`

#### Scenario: The last call wins

- **WHEN** the host calls `App::tokens` and then `App::tokens_with`, or the other way round
- **THEN** `serve` checks the tokens of the later call, and calls the function only when it came later

### Requirement: `serve` has no tokens file

`serve` SHALL have no `--tokens-file`, and a non-blank `CICADA_TOKENS_FILE` SHALL fail `serve` with exit code 2
before the store opens, with an error that names `App::tokens`, so that no deployment loses its token check without a
word.

#### Scenario: A left-over tokens file

- **WHEN** `serve` gets `--tokens-file`, or `CICADA_TOKENS_FILE` is set and not blank
- **THEN** the flag is refused as unknown (exit code 2), and the variable fails `serve` with exit code 2 before the
  store opens and an error that names `App::tokens`

### Requirement: `serve` requires auth unless the operator opts out

`serve` SHALL start only with tokens of `App::tokens` or `App::tokens_with`, with `App::host_auth()`, or with
`--no-auth` / `CICADA_NO_AUTH=true`. Without any it SHALL fail with exit code 2 before the store opens. The opt-out
with `App::tokens`, `App::tokens_with` or `App::host_auth()` SHALL fail it the same way. `worker` SHALL have no
`--no-auth`.

#### Scenario: No auth and no opt-out

- **WHEN** `serve --store a.db` runs with no `App::tokens`, no `App::tokens_with`, no `App::host_auth()` and no
  `--no-auth`
- **THEN** it fails with exit code 2, the error names `App::tokens`, `App::host_auth` and `--no-auth`, and `a.db` is not
  created

#### Scenario: Tokens from the host's function

- **WHEN** the host gives `App::tokens_with` a function that returns one operator line, and `serve` runs without an
  opt-out
- **THEN** it starts, and a request without that token gets `401`

#### Scenario: The host authenticates

- **WHEN** the host calls `App::host_auth()` and adds a refusing layer, and `serve` runs without tokens
- **THEN** it starts, a request without the host's credential gets the layer's refusal, and the start log says the
  host authenticates

#### Scenario: Both checks

- **WHEN** the host calls `App::host_auth()` with a refusing layer and gives `App::tokens`
- **THEN** a request gets the layer's refusal first, and one that passes the layer still needs a token

#### Scenario: Conflicting settings

- **WHEN** `serve` gets `--no-auth` or `CICADA_NO_AUTH=true` with `App::tokens`, `App::tokens_with` or
  `App::host_auth()`, or `CICADA_NO_AUTH=yes`
- **THEN** it fails with exit code 2 before the store opens, and the error names the flag or the variable

### Requirement: A host adds a command of its own

`App::command(name, about, run)` SHALL add a command named `name` that parses its arguments with the host's
`clap::Args` type and runs `run` with them and a `CommandContext`. `Ok` SHALL give exit code 0, `Err` exit code 1 with
the error printed, unless the error is an `Exit` with a code of its own; refused arguments exit code 2 without calling
`run`. The top help SHALL list it as `name` with `about`, before `help`, whatever name and about the type's attributes
give. `node_command` SHALL not count it; `App::run` and `App::run_async` SHALL set up no logging for it.

#### Scenario: A host command runs

- **WHEN** a binary with `App::command("run", …)` runs `myapp run task.toml`
- **THEN** `run` gets the parsed arguments, and the command ends with exit code 0 when `run` returns `Ok`

#### Scenario: A host command fails

- **WHEN** `run` returns an error that is no `Exit`
- **THEN** the command fails with exit code 1 and prints the error

#### Scenario: Arguments the host's type refuses

- **WHEN** `myapp run` misses an argument the host's type requires
- **THEN** it is a usage error with exit code 2, and `run` is not called

#### Scenario: The help lists it

- **WHEN** the binary runs `--help`
- **THEN** the commands list `run` with its `about`, after the built-in commands and before `help`

#### Scenario: The host's name and about win over the type's

- **WHEN** the host's type has a doc comment of two paragraphs and `#[command(name = "other", about = "theirs")]`,
  and the host adds it as `App::command("run", "ours", …)`
- **THEN** the top help and `run -h` show `run` and `ours`, `run --help` shows the doc comment as its long help, and
  `other` is no command

#### Scenario: Not a node command

- **WHEN** a host asks `node_command` about `myapp run task.toml`
- **THEN** the answer is no

### Requirement: A host command reaches the server as the operator commands do

A `CommandContext` SHALL resolve the server, context and token from `--context`, `--server` and `--token`, given
before or after the command, else from `CICADA_SERVER`, `CICADA_CONTEXT` and `CICADA_TOKEN`, else from the config
file, with the context's headers. Its `default_server` SHALL apply only when none of them gives a server. Its
`default_token` SHALL apply only when none of them gives a token, also when a context gives the server; a context
whose headers hold `Authorization` gives a token. It SHALL not change the server. The default token SHALL be
trimmed, and a blank one SHALL count as none; a blank token of a flag, variable or context SHALL count as none too.
`Debug` SHALL show the default token as `***`. `client` SHALL send the token and headers and give up after its
timeout. A host command SHALL refuse `-o`.

#### Scenario: The host's default server

- **WHEN** a host command's context has `default_server("http://127.0.0.1:8080")`, and no flag, variable or context
  gives a server
- **THEN** `server()` gives `http://127.0.0.1:8080`

#### Scenario: The operator's server wins over the default

- **WHEN** `--server`, `CICADA_SERVER` or the current context of the config file gives a server
- **THEN** the context resolves to that server, not to the default

#### Scenario: The token

- **WHEN** `CICADA_TOKEN` is `t1` and `run` calls the server through `client`
- **THEN** each request carries `Authorization: Bearer t1`

#### Scenario: The host's default token

- **WHEN** a host command's context has `default_token("local")`, `--server` names a server, no flag, variable or
  context gives a token, and `run` calls the server through `client`
- **THEN** each request carries `Authorization: Bearer local`, and `server()` gives the server of `--server`

#### Scenario: The operator's token wins over the default

- **WHEN** a host command's context has `default_token("local")`, and `--token`, `CICADA_TOKEN` or the chosen context
  gives the token `t1`
- **THEN** each request carries `Authorization: Bearer t1`

#### Scenario: A context with a server and no token

- **WHEN** a host command's context has `default_token("local")`, and the current context of the config file gives a
  server but no token
- **THEN** each request to that server carries `Authorization: Bearer local`

#### Scenario: A context's own Authorization header

- **WHEN** a host command's context has `default_token("local")`, and the current context of the config file gives a
  server, no token, and the header `Authorization: Basic abc`
- **THEN** each request carries `Authorization: Basic abc`

#### Scenario: A blank default token

- **WHEN** a host command's context has `default_token("  ")`, and no flag, variable or context gives a token
- **THEN** the requests carry no `Authorization` header

#### Scenario: A default token with whitespace at its ends

- **WHEN** a host command's context has `default_token("local\n")`, and no flag, variable or context gives a token
- **THEN** each request carries `Authorization: Bearer local`

#### Scenario: A blank context token and the host's default token

- **WHEN** a host command's context has `default_token("local")`, and the current context of the config file gives a
  server and `token = "  "`
- **THEN** each request carries `Authorization: Bearer local`

#### Scenario: The default token stays hidden

- **WHEN** a host command formats its context with `{:?}` after `default_token("s3cret")`
- **THEN** the text shows `***` and not `s3cret`

#### Scenario: No server

- **WHEN** no flag, variable, context or default gives a server
- **THEN** `server()` and `client()` fail with the hint of the spec `cli` on how to name a server

#### Scenario: The output flag

- **WHEN** the binary runs `myapp run task.toml -o json`
- **THEN** it is a usage error with exit code 2 that says `run` does not take `-o`, without "only its log"

### Requirement: A host command never shadows a built-in one

Before it reads any command line, the binary SHALL fail with exit code 2, naming the command, when a host command's
final name or one of its aliases, visible or hidden, is a built-in command's name or alias (`serve`, `worker`, an
operator command, `tui`, `help`, whatever features and types), when two host commands share a name or one's name or
alias is another's name or alias, when two host commands share a short or long subcommand flag or flag alias, when the
host command's own short or long flag or one of their aliases is one of the reserved flags, or when the host type's
arguments use the id, flag or alias, long or short, visible or hidden, of `--context`, `--server`, `--token`, `-o`,
`-h`/`--help` or `-V`/`--version`. The type's own subcommands SHALL not be checked.

#### Scenario: The name of an operator command

- **WHEN** a host adds a command named `get`, and the binary runs `--help`
- **THEN** it fails with exit code 2, and the error names `get`

#### Scenario: A node command's name in a binary without types

- **WHEN** a binary without types adds a host command named `serve`
- **THEN** every command line fails with exit code 2

#### Scenario: Two commands with one name

- **WHEN** a host adds two commands named `run`
- **THEN** every command line fails with exit code 2, and the error names `run`

#### Scenario: An alias with a built-in name

- **WHEN** the host command `run` has the alias `get`, or the visible alias `serve`
- **THEN** every command line fails with exit code 2, and the error names `run` and the alias

#### Scenario: A command flag that is a reserved flag

- **WHEN** the host command `run` has the long flag `server`, or the short flag `V`
- **THEN** every command line fails with exit code 2, and the error names `run` and the flag

#### Scenario: A server flag of the host's own

- **WHEN** the arguments of the host command `run` have a flag `--server`
- **THEN** every command line fails with exit code 2, and the error names `run` and `--server`

#### Scenario: An argument alias that is a reserved flag

- **WHEN** an argument of the host command `run` has the alias `server`, or the short alias `V`
- **THEN** every command line fails with exit code 2, and the error names `run` and `--server` or `-V`

#### Scenario: A version flag of the host's own

- **WHEN** the arguments of the host command `run` have a flag `-V`
- **THEN** every command line fails with exit code 2, and the error names `run` and `-V`

#### Scenario: An alias of one host command is another's name

- **WHEN** the host commands `run` and `go` exist and `go` has the alias `run`
- **THEN** every command line fails with exit code 2, and the error names `go` and the alias

#### Scenario: Two host commands with one subcommand flag

- **WHEN** the host commands `run` and `go` exist, `run` has the long flag `start`, and `go` has the long flag alias
  `start`
- **THEN** every command line fails with exit code 2, and the error names `run`, `go` and `--start`

### Requirement: The host adds to the help of serve and worker

`App::node_help(text)` SHALL print `text` after the help of `serve` and of `worker`, after `worker`'s own text. The
last call SHALL win. The top help and the help of the other commands SHALL not show it.

#### Scenario: The help of a node command

- **WHEN** the host calls `App::node_help("Config: MYAPP_CONFIG names the file.")`, and the binary runs
  `serve --help` or `worker -h`
- **THEN** the help ends with that text

#### Scenario: Other help

- **WHEN** the binary runs `--help` or `get --help`
- **THEN** the text is not in the help

### Requirement: Only serve calls the host's token function

`App::tokens_with(f)` SHALL act as `App::tokens` with the lines `f` returns. `serve` SHALL call `f` once, before the
store opens; no other command and no help SHALL call it. `--no-auth` or `CICADA_NO_AUTH=true` SHALL fail `serve`
with exit code 2 without calling `f`. An error of `f` SHALL fail `serve` with exit code 1; a bad line SHALL fail it with exit code 2, naming
`App::tokens_with` and the line.

#### Scenario: Serve asks once

- **WHEN** the host gives `App::tokens_with` a function that returns one worker line, and the binary runs `serve`
- **THEN** the function is called once, and `serve` logs that the token check is on

#### Scenario: Other commands never ask

- **WHEN** the binary runs `worker`, `get actors`, a host command or `serve --help`
- **THEN** the function is not called

#### Scenario: The opt-out

- **WHEN** the binary runs `serve --no-auth`, or `serve` with `CICADA_NO_AUTH=true`
- **THEN** it fails with exit code 2, and the function is not called

#### Scenario: The function fails

- **WHEN** the function returns an error, and the binary runs `serve --store a.db`
- **THEN** `serve` fails with exit code 1 and that error, and `a.db` is not created

#### Scenario: A bad line

- **WHEN** the function returns a line without the `sha256:` prefix
- **THEN** `serve` fails with exit code 2, the error names `App::tokens_with` and the line number, and the line's
  text does not appear in it

### Requirement: The host sets the default log filter

The logging of `serve` and `worker` in `run` SHALL take `RUST_LOG` when it parses and is not blank; a `RUST_LOG` that is
empty or only spaces SHALL count as unset. When `RUST_LOG` is unset, blank or does not parse,
`App::log_default(directives)` SHALL replace `info,sqlx=warn`, with the cap on `bollard` kept; without it, or when its
directives are blank, the filter SHALL be `info,sqlx=warn`. Directives that do not parse SHALL fail `serve` and `worker`
with exit code 2 before anything starts, also in `run_with` and whatever `RUST_LOG` says, naming `App::log_default`.
Other commands SHALL not check them. The last call SHALL win.

#### Scenario: The host's default

- **WHEN** the host gives `App::log_default("info,myapp=debug")` and `RUST_LOG` is unset
- **THEN** a `debug` event of `myapp` reaches the log, and a `debug` event of `bollard` does not

#### Scenario: RUST_LOG wins

- **WHEN** the host gives `App::log_default("info,myapp=debug")` and `RUST_LOG` is `warn`
- **THEN** an `info` event of `myapp` does not reach the log

#### Scenario: A RUST_LOG that does not parse

- **WHEN** the host gives `App::log_default("info,myapp=debug")` and `RUST_LOG` does not parse
- **THEN** the host's directives filter the log

#### Scenario: A blank RUST_LOG

- **WHEN** the host gives `App::log_default("info,myapp=debug")` and `RUST_LOG` is empty or only spaces
- **THEN** the host's directives filter the log: a `debug` event of `myapp` reaches it

#### Scenario: A blank RUST_LOG without the host's directives

- **WHEN** the host gives no `App::log_default` and `RUST_LOG` is empty
- **THEN** `info,sqlx=warn` filters the log: an `info` event of `cicada` reaches it, and a `debug` event does not

#### Scenario: Blank directives of the host

- **WHEN** the host gives `App::log_default("")` and `RUST_LOG` is unset
- **THEN** `info,sqlx=warn` filters the log

#### Scenario: Bad directives

- **WHEN** the host gives `App::log_default("myapp=loud")`, and the binary runs `serve --store a.db` or
  `worker --store a.db`
- **THEN** it fails with exit code 2, the error names `App::log_default`, and `a.db` is not created

#### Scenario: Other commands

- **WHEN** the host gives directives that do not parse, and the binary runs `get actors`
- **THEN** the command is not refused for them

### Requirement: A host command chooses its exit code

When the error of a host command of `App::command` is a `cicada_app::Exit(code)` returned as it is (the outermost
error, not under `.context()` nor in a `source()` chain), the binary SHALL exit with `code` and print no `error:` line.
Any other error SHALL stay as it is: `error: …` and exit code 1. Only host commands SHALL do so.

#### Scenario: A host command exits with its own code

- **WHEN** a host command prints a failed run to standard output and returns `Err(Exit(3).into())`
- **THEN** the binary exits with code 3, its standard output holds the run, and nothing is printed to standard error

#### Scenario: Through a context

- **WHEN** a host command returns `Exit(3)` wrapped by `.context("the run failed")`
- **THEN** the binary prints `error: the run failed: exit code 3` and exits with code 1

#### Scenario: Deeper in the chain

- **WHEN** a host command returns an error of its own type whose `source()` is `Exit(3)`
- **THEN** the binary prints `error: ` and the error's message ending with `: exit code 3`, and exits with code 1

#### Scenario: Code zero

- **WHEN** a host command returns `Err(Exit(0).into())`
- **THEN** the binary exits with code 0 and prints no `error:` line

#### Scenario: Other host code

- **WHEN** a start hook of `serve`, the token function of `App::tokens_with` or the function of
  `App::node_config_for` returns `Err(Exit(4).into())`
- **THEN** it is an ordinary error, as its own requirement says: the binary prints `error: exit code 4` and exits with
  code 1; an `Exit` from a task of `App::task` is handled as any other error of a task

#### Scenario: Through run_with

- **WHEN** a host calls `run_with` for a host command that returns `Exit(3)`
- **THEN** it gets `Err(AppError::Failed(_))` whose `exit_code()` is 3, and no `error:` line is written to its output
