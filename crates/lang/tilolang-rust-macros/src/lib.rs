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
    doc: Vec<String>,
    merge: Option<String>,
}

/// One resource type.
struct Resource {
    name: syn::Ident,
    doc: Vec<String>,
    root: bool,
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

/// An op or a view: a function of text the package's tilolang asks by name.
struct Asked {
    name: syn::Ident,
    doc: Vec<String>,
}

#[derive(Default)]
struct Surface {
    resources: Vec<Resource>,
    actions: Vec<Action>,
    ops: Vec<Asked>,
    views: Vec<Asked>,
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
                    surface.resources.push(resource(&attr, item)?);
                }
            }
            Item::Fn(item) => {
                if let Some(attr) = take_attr(&mut item.attrs, "action") {
                    surface.actions.push(action(&attr, item)?);
                } else if let Some(attr) = take_attr(&mut item.attrs, "op") {
                    surface.ops.push(asked(&attr, item, "op")?);
                } else if let Some(attr) = take_attr(&mut item.attrs, "view") {
                    surface.views.push(asked(&attr, item, "view")?);
                }
            }
            _ => {}
        }
    }
    for action in &surface.actions {
        for param in &action.params {
            if let Takes::Resource { ty, .. } = &param.takes
                && !surface.resources.iter().any(|r| r.name == *ty)
            {
                return Err(syn::Error::new(
                    ty.span(),
                    format!(
                        "`{ty}` is no `#[resource]` of this module: an action reads and writes \
                         the resources its package's Rust declares"
                    ),
                ));
            }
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
        .map(|line| line.strip_prefix(' ').unwrap_or(&line).trim_end().to_owned())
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

fn resource(attr: &Attribute, item: &mut ItemStruct) -> syn::Result<Resource> {
    let mut root = false;
    for arg in attr_args(attr)? {
        match &arg {
            Meta::Path(path) if path.is_ident("root") => root = true,
            other => {
                return Err(syn::Error::new(
                    other.span(),
                    "`#[resource]` takes `root`: the one resource of its type the app keeps",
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
        if let Some(attr) = take_attr(&mut field.attrs, "field") {
            for arg in attr_args(&attr)? {
                match &arg {
                    Meta::NameValue(nv) if nv.path.is_ident("merge") => {
                        merge = Some(word(&nv.value)?);
                    }
                    other => {
                        return Err(syn::Error::new(
                            other.span(),
                            "`#[field]` takes `merge = counter`: how concurrent changes merge",
                        ));
                    }
                }
            }
        }
        fields.push(Field {
            ty: tl_type(&field.ty)?,
            doc: doc(&field.attrs),
            name,
            merge,
        });
    }
    Ok(Resource {
        name: item.ident.clone(),
        doc: doc(&item.attrs),
        root,
        fields,
    })
}

/// A bare word: `counter`, or `"counter"`.
fn word(expr: &Expr) -> syn::Result<String> {
    match expr {
        Expr::Path(path) if path.path.get_ident().is_some() => {
            Ok(path.path.get_ident().map(ToString::to_string).unwrap_or_default())
        }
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

fn action(attr: &Attribute, item: &ItemFn) -> syn::Result<Action> {
    let mut role = None;
    let mut opts = Vec::new();
    for arg in attr_args(attr)? {
        match &arg {
            Meta::Path(path) => {
                let word = path.get_ident().map(ToString::to_string).unwrap_or_default();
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
    let mut params = Vec::new();
    for input in &sig.inputs {
        let FnArg::Typed(typed) = input else {
            return Err(syn::Error::new(input.span(), "an action is a free function"));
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
        params.push(Param {
            name: name.ident.clone(),
            ty,
            takes,
        });
    }
    Ok(Action {
        name: sig.ident.clone(),
        doc: doc(&item.attrs),
        role,
        opts,
        params,
        fallible,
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
            _ => Err(syn::Error::new(last.span(), "the type it holds, between `<` and `>`")),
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
            format!(".{}", path.path.get_ident().map(ToString::to_string).unwrap_or_default())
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
            "fields": r.fields.iter().map(|f| json!({
                "name": f.name.to_string(),
                "ty": f.ty,
                "doc": f.doc,
                "merge": f.merge,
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
        "views": surface.views.iter().map(|v| json!({ "name": v.name.to_string(), "doc": v.doc })).collect::<Vec<_>>(),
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
    let views = surface.views.iter().map(|v| {
        let name = &v.name;
        let view = name.to_string();
        quote!(#view => #name(input),)
    });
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
    quote! {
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
