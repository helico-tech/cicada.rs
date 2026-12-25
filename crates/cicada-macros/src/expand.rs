//! What the attributes write. A type that is refused is written out all the same, so that the compiler reports the
//! refusal alone and not every use of the type.

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, format_ident, quote};
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{Data, DeriveInput, Error, Expr, ExprLit, Fields, Lit, Path, Token, Type, Variant, parse2};

use crate::serde_options;

/// The refusals of one type; the compiler gets all of them at once.
#[derive(Default)]
struct Refusals(Option<Error>);

impl Refusals {
    fn add(&mut self, error: Error) {
        match &mut self.0 {
            Some(errors) => errors.combine(error),
            None => self.0 = Some(error),
        }
    }

    /// `expansion` with the refusals as compile errors.
    fn beside(self, mut expansion: TokenStream) -> TokenStream {
        expansion.extend(self.0.map(Error::into_compile_error));
        expansion
    }
}

pub fn actor_ref(args: TokenStream, item: TokenStream) -> TokenStream {
    let item: DeriveInput = match parse2(item) {
        Ok(item) => item,
        Err(e) => return e.into_compile_error(),
    };
    let mut refusals = Refusals::default();
    let (mut type_name, mut message): (Option<Expr>, Option<Type>) = (None, None);
    let parsed = syn::meta::parser(|meta| {
        if meta.path.is_ident("type") {
            type_name = Some(meta.value()?.parse()?);
        } else if meta.path.is_ident("message") {
            message = Some(meta.value()?.parse()?);
        } else {
            return Err(meta.error("not an argument of actor_ref: it takes `type` and `message`"));
        }
        Ok(())
    })
    .parse2(args);
    if let Err(e) = parsed {
        refusals.add(e);
    } else if type_name.is_none() || message.is_none() {
        refusals.add(Error::new(
            Span::call_site(),
            "actor_ref needs the name of the actor type and its messages: write \
             `#[cicada::actor_ref(type = \"counter\", message = CounterMsg)]`",
        ));
    }
    if let Some(Expr::Lit(ExprLit { lit: Lit::Str(name), .. })) = &type_name
        && !is_type_name(&name.value())
    {
        refusals.add(Error::new(
            name.span(),
            format!(
                "`{}` is not a type name: it starts with a-z, goes on with a-z, 0-9, `.`, `_` or `-`, and has at most \
                 100 characters",
                name.value()
            ),
        ));
    }
    if let Some(error) = no_key(&item) {
        refusals.add(error);
    }
    let implementation = type_name.zip(message).map(|(type_name, message)| {
        let name = &item.ident;
        let (generics, arguments, bounds) = item.generics.split_for_impl();
        quote! {
            impl #generics ::cicada::ActorRef for #name #arguments #bounds {
                const TYPE: &'static str = #type_name;
                type Message = #message;
            }
        }
    });
    let mut expansion = with_derives(&item, &["Debug", "Clone", "Serialize", "Deserialize"], &TokenStream::new());
    expansion.extend(implementation);
    refusals.beside(expansion)
}

pub fn message(args: TokenStream, item: TokenStream) -> TokenStream {
    let item: DeriveInput = match parse2(item) {
        Ok(item) => item,
        Err(e) => return e.into_compile_error(),
    };
    let mut refusals = Refusals::default();
    no_arguments("message", &args, &mut refusals);
    match &item.data {
        Data::Enum(family) => {
            for option in ["tag", "untagged"] {
                if let Some(place) = serde_options::find(&item.attrs, option) {
                    refusals.add(Error::new(
                        place,
                        format!("remove `{option}`: `#[cicada::message]` writes `#[serde(tag = \"type\")]` itself"),
                    ));
                }
            }
            let fields_are_renamed = serde_options::find(&item.attrs, "rename_all_fields").is_some();
            for variant in &family.variants {
                if let Some(error) = no_message(variant, fields_are_renamed) {
                    refusals.add(error);
                }
            }
        }
        _ => refusals.add(Error::new(
            item.ident.span(),
            format!(
                "the messages of an actor are an enum with one variant per message: write `enum {0} {{ .. }}`, and use \
                 `#[cicada::state]` for a struct inside a message",
                item.ident
            ),
        )),
    }
    // Without the tag serde and schemars have nothing to say about a type that is refused already.
    let tag = if refusals.0.is_none() { quote!(tag = "type",) } else { TokenStream::new() };
    refusals.beside(with_derives(&item, &["Debug", "Serialize", "Deserialize", "JsonSchema"], &tag))
}

pub fn state(args: TokenStream, item: TokenStream) -> TokenStream {
    let item: DeriveInput = match parse2(item) {
        Ok(item) => item,
        Err(e) => return e.into_compile_error(),
    };
    let mut refusals = Refusals::default();
    no_arguments("state", &args, &mut refusals);
    refusals.beside(with_derives(&item, &["Debug", "Serialize", "Deserialize", "JsonSchema"], &TokenStream::new()))
}

/// `item` with `derives`, but those it lists itself, and with `options` for serde.
fn with_derives(item: &DeriveInput, derives: &[&str], options: &TokenStream) -> TokenStream {
    let own: Vec<String> = item
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("derive"))
        .filter_map(|a| a.parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated).ok())
        .flatten()
        .filter_map(|path| path.segments.last().map(|s| s.ident.to_string()))
        .collect();
    let paths = derives.iter().filter(|name| !own.iter().any(|o| o == *name)).map(|name| {
        let ident = format_ident!("{name}");
        match *name {
            "Debug" => quote!(::core::fmt::#ident),
            "Clone" => quote!(::core::clone::#ident),
            "JsonSchema" => quote!(::cicada::__private::schemars::#ident),
            _ => quote!(::cicada::__private::serde::#ident),
        }
    });
    let schema = derives.contains(&"JsonSchema").then(|| quote!(#[schemars(crate = "::cicada::__private::schemars")]));
    quote! {
        #[derive(#(#paths),*)]
        #[serde(#options crate = "::cicada::__private::serde")]
        #schema
        #item
    }
}

fn no_arguments(name: &str, args: &TokenStream, refusals: &mut Refusals) {
    if !args.is_empty() {
        refusals.add(Error::new(
            args.span(),
            format!("`{name}` takes no arguments: write the options of serde below it, as `#[serde(..)]`"),
        ));
    }
}

/// The rule of `cicada::TypeName::parse`, which the node's start checks for a name in a constant.
fn is_type_name(name: &str) -> bool {
    name.len() <= 100
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

/// Why the shape of `item` gives no key. It counts fields only; whether the one field is a string is for the node's
/// start, which knows its type.
fn no_key(item: &DeriveInput) -> Option<Error> {
    if serde_options::find(&item.attrs, "into").is_some() {
        return None;
    }
    let convert = "convert the parts with `#[serde(into = \"String\", try_from = \"String\")]`";
    match &item.data {
        Data::Struct(data) => {
            let is_skipped = |attrs: &[syn::Attribute]| {
                let has = |option| serde_options::find(attrs, option).is_some();
                has("skip") || (has("skip_serializing") && has("skip_deserializing"))
            };
            let second = data.fields.iter().filter(|f| !is_skipped(&f.attrs)).nth(1)?;
            Some(Error::new_spanned(second, format!("the key of an actor is one string: keep one field, or {convert}")))
        }
        _ => Some(Error::new(
            item.ident.span(),
            format!("the key of an actor is one string: make this a struct with one field, or {convert}"),
        )),
    }
}

/// Why `variant` cannot be a message.
fn no_message(variant: &Variant, fields_are_renamed: bool) -> Option<Error> {
    let name = &variant.ident;
    match &variant.fields {
        Fields::Unit => None,
        Fields::Named(fields) => {
            if fields_are_renamed || serde_options::find(&variant.attrs, "rename_all").is_some() {
                return None; // serde knows the names, and refuses a `type` itself
            }
            let field = fields.named.iter().find(|f| {
                f.ident.as_ref().is_some_and(|i| i == "r#type") && serde_options::find(&f.attrs, "rename").is_none()
            })?;
            Some(Error::new_spanned(
                &field.ident,
                format!("a stored message has its own name, `{name}`, under `type`: give this field another name"),
            ))
        }
        Fields::Unnamed(fields) => {
            let types: Vec<String> = fields.unnamed.iter().map(|f| readable(&f.ty)).collect();
            if types.len() == 1 {
                let field = &fields.unnamed[0];
                let custom = [&variant.attrs, &field.attrs].into_iter().flat_map(|a| serde_options::of(a));
                if !has_no_fields(&field.ty)
                    || custom.into_iter().any(|(o, _)| matches!(&*o, "with" | "serialize_with" | "skip"))
                {
                    return None;
                }
                return Some(Error::new_spanned(
                    &field.ty,
                    format!(
                        "a message is stored as a JSON object, so this `{0}` needs a field name: write `{name} {{ \
                         value: {0} }}`",
                        types[0]
                    ),
                ));
            }
            let named: Vec<String> = types.iter().enumerate().map(|(i, t)| format!("field{}: {t}", i + 1)).collect();
            Some(Error::new_spanned(
                fields,
                format!(
                    "a message is stored as a JSON object, so its fields need names: write `{name} {{ {} }}`",
                    named.join(", ")
                ),
            ))
        }
    }
}

/// True for a type that serde cannot write into a tagged variant, as far as its name tells: it is no object, or it is
/// an `Option`, which serde refuses whatever it holds.
fn has_no_fields(ty: &Type) -> bool {
    const NAMES: &[&str] = &[
        "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128",
        "usize", "String", "Option", "Vec", "VecDeque", "HashSet", "BTreeSet",
    ];
    match ty {
        Type::Path(path) => path.path.segments.last().is_some_and(|s| NAMES.iter().any(|n| s.ident == n)),
        Type::Tuple(tuple) => !tuple.elems.is_empty(),
        Type::Array(_) => true,
        _ => false,
    }
}

/// `ty` as a person writes it: `Vec<(i64, String)>`.
fn readable(ty: &Type) -> String {
    ty.to_token_stream().to_string().replace(' ', "").replace(',', ", ").replace(';', "; ")
}
