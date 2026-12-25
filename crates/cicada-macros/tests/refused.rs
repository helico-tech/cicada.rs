//! What the macros refuse, with the text and the place the user sees: each file in `tests/refused` and its `.stderr`.
//! After a change of a text, `TRYBUILD=overwrite cargo test -p cicada-macros --test refused` rewrites the `.stderr`
//! files; read the difference before you commit it. The texts are the macros' own, so a new compiler rarely changes
//! more than the frame around them.

#[test]
fn a_mistake_is_refused_where_it_is_with_what_to_write() {
    trybuild::TestCases::new().compile_fail("tests/refused/*.rs");
}
