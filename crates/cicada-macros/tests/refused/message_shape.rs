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

fn main() {}
