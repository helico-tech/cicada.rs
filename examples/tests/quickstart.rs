//! The quickstart is one program, shown in three places: `examples/examples/quickstart.rs`, the code of the README and
//! the end of the tutorial's steps. The tutorial reaches it from a first actor by changes shown as diffs. These tests
//! fail when the three drift apart, so that a reader who follows the tutorial ends with the file that runs in CI.

use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(path: &str) -> String {
    let path = root().join(path);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The bodies of the fenced blocks of `markdown` whose info string starts with `lang`, as `lang` is `rust` for
/// `rust,no_run`.
fn blocks(markdown: &str, lang: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut open: Option<String> = None;
    for line in markdown.lines() {
        match (&mut open, line.strip_prefix("```")) {
            (None, Some(info)) if info.split(',').next() == Some(lang) => open = Some(String::new()),
            (Some(body), Some("")) => {
                found.push(std::mem::take(body));
                open = None;
            }
            (Some(body), _) => {
                body.push_str(line);
                body.push('\n');
            }
            (None, _) => {}
        }
    }
    found
}

/// `base` with the changes of `diff` made: lines with a space are context, `-` are removed, `+` are added. A line of
/// context or a removed line is searched for from where the last one ended, so a hunk names its place by its first line.
fn apply(base: &str, diff: &str) -> String {
    let base: Vec<&str> = base.lines().collect();
    let (mut out, mut next) = (Vec::new(), 0);
    for line in diff.lines() {
        let (kind, text) = line.split_at(1);
        if kind != "+" {
            if base.get(next) != Some(&text) {
                let found = base[next..].iter().position(|l| *l == text);
                let at =
                    next + found.unwrap_or_else(|| panic!("the diff line {line:?} is not in the file after {next}"));
                out.extend(&base[next..at]);
                next = at;
            }
            if kind == " " {
                out.push(base[next]);
            }
            next += 1;
        } else {
            out.push(text);
        }
    }
    out.extend(&base[next..]);
    out.join("\n") + "\n"
}

/// The program of the example file, and its tests.
fn example() -> (String, String) {
    let file = read("examples/examples/quickstart.rs");
    let program = file.find("use std::sync").expect("the example's first line of code");
    let tests = file.find("#[cfg(test)]\n").expect("the example's tests");
    (file[program..tests].trim_end().to_owned() + "\n", file[tests..].trim_end().to_owned() + "\n")
}

#[test]
fn the_readme_shows_the_example() {
    let (program, _) = example();
    let readme = blocks(&read("README.md"), "rust");
    assert_eq!(readme[0], program, "the first Rust block of README.md is not the quickstart's program");
}

#[test]
fn the_tutorial_leads_from_a_first_actor_to_the_example() {
    let (program, tests) = example();
    let tutorial = read("docs/tutorial.md");
    let rust = blocks(&tutorial, "rust");
    let diffs = blocks(&tutorial, "diff");
    assert_eq!(
        (rust.len(), diffs.len()),
        (3, 5),
        "the tutorial has a first actor, a flow program, tests and five diffs"
    );

    // Step 4 changes the state of the first actor: each line it leaves is a line of the flow program, which keeps them.
    let changed = diffs[..2].iter().fold(rust[0].clone(), |text, diff| apply(&text, diff));
    let actor = changed.split("fn main").next().unwrap();
    for line in actor.lines().filter(|line| !line.starts_with("use ")) {
        assert!(rust[1].lines().any(|l| l == line), "step 4 leaves the line {line:?}, which step 5's program lacks");
    }
    // Step 6 changes the program of step 5 into the example.
    let container = diffs[2..].iter().fold(rust[1].clone(), |text, diff| apply(&text, diff));
    assert_eq!(container, program, "steps 5 and 6 of the tutorial do not make the quickstart's program");
    assert_eq!(rust[2], tests, "the tests of step 7 are not those of the quickstart");
}

#[test]
fn a_diff_is_applied_by_its_context() {
    let base = "a\nb\nc\nd\n";
    assert_eq!(apply(base, " b\n-c\n+x\n+y\n d\n"), "a\nb\nx\ny\nd\n");
}
