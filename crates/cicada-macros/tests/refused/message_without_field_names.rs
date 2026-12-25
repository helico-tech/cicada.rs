//! The likeliest mistake: by hand this compiles, and fails when the first `Add` is sent.

#[cicada::message]
enum CounterMsg {
    Add(i64),
    Rename(String),
    Import(Vec<(i64, String)>),
    Limit(Option<i64>),
    Move(i64, i64),
}

fn main() {}
