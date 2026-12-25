#[cicada::message]
enum CounterMsg {
    Reset,
}

#[cicada::actor_ref(type = "Counter", message = CounterMsg)]
struct Counter {
    id: String,
}

#[cicada::actor_ref(message = CounterMsg)]
struct WithoutType {
    id: String,
}

#[cicada::actor_ref(type = "counter")]
struct WithoutMessage {
    id: String,
}

#[cicada::actor_ref(name = "counter", message = CounterMsg)]
struct OtherArgument {
    id: String,
}

fn main() {}
