//! The command line of a binary built from [`crate::App`]: the operator commands of [`crate::cli`], `dev`, `serve`
//! and `worker` in a binary that hosts types, and the host's own commands of [`crate::App::command`], named after the
//! binary as it was called.

use std::ffi::OsString;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;

use clap::error::ErrorKind;
use clap::parser::ValueSource;
use clap::{Arg, ArgMatches, Command, CommandFactory, FromArgMatches};

use crate::cli::Cli;
use crate::config::{CommandContext, Overrides};
use crate::settings::{DevArgs, ServeArgs, WorkerArgs};

/// The future of a host command.
pub(crate) type HostFuture = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send>>;

/// The run of a host command: its arguments read from the matches of its subcommand, then the host's function; an
/// error is arguments that the host's type refuses.
pub(crate) type HostRun = Box<dyn FnOnce(&ArgMatches, CommandContext) -> Result<HostFuture, clap::Error> + Send>;

/// A command of the host: its subcommand, with the host's name and `about`, and its run.
pub(crate) struct HostCommand {
    pub(crate) command: Command,
    pub(crate) run: HostRun,
}

/// What the host adds to the command line: its commands, and the text after the help of `dev`, `serve` and `worker`.
#[derive(Clone, Copy, Default)]
pub(crate) struct Extras<'a> {
    pub(crate) commands: &'a [HostCommand],
    pub(crate) node_help: Option<&'a str>,
}

/// What a command line asks for.
pub(crate) enum Parsed {
    /// An operator command.
    Operator(Box<Cli>),
    /// `dev`.
    Dev(DevArgs),
    /// `serve`.
    Serve(Box<ServeArgs>),
    /// `worker`.
    Worker(Box<WorkerArgs>),
    /// The host command at `index` of [`Extras::commands`], with the matches of its subcommand and the global flags.
    Host { index: usize, matches: Box<ArgMatches>, flags: Overrides },
    /// The help, rendered.
    Help(String),
    /// The version.
    Version,
}

/// The flags of the operator commands, by id, which `dev` and `serve` refuse.
const OPERATOR_FLAGS: [(&str, &str); 4] =
    [("context", "--context"), ("server", "--server"), ("token", "--token"), ("output", "-o")];
/// The flag of the operator commands that `worker` refuses: it takes the others, for HTTP mode (ADR 0042).
const OUTPUT_FLAG: [(&str, &str); 1] = [("output", "-o")];

/// The name of the binary as it was called: the file name of `args[0]`.
pub(crate) fn program_name(args: &[OsString]) -> String {
    args.first()
        .and_then(|first| Path::new(first).file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "cicada".to_owned())
}

/// The command tree of a binary called `name`; with `node`, it has `dev`, `serve` and `worker`, with the host's text
/// after their help. The host's commands come after the built-in ones, in the order of the calls, with or without
/// `node`.
pub(crate) fn command(name: &str, node: bool, extras: Extras<'_>) -> Command {
    let mut command = Cli::command().name(name.to_owned()).bin_name(name.to_owned());
    if node {
        let mut dev = DevArgs::command()
            .about(
                "Host the types and serve the HTTP API on this machine while you develop, without a setting; not for \
                 production",
            )
            .display_order(0);
        let mut serve = ServeArgs::command()
            .about(
                "Host the types and serve the HTTP API, until SIGTERM or SIGINT; it needs the host's auth or --no-auth",
            )
            .display_order(0);
        let mut worker_help = WORKER_HELP.to_owned();
        if let Some(text) = extras.node_help {
            dev = dev.after_help(text.to_owned());
            serve = serve.after_help(text.to_owned());
            worker_help = format!("{worker_help}\n\n{text}");
        }
        let worker = WorkerArgs::command()
            .about(
                "Host the types and serve nothing, on a store or through a server's HTTP API, until SIGTERM or SIGINT",
            )
            .after_help(worker_help)
            .display_order(0);
        command = command
            .about("Run a Cicada node, or talk to one over its HTTP API.")
            .subcommand(hide_flags(dev, &OPERATOR_FLAGS))
            .subcommand(hide_flags(serve, &OPERATOR_FLAGS))
            .subcommand(hide_flags(worker, &OUTPUT_FLAG));
    }
    command.subcommands(extras.commands.iter().map(|host| hide_flags(host.command.clone(), &OUTPUT_FLAG)))
}

/// The names and aliases of the built-in commands of `tree`, and those that every build keeps, whatever the features
/// and the types: a host command never takes one.
fn built_in_names(tree: &Command) -> Vec<String> {
    let fixed = ["dev", "serve", "worker", "tui", "help"].into_iter().map(str::to_owned);
    fixed.chain(names_and_aliases(tree)).collect()
}

/// The names of the subcommands of `tree`, each with its aliases, hidden or visible.
fn names_and_aliases(tree: &Command) -> Vec<String> {
    let names = tree.get_subcommands().flat_map(|sub| std::iter::once(sub.get_name()).chain(sub.get_all_aliases()));
    names.map(str::to_owned).collect()
}

/// The name of `command` and its aliases, hidden or visible.
fn own_names(command: &Command) -> Vec<&str> {
    std::iter::once(command.get_name()).chain(command.get_all_aliases()).collect()
}

/// The subcommand flags of `command` (`long_flag`, `short_flag` and their aliases), as `--long` and `-s`.
fn own_flags(command: &Command) -> Vec<String> {
    let longs =
        command.get_long_flag().into_iter().chain(command.get_all_long_flag_aliases()).map(|l| format!("--{l}"));
    let shorts =
        command.get_short_flag().into_iter().chain(command.get_all_short_flag_aliases()).map(|s| format!("-{s}"));
    longs.chain(shorts).collect()
}

/// The flags of every command, as id and long flag with the short one, that the arguments of a host command must not
/// use: the global flags of the operator commands, `-o` (which a host command refuses), the help and the version.
const RESERVED_FLAGS: [(&str, Option<char>); 6] = [
    ("context", None),
    ("server", None),
    ("token", None),
    ("output", Some('o')),
    ("help", Some('h')),
    ("version", Some('V')),
];

/// `--long` when `long` is the long flag of one of [`RESERVED_FLAGS`].
fn reserved_long(long: &str) -> Option<String> {
    RESERVED_FLAGS.iter().any(|(reserved, _)| *reserved == long).then(|| format!("--{long}"))
}

/// `-short` when `short` is the short flag of one of [`RESERVED_FLAGS`].
fn reserved_short(short: char) -> Option<String> {
    RESERVED_FLAGS.iter().any(|(_, reserved)| *reserved == Some(short)).then(|| format!("-{short}"))
}

/// Refuses host commands that would shadow a built-in one: a name or alias of a built-in command, a name, alias or
/// subcommand flag that another host command has, a flag of the command itself (`short_flag`, `long_flag` or one of
/// their aliases) that is one of [`RESERVED_FLAGS`], or an argument with the id, long or short flag, or alias of one.
/// The subcommands of a host's type are not checked.
pub(crate) fn check_hosts(hosts: &[HostCommand]) -> Result<(), String> {
    check_hosts_in(hosts, &command("cicada", true, Extras::default()))
}

/// [`check_hosts`] against the built-in commands of `tree`.
fn check_hosts_in(hosts: &[HostCommand], tree: &Command) -> Result<(), String> {
    let built_in = built_in_names(tree);
    for (at, host) in hosts.iter().enumerate() {
        let command = &host.command;
        let name = command.get_name();
        if built_in.iter().any(|b| b == name) {
            return Err(format!("the host command {name} has the name of a built-in command"));
        }
        if let Some(alias) = command.get_all_aliases().find(|alias| built_in.iter().any(|b| b == alias)) {
            return Err(format!("the host command {name} has the alias {alias}, a name of a built-in command"));
        }
        let names = own_names(command);
        let flags = own_flags(command);
        for earlier in &hosts[..at] {
            let other = earlier.command.get_name();
            if other == name {
                return Err(format!("two host commands named {name}"));
            }
            if let Some(shared) = own_names(&earlier.command).into_iter().find(|n| names.contains(n)) {
                return Err(format!("the host commands {other} and {name} both have the name or alias {shared}"));
            }
            if let Some(shared) = own_flags(&earlier.command).into_iter().find(|f| flags.contains(f)) {
                return Err(format!("the host commands {other} and {name} both have the flag {shared}"));
            }
        }
        let longs = command.get_long_flag().into_iter().chain(command.get_all_long_flag_aliases());
        let shorts = command.get_short_flag().into_iter().chain(command.get_all_short_flag_aliases());
        if let Some(flag) = longs.filter_map(reserved_long).chain(shorts.filter_map(reserved_short)).next() {
            return Err(format!(
                "the host command {name} has the flag {flag}, a flag the command line keeps for itself"
            ));
        }
        for arg in command.get_arguments() {
            let longs = arg.get_long().into_iter().chain(arg.get_all_aliases().unwrap_or_default());
            let by_id = reserved_long(arg.get_id().as_str());
            let shorts = arg.get_short().into_iter().chain(arg.get_all_short_aliases().unwrap_or_default());
            let clash = longs.filter_map(reserved_long).chain(by_id).chain(shorts.filter_map(reserved_short)).next();
            if let Some(flag) = clash {
                return Err(format!(
                    "the host command {name} has an argument that clashes with {flag}, a flag the command line keeps \
                     for itself"
                ));
            }
        }
    }
    Ok(())
}

/// What the help of `worker` says after its flags.
const WORKER_HELP: &str = "\
Mode: --store runs the turns on the store, --server or --context through a server's HTTP API; not both.
Without either, a non-blank CICADA_STORE selects the store, else a non-blank CICADA_SERVER or CICADA_CONTEXT
selects HTTP; a token, or the current context of the config file, alone selects nothing.

Over HTTP the server owns the store and the leases: --store-schema, --store-pool-size, --retention, --lease-ttl,
--heartbeat-interval and --max-lost-claims are refused, and their variables are not read. The server, the token
and the headers come as for the operator commands.";

/// The flags `flags` of the operator commands, hidden: clap then does not give the global ones to `command`, so its
/// help does not show them, and [`refuse_flags`] still sees them.
fn hide_flags(command: Command, flags: &[(&'static str, &'static str)]) -> Command {
    command.args(flags.iter().map(|&(id, flag)| {
        let arg = Arg::new(id).value_name("VALUE").hide(true);
        match flag.strip_prefix("--") {
            Some(long) => arg.long(long),
            None => arg.short('o').long("output"),
        }
    }))
}

/// Reads `args`, which start with the name of the program; `node` says whether the binary hosts types. An error is the
/// message of a command line that cannot be used, without clap's `error: `.
pub(crate) fn parse(args: &[OsString], node: bool, extras: Extras<'_>) -> Result<Parsed, String> {
    let name = program_name(args);
    let mut command = command(&name, node, extras);
    let matches = match command.try_get_matches_from_mut(args) {
        Ok(matches) => matches,
        Err(e) => {
            return match e.kind() {
                ErrorKind::DisplayHelp => Ok(Parsed::Help(e.render().to_string())),
                ErrorKind::DisplayVersion => Ok(Parsed::Version),
                ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => {
                    let dev =
                        if node { format!("; `{name} dev` starts a node on this machine") } else { String::new() };
                    let help = e.render().to_string();
                    Err(hide_passwords(&format!("a command is missing{dev}\n\n{}", help.trim_end())))
                }
                _ => Err(usage(&e)),
            };
        }
    };
    if let Some((host, sub)) = matches.subcommand()
        && let Some(index) = extras.commands.iter().position(|h| h.command.get_name() == host)
    {
        if !given_flags(&OUTPUT_FLAG, &matches, sub).is_empty() {
            return Err(format!("{host} does not take -o"));
        }
        // A global flag reaches the matches of the subcommand from before or after it; the one after it wins.
        let flag = |id: &str| sub.get_one::<String>(id).cloned();
        let flags = Overrides { context: flag("context"), server: flag("server"), token: flag("token") };
        return Ok(Parsed::Host { index, matches: Box::new(sub.clone()), flags });
    }
    match matches.subcommand() {
        Some(("dev", sub)) => {
            refuse_flags("dev", &OPERATOR_FLAGS, &matches, sub)?;
            DevArgs::from_arg_matches(sub).map(Parsed::Dev).map_err(|e| usage(&e))
        }
        Some(("serve", sub)) => {
            refuse_flags("serve", &OPERATOR_FLAGS, &matches, sub)?;
            ServeArgs::from_arg_matches(sub).map(|args| Parsed::Serve(Box::new(args))).map_err(|e| usage(&e))
        }
        Some(("worker", sub)) => {
            refuse_flags("worker", &OUTPUT_FLAG, &matches, sub)?;
            let mut args = WorkerArgs::from_arg_matches(sub).map_err(|e| usage(&e))?;
            // A global flag before `worker` is in the matches of the top: the one after `worker` wins.
            let top = |id: &str| matches.get_one::<String>(id).cloned();
            args.server = args.server.or_else(|| top("server"));
            args.context = args.context.or_else(|| top("context"));
            args.token = args.token.or_else(|| top("token"));
            Ok(Parsed::Worker(Box::new(args)))
        }
        _ => Cli::from_arg_matches(&matches)
            .and_then(|cli| cli.check(&command).map(|()| cli))
            .map(|cli| Parsed::Operator(Box::new(cli)))
            .map_err(|e| usage(&e)),
    }
}

/// The flags of the operator commands are global, so clap takes them before `dev`, `serve` and `worker` too, and after
/// them as the hidden flags of [`hide_flags`]; there `flags` would do nothing, and `serve --token` would look like
/// protection.
fn refuse_flags(command: &str, flags: &[(&str, &str)], top: &ArgMatches, sub: &ArgMatches) -> Result<(), String> {
    let given = given_flags(flags, top, sub);
    if given.is_empty() {
        return Ok(());
    }
    if command == "dev" {
        return Err(format!(
            "dev does not take {}: --context, --server, --token and -o are flags of the operator commands; dev starts a \
             node on this machine and checks no tokens",
            given.join(", ")
        ));
    }
    if command == "serve" {
        return Err(format!(
            "serve does not take {}: --context, --server, --token and -o are flags of the operator commands; serve \
             checks the tokens the host gives with App::tokens, or a host protects the API with a layer in App::http",
            given.join(", ")
        ));
    }
    Err(format!("{command} does not take {}: it prints no results, only its log", given.join(", ")))
}

/// The flags of `flags` given on the command line, before or after the command.
fn given_flags<'a>(flags: &[(&str, &'a str)], top: &ArgMatches, sub: &ArgMatches) -> Vec<&'a str> {
    flags
        .iter()
        .filter(|(id, _)| [top, sub].iter().any(|m| m.value_source(id) == Some(ValueSource::CommandLine)))
        .map(|(_, flag)| *flag)
        .collect()
}

/// The text of a clap error without its leading `error: ` and its trailing newline, and without passwords: clap quotes
/// what it cannot use, such as an address given without `--store`.
pub(crate) fn usage(error: &clap::Error) -> String {
    let text = error.render().to_string();
    let text = text.strip_prefix("error: ").unwrap_or(&text);
    hide_passwords(text.trim_end())
}

/// `text` with the password of every address in it that has one (`scheme://user:secret@host` becomes
/// `scheme://user:***@host`): everything between the first `:` and the last `@` of the authority, also a raw `'` or
/// another sub-delimiter, so that a quote of clap or a following address never cuts the password short. Where the end
/// of an address is unclear it hides more, not less, and hiding twice gives what hiding once gave. It leaves alone a
/// password with a raw `/`, `#`, `?`, `"`, `` ` `` or a space, which end the authority, an authority without `@`, an
/// address without `//` (`postgres:u:pw@h`) and the libpq form (`host=h password=…`).
pub(crate) fn hide_passwords(text: &str) -> String {
    let mut hidden = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("://") {
        let (before, after) = rest.split_at(i + 3);
        hidden.push_str(before);
        let boundary =
            after.find(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '`')).unwrap_or(after.len());
        // A following address (`a://h,b://u:pw@k`) starts a scan of its own: its scheme is not this one's port.
        let end = match after[..boundary].strip_suffix(':') {
            Some(prefix) if after[boundary..].starts_with("//") => {
                let scheme = prefix.bytes().rev().take_while(|b| b.is_ascii_alphanumeric() || b"+-.".contains(b));
                prefix.len() - scheme.count()
            }
            _ => boundary,
        };
        let authority = &after[..end];
        match authority.rfind('@').and_then(|at| authority[..at].find(':').map(|colon| (colon, at))) {
            Some((colon, at)) => {
                hidden.push_str(&authority[..=colon]);
                hidden.push_str("***");
                hidden.push_str(&authority[at..]);
            }
            None => hidden.push_str(authority),
        }
        rest = &after[end..];
    }
    hidden.push_str(rest);
    hidden
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn the_password_of_an_address_is_hidden() {
        assert_eq!(
            hide_passwords("unexpected argument 'postgres://u:pw@h:5432/db?sslmode=require' found"),
            "unexpected argument 'postgres://u:***@h:5432/db?sslmode=require' found"
        );
        assert_eq!(hide_passwords("a://x:p@q@h b://n@h c://h:1 d://u:@h"), "a://x:***@h b://n@h c://h:1 d://u:***@h");
        assert_eq!(hide_passwords("no address here"), "no address here");
    }

    /// Each pair is a text and what is printed of it; hiding the result again changes nothing.
    #[test]
    fn a_password_is_hidden_also_with_an_apostrophe_or_a_following_address() {
        let cases = [
            // A raw `'` in the password, the user name or just before the `@`, also inside clap's quotes.
            (
                "unexpected argument 'postgres://u:S3'CRET@h/db' found",
                "unexpected argument 'postgres://u:***@h/db' found",
            ),
            ("postgres://o'neil:S3'CRET@h/db", "postgres://o'neil:***@h/db"),
            ("'a://u:pw'@h'", "'a://u:***@h'"),
            // Sub-delimiters, percent escapes and Unicode, copied as they are.
            ("a://u:!$&'()*+,;=:@h:1/x", "a://u:***@h:1/x"),
            ("a://u%40x:p%27q@h", "a://u%40x:***@h"),
            ("a://ü:pässwörd@hôst/ß", "a://ü:***@hôst/ß"),
            // Empty and multiple `@`: the last `@` ends the password.
            ("a://u:@h", "a://u:***@h"),
            ("a://u:p@q@h", "a://u:***@h"),
            // Adjacent addresses, quoted or after an empty name of --types.
            ("'a://u:p'q@h','b://v:r's@k'", "'a://u:***@h','b://v:***@k'"),
            ("a://h,,b://u:secret@k", "a://h,,b://u:***@k"),
            ("a://h/x,b+c.d-e://u:p@k,c://h:1", "a://h/x,b+c.d-e://u:***@k,c://h:1"),
            ("a://u:p@h,://x", "a://u:***@h,://x"),
            // No password, a port, IPv6, an authority without `@`, plain text.
            (
                "a://user@host b://host:5432 c://[::1]:5432/db d://u@[::1]:1",
                "a://user@host b://host:5432 c://[::1]:5432/db d://u@[::1]:1",
            ),
            ("a://u:p@[::1]:5432/db", "a://u:***@[::1]:5432/db"),
            ("a://u:secret", "a://u:secret"),
            ("ünïcode, no address: here", "ünïcode, no address: here"),
        ];
        for (text, printed) in cases {
            let once = hide_passwords(text);
            assert_eq!(once, printed, "{text}");
            assert_eq!(hide_passwords(&once), once, "{text}: twice");
        }
    }

    #[test]
    fn the_command_trees_are_consistent() {
        command("myapp", false, Extras::default()).debug_assert();
        command("myapp", true, Extras::default()).debug_assert();
    }

    #[test]
    fn the_name_is_the_file_name_of_the_first_argument() {
        assert_eq!(program_name(&args(&["/usr/local/bin/myapp", "get", "actors"])), "myapp");
        assert_eq!(program_name(&args(&["myapp"])), "myapp");
        assert_eq!(program_name(&[]), "cicada");
    }

    #[test]
    fn the_help_names_the_binary_as_it_was_called() {
        let Ok(Parsed::Help(help)) = parse(&args(&["/opt/myapp", "--help"]), true, Extras::default()) else {
            panic!("help")
        };
        assert!(help.contains("Usage: myapp") && help.contains("\n  serve ") && help.contains("\n  worker "), "{help}");
        let Ok(Parsed::Help(help)) = parse(&args(&["cicada", "--help"]), false, Extras::default()) else {
            panic!("help")
        };
        assert!(!help.contains("\n  serve ") && !help.contains("\n  worker "), "{help}");
    }

    /// Scenario: Startup hooks run over HTTP (the worker's help no longer refuses them; ADR 0088).
    #[test]
    fn the_worker_help_names_the_mode_and_refuses_no_hook() {
        let Ok(Parsed::Help(help)) = parse(&args(&["myapp", "worker", "--help"]), true, Extras::default()) else {
            panic!("help")
        };
        assert!(help.contains("the server owns the store and the leases"), "{help}");
        assert!(!help.contains("App::on_start") && !help.contains("App::task"), "{help}");
    }

    #[test]
    fn an_unknown_command_is_a_usage_error_without_the_prefix() {
        let Err(error) = parse(&args(&["myapp", "nope"]), true, Extras::default()) else { panic!("an error") };
        assert!(error.starts_with("unrecognized subcommand 'nope'"), "{error}");
        assert!(error.contains("Usage: myapp"), "{error}");
    }

    #[test]
    fn no_command_is_a_usage_error_with_the_help() {
        let Err(error) = parse(&args(&["myapp"]), true, Extras::default()) else { panic!("an error") };
        assert!(error.starts_with("a command is missing") && error.contains("Usage: myapp"), "{error}");
    }

    #[test]
    fn dev_comes_first_and_refuses_the_flags_of_the_operator_commands() {
        let Ok(Parsed::Help(help)) = parse(&args(&["myapp", "--help"]), true, Extras::default()) else {
            panic!("help")
        };
        let at = |command: &str| help.find(&format!("\n  {command} ")).unwrap_or_else(|| panic!("{command}: {help}"));
        assert!(at("dev") < at("serve") && at("serve") < at("worker") && at("worker") < at("get"), "{help}");
        for line in [&["myapp", "dev", "--token", "secret"][..], &["myapp", "--server", "http://x", "dev"]] {
            let Err(error) = parse(&args(line), true, Extras::default()) else { panic!("{line:?}: an error") };
            assert!(error.starts_with("dev does not take --"), "{line:?}: {error}");
        }
        let Err(error) = parse(&args(&["myapp", "dev", "--store", "x.db"]), true, Extras::default()) else {
            panic!("an error")
        };
        assert!(error.starts_with("unexpected argument '--store'"), "{error}");
    }

    /// Scenario: An operator flag on `serve`.
    #[test]
    fn serve_and_worker_refuse_the_flags_of_the_operator_commands() {
        for line in [
            &["myapp", "serve", "--token", "secret"][..],
            &["myapp", "--token", "secret", "serve"],
            &["myapp", "serve", "--server", "http://x"],
            &["myapp", "serve", "--context", "prod"],
            &["myapp", "serve", "-o", "json"],
        ] {
            let Err(error) = parse(&args(line), true, Extras::default()) else { panic!("{line:?}: an error") };
            assert!(error.starts_with("serve does not take "), "{line:?}: {error}");
            assert!(error.contains("App::tokens") && error.contains("App::http"), "{error}");
            assert!(!error.contains("no authentication"), "{error}");
        }
        for line in [&["myapp", "worker", "-o", "json"][..], &["myapp", "-o", "json", "worker"]] {
            let Err(error) = parse(&args(line), true, Extras::default()) else { panic!("{line:?}: an error") };
            assert!(error.starts_with("worker does not take -o"), "{line:?}: {error}");
        }
    }

    /// The worker flags of HTTP mode, before or after `worker`.
    #[test]
    fn worker_takes_the_server_context_and_token_before_or_after_the_command() {
        for line in [
            &["myapp", "worker", "--server", "http://x", "--context", "c", "--token", "t"][..],
            &["myapp", "--server", "http://x", "--context", "c", "--token", "t", "worker"],
            &["myapp", "--server", "http://x", "worker", "--context", "c", "--token", "t"],
        ] {
            let Ok(Parsed::Worker(worker)) = parse(&args(line), true, Extras::default()) else {
                panic!("{line:?}: a worker")
            };
            let given = (worker.server.as_deref(), worker.context.as_deref(), worker.token.as_deref());
            assert_eq!(given, (Some("http://x"), Some("c"), Some("t")), "{line:?}");
        }
        let Ok(Parsed::Worker(worker)) =
            parse(&args(&["myapp", "--server", "http://a", "worker", "--server", "http://b"]), true, Extras::default())
        else {
            panic!("a worker")
        };
        assert_eq!(worker.server.as_deref(), Some("http://b"), "the flag after the command wins");
        assert!(crate::node_command(&args(&["myapp", "--server", "http://x", "worker"])));
        assert!(crate::node_command(&args(&["myapp", "worker", "--context", "prod"])));
        let Ok(Parsed::Help(help)) = parse(&args(&["myapp", "worker", "--help"]), true, Extras::default()) else {
            panic!("help")
        };
        assert!(help.contains("--server <URL>") && help.contains("--token <TOKEN>"), "{help}");
        assert!(!help.contains("--output"), "{help}");
    }

    /// Arguments of a host command.
    #[derive(Debug, clap::Args)]
    struct RunArgs {
        /// The task file.
        file: String,
        /// Follow the run.
        #[arg(long)]
        follow: bool,
    }

    /// Runs a task file.
    ///
    /// The long help of the type: it says more than the first paragraph.
    #[derive(Debug, clap::Args)]
    #[command(name = "other", about = "theirs")]
    struct Documented {
        file: String,
    }

    /// The host commands of `app`.
    fn hosts(app: crate::App) -> Vec<HostCommand> {
        app.commands
    }

    fn run_command() -> Vec<HostCommand> {
        hosts(crate::App::new().command("launch", "Run a task file", |_: RunArgs, _| async { Ok(()) }))
    }

    fn with_hosts(commands: &[HostCommand]) -> Extras<'_> {
        Extras { commands, node_help: None }
    }

    fn help(line: &[&str], node: bool, extras: Extras<'_>) -> String {
        match parse(&args(line), node, extras) {
            Ok(Parsed::Help(help)) => help,
            Err(e) => panic!("{line:?}: {e}"),
            Ok(_) => panic!("{line:?}: no help"),
        }
    }

    /// The names of the commands in the top help, in order.
    fn listed(help: &str) -> Vec<String> {
        let commands = help.split("Commands:\n").nth(1).unwrap_or_default();
        commands
            .lines()
            .take_while(|l| l.starts_with("  "))
            .filter_map(|l| l.split_whitespace().next().map(str::to_owned))
            .collect()
    }

    #[test]
    fn the_trees_with_host_commands_are_consistent() {
        let commands = run_command();
        command("myapp", false, with_hosts(&commands)).debug_assert();
        command("myapp", true, with_hosts(&commands)).debug_assert();
    }

    /// app, Scenario: The help lists it (also without types).
    #[test]
    fn the_help_lists_host_commands_after_the_built_in_ones_and_before_help() {
        let commands =
            hosts(crate::App::new().command("launch", "Run a task file", |_: RunArgs, _| async { Ok(()) }).command(
                "audit",
                "Audit the runs",
                |_: RunArgs, _| async { Ok(()) },
            ));
        for node in [true, false] {
            let help = help(&["myapp", "--help"], node, with_hosts(&commands));
            let names = listed(&help);
            assert_eq!(names[names.len() - 3..], ["launch", "audit", "help"], "{help}");
            assert_eq!(names.contains(&"serve".to_owned()), node, "{help}");
            assert!(help.contains("  launch ") && help.contains("Run a task file"), "{help}");
        }
    }

    /// app, Scenario: The host's name and about win over the type's.
    #[test]
    fn the_host_s_name_and_about_win_over_the_type_s() {
        let commands = hosts(crate::App::new().command("launch", "ours", |_: Documented, _| async { Ok(()) }));
        let extras = with_hosts(&commands);
        let top = help(&["myapp", "--help"], true, extras);
        assert!(top.contains("ours") && !top.contains("theirs") && !listed(&top).contains(&"other".to_owned()));
        let short = help(&["myapp", "launch", "-h"], true, extras);
        assert!(short.starts_with("ours") && short.contains("Usage: myapp launch"), "{short}");
        let long = help(&["myapp", "launch", "--help"], true, extras);
        assert!(long.contains("it says more than the first paragraph"), "{long}");
        let Err(error) = parse(&args(&["myapp", "other", "x"]), true, extras) else { panic!("other is no command") };
        assert!(error.contains("unrecognized subcommand 'other'"), "{error}");
    }

    /// The help of a host command shows its arguments and the three global flags, not `-o`.
    #[test]
    fn the_help_of_a_host_command_shows_its_arguments_and_the_global_flags() {
        let commands = run_command();
        let help = help(&["myapp", "launch", "--help"], false, with_hosts(&commands));
        assert!(help.contains("<FILE>") && help.contains("--follow"), "{help}");
        for flag in ["--context <CONTEXT>", "--server <SERVER>", "--token <TOKEN>"] {
            assert!(help.contains(flag), "{flag}: {help}");
        }
        assert!(!help.contains("--output"), "{help}");
    }

    /// The global flags before or after the host command; the one after it wins.
    #[test]
    fn a_host_command_takes_the_global_flags_before_or_after_it() {
        let commands = run_command();
        let flags = |line: &[&str]| match parse(&args(line), true, with_hosts(&commands)) {
            Ok(Parsed::Host { index: 0, flags, .. }) => (flags.context, flags.server, flags.token),
            Err(e) => panic!("{line:?}: {e}"),
            Ok(_) => panic!("{line:?}: not the host command"),
        };
        let all = (Some("c".to_owned()), Some("http://x".to_owned()), Some("t".to_owned()));
        for line in [
            &["myapp", "--context", "c", "--server", "http://x", "--token", "t", "launch", "f"][..],
            &["myapp", "launch", "f", "--context", "c", "--server", "http://x", "--token", "t"],
            &["myapp", "--server", "http://x", "launch", "--context", "c", "f", "--token", "t"],
        ] {
            assert_eq!(flags(line), all, "{line:?}");
        }
        let after = flags(&["myapp", "--server", "http://a", "launch", "f", "--server", "http://b"]);
        assert_eq!(after.1.as_deref(), Some("http://b"), "the flag after the command wins");
        assert_eq!(flags(&["myapp", "launch", "f"]), (None, None, None));
    }

    /// app, Scenario: The output flag.
    #[test]
    fn a_host_command_refuses_the_output_flag_with_a_message_of_its_own() {
        let commands = run_command();
        for line in
            [&["myapp", "launch", "task.toml", "-o", "json"][..], &["myapp", "-o", "json", "launch", "task.toml"]]
        {
            let Err(error) = parse(&args(line), true, with_hosts(&commands)) else { panic!("{line:?}: an error") };
            assert_eq!(error, "launch does not take -o", "{line:?}");
        }
    }

    /// app, Scenario: Not a node command.
    #[test]
    fn a_host_command_is_not_a_node_command() {
        assert!(!crate::node_command(&args(&["myapp", "launch", "task.toml"])));
    }

    /// Arguments that clash with a flag of every command, by long flag, short flag or id.
    #[derive(Debug, clap::Args)]
    struct OwnServer {
        #[arg(long)]
        server: String,
    }
    #[derive(Debug, clap::Args)]
    struct OwnVersion {
        #[arg(short = 'V')]
        verbose: bool,
    }
    #[derive(Debug, clap::Args)]
    struct OwnHelp {
        #[arg(long = "help")]
        assist: bool,
    }
    #[derive(Debug, clap::Args)]
    struct TokenById {
        token: Option<String>,
    }
    #[derive(Debug, clap::Args)]
    struct OwnOutput {
        #[arg(short)]
        out: Option<String>,
    }

    /// Host commands with aliases or flags of their own that clash with a built-in name or a reserved flag.
    #[derive(Debug, clap::Args)]
    #[command(alias = "get")]
    struct AliasGet {}
    #[derive(Debug, clap::Args)]
    #[command(visible_alias = "serve")]
    struct SeenAsServe {}
    #[derive(Debug, clap::Args)]
    #[command(long_flag = "server")]
    struct FlagServer {}
    #[derive(Debug, clap::Args)]
    #[command(short_flag = 'V')]
    struct FlagVersion {}
    #[derive(Debug, clap::Args)]
    #[command(long_flag = "go", long_flag_alias = "token")]
    struct FlagAliases {}
    #[derive(Debug, clap::Args)]
    #[command(short_flag = 'g', short_flag_alias = 'h')]
    struct ShortFlagAlias {}
    #[derive(Debug, clap::Args)]
    #[command(alias = "launch")]
    struct AliasRun {}
    #[derive(Debug, clap::Args)]
    #[command(alias = "fetch")]
    struct AliasFetch {}
    #[derive(Debug, clap::Args)]
    #[command(long_flag = "start")]
    struct FlagStart {}
    #[derive(Debug, clap::Args)]
    #[command(long_flag = "begin", long_flag_alias = "start")]
    struct FlagAliasStart {}
    #[derive(Debug, clap::Args)]
    #[command(short_flag = 'r')]
    struct ShortR {}
    #[derive(Debug, clap::Args)]
    #[command(short_flag = 'g', short_flag_alias = 'r')]
    struct ShortAliasR {}
    /// Arguments whose aliases clash with a reserved flag.
    #[derive(Debug, clap::Args)]
    struct ArgAlias {
        #[arg(long, alias = "server")]
        target: Option<String>,
    }
    #[derive(Debug, clap::Args)]
    struct ArgShortAlias {
        #[arg(short = 'v', short_alias = 'V')]
        verbose: bool,
    }
    #[derive(Debug, clap::Args)]
    struct SeenArgAlias {
        #[arg(long, visible_alias = "context")]
        place: Option<String>,
    }
    #[derive(Debug, clap::Args)]
    struct SeenShortAlias {
        #[arg(short = 'f', visible_short_alias = 'o')]
        format: Option<String>,
    }

    /// app, Scenarios of "A host command never shadows a built-in one".
    #[test]
    fn host_commands_that_shadow_a_built_in_one_are_refused() {
        let ok = |_: RunArgs, _| async { Ok(()) };
        for name in ["serve", "worker", "get", "run", "logs", "download", "signal", "config", "tui", "help"] {
            let error = check_hosts(&hosts(crate::App::new().command(name, "x", ok))).unwrap_err();
            assert!(error.contains(&format!("host command {name} ")), "{error}");
        }
        let error =
            check_hosts(&hosts(crate::App::new().command("launch", "a", ok).command("launch", "b", ok))).unwrap_err();
        assert_eq!(error, "two host commands named launch");
        let flag = |commands: Vec<HostCommand>| check_hosts(&commands).unwrap_err();
        let cases = [
            (flag(hosts(crate::App::new().command("launch", "x", |_: OwnServer, _| async { Ok(()) }))), "--server"),
            (flag(hosts(crate::App::new().command("launch", "x", |_: OwnVersion, _| async { Ok(()) }))), "-V"),
            (flag(hosts(crate::App::new().command("launch", "x", |_: OwnHelp, _| async { Ok(()) }))), "--help"),
            (flag(hosts(crate::App::new().command("launch", "x", |_: TokenById, _| async { Ok(()) }))), "--token"),
            (flag(hosts(crate::App::new().command("launch", "x", |_: OwnOutput, _| async { Ok(()) }))), "-o"),
        ];
        for (error, named) in cases {
            assert!(
                error.contains("host command launch ") && error.contains(&format!(" {named},")),
                "{named}: {error}"
            );
        }
        check_hosts(&run_command()).unwrap();

        let refused = |app: crate::App| check_hosts(&hosts(app)).unwrap_err();
        let one = |app: fn(crate::App) -> crate::App| refused(app(crate::App::new()));
        let cases = [
            (
                one(|a| a.command("launch", "x", |_: AliasGet, _| async { Ok(()) })),
                ["host command launch ", "alias get,"],
            ),
            (
                one(|a| a.command("launch", "x", |_: SeenAsServe, _| async { Ok(()) })),
                ["host command launch ", "alias serve,"],
            ),
            (
                one(|a| a.command("launch", "x", |_: FlagServer, _| async { Ok(()) })),
                ["host command launch ", "flag --server,"],
            ),
            (
                one(|a| a.command("launch", "x", |_: FlagVersion, _| async { Ok(()) })),
                ["host command launch ", "flag -V,"],
            ),
            (
                one(|a| a.command("launch", "x", |_: FlagAliases, _| async { Ok(()) })),
                ["host command launch ", "flag --token,"],
            ),
            (
                one(|a| a.command("launch", "x", |_: ShortFlagAlias, _| async { Ok(()) })),
                ["host command launch ", "flag -h,"],
            ),
            (
                one(|a| a.command("launch", "x", |_: ArgAlias, _| async { Ok(()) })),
                ["host command launch ", " --server,"],
            ),
            (
                one(|a| a.command("launch", "x", |_: ArgShortAlias, _| async { Ok(()) })),
                ["host command launch ", " -V,"],
            ),
            (
                one(|a| a.command("launch", "x", |_: SeenArgAlias, _| async { Ok(()) })),
                ["host command launch ", " --context,"],
            ),
            (
                one(|a| a.command("launch", "x", |_: SeenShortAlias, _| async { Ok(()) })),
                ["host command launch ", " -o,"],
            ),
            (
                one(|a| {
                    a.command("launch", "x", |_: RunArgs, _| async { Ok(()) }).command(
                        "go",
                        "y",
                        |_: AliasRun, _| async { Ok(()) },
                    )
                }),
                [" launch and go ", " launch"],
            ),
            (
                one(|a| {
                    a.command("go", "y", |_: AliasRun, _| async { Ok(()) }).command(
                        "launch",
                        "x",
                        |_: RunArgs, _| async { Ok(()) },
                    )
                }),
                [" go and launch ", " launch"],
            ),
            (
                one(|a| {
                    a.command("go", "y", |_: AliasRun, _| async { Ok(()) }).command(
                        "walk",
                        "z",
                        |_: AliasRun, _| async { Ok(()) },
                    )
                }),
                [" go and walk ", " launch"],
            ),
            (
                one(|a| {
                    a.command("launch", "x", |_: FlagStart, _| async { Ok(()) }).command(
                        "go",
                        "y",
                        |_: FlagAliasStart, _| async { Ok(()) },
                    )
                }),
                [" launch and go ", "flag --start"],
            ),
            (
                one(|a| {
                    a.command("launch", "x", |_: ShortR, _| async { Ok(()) }).command(
                        "go",
                        "y",
                        |_: ShortAliasR, _| async { Ok(()) },
                    )
                }),
                [" launch and go ", "flag -r"],
            ),
        ];
        for (error, named) in cases {
            assert!(named.iter().all(|n| error.contains(n)), "{named:?}: {error}");
        }
    }

    /// The built-in names come with the aliases of the command tree, hidden or visible: a host command that uses
    /// a built-in alias, as name or as alias, is refused.
    #[test]
    fn the_built_in_names_hold_the_aliases_of_the_tree() {
        let tree = Command::new("myapp").subcommand(Command::new("get").alias("g").visible_alias("fetch"));
        assert_eq!(names_and_aliases(&tree), ["get", "g", "fetch"]);
        let named_g = hosts(crate::App::new().command("g", "x", |_: RunArgs, _| async { Ok(()) }));
        let error = check_hosts_in(&named_g, &tree).unwrap_err();
        assert_eq!(error, "the host command g has the name of a built-in command");
        let alias_fetch = hosts(crate::App::new().command("launch", "x", |_: AliasFetch, _| async { Ok(()) }));
        let error = check_hosts_in(&alias_fetch, &tree).unwrap_err();
        assert!(error.contains("host command launch ") && error.contains("alias fetch,"), "{error}");
        check_hosts_in(&alias_fetch, &Command::new("myapp")).unwrap();
    }
}
