#[cicada::message]
struct CounterMsg {
    amount: i64,
}

#[cicada::message]
#[serde(tag = "kind")]
enum OwnTag {
    Reset,
}

#[cicada::message]
enum TypeField {
    Add { r#type: String },
}

#[cicada::message(tag = "kind")]
enum Arguments {
    Reset,
}

#[cicada::message]
#[serde(untagged)]
enum Untagged {
    Add { amount: i64 },
}

#[cicada::state(default)]
struct StateArguments {
    total: i64,
}

fn main() {}
