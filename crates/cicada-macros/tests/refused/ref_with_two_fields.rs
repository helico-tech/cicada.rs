//! The second likeliest mistake: by hand this compiles, and fails when a node that hosts the type starts.

#[cicada::message]
enum OrderMsg {
    Ship,
}

#[cicada::actor_ref(type = "order", message = OrderMsg)]
struct Order {
    shop: String,
    number: String,
}

#[cicada::actor_ref(type = "order.half", message = OrderMsg)]
struct SkippedOneWay {
    shop: String,
    #[serde(skip_deserializing)]
    number: String,
}

#[cicada::actor_ref(type = "order.kind", message = OrderMsg)]
enum Kind {
    Large,
}

fn main() {}
