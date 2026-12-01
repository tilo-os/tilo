//! `#[tilolang_rust::package]`: a package's resource types, actions, ops and views declared in
//! Rust, in one module.
//!
//! The macro reads the module once and writes two things from it. The first is the package's
//! surface as data: each resource type with its fields, each action with its parameters and
//! options, each op and each view. It goes in the module's `tilolang.rust.surface` section, which
//! `tilolang build` reads and declares in the package's tilolang, so a Rust action is a tilolang
//! action of the package with the same contract. The second is the [`Package`] answering those
//! declarations: an action's call decodes its resources and arguments, runs the function, and
//! answers the fields it changed, which the package's tilolang writes to the store.
//!
//! [`Package`]: ../tilolang_rust/trait.Package.html

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as Tokens};
use quote::{ToTokens as _, format_ident, quote};
use serde_json::{Value as Json, json};
use syn::parse::Parser as _;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::{
    Attribute, Expr, ExprLit, FnArg, GenericArgument, Item, ItemFn, ItemMod, ItemStruct, Lit, Meta,
    Pat, PathArguments, ReturnType, Token, Type,
};

/// The name of the custom section the surface is written to: what `tilolang build` reads.
const SECTION: &str = "tilolang.rust.surface";

/// The version of the surface's shape; `tilolang build` refuses one it does not read.
const VERSION: u64 = 1;

mod components;

/// `tilolang_rust::ui`'s builder of each component of the toolkit's catalogue, written from the
/// catalogue as the crate is built.
#[proc_macro]
pub fn components(args: TokenStream) -> TokenStream {
    let args = Tokens::from(args);
    if !args.is_empty() {
        return syn::Error::new(args.span(), "`components!()` takes nothing")
            .to_compile_error()
            .into();
    }
    let written = components::written(tilo_ui_graph::component::catalogue())
        .and_then(|source| source.parse::<Tokens>().map_err(|why| why.to_string()));
    match written {
        Ok(tokens) => tokens.into(),
        Err(why) => syn::Error::new(Span::call_site(), why)
            .to_compile_error()
            .into(),
    }
}

/// Declare the package's resource types (`#[resource]`), actions (`#[action]`), ops (`#[op]`)
/// and views (`#[view]`) in the module it marks. See the `tilolang-rust` crate's documentation.
#[proc_macro_attribute]
pub fn package(args: TokenStream, item: TokenStream) -> TokenStream {
    let args = Tokens::from(args);
    let module = syn::parse_macro_input!(item as ItemMod);
    match expand(&args, module) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

/// One field of a resource type.
struct Field {
    name: syn::Ident,
    ty: String,
    rust: Box<Type>,
    doc: Vec<String>,
    merge: Option<String>,
    /// What it holds before anything is written, as tilolang writes it.
    default: Option<String>,
}

/// One resource type.
struct Resource {
    name: syn::Ident,
    doc: Vec<String>,
    root: bool,
    /// The app's preferences (`#[prefs]`): the person's, kept by the settings service, each
    /// field changed through its own setter.
    prefs: bool,
    fields: Vec<Field>,
}

/// How an action takes one of its parameters.
enum Takes {
    /// A resource the package declares: `&Tally` reads it, `&mut Tally` writes it.
    Resource { ty: syn::Ident, writes: bool },
    /// A value, decoded from its JSON.
    Value(Box<Type>),
}

struct Param {
    name: syn::Ident,
    ty: String,
    takes: Takes,
}

struct Action {
    name: syn::Ident,
    doc: Vec<String>,
    role: Option<String>,
    opts: Vec<(String, String)>,
    params: Vec<Param>,
    /// Whether it answers `Result<(), String>` (refusing with the error) rather than `()`.
    fallible: bool,
}

/// An op: a function of text the package's tilolang asks by name.
struct Asked {
    name: syn::Ident,
    doc: Vec<String>,
}

/// A view: a function of the resources it shows, each `&Viewed<T>`, drawing a node.
struct View {
    name: syn::Ident,
    doc: Vec<String>,
    shows: Vec<(syn::Ident, syn::Ident)>,
    /// The words it says: each `say("...")` in its body.
    words: Vec<String>,
}

#[derive(Default)]
struct Surface {
    resources: Vec<Resource>,
    actions: Vec<Action>,
    ops: Vec<Asked>,
    views: Vec<View>,
}

fn expand(args: &Tokens, mut module: ItemMod) -> syn::Result<Tokens> {
    if !args.is_empty() {
        return Err(syn::Error::new(
            args.span(),
            "`#[tilolang_rust::package]` takes nothing: mark the module's items instead",
        ));
    }
    let Some((_, items)) = module.content.as_mut() else {
        return Err(syn::Error::new(
            module.span(),
            "`#[tilolang_rust::package]` marks a module written in place: `mod tally { ... }`",
        ));
    };
    let mut surface = Surface::default();
    for item in items.iter_mut() {
        match item {
            Item::Struct(item) => {
                if let Some(attr) = take_attr(&mut item.attrs, "resource") {
                    surface.resources.push(resource(&attr, item, false)?);
                } else if let Some(attr) = take_attr(&mut item.attrs, "prefs") {
                    surface.resources.push(resource(&attr, item, true)?);
                }
            }
            Item::Fn(item) => {
                if let Some(attr) = take_attr(&mut item.attrs, "action") {
                    surface.actions.push(action(&attr, item)?);
                } else if let Some(attr) = take_attr(&mut item.attrs, "op") {
                    surface.ops.push(asked(&attr, item, "op")?);
                } else if let Some(attr) = take_attr(&mut item.attrs, "view") {
                    surface.views.push(view(&attr, item)?);
                }
            }
            _ => {}
        }
    }
    let shown = surface
        .views
        .iter()
        .flat_map(|v| v.shows.iter().map(|(_, ty)| ty));
    let taken = surface.actions.iter().flat_map(|a| {
        a.params.iter().filter_map(|p| match &p.takes {
            Takes::Resource { ty, .. } => Some(ty),
            Takes::Value(_) => None,
        })
    });
    for ty in taken.chain(shown) {
        if !surface.resources.iter().any(|r| r.name == *ty) {
            return Err(syn::Error::new(
                ty.span(),
                format!(
                    "`{ty}` is no `#[resource]` of this module: an action and a view take \
                     the resources its package's Rust declares"
                ),
            ));
        }
    }
    let generated = generated(&surface);
    items.extend(syn::parse2::<syn::File>(generated)?.items);
    Ok(module.into_token_stream())
}

/// The attribute `#[name]` or `#[name(...)]`, taken off `attrs`.
fn take_attr(attrs: &mut Vec<Attribute>, name: &str) -> Option<Attribute> {
    let at = attrs.iter().position(|attr| attr.path().is_ident(name))?;
    Some(attrs.remove(at))
}

/// The `///` lines of `attrs`, as tilolang writes them.
fn doc(attrs: &[Attribute]) -> Vec<String> {
    attrs
        .iter()
        .filter(|attr| attr.path().is_ident("doc"))
        .filter_map(|attr| match &attr.meta {
            Meta::NameValue(nv) => match &nv.value {
                Expr::Lit(ExprLit {
                    lit: Lit::Str(text),
                    ..
                }) => Some(text.value()),
                _ => None,
            },
            _ => None,
        })
        .map(|line| {
            line.strip_prefix(' ')
                .unwrap_or(&line)
                .trim_end()
                .to_owned()
        })
        .collect()
}

/// The arguments of `#[name(a, b = c)]`; none for `#[name]`.
fn attr_args(attr: &Attribute) -> syn::Result<Vec<Meta>> {
    match &attr.meta {
        Meta::Path(_) => Ok(Vec::new()),
        Meta::List(list) => Ok(Punctuated::<Meta, Token![,]>::parse_terminated
            .parse2(list.tokens.clone())?
            .into_iter()
            .collect()),
        Meta::NameValue(nv) => Err(syn::Error::new(
            nv.span(),
            "write the attribute's options in parentheses",
        )),
    }
}

fn resource(attr: &Attribute, item: &mut ItemStruct, prefs: bool) -> syn::Result<Resource> {
    let mut root = false;
    for arg in attr_args(attr)? {
        match &arg {
            Meta::Path(path) if path.is_ident("root") && !prefs => root = true,
            other => {
                return Err(syn::Error::new(
                    other.span(),
                    if prefs {
                        "`#[prefs]` takes nothing: the person's preferences are one record"
                    } else {
                        "`#[resource]` takes `root`: the one resource of its type the app keeps"
                    },
                ));
            }
        }
    }
    if !item.generics.params.is_empty() {
        return Err(syn::Error::new(
            item.generics.span(),
            "a resource type has no generics",
        ));
    }
    let syn::Fields::Named(named) = &mut item.fields else {
        return Err(syn::Error::new(
            item.span(),
            "a resource type names its fields: `struct Tally { count: i64 }`",
        ));
    };
    let mut fields = Vec::new();
    for field in &mut named.named {
        let Some(name) = field.ident.clone() else {
            continue;
        };
        let mut merge = None;
        let mut default = None;
        if let Some(attr) = take_attr(&mut field.attrs, "field") {
            for arg in attr_args(&attr)? {
                match &arg {
                    Meta::NameValue(nv) if nv.path.is_ident("merge") => {
                        merge = Some(word(&nv.value)?);
                    }
                    Meta::NameValue(nv) if nv.path.is_ident("default") => {
                        default = Some(tl_expr(&nv.value)?);
                    }
                    other => {
                        return Err(syn::Error::new(
                            other.span(),
                            "`#[field]` takes `merge = counter` (how concurrent changes merge) and \
                             `default = ...` (what it holds before anything is written)",
                        ));
                    }
                }
            }
        }
        fields.push(Field {
            ty: tl_type(&field.ty)?,
            rust: Box::new(field.ty.clone()),
            doc: doc(&field.attrs),
            name,
            merge,
            default,
        });
    }
    Ok(Resource {
        name: item.ident.clone(),
        doc: doc(&item.attrs),
        root,
        prefs,
        fields,
    })
}

/// A bare word: `counter`, or `"counter"`.
fn word(expr: &Expr) -> syn::Result<String> {
    match expr {
        Expr::Path(path) if path.path.get_ident().is_some() => Ok(path
            .path
            .get_ident()
            .map(ToString::to_string)
            .unwrap_or_default()),
        Expr::Lit(ExprLit {
            lit: Lit::Str(text),
            ..
        }) => Ok(text.value()),
        other => Err(syn::Error::new(other.span(), "a word, such as `counter`")),
    }
}

/// The roles an action may have, written before `action` in tilolang.
const ROLES: [&str; 7] = [
    "primary",
    "destructive",
    "agents",
    "migration",
    "initial",
    "opened",
    "closed",
];

/// An action's `name = value` options, each value written as tilolang.
type Options = Vec<(String, String)>;

/// An action attribute's role word and its options.
fn action_args(attr: &Attribute) -> syn::Result<(Option<String>, Options)> {
    let mut role = None;
    let mut opts = Vec::new();
    for arg in attr_args(attr)? {
        match &arg {
            Meta::Path(path) => {
                let word = path
                    .get_ident()
                    .map(ToString::to_string)
                    .unwrap_or_default();
                if !ROLES.contains(&word.as_str()) {
                    return Err(syn::Error::new(
                        path.span(),
                        format!(
                            "an action's role is one of {}; options are written `name = value`",
                            ROLES.join(", ")
                        ),
                    ));
                }
                if role.replace(word).is_some() {
                    return Err(syn::Error::new(path.span(), "an action has one role"));
                }
            }
            Meta::NameValue(nv) => {
                let name = nv
                    .path
                    .get_ident()
                    .map(ToString::to_string)
                    .ok_or_else(|| syn::Error::new(nv.path.span(), "an option's name is a word"))?;
                opts.push((name, tl_expr(&nv.value)?));
            }
            Meta::List(list) => {
                return Err(syn::Error::new(
                    list.span(),
                    "an action's options are written `name = value`",
                ));
            }
        }
    }
    Ok((role, opts))
}

fn action(attr: &Attribute, item: &ItemFn) -> syn::Result<Action> {
    let (role, opts) = action_args(attr)?;
    let sig = &item.sig;
    if !sig.generics.params.is_empty() || sig.asyncness.is_some() {
        return Err(syn::Error::new(
            sig.span(),
            "an action is a plain function of its resources and arguments",
        ));
    }
    let fallible = match &sig.output {
        ReturnType::Default => false,
        ReturnType::Type(_, ty) if is_result(ty) => true,
        ReturnType::Type(_, ty) => {
            return Err(syn::Error::new(
                ty.span(),
                "an action answers nothing, or `Result<(), String>` to refuse with the error",
            ));
        }
    };
    let params = sig
        .inputs
        .iter()
        .map(param)
        .collect::<syn::Result<Vec<_>>>()?;
    Ok(Action {
        name: sig.ident.clone(),
        doc: doc(&item.attrs),
        role,
        opts,
        params,
        fallible,
    })
}

/// One parameter of an action's function: a resource it reads or writes, taken by reference to
/// one of the package's types, or a value of a type tilolang has.
fn param(input: &FnArg) -> syn::Result<Param> {
    let FnArg::Typed(typed) = input else {
        return Err(syn::Error::new(
            input.span(),
            "an action is a free function",
        ));
    };
    let Pat::Ident(name) = &*typed.pat else {
        return Err(syn::Error::new(typed.pat.span(), "name the parameter"));
    };
    let (ty, takes) = match &*typed.ty {
        Type::Reference(reference) => {
            let Type::Path(path) = &*reference.elem else {
                return Err(syn::Error::new(
                    reference.span(),
                    "a reference names one of the package's resource types",
                ));
            };
            let ident = path
                .path
                .get_ident()
                .cloned()
                .ok_or_else(|| syn::Error::new(path.span(), "a resource type's name"))?;
            (
                ident.to_string(),
                Takes::Resource {
                    ty: ident,
                    writes: reference.mutability.is_some(),
                },
            )
        }
        other => (tl_type(other)?, Takes::Value(Box::new(other.clone()))),
    };
    Ok(Param {
        name: name.ident.clone(),
        ty,
        takes,
    })
}

fn asked(attr: &Attribute, item: &ItemFn, what: &str) -> syn::Result<Asked> {
    if !attr_args(attr)?.is_empty() {
        return Err(syn::Error::new(
            attr.span(),
            format!("`#[{what}]` takes nothing"),
        ));
    }
    if item.sig.inputs.len() != 1 {
        return Err(syn::Error::new(
            item.sig.span(),
            format!(
                "{what} `{}` takes the text the package's tilolang hands it: `fn {}(input: &str)`",
                item.sig.ident, item.sig.ident
            ),
        ));
    }
    Ok(Asked {
        name: item.sig.ident.clone(),
        doc: doc(&item.attrs),
    })
}

fn view(attr: &Attribute, item: &ItemFn) -> syn::Result<View> {
    if !attr_args(attr)?.is_empty() {
        return Err(syn::Error::new(attr.span(), "`#[view]` takes nothing"));
    }
    let wrong = |span: Span| {
        syn::Error::new(
            span,
            "a view takes the resources it shows, each as `&Viewed<T>`: \
             `fn board(t: &Viewed<Tally>) -> ui::Node`",
        )
    };
    let mut shows = Vec::new();
    for input in &item.sig.inputs {
        let FnArg::Typed(typed) = input else {
            return Err(wrong(input.span()));
        };
        let Pat::Ident(name) = &*typed.pat else {
            return Err(syn::Error::new(typed.pat.span(), "name the parameter"));
        };
        let resource = match &*typed.ty {
            Type::Reference(reference) if reference.mutability.is_none() => viewed(&reference.elem),
            _ => None,
        };
        let Some(ty) = resource else {
            return Err(wrong(typed.ty.span()));
        };
        shows.push((name.ident.clone(), ty));
    }
    let mut words = Vec::new();
    said(item.block.to_token_stream(), &mut words)?;
    Ok(View {
        name: item.sig.ident.clone(),
        doc: doc(&item.attrs),
        shows,
        words,
    })
}

/// Each `say("...")` in `tokens`: the words a view says, which its package's catalogue holds.
fn said(tokens: Tokens, words: &mut Vec<String>) -> syn::Result<()> {
    let mut tokens = tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        match token {
            proc_macro2::TokenTree::Ident(ident) if ident == "say" => {
                let Some(proc_macro2::TokenTree::Group(args)) = tokens.peek() else {
                    continue;
                };
                if args.delimiter() != proc_macro2::Delimiter::Parenthesis {
                    continue;
                }
                let text = match syn::parse2::<syn::LitStr>(args.stream()) {
                    Ok(text) => text.value(),
                    Err(_) => {
                        return Err(syn::Error::new(
                            args.span(),
                            "a view says words as written: `say(\"Add one\")`, with what \
                             changes in them its arguments (`say(\"{n} left\").arg(\"n\", n)`)",
                        ));
                    }
                };
                if !words.contains(&text) {
                    words.push(text);
                }
            }
            proc_macro2::TokenTree::Group(group) => said(group.stream(), words)?,
            _ => {}
        }
    }
    Ok(())
}

/// `T` of `Viewed<T>`.
fn viewed(ty: &Type) -> Option<syn::Ident> {
    let Type::Path(path) = ty else { return None };
    let last = path.path.segments.last()?;
    if last.ident != "Viewed" {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &last.arguments else {
        return None;
    };
    match args.args.first()? {
        GenericArgument::Type(Type::Path(inner)) => inner.path.get_ident().cloned(),
        _ => None,
    }
}

fn is_result(ty: &Type) -> bool {
    matches!(ty, Type::Path(path) if path.path.segments.last().is_some_and(|s| s.ident == "Result"))
}

/// The tilolang type a Rust type is written as.
fn tl_type(ty: &Type) -> syn::Result<String> {
    let Type::Path(path) = ty else {
        return Err(syn::Error::new(
            ty.span(),
            "a field or argument is a number, a flag, text, a list or an option of them, or a \
             type the package declares",
        ));
    };
    let Some(last) = path.path.segments.last() else {
        return Err(syn::Error::new(ty.span(), "a type's name"));
    };
    let inner = || -> syn::Result<String> {
        match &last.arguments {
            PathArguments::AngleBracketed(args) => match args.args.first() {
                Some(GenericArgument::Type(inner)) if args.args.len() == 1 => tl_type(inner),
                _ => Err(syn::Error::new(args.span(), "one type between `<` and `>`")),
            },
            _ => Err(syn::Error::new(
                last.span(),
                "the type it holds, between `<` and `>`",
            )),
        }
    };
    Ok(match last.ident.to_string().as_str() {
        "i64" | "i32" | "i16" | "i8" | "u32" | "u16" | "u8" => "Int".to_owned(),
        "f64" | "f32" => "Float".to_owned(),
        "bool" => "Bool".to_owned(),
        "String" => "Text".to_owned(),
        "Vec" => format!("List<{}>", inner()?),
        "Option" => format!("Option<{}>", inner()?),
        other if last.arguments.is_empty() => other.to_owned(),
        _ => {
            return Err(syn::Error::new(
                ty.span(),
                "a type the package declares has no generics",
            ));
        }
    })
}

/// An option's value as tilolang writes it: a word is a case (`icon = plus` is `.plus`), text,
/// a number and a flag are themselves, and a path is read as written (`settles = t.status`).
fn tl_expr(expr: &Expr) -> syn::Result<String> {
    Ok(match expr {
        Expr::Path(path) if path.path.get_ident().is_some() => {
            format!(
                ".{}",
                path.path
                    .get_ident()
                    .map(ToString::to_string)
                    .unwrap_or_default()
            )
        }
        Expr::Lit(ExprLit { lit, .. }) => match lit {
            Lit::Str(text) => tl_text(&text.value()),
            Lit::Int(int) => int.base10_digits().to_owned(),
            Lit::Float(float) => float.base10_digits().to_owned(),
            Lit::Bool(flag) => flag.value.to_string(),
            other => return Err(syn::Error::new(other.span(), "text, a number or a flag")),
        },
        Expr::Field(_) => expr.to_token_stream().to_string().replace(' ', ""),
        other => {
            return Err(syn::Error::new(
                other.span(),
                "a word (`plus`), text, a number, a flag or a field (`t.status`)",
            ));
        }
    })
}

/// `text` as a tilolang text literal. Its `{...}` stay what they are in tilolang: the words of an
/// argument (`did = "added {amount}"`).
fn tl_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len().saturating_add(2));
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn surface_json(surface: &Surface) -> Json {
    json!({
        "version": VERSION,
        "types": surface.resources.iter().map(|r| json!({
            "name": r.name.to_string(),
            "doc": r.doc,
            "root": r.root,
            "prefs": r.prefs,
            "fields": r.fields.iter().map(|f| json!({
                "name": f.name.to_string(),
                "ty": f.ty,
                "doc": f.doc,
                "merge": f.merge,
                "default": f.default,
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "actions": surface.actions.iter().map(|a| json!({
            "name": a.name.to_string(),
            "doc": a.doc,
            "role": a.role,
            "opts": a.opts,
            "params": a.params.iter().map(|p| json!({
                "name": p.name.to_string(),
                "ty": p.ty,
                "resource": matches!(p.takes, Takes::Resource { .. }),
                "writes": matches!(p.takes, Takes::Resource { writes: true, .. }),
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "ops": surface.ops.iter().map(|o| json!({ "name": o.name.to_string(), "doc": o.doc })).collect::<Vec<_>>(),
        "views": surface.views.iter().map(|v| json!({
            "name": v.name.to_string(),
            "doc": v.doc,
            "params": v.shows.iter().map(|(name, ty)| json!({
                "name": name.to_string(),
                "ty": ty.to_string(),
                "resource": true,
            })).collect::<Vec<_>>(),
            "words": v.words,
        })).collect::<Vec<_>>(),
    })
}

/// What the macro adds to the module: each resource's decoding, the package answering its
/// actions, ops and views, and the surface in its section.
fn generated(surface: &Surface) -> Tokens {
    let krate = quote!(::tilolang_rust);
    let resources = surface.resources.iter().map(resource_impl);
    let actions = surface.actions.iter().map(action_arm);
    let ops = surface.ops.iter().map(|o| {
        let name = &o.name;
        let op = name.to_string();
        quote!(#op => #name(input),)
    });
    let views = surface.views.iter().map(view_arm);
    let runs = surface.actions.iter().map(run_builder);
    let text = surface_json(surface).to_string();
    let bytes = text.as_bytes();
    let len = bytes.len();
    let literal = syn::LitByteStr::new(bytes, Span::call_site());
    let section = SECTION;
    quote! {
        /// What the package's tilolang asks of its Rust: the actions, ops and views this module
        /// declares.
        pub struct Answers;

        /// The surface this module declares, as `tilolang build` reads it from the module.
        pub const SURFACE: &str = #text;

        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code, reason = "a custom section is named by its link section")]
        #[unsafe(link_section = #section)]
        #[used]
        static __TILOLANG_RUST_SURFACE: [u8; #len] = *#literal;

        #( #resources )*

        /// What a control of a view runs: each of the module's actions, on the resources the
        /// view shows and with its arguments.
        pub mod run {
            #[allow(unused_imports, reason = "the actions' types, as the module names them")]
            use super::*;

            #( #runs )*
        }

        impl #krate::Package for Answers {
            fn call(&self, op: &str, input: &str) -> ::core::result::Result<::std::string::String, ::std::string::String> {
                #[allow(unused_variables, reason = "a package may declare no ops")]
                let input = input;
                match op {
                    #( #actions )*
                    #( #ops )*
                    _ => ::core::result::Result::Err(::std::format!("`{op}` is no op of this package")),
                }
            }

            fn view(&self, name: &str, input: &str) -> ::core::result::Result<#krate::ui::Node, ::std::string::String> {
                #[allow(unused_variables, reason = "a package may draw no views")]
                let input = input;
                match name {
                    #( #views )*
                    _ => ::core::result::Result::Err(::std::format!("`{name}` is no view of this package")),
                }
            }
        }

        #[cfg(target_arch = "wasm32")]
        #krate::export!(Answers);
    }
}

/// How a resource type is read from its fields and answers which an action changed.
fn resource_impl(r: &Resource) -> Tokens {
    let krate = quote!(::tilolang_rust);
    let name = &r.name;
    let names: Vec<String> = r.fields.iter().map(|f| f.name.to_string()).collect();
    let idents: Vec<&syn::Ident> = r.fields.iter().map(|f| &f.name).collect();
    let at = 0..r.fields.len();
    let at2 = 0..r.fields.len();
    let consts = r.fields.iter().map(|f| {
        let konst = format_ident!("{}", f.name.to_string().to_uppercase());
        let field = f.name.to_string();
        let ty = &f.rust;
        let doc = format!("The field `{field}`, for a control of a view to show and change.");
        quote! {
            #[doc = #doc]
            pub const #konst: #krate::ui::Field<#name, #ty> = #krate::ui::Field::new(#field);
        }
    });
    quote! {
        impl #name {
            #( #consts )*
        }

        impl #krate::binding::Resource for #name {
            fn read(fields: &[#krate::serde_json::Value]) -> ::core::result::Result<Self, ::std::string::String> {
                ::core::result::Result::Ok(Self {
                    #( #idents: #krate::binding::field(fields, #at, #names)?, )*
                })
            }

            fn changed(&self, before: &[#krate::serde_json::Value], into: &mut #krate::binding::Changes, param: &str) {
                #( into.field(param, #names, before.get(#at2), &self.#idents); )*
            }
        }
    }
}

/// A view's arm of the package's views: the resources it shows read, and the node it draws.
fn view_arm(v: &View) -> Tokens {
    let krate = quote!(::tilolang_rust);
    let name = &v.name;
    let view = name.to_string();
    let reads = v.shows.iter().enumerate().map(|(at, (param, ty))| {
        let local = format_ident!("__{}", param);
        let pname = param.to_string();
        quote! {
            let #local = #krate::ui::Viewed::new(#at, __args.resource::<#ty>(#at, #pname)?);
        }
    });
    let call = v.shows.iter().map(|(param, _)| {
        let local = format_ident!("__{}", param);
        quote!(&#local)
    });
    quote! {
        #view => {
            let __args = #krate::binding::Args::read(input)?;
            #( #reads )*
            ::core::result::Result::Ok(::core::convert::Into::into(#name(#(#call),*)))
        }
    }
}

/// The builder of what a control runs for an action: its resources by their place in the view,
/// and each argument a value or what the control's event carries.
fn run_builder(a: &Action) -> Tokens {
    let krate = quote!(::tilolang_rust);
    let name = &a.name;
    let action = name.to_string();
    let doc = format!("Run `{action}`.");
    let params = a.params.iter().map(|p| {
        let param = &p.name;
        match &p.takes {
            Takes::Resource { ty, .. } => quote!(#param: &#krate::ui::Viewed<#ty>),
            Takes::Value(ty) => quote!(#param: impl ::core::convert::Into<#krate::ui::Arg<#ty>>),
        }
    });
    let args = a.params.iter().map(|p| {
        let param = &p.name;
        match &p.takes {
            Takes::Resource { .. } => quote!(.place(#param)),
            Takes::Value(_) => quote!(.value(::core::convert::Into::into(#param))),
        }
    });
    quote! {
        #[doc = #doc]
        #[must_use]
        pub fn #name(#(#params),*) -> #krate::ui::Run {
            #krate::ui::Run::new(#action) #( #args )*
        }
    }
}

/// An action's arm of the package's call: its resources and arguments read, the function run,
/// and the fields it changed answered.
fn action_arm(a: &Action) -> Tokens {
    let krate = quote!(::tilolang_rust);
    let name = &a.name;
    let op = name.to_string();
    let mut reads = Vec::new();
    let mut call = Vec::new();
    let mut answers = Vec::new();
    for (at, param) in a.params.iter().enumerate() {
        let local = format_ident!("__{}", param.name);
        let pname = param.name.to_string();
        match &param.takes {
            Takes::Resource { ty, writes } => {
                if *writes {
                    reads.push(quote! {
                        let mut #local: #ty = __args.resource(#at, #pname)?;
                    });
                    call.push(quote!(&mut #local));
                    answers.push(quote! {
                        #krate::binding::Resource::changed(&#local, __args.fields(#at), &mut __changes, #pname);
                    });
                } else {
                    reads.push(quote! {
                        let #local: #ty = __args.resource(#at, #pname)?;
                    });
                    call.push(quote!(&#local));
                }
            }
            Takes::Value(ty) => {
                reads.push(quote! {
                    let #local: #ty = __args.value(#at, #pname)?;
                });
                call.push(quote!(#local));
            }
        }
    }
    let run = if a.fallible {
        quote!(#name(#(#call),*)?;)
    } else {
        quote!(#name(#(#call),*);)
    };
    quote! {
        #op => {
            let __args = #krate::binding::Args::read(input)?;
            #( #reads )*
            #run
            #[allow(unused_mut, reason = "an action that writes nothing changes nothing")]
            let mut __changes = #krate::binding::Changes::default();
            #( #answers )*
            ::core::result::Result::Ok(__changes.text())
        }
    }
}
