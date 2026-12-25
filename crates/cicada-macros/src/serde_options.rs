//! The names in the `#[serde(..)]` attributes of a user: enough to know which rule is the user's own.

use proc_macro2::{Span, TokenStream};
use syn::Attribute;

/// The options in `#[serde(..)]`, each as its name and its place: `into` of `#[serde(into = "String")]`. An attribute
/// that does not parse ends the list: serde's own derive reports it.
pub fn of(attrs: &[Attribute]) -> Vec<(String, Span)> {
    let mut options = Vec::new();
    for attr in attrs.iter().filter(|a| a.path().is_ident("serde")) {
        let _ = attr.parse_nested_meta(|meta| {
            if let Some(name) = meta.path.get_ident() {
                options.push((name.to_string(), name.span()));
            }
            if meta.input.peek(syn::Token![=]) {
                meta.value()?.parse::<syn::Expr>()?;
            } else if meta.input.peek(syn::token::Paren) {
                let inside;
                syn::parenthesized!(inside in meta.input);
                inside.parse::<TokenStream>()?;
            }
            Ok(())
        });
    }
    options
}

/// The place of the option `name`, when it is there.
pub fn find(attrs: &[Attribute], name: &str) -> Option<Span> {
    of(attrs).into_iter().find(|(n, _)| n == name).map(|(_, span)| span)
}
