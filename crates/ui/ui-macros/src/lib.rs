//! Procedural macros for `tilo-ui`. See `tilo_ui_base::component` for the API; this crate only
//! generates calls into it.

use proc_macro::TokenStream;
use proc_macro2::TokenStream as Tokens;
use quote::quote;
use syn::spanned::Spanned;
use syn::{
    Attribute, Data, DeriveInput, Expr, ExprLit, Fields, Lit, LitStr, Meta, parse_macro_input,
};

/// Derive `tilo_ui_base::component::Component` for a widget's props: the struct an instance of the
/// widget is made from. The widget's component description is generated from it, so the
/// description cannot drift from the widget.
///
/// Struct attribute: `#[component(name = "ListRow", role = "ListItem")]`, with optional
/// `label = "prop"` (the prop that names it to assistive technology) and
/// `presents = "prop"` (the prop holding the resource it shows). The struct's doc text is the
/// component's.
///
/// Each field is one part of the description, with its doc text:
///
/// - no attribute, or `#[component(required)]`, `#[component(positional)]`: a **prop**, whose
///   type implements `PropType`; `#[component(data)]` says its text is data the component
///   reads (a key, an address), not words it shows, so a view's literal there is no message;
///   `#[component(identity)]` says it names the value among its siblings (a list's chosen
///   item), which takes a typed filter in its place, the query it asks;
/// - `#[component(part)]`, `#[component(part(default))]`: a **part**, whose type implements
///   `PartType` (`Option<Element>`, `Vec<Element>`, or `Option<P>` of another component's props:
///   the part accepts only that component);
/// - `#[component(event)]`, `#[component(event(value = T))]`: an **event**, of type `Event`;
///   `event(value = T, at = i64)` also says where the value lands (a drop's place);
/// - `#[component(bind)]`, `#[component(bind(merge = "splice"))]`: a **binding**, of type
///   `Bound<T>`; `bind(ty = Type)` describes it as another type the field holds differently (a
///   moment a widget edits as its ISO text);
/// - `#[component(state)]`: the widget's own **state** (lens state) to restore, a `PropType`;
/// - `#[component(key)]`: the instance's stable key, a `String`, not described;
/// - `#[component(skip)]`: Rust only, not described.
///
/// A field of any other type does not compile: an event is data (`Event`), never a closure.
#[proc_macro_derive(Component, attributes(component))]
pub fn derive_component(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match expand(&input) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

/// Say of a public widget why it is not a described component, where it is declared:
/// `#[not_a_component(layout, "the language's `stack`")]`. The toolkit's coverage check reads
/// it: every public widget is either described (`impl Described`) or says why not, so a widget
/// that works in Tilo is either in tilolang or names the reason it never will be.
///
/// The kinds:
///
/// - `layout`: a layout the language's own primitive builds (name it);
/// - `shell`: window management the system owns, never inside an app's window;
/// - `system`: a surface only the system may draw (a prompt for a secret or a permission, the
///   palette, system search), which an app must not be able to forge;
/// - `part`: a part of another component, reached through it (name it);
/// - `framework`: behaviour the framework applies around a view, not something a view places.
///
/// The item is left as it is.
#[proc_macro_attribute]
pub fn not_a_component(attr: TokenStream, item: TokenStream) -> TokenStream {
    match exemption(attr.into()) {
        Ok(()) => item,
        Err(error) => {
            let mut tokens: Tokens = error.to_compile_error();
            tokens.extend(Tokens::from(item));
            tokens.into()
        }
    }
}

/// The kinds `not_a_component` takes.
const EXEMPTIONS: [&str; 5] = ["layout", "shell", "system", "part", "framework"];

fn exemption(attr: Tokens) -> syn::Result<()> {
    let parser = |input: syn::parse::ParseStream<'_>| -> syn::Result<()> {
        let kind: syn::Ident = input.parse()?;
        if !EXEMPTIONS.iter().any(|k| kind == k) {
            return Err(syn::Error::new(
                kind.span(),
                format!(
                    "a widget is not a component for one of: {}",
                    EXEMPTIONS.join(", ")
                ),
            ));
        }
        input.parse::<syn::Token![,]>()?;
        let reason: LitStr = input.parse()?;
        if reason.value().trim().is_empty() {
            return Err(syn::Error::new(
                reason.span(),
                "say why it is not a component",
            ));
        }
        Ok(())
    };
    syn::parse::Parser::parse2(parser, attr)
}

/// The struct attribute.
#[derive(Default)]
struct Head {
    name: Option<String>,
    role: Option<String>,
    label: Option<String>,
    presents: Option<String>,
    /// It draws nothing where it stands and attaches to the view it stands in.
    attaches: bool,
    /// Why the gallery cannot show it, when it cannot: `#[component(not_in_gallery = "…")]`.
    not_in_gallery: Option<String>,
    /// The function answering the actions the component contributes to what it is bound to:
    /// `#[component(actions = block_editor_actions)]`.
    actions: Option<syn::Expr>,
}

/// What a field is.
enum Member {
    Prop {
        required: bool,
        positional: bool,
        data: bool,
        identity: bool,
    },
    Part {
        default: bool,
        /// The part holds the document a row opens into where it stands, rendered only while
        /// that row stands open.
        when_open: bool,
    },
    Event {
        value: Option<Box<syn::Type>>,
        at: Option<Box<syn::Type>>,
        press: bool,
    },
    Bind {
        merge: Tokens,
        /// The type the binding is described as, when it is not the one the field is a
        /// [`Bound`](crate::component::Bound) of: a moment the widget holds as its ISO text.
        described: Option<Box<syn::Type>>,
    },
    State,
    /// The instance's key.
    Key,
    Skip,
}

fn doc_of(attrs: &[Attribute]) -> String {
    let lines: Vec<String> = attrs
        .iter()
        .filter(|a| a.path().is_ident("doc"))
        .filter_map(|a| match &a.meta {
            Meta::NameValue(nv) => match &nv.value {
                Expr::Lit(ExprLit {
                    lit: Lit::Str(s), ..
                }) => Some(s.value()),
                _ => None,
            },
            _ => None,
        })
        .map(|line| line.trim().to_owned())
        .collect();
    // A paragraph is one line of the description; paragraphs are separated by a line break.
    let mut doc = String::new();
    for line in lines {
        if line.is_empty() {
            if !doc.is_empty() && !doc.ends_with('\n') {
                doc.push('\n');
            }
        } else {
            if !doc.is_empty() && !doc.ends_with('\n') {
                doc.push(' ');
            }
            doc.push_str(&line);
        }
    }
    doc.trim().to_owned()
}

fn head_of(attrs: &[Attribute]) -> syn::Result<Head> {
    let mut head = Head::default();
    for attr in attrs.iter().filter(|a| a.path().is_ident("component")) {
        attr.parse_nested_meta(|meta| {
            let value = || -> syn::Result<String> { Ok(meta.value()?.parse::<LitStr>()?.value()) };
            if meta.path.is_ident("name") {
                head.name = Some(value()?);
            } else if meta.path.is_ident("role") {
                head.role = Some(value()?);
            } else if meta.path.is_ident("label") {
                head.label = Some(value()?);
            } else if meta.path.is_ident("presents") {
                head.presents = Some(value()?);
            } else if meta.path.is_ident("attaches") {
                head.attaches = true;
            } else if meta.path.is_ident("not_in_gallery") {
                let reason = value()?;
                if reason.trim().is_empty() {
                    return Err(meta.error("say why the gallery cannot show it"));
                }
                head.not_in_gallery = Some(reason);
            } else if meta.path.is_ident("actions") {
                head.actions = Some(meta.value()?.parse::<syn::Expr>()?);
            } else {
                return Err(meta.error(
                    "a component takes `name = \"..\"`, `role = \"..\"`, `label = \"..\"`, `presents = \"..\"`, `attaches`, `not_in_gallery = \"..\"` and `actions = f`",
                ));
            }
            Ok(())
        })?;
    }
    Ok(head)
}

/// `event`, `event(value = T)`, `event(at = U)` or `event(press)`: an event, what it carries,
/// where that lands and whether a press of its control runs the action the view bound.
fn event_part(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<Member> {
    let (mut value, mut at) = (None, None);
    let mut press = false;
    if meta.input.peek(syn::token::Paren) {
        meta.parse_nested_meta(|inner| {
            if inner.path.is_ident("value") {
                value = Some(Box::new(inner.value()?.parse::<syn::Type>()?));
                Ok(())
            } else if inner.path.is_ident("at") {
                at = Some(Box::new(inner.value()?.parse::<syn::Type>()?));
                Ok(())
            } else if inner.path.is_ident("press") {
                press = true;
                Ok(())
            } else {
                Err(inner.error("an event takes `value = Type`, `at = Type` and `press`"))
            }
        })?;
    }
    Ok(Member::Event { value, at, press })
}

/// `part`, `part(default)` or `part(when_open)`: a part, and whether the block fills it when it
/// names none, and whether it holds the document a row opens into where it stands.
fn part_member(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<Member> {
    let (mut default, mut when_open) = (false, false);
    if meta.input.peek(syn::token::Paren) {
        meta.parse_nested_meta(|inner| {
            if inner.path.is_ident("default") {
                default = true;
            } else if inner.path.is_ident("when_open") {
                when_open = true;
            } else {
                return Err(inner.error("a part takes `default` or `when_open`"));
            }
            Ok(())
        })?;
    }
    Ok(Member::Part { default, when_open })
}

fn part_of(field: &syn::Field) -> syn::Result<Member> {
    let mut part = None;
    let mut required = false;
    let mut positional = false;
    let mut data = false;
    let mut identity = false;
    let set = |part: &mut Option<Member>, new: Member, span: proc_macro2::Span| {
        if part.is_some() {
            return Err(syn::Error::new(span, "a field is one part of a component"));
        }
        *part = Some(new);
        Ok(())
    };
    for attr in field
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("component"))
    {
        attr.parse_nested_meta(|meta| {
            let span = meta.path.span();
            if meta.path.is_ident("required") {
                required = true;
            } else if meta.path.is_ident("positional") {
                positional = true;
            } else if meta.path.is_ident("data") {
                data = true;
            } else if meta.path.is_ident("identity") {
                identity = true;
            } else if meta.path.is_ident("part") {
                set(&mut part, part_member(&meta)?, span)?;
            } else if meta.path.is_ident("event") {
                set(&mut part, event_part(&meta)?, span)?;
            } else if meta.path.is_ident("bind") {
                let mut merge = quote!(Register);
                let mut described = None;
                if meta.input.peek(syn::token::Paren) {
                    meta.parse_nested_meta(|inner| {
                        if inner.path.is_ident("merge") {
                            let how = inner.value()?.parse::<LitStr>()?;
                            merge = match how.value().as_str() {
                                "splice" => quote!(Splice),
                                "register" => quote!(Register),
                                "rich" => quote!(Rich),
                                _ => {
                                    return Err(syn::Error::new(
                                        how.span(),
                                        "a binding merges by \"splice\", \"rich\" or \"register\"",
                                    ));
                                }
                            };
                            Ok(())
                        } else if inner.path.is_ident("ty") {
                            // A value the field holds another way (a moment as its ISO text):
                            // the description says what it is, which is what tilolang binds.
                            described = Some(Box::new(inner.value()?.parse::<syn::Type>()?));
                            Ok(())
                        } else {
                            Err(inner.error("a binding takes `merge = \"splice\"` or `ty = Type`"))
                        }
                    })?;
                }
                set(&mut part, Member::Bind { merge, described }, span)?;
            } else if meta.path.is_ident("state") {
                set(&mut part, Member::State, span)?;
            } else if meta.path.is_ident("key") {
                set(&mut part, Member::Key, span)?;
            } else if meta.path.is_ident("skip") {
                set(&mut part, Member::Skip, span)?;
            } else {
                return Err(meta.error(
                    "a component field is `required`, `positional`, `data`, `identity`, `part`, `event`, `bind`, `state`, `key` or `skip`",
                ));
            }
            Ok(())
        })?;
    }
    match part {
        Some(other) if required || positional || data || identity => Err(syn::Error::new(
            field.span(),
            match other {
                Member::Skip | Member::Key => "a skipped field or the key is not a prop",
                _ => "only a prop is `required`, `positional`, `data` or `identity`",
            },
        )),
        Some(part) => Ok(part),
        None => Ok(Member::Prop {
            required,
            positional,
            data,
            identity,
        }),
    }
}

/// The struct attribute, the component's name and role, and its doc text.
fn described(input: &DeriveInput) -> syn::Result<(Head, String, String, String)> {
    let head = head_of(&input.attrs)?;
    let Some(name) = head.name.clone() else {
        return Err(syn::Error::new(
            input.span(),
            "name the component: `#[component(name = \"ListRow\", role = \"ListItem\")]`",
        ));
    };
    let Some(role) = head.role.clone() else {
        return Err(syn::Error::new(
            input.span(),
            "give the component's accessibility role: `#[component(role = \"ListItem\")]`",
        ));
    };
    let doc = doc_of(&input.attrs);
    if doc.is_empty() {
        return Err(syn::Error::new(
            input.span(),
            "a component's doc text is what tilolang shows for it: document the struct",
        ));
    }
    Ok((head, name, role, doc))
}

fn expand(input: &DeriveInput) -> syn::Result<Tokens> {
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new(
            input.span(),
            "a component's props are a struct with named fields",
        ));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(syn::Error::new(
            input.span(),
            "a component's props are a struct with named fields",
        ));
    };
    let (head, name, role, doc) = described(input)?;
    let ident = &input.ident;
    let k = quote!(::tilo_ui_base::component);
    let mut out = Generated::default();
    for field in &fields.named {
        out.field(field, &k, &name)?;
    }
    let Generated {
        props,
        parts,
        events,
        bindings,
        states,
        reads,
        known,
    } = out;
    for (what, prop) in [("label", &head.label), ("presents", &head.presents)] {
        if let Some(prop) = prop
            && !known.contains(prop)
        {
            return Err(syn::Error::new(
                input.span(),
                format!("`{what} = \"{prop}\"` names no part of the component"),
            ));
        }
    }
    let label = option_tokens(head.label.as_deref());
    let presents = option_tokens(head.presents.as_deref());
    let attaches = head.attaches;
    let not_in_gallery = option_tokens(head.not_in_gallery.as_deref());
    // The actions it contributes to what it is bound to: a function of its own, so a component
    // that contributes none writes none.
    let actions = head
        .actions
        .as_ref()
        .map_or_else(|| quote!(vec![]), |path| quote!((#path)()));
    // A component of no parts reads nothing into its props.
    let binding = if reads.is_empty() {
        quote!(let _ = source; let props)
    } else {
        quote!(let mut props)
    };
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    Ok(quote! {
        impl #impl_generics #k::Component for #ident #ty_generics #where_clause {
            const NAME: &'static str = #name;

            fn describe() -> #k::Description {
                #k::Description {
                    name: #name.into(),
                    doc: #doc.into(),
                    props: vec![#(#props),*],
                    parts: vec![#(#parts),*],
                    events: vec![#(#events),*],
                    bindings: vec![#(#bindings),*],
                    state: vec![#(#states),*],
                    actions: #actions,
                    semantics: #k::Semantics {
                        role: #role.into(),
                        label: #label,
                        presents: #presents,
                        attaches: #attaches,
                        item: false,
                        not_in_gallery: #not_in_gallery,
                    },
                }
            }

            fn from_source(source: &mut dyn #k::Source) -> ::core::result::Result<Self, #k::Error> {
                #binding = <Self as ::core::default::Default>::default();
                #(#reads)*
                Ok(props)
            }
        }
    })
}

/// What the fields of a props struct generate: each part of the description, and how an
/// instance's value of it is read.
#[derive(Default)]
struct Generated {
    props: Vec<Tokens>,
    parts: Vec<Tokens>,
    events: Vec<Tokens>,
    bindings: Vec<Tokens>,
    states: Vec<Tokens>,
    reads: Vec<Tokens>,
    /// The names of the described parts.
    known: Vec<String>,
}

impl Generated {
    fn field(&mut self, field: &syn::Field, k: &Tokens, name: &str) -> syn::Result<()> {
        let Some(member) = &field.ident else {
            return Ok(());
        };
        let part = part_of(field)?;
        if self.undescribed(&part, member) {
            return Ok(());
        }
        let ty = &field.ty;
        let key = member.to_string();
        let key = key.strip_prefix("r#").unwrap_or(&key).to_owned();
        let field_doc = doc_of(&field.attrs);
        if field_doc.is_empty() {
            return Err(syn::Error::new(
                field.span(),
                "every part of a component is documented: its doc text is what tilolang shows",
            ));
        }
        self.known.push(key.clone());
        match part {
            Member::Prop {
                required,
                positional,
                data,
                identity,
            } => self.prop(
                k,
                name,
                member,
                ty,
                &key,
                &field_doc,
                (required, positional, data, identity),
            ),
            Member::Part { default, when_open } => {
                self.parts.push(quote! {
                    #k::Part {
                        name: #key.into(),
                        doc: #field_doc.into(),
                        accepts: <#ty as #k::PartType>::accepts(),
                        many: <#ty as #k::PartType>::MANY,
                        default: #default,
                        when_open: #when_open,
                    }
                });
                self.reads.push(quote! {
                    <#ty as #k::PartType>::fill(&mut props.#member, source, #key)
                        .map_err(|message| #k::Error::value(#name, #key, message))?;
                });
            }
            Member::Event { value, at, press } => {
                let ty = |t: Option<Box<syn::Type>>| {
                    t.map_or_else(
                        || quote!(None),
                        |v| quote!(Some(<#v as #k::PropType>::ty())),
                    )
                };
                let (value, at) = (ty(value), ty(at));
                self.events.push(quote! {
                    #k::EventDescription {
                        name: #key.into(),
                        doc: #field_doc.into(),
                        value: #value,
                        at: #at,
                        press: #press,
                    }
                });
                // An event is data: the field is an `Event`, never a closure.
                self.reads.push(quote! {
                    props.#member = source.event(#key);
                });
            }
            Member::Bind { merge, described } => {
                self.binding(
                    k,
                    name,
                    field,
                    &key,
                    &field_doc,
                    &merge,
                    described.as_deref(),
                );
            }
            Member::State => {
                self.states.push(quote! {
                    #k::StateDescription {
                        name: #key.into(),
                        doc: #field_doc.into(),
                        ty: <#ty as #k::PropType>::ty(),
                    }
                });
                self.reads.push(quote! {
                    if let Some(value) = source.state(#key) {
                        props.#member = <#ty as #k::PropType>::from_value(&value)
                            .map_err(|message| #k::Error::value(#name, #key, message))?;
                    }
                });
            }
            Member::Key | Member::Skip => {}
        }
        Ok(())
    }

    /// A field that is not part of the description: skipped, or the instance's key.
    fn undescribed(&mut self, part: &Member, member: &syn::Ident) -> bool {
        match part {
            Member::Skip => true,
            Member::Key => {
                self.reads.push(quote! {
                    props.#member = ::std::string::ToString::to_string(source.key());
                });
                true
            }
            _ => false,
        }
    }

    /// A binding: what it is described as, and how an instance's binding reads into it.
    fn binding(
        &mut self,
        k: &Tokens,
        name: &str,
        field: &syn::Field,
        key: &str,
        doc: &str,
        merge: &Tokens,
        described: Option<&syn::Type>,
    ) {
        let (member, ty) = match &field.ident {
            Some(member) => (member, &field.ty),
            None => return,
        };
        let described = described.map_or_else(
            || quote!(<#ty as #k::BindType>::ty()),
            |shown| quote!(<#shown as #k::PropType>::ty()),
        );
        self.bindings.push(quote! {
            #k::BindingDescription {
                name: #key.into(),
                doc: #doc.into(),
                ty: #described,
                merge: #k::Merge::#merge,
            }
        });
        self.reads.push(quote! {
            if let Some(bound) = source.binding(#key) {
                props.#member = <#ty as #k::BindType>::from_bound(bound)
                    .map_err(|message| #k::Error::value(#name, #key, message))?;
            }
        });
    }

    fn prop(
        &mut self,
        k: &Tokens,
        name: &str,
        member: &syn::Ident,
        ty: &syn::Type,
        key: &str,
        doc: &str,
        (required, positional, data, identity): (bool, bool, bool, bool),
    ) {
        self.props.push(quote! {
            #k::Prop {
                name: #key.into(),
                doc: #doc.into(),
                ty: <#ty as #k::PropType>::ty(),
                required: #required,
                positional: #positional,
                data: #data,
                identity: #identity,
            }
        });
        let missing = if required {
            quote!({ return Err(#k::Error::missing(#name, #key)); })
        } else {
            quote!({})
        };
        self.reads.push(quote! {
            match source.prop(#key) {
                Some(value) => {
                    props.#member = <#ty as #k::PropType>::read(&value, source)
                        .map_err(|message| #k::Error::value(#name, #key, message))?;
                }
                None => #missing
            }
        });
    }
}

fn option_tokens(value: Option<&str>) -> Tokens {
    value.map_or_else(|| quote!(None), |v| quote!(Some(#v.into())))
}

/// Derive the builder setters of a described widget from its props struct: one method, documented
/// by the prop's own doc text, per prop that is a plain value.
///
/// The widget keeps its props (`props: Props`) and every builder writes one prop, so the props
/// struct is the one place a widget's configurable parts are declared.
///
/// Struct attributes:
///
/// - `#[builders(widget = ListRow)]`: the widget the setters are generated on (required);
/// - `#[builders(props = props)]`: the field holding the props (default `props`);
/// - `#[builders(touch = "self.dirty = true")]`: a statement each setter runs after writing its
///   prop, such as marking the widget dirty.
///
/// Field attributes:
///
/// - `#[builders(setter = "title")]`: the builder's name (default the field's);
/// - `#[builders(set = "set_title")]`: its `set_` name (default `set_<field>`);
/// - `#[builders(into)]`: take `impl Into<T>` (and `Some` it for an `Option<T>`);
/// - `#[builders(flag)]`: a `bool` set by a builder with no argument (`quiet()`);
/// - `#[builders(clear)]`: also generate `clear_<name>` and `set_clear_<name>` for an `Option`;
/// - `#[builders(skip)]`: no setter (a value the host supplies another way);
/// - `#[builders(keep)]`: a setter is written by hand;
/// - `#[builders(no_builder)]`: generate only the `set_` method, for a field whose builder name
///   belongs to a constructor (`new`, `with_size`) or a getter;
/// - `#[builders(no_set)]`: generate the consuming builder only;
/// - `#[builders(touch = "...")]`: this field's own statement, instead of the struct's.
///
/// A field the description marks `#[component(key)]` generates nothing: the instance's key names
/// it among its siblings, and a host adapter fills it.
#[proc_macro_derive(Builders, attributes(builders))]
pub fn derive_builders(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match expand_builders(&input) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

/// The struct attribute of [`Builders`].
#[derive(Default)]
struct BuilderHead {
    widget: Option<syn::Path>,
    props: Option<syn::Ident>,
    touch: Option<syn::Block>,
}

/// What a field's `#[builders(..)]` says.
#[derive(Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each flag names one independent part of a setter, not a state machine"
)]
struct BuilderField {
    setter: Option<String>,
    set: Option<String>,
    into: bool,
    flag: bool,
    clear: bool,
    skip: bool,
    keep: bool,
    no_builder: bool,
    no_set: bool,
    touch: Option<syn::Block>,
}

fn builder_block(text: &str) -> syn::Result<syn::Block> {
    syn::parse_str::<syn::Block>(&format!("{{ {text} }}"))
}

fn builder_head(attrs: &[Attribute]) -> syn::Result<BuilderHead> {
    let mut head = BuilderHead::default();
    for attr in attrs.iter().filter(|a| a.path().is_ident("builders")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("widget") {
                head.widget = Some(meta.value()?.parse::<syn::Path>()?);
            } else if meta.path.is_ident("props") {
                head.props = Some(meta.value()?.parse::<syn::Ident>()?);
            } else if meta.path.is_ident("touch") {
                let text = meta.value()?.parse::<LitStr>()?.value();
                head.touch = Some(builder_block(&text)?);
            } else {
                return Err(meta.error(
                    "builders takes `widget = Type`, `props = field` and `touch = \"..\"`",
                ));
            }
            Ok(())
        })?;
    }
    Ok(head)
}

fn builder_field(attrs: &[Attribute]) -> syn::Result<BuilderField> {
    let mut field = BuilderField::default();
    for attr in attrs.iter().filter(|a| a.path().is_ident("builders")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("setter") {
                field.setter = Some(meta.value()?.parse::<LitStr>()?.value());
            } else if meta.path.is_ident("set") {
                field.set = Some(meta.value()?.parse::<LitStr>()?.value());
            } else if meta.path.is_ident("into") {
                field.into = true;
            } else if meta.path.is_ident("flag") {
                field.flag = true;
            } else if meta.path.is_ident("clear") {
                field.clear = true;
            } else if meta.path.is_ident("skip") {
                field.skip = true;
            } else if meta.path.is_ident("keep") {
                field.keep = true;
            } else if meta.path.is_ident("no_set") {
                field.no_set = true;
            } else if meta.path.is_ident("no_builder") {
                field.no_builder = true;
            } else if meta.path.is_ident("touch") {
                let text = meta.value()?.parse::<LitStr>()?.value();
                field.touch = Some(builder_block(&text)?);
            } else {
                return Err(meta.error(
                    "a builders field takes `setter = \"..\"`, `set = \"..\"`, `into`, `flag`, `clear`, `skip`, `keep`, `no_builder`, `no_set` and `touch = \"..\"`",
                ));
            }
            Ok(())
        })?;
    }
    Ok(field)
}

/// Whether a field is the component's key: `#[component(key)]`.
fn component_key(attrs: &[Attribute]) -> bool {
    attrs
        .iter()
        .filter(|attr| attr.path().is_ident("component"))
        .any(|attr| match &attr.meta {
            Meta::List(list) => list.tokens.to_string().trim() == "key",
            _ => false,
        })
}

/// The type inside an `Option<T>`, when the field is one.
fn option_inner(ty: &syn::Type) -> Option<&syn::Type> {
    let syn::Type::Path(path) = ty else {
        return None;
    };
    let segment = path.path.segments.last()?;
    if segment.ident != "Option" {
        return None;
    }
    let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return None;
    };
    arguments.args.iter().find_map(|argument| match argument {
        syn::GenericArgument::Type(ty) => Some(ty),
        _ => None,
    })
}

fn expand_builders(input: &DeriveInput) -> syn::Result<Tokens> {
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new(
            input.span(),
            "a props struct has named fields",
        ));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(syn::Error::new(
            input.span(),
            "a props struct has named fields",
        ));
    };
    let head = builder_head(&input.attrs)?;
    let Some(widget) = head.widget.clone() else {
        return Err(syn::Error::new(
            input.span(),
            "name the widget the setters are generated on: `#[builders(widget = ListRow)]`",
        ));
    };
    let props = head
        .props
        .clone()
        .unwrap_or_else(|| syn::Ident::new("props", input.span()));
    let mut out = Tokens::new();
    for field in &fields.named {
        out.extend(field_setters(field, &head, &props)?);
    }
    Ok(quote! {
        impl #widget {
            #out
        }
    })
}

/// The setters one field generates: its builder, its `set_` method and, asked for, its clearers.
fn field_setters(
    field: &syn::Field,
    head: &BuilderHead,
    props: &syn::Ident,
) -> syn::Result<Tokens> {
    let Some(member) = &field.ident else {
        return Ok(Tokens::new());
    };
    // The instance's key names it among its siblings, and is not something a host sets from
    // beside the widget: the host adapter fills it.
    if component_key(&field.attrs) {
        return Ok(Tokens::new());
    }
    let spec = builder_field(&field.attrs)?;
    if spec.skip || spec.keep {
        return Ok(Tokens::new());
    }
    let doc = doc_of(&field.attrs);
    let ty = &field.ty;
    let bare = member.to_string();
    let bare = bare.strip_prefix("r#").unwrap_or(&bare).to_owned();
    let name = syn::Ident::new(
        &spec.setter.clone().unwrap_or_else(|| bare.clone()),
        member.span(),
    );
    let set_name = syn::Ident::new(
        &spec.set.clone().unwrap_or_else(|| format!("set_{bare}")),
        member.span(),
    );
    let touch = spec.touch.clone().or_else(|| head.touch.clone());
    let touch = touch.map_or_else(Tokens::new, |block| quote!(#block));
    let inner = option_inner(ty);
    let (args, value) = if spec.flag {
        (quote!(), quote!(true))
    } else if spec.into {
        match inner {
            Some(inner) => (
                quote!(value: impl ::core::convert::Into<#inner>),
                quote!(::core::option::Option::Some(value.into())),
            ),
            None => (
                quote!(value: impl ::core::convert::Into<#ty>),
                quote!(value.into()),
            ),
        }
    } else {
        (quote!(value: #ty), quote!(value))
    };
    let doc = if doc.is_empty() {
        Tokens::new()
    } else {
        quote!(#[doc = #doc])
    };
    let mut out = Tokens::new();
    if !spec.no_builder {
        out.extend(quote! {
            #doc
            #[must_use]
            pub fn #name(mut self, #args) -> Self {
                self.#props.#member = #value;
                #touch
                self
            }
        });
    }
    if !spec.no_set {
        out.extend(quote! {
            #doc
            pub fn #set_name(&mut self, #args) {
                self.#props.#member = #value;
                #touch
            }
        });
    }
    if spec.clear && inner.is_some() {
        let clear = syn::Ident::new(&format!("clear_{name}"), member.span());
        let set_clear = syn::Ident::new(&format!("set_clear_{name}"), member.span());
        out.extend(quote! {
            #doc
            #[must_use]
            pub fn #clear(mut self) -> Self {
                self.#props.#member = ::core::option::Option::None;
                #touch
                self
            }

            #doc
            pub fn #set_clear(&mut self) {
                self.#props.#member = ::core::option::Option::None;
                #touch
            }
        });
    }
    Ok(out)
}
