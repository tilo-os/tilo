//! Slides (`apps/tl/slides/app.tl`) end to end: a deck begun with a title slide, slides added
//! from an outline, elements placed, moved, sized and restacked through its actions, the deck
//! read as text, and its window drawn on a stage of the slide's own size.

#[cfg(test)]
mod cases {

    use crate::common::*;
    use tilolang_runtime::{
        EnumValue, InvokeOutcome, ResourceRef, Runtime, Space, UiNode, Value, ViewInstance,
    };

    const SOURCE: &str = include_str!("../../../../apps/tl/slides/app.tl");

    /// A 4 × 4 picture, each pixel its own: a chosen picture the device can read.
    const LOGO: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x08, 0x06, 0x00, 0x00, 0x00, 0xa9,
        0xf1, 0x9e, 0x7e, 0x00, 0x00, 0x00, 0x36, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x0d, 0xc8,
        0x41, 0x01, 0x00, 0x30, 0x0c, 0x02, 0x31, 0x94, 0x54, 0x09, 0x4a, 0xaa, 0x04, 0x25, 0x53,
        0x82, 0xbf, 0x5b, 0xf3, 0x8c, 0x24, 0x61, 0x0d, 0x91, 0xa9, 0x16, 0xc9, 0x83, 0x6d, 0xe2,
        0xa5, 0xce, 0x45, 0x8c, 0xb3, 0x24, 0xa1, 0x79, 0x17, 0x5d, 0xdc, 0x90, 0x3e, 0xda, 0xf2,
        0x01, 0xb8, 0xf1, 0x20, 0xd1, 0xca, 0x93, 0x82, 0x32, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
        0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    struct Slides {
        rt: Runtime,
        app: App,
        deck: ResourceRef,
    }

    impl Slides {
        fn new() -> Self {
            let app = App::compile(SOURCE, &[]);
            let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
            app.load(&rt);
            let deck = rt.create_root("Deck").unwrap();
            Self { rt, app, deck }
        }

        fn id(&self, name: &str) -> String {
            self.app
                .compiled
                .ids
                .get(name)
                .unwrap_or_else(|| panic!("no id {name}"))
                .to_owned()
        }

        fn case(&self, ty: &str, variant: &str) -> Value {
            Value::Enum(EnumValue {
                ty: self.id(ty),
                variant: self.id(variant),
                fields: std::collections::BTreeMap::default(),
            })
        }

        fn call(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
            let id = self.app.action(action);
            self.rt.invoke_action(&me(), (id.as_str(), args)).unwrap()
        }

        fn call_with(&self, action: &str, given: &[(&str, Value)]) -> InvokeOutcome {
            let args = self.app.args(&self.rt, action, given);
            self.call(action, args)
        }

        fn slides(&self) -> Vec<ResourceRef> {
            refs(self.rt.read(&self.deck, "slides").unwrap())
        }

        fn slide(&self, at: usize) -> ResourceRef {
            let slides = self.slides();
            slides
                .get(at)
                .unwrap_or_else(|| panic!("no slide {at} of {}", slides.len()))
                .clone()
        }

        fn elements(&self, slide: &ResourceRef) -> Vec<ResourceRef> {
            refs(self.rt.read(slide, "elements").unwrap())
        }

        fn add_element(&self, slide: &ResourceRef, fields: &[(&str, Value)]) -> ResourceRef {
            let mut given: Vec<(&str, Value)> = vec![("s", Value::resource(slide))];
            given.extend(fields.iter().cloned());
            let args = self.app.args(&self.rt, "add_element", &given);
            returned_ref(self.call("add_element", args))
        }

        fn window(&self) -> ViewInstance {
            let mut view = self
                .rt
                .open_view(
                    &me(),
                    &self.app.view("deck"),
                    vec![Value::resource(&self.deck)],
                )
                .unwrap_or_else(|e| panic!("deck: {e}"));
            view.set_lazy_rows(false).unwrap();
            view
        }

        /// Why the app refused `action` with `given`, as its `require` says it.
        fn refused(&self, action: &str, given: &[(&str, Value)]) -> String {
            let args = self.app.args(&self.rt, action, given);
            let id = self.app.action(action);
            match self.rt.invoke_action(&me(), (id.as_str(), args)) {
                Ok(other) => panic!("{action} was expected to be refused, and answered {other:?}"),
                Err(error) => format!("{error:?}"),
            }
        }

        /// Every change the deck's document holds, oldest first.
        fn changes(&self) -> Vec<tilolang_runtime::ChangeNote> {
            self.rt.history(&self.deck.doc).unwrap()
        }
    }

    /// Whether a prop or a state holds yes, as the view gave it: the language compiles `true` to
    /// the whole number one, and a state's slot boxes a scalar.
    fn is_true(value: Option<&Value>) -> bool {
        match value {
            Some(Value::Bool(on)) => *on,
            Some(Value::Int(on)) => *on != 0,
            Some(Value::Opt(Some(inner))) => is_true(Some(inner)),
            _ => false,
        }
    }

    /// A view state holding yes or no, as the view's slot keeps it: the slot boxes a scalar, and
    /// a `Bool` the view wrote arrives as the whole number the language compiles it to.
    fn state_flag(view: &ViewInstance, name: &str) -> Option<bool> {
        match view.view_state(name)? {
            Value::Opt(Some(inner)) => match *inner {
                Value::Bool(on) => Some(on),
                Value::Int(on) => Some(on != 0),
                _ => None,
            },
            Value::Bool(on) => Some(on),
            _ => None,
        }
    }

    /// The resources a collection read holds, in their order.
    fn refs(read: Value) -> Vec<ResourceRef> {
        match read {
            Value::List(items) => items
                .into_iter()
                .map(|item| match item {
                    Value::Ref(reference) => std::rc::Rc::unwrap_or_clone(reference.target),
                    other => panic!("an item read as {other:?}"),
                })
                .collect(),
            other => panic!("a collection read as {other:?}"),
        }
    }

    fn of_kind<'a>(node: &'a UiNode, kind: &str, out: &mut Vec<&'a UiNode>) {
        if node.kind == kind {
            out.push(node);
        }
        for child in &node.children {
            of_kind(child, kind, out);
        }
    }

    /// The deck's window shell, as the view builds it.
    fn nav_shell(view: &ViewInstance) -> &UiNode {
        let mut shells = Vec::new();
        of_kind(view.tree(), "ui.NavShell", &mut shells);
        shells
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("the deck builds its window's shell"))
    }

    /// The button the deck labels `label`.
    fn button_named<'a>(view: &'a ViewInstance, label: &str) -> &'a UiNode {
        let mut buttons = Vec::new();
        of_kind(view.tree(), "ui.Button", &mut buttons);
        buttons
            .into_iter()
            .find(
                |node| matches!(node.props.get("label"), Some(Value::Text(text)) if text == label),
            )
            .unwrap_or_else(|| panic!("the deck offers a `{label}` button"))
    }

    /// Whether the shell prop `name` asks yes.
    fn prop_flag(node: &UiNode, name: &str) -> Option<bool> {
        node.props.get(name).map(|value| is_true(Some(value)))
    }

    /// The slide's notes as the window binds them: the editor the inspector (and a compact
    /// window's content) places for the notes of `slide`.
    fn notes_binders(view: &ViewInstance, slide: &ResourceRef) -> usize {
        use tilolang_runtime::{BindTarget, Binding};

        let mut editors = Vec::new();
        of_kind(view.tree(), "ui.BlockEditor", &mut editors);
        editors
            .iter()
            .filter(|node| {
                matches!(
                    &node.binding,
                    Some(Binding {
                        target: BindTarget::Field { target, .. },
                        ..
                    }) if target.id_string() == slide.id_string()
                )
            })
            .count()
    }

    tilo_test_env::scenario! {
        fn e2e_slides_1;

        phase a_deck_starts_on_a_title_slide_and_grows_slide_by_slide;
        {
            let s = Slides::new();
            assert_eq!(s.slides().len(), 1, "a deck starts with one slide");
            let first = s.slide(0);
            assert_eq!(
                s.rt.read(&first, "layout").unwrap(),
                s.case("Layout", "Layout.title"),
                "the first slide is the title slide"
            );

            let second = returned_ref(s.call_with(
                "add_slide",
                &[
                    ("d", Value::resource(&s.deck)),
                    ("title", Value::text("The plan")),
                ],
            ));
            let third = returned_ref(s.call_with(
                "add_slide",
                &[
                    ("d", Value::resource(&s.deck)),
                    ("title", Value::text("Two columns")),
                    ("body", Value::text("Left and right")),
                    ("layout", s.case("Layout", "Layout.two_column")),
                ],
            ));
            assert_eq!(
                s.slides().len(),
                2,
                "the first slide anyone adds takes the empty starter's place"
            );
            assert_eq!(
                s.slides()[0].id_string(),
                second.id_string(),
                "a slide lands after the shown one"
            );
            assert_eq!(
                s.rt.read(&third, "layout").unwrap(),
                s.case("Layout", "Layout.two_column")
            );

            // The template a slide comes from carries its boxes, and the words go in the first two.
            let boxes = s.elements(&third);
            assert!(boxes.len() >= 2, "a two-column slide starts with its boxes");
            assert_eq!(
                s.rt.read(&third, "notes").unwrap(),
                Value::Rich(tilolang_runtime::rich::RichValue::default()),
                "a slide opens with no speaker notes"
            );

            let read = match s.call("read_deck", vec![Value::resource(&s.deck)]) {
                InvokeOutcome::Done(Value::Text(text)) => text,
                other => panic!("read_deck answered {other:?}"),
            };
            assert!(read.contains("(2 slides)"), "{read}");
            assert!(read.contains("The plan"), "{read}");
            assert!(read.contains("Two columns"), "{read}");

            // A copy of a slide carries its words, and it can be moved and deleted again.
            let copy = returned_ref(s.call(
                "duplicate_slide",
                vec![Value::resource(&s.deck), Value::resource(&second)],
            ));
            assert_eq!(s.slides().len(), 3);
            assert_eq!(
                s.slides()[1].id_string(),
                copy.id_string(),
                "a copy follows the slide"
            );
            s.call(
                "move_slide",
                vec![
                    Value::resource(&s.deck),
                    Value::resource(&copy),
                    Value::Int(0),
                ],
            );
            assert_eq!(
                s.slides()[0].id_string(),
                copy.id_string(),
                "a slide moves to the front"
            );
            s.call(
                "delete_slide",
                vec![Value::resource(&s.deck), Value::resource(&copy)],
            );
            assert_eq!(s.slides().len(), 2, "a slide is deleted");

            // The template's first two boxes take a slide's title and body.
            s.call(
                "set_text",
                vec![
                    Value::resource(&s.deck),
                    Value::resource(&third),
                    Value::text("Two columns"),
                    Value::text("Left and right"),
                ],
            );
            let boxes = s.elements(&third);
            let first_words = s.rt.read(&boxes[0], "body").unwrap();
            assert!(
                matches!(&first_words, Value::Rich(rich) if rich.written_text().contains("Two columns")),
                "the title lands in the slide's first box: {first_words:?}"
            );
        }

        phase the_first_slide_someone_adds_takes_the_untouched_starters_place;
        {
            let s = Slides::new();
            let starter = s.slide(0);
            let made = returned_ref(s.call_with(
                "add_slide",
                &[
                    ("d", Value::resource(&s.deck)),
                    ("title", Value::text("Kickoff")),
                ],
            ));
            assert_eq!(s.slides().len(), 1, "the empty starter gave way");
            assert_eq!(s.slides()[0].id_string(), made.id_string());
            assert_ne!(starter.id_string(), made.id_string());

            // A deck someone wrote on keeps its slides: the next one lands after them.
            let written = s.slides()[0].clone();
            s.call(
                "set_text",
                vec![
                    Value::resource(&s.deck),
                    Value::resource(&written),
                    Value::text("Written"),
                    Value::text(""),
                ],
            );
            let later = returned_ref(s.call_with(
                "add_slide",
                &[
                    ("d", Value::resource(&s.deck)),
                    ("title", Value::text("Agenda")),
                ],
            ));
            assert_eq!(s.slides().len(), 2, "the slide someone wrote on stays");
            assert_eq!(s.slides()[1].id_string(), later.id_string());
        }

        phase an_element_is_placed_moved_sized_styled_and_restacked;
        {
            let s = Slides::new();
            let slide = s.slide(0);
            let text = s.add_element(
                &slide,
                &[
                    ("kind", s.case("ElementKind", "ElementKind.text")),
                    ("x", Value::Int(96)),
                    ("y", Value::Int(90)),
                    ("w", Value::Int(600)),
                    ("h", Value::Int(120)),
                    ("font_size", Value::Opt(Some(Box::new(Value::Float(48.0))))),
                ],
            );
            let rect = s.add_element(
                &slide,
                &[
                    ("kind", s.case("ElementKind", "ElementKind.rect")),
                    ("x", Value::Int(100)),
                    ("y", Value::Int(100)),
                    ("w", Value::Int(200)),
                    ("h", Value::Int(120)),
                    ("fill", Value::Opt(Some(Box::new(Value::text("accent"))))),
                    ("radius", Value::Opt(Some(Box::new(Value::Float(8.0))))),
                ],
            );
            assert_eq!(
                s.rt.read(&rect, "kind").unwrap(),
                s.case("ElementKind", "ElementKind.rect")
            );
            assert_eq!(s.rt.read(&rect, "fill").unwrap(), Value::text("accent"));

            // A drag reports where, and the element lands there.
            s.call(
                "move_element",
                vec![
                    Value::resource(&slide),
                    Value::resource(&rect),
                    Value::Int(240),
                    Value::Int(160),
                ],
            );
            assert_eq!(s.rt.read(&rect, "x").unwrap(), Value::Int(240));
            assert_eq!(s.rt.read(&rect, "y").unwrap(), Value::Int(160));

            // A drag of its corner reports the size it took, never smaller than it can be seen.
            s.call(
                "resize_element",
                vec![
                    Value::resource(&slide),
                    Value::resource(&rect),
                    Value::List(vec![Value::Int(4), Value::Int(200)]),
                ],
            );
            assert_eq!(
                s.rt.read(&rect, "w").unwrap(),
                Value::Int(16),
                "a size floors at 16"
            );
            assert_eq!(s.rt.read(&rect, "h").unwrap(), Value::Int(200));

            // The inspector's swatches write the element's own fields.
            let some = |value: Value| Value::Opt(Some(Box::new(value)));
            let args = s.app.args(
                &s.rt,
                "set_style",
                &[
                    ("e", Value::resource(&rect)),
                    ("stroke", some(Value::text("warning"))),
                    ("radius", some(Value::Float(24.0))),
                ],
            );
            s.call("set_style", args);
            assert_eq!(s.rt.read(&rect, "stroke").unwrap(), Value::text("warning"));
            assert_eq!(s.rt.read(&rect, "radius").unwrap(), Value::Float(24.0));

            // The stage's move of what it names by key: the drag reports the id, not the value.
            s.call(
                "move_element_to",
                vec![
                    Value::resource(&slide),
                    Value::text(rect.id_string()),
                    Value::List(vec![Value::Int(320), Value::Int(64)]),
                ],
            );
            assert_eq!(s.rt.read(&rect, "x").unwrap(), Value::Int(320));

            // Arranging: the rect was drawn after the text, and the text comes to the front.
            let order = s.elements(&slide);
            assert_eq!(order.last().unwrap().id_string(), rect.id_string());
            s.call(
                "bring_to_front",
                vec![Value::resource(&slide), Value::resource(&text)],
            );
            let order = s.elements(&slide);
            assert_eq!(
                order.last().unwrap().id_string(),
                text.id_string(),
                "the text came to the front"
            );
            s.call(
                "send_to_back",
                vec![Value::resource(&slide), Value::resource(&text)],
            );
            assert_eq!(
                s.elements(&slide)[0].id_string(),
                text.id_string(),
                "and back again"
            );
        }

        phase an_element_is_duplicated_and_one_pasted_from_json_lands_whole;
        {
            let s = Slides::new();
            let slide = s.slide(0);
            let rect = s.add_element(
                &slide,
                &[
                    ("kind", s.case("ElementKind", "ElementKind.rect")),
                    ("x", Value::Int(100)),
                    ("y", Value::Int(100)),
                    ("w", Value::Int(200)),
                    ("h", Value::Int(120)),
                    ("fill", Value::Opt(Some(Box::new(Value::text("accent"))))),
                ],
            );
            let copy = returned_ref(s.call(
                "duplicate_element",
                vec![Value::resource(&slide), Value::resource(&rect)],
            ));
            assert_eq!(
                s.rt.read(&copy, "x").unwrap(),
                Value::Int(116),
                "the copy stands off by 16"
            );
            assert_eq!(s.rt.read(&copy, "y").unwrap(), Value::Int(116));
            assert_eq!(s.rt.read(&copy, "w").unwrap(), Value::Int(200));
            assert_eq!(s.rt.read(&copy, "fill").unwrap(), Value::text("accent"));

            // A paste carries an element whole, as another deck's copy wrote it.
            let held = r#"{"id":"elsewhere","kind":"rect","x":32.0,"y":48.0,"w":220.0,"h":140.0,"text":"","src":"","fill":"success","stroke":"warning","stroke_width":4.0,"font_size":32.0,"align":"center","bold":false,"italic":false,"radius":12.0}"#;
            let before = s.elements(&slide).len();
            s.call(
                "insert_element",
                vec![Value::resource(&slide), Value::text(held)],
            );
            let after = s.elements(&slide);
            assert_eq!(after.len(), before + 1, "the paste lands an element");
            let pasted = after.last().unwrap();
            assert_eq!(s.rt.read(pasted, "x").unwrap(), Value::Int(32));
            assert_eq!(s.rt.read(pasted, "fill").unwrap(), Value::text("success"));
            assert_eq!(s.rt.read(pasted, "stroke").unwrap(), Value::text("warning"));
            assert_eq!(
                s.rt.read(pasted, "align").unwrap(),
                s.case("Align", "Align.center"),
                "the pasted words keep their alignment"
            );

            // Words that are no element land nothing.
            s.call(
                "insert_element",
                vec![Value::resource(&slide), Value::text("not an element")],
            );
            assert_eq!(
                s.elements(&slide).len(),
                before + 1,
                "a bad paste changes nothing"
            );
        }

        phase a_deck_survives_a_trip_through_a_presentation_file;
        {
            let s = Slides::new();
            s.rt.set_blobs(Files::default());
            s.call(
                "set_title",
                vec![Value::resource(&s.deck), Value::text("Round trip")],
            );
            let first = s.slide(0);
            s.call(
                "set_text",
                vec![
                    Value::resource(&s.deck),
                    Value::resource(&first),
                    Value::text("Written in Tilo"),
                    Value::text("and read back from a file"),
                ],
            );
            s.call_with(
                "add_slide",
                &[
                    ("d", Value::resource(&s.deck)),
                    ("title", Value::text("Second")),
                ],
            );
            assert_eq!(s.slides().len(), 2);

            // The deck written as .pptx, and the deck replaced by what the file holds.
            let written = match s.call("export_pptx", vec![Value::resource(&s.deck)]) {
                InvokeOutcome::Done(Value::File(file)) => file,
                other => panic!("export_pptx answered {other:?}"),
            };
            s.call_with(
                "add_slide",
                &[
                    ("d", Value::resource(&s.deck)),
                    ("title", Value::text("Thrown away")),
                ],
            );
            assert_eq!(s.slides().len(), 3);
            s.call(
                "adopt",
                vec![Value::resource(&s.deck), Value::File(written)],
            );
            assert_eq!(
                s.rt.read(&s.deck, "title").unwrap(),
                Value::text("Round trip"),
                "the deck's name comes back from the file"
            );
            assert_eq!(s.slides().len(), 2, "the file's slides replace the deck's");
            let words = s.rt.read(&s.slide(0), "elements").unwrap();
            let boxes = refs(words);
            let first_words = s.rt.read(&boxes[0], "body").unwrap();
            assert!(
                matches!(&first_words, Value::Rich(rich) if rich.written_text().contains("Written in Tilo")),
                "the first slide's title comes back: {first_words:?}"
            );
            assert!(
                matches!(&s.rt.read(&s.deck, "notice").unwrap(), Value::Text(notice) if notice.is_empty()),
                "a file that opened says nothing"
            );
        }

        phase the_window_stands_the_slide_on_a_stage_of_its_own_size;
        {
            let s = Slides::new();
            let slide = s.slide(0);
            let added = s.add_element(
                &slide,
                &[
                    ("kind", s.case("ElementKind", "ElementKind.text")),
                    ("x", Value::Int(100)),
                    ("y", Value::Int(100)),
                    ("w", Value::Int(500)),
                    ("h", Value::Int(160)),
                    ("font_size", Value::Opt(Some(Box::new(Value::Float(40.0))))),
                ],
            );
            let mut view = s.window();
            let mut stages = Vec::new();
            of_kind(view.tree(), "ui.Stage", &mut stages);
            let stage = stages
                .iter()
                .find(|stage| stage.props.get("name") == Some(&Value::text("Slide")))
                .expect("the editor shows the slide on a stage");
            assert_eq!(
                stage.props.get("canvas"),
                Some(&Value::List(vec![Value::Int(1280), Value::Int(720)])),
                "the stage is the slide's own size, so its words break as they will on the slide"
            );
            assert!(
                stage.props.contains_key("background"),
                "the stage is painted in the ground the slide stands on: {}",
                dump(view.tree())
            );
            let mut pins = Vec::new();
            of_kind(stage, "ui.StagePin", &mut pins);
            assert_eq!(
                pins.len(),
                s.elements(&slide).len(),
                "every element of the slide stands on the stage"
            );
            let pin = pins
                .iter()
                .find(|pin| pin.props.get("item") == Some(&Value::text(added.id_string())))
                .expect("the element just added stands on the stage");
            assert_eq!(
                pin.props.get("x"),
                Some(&Value::Int(100)),
                "a place stands at its own point on the page"
            );
            let mut rail = Vec::new();
            of_kind(view.tree(), "ui.Stage", &mut rail);
            assert!(
                rail.len() > 1,
                "the rail shows the slide as a picture of itself beside the stage"
            );
            // Presenting opens the presenter's view: the slide, the next one and its notes.
            let present = button_named(&view, "Present").key.clone();
            view.press(&present).unwrap();
            view.poll_patches().unwrap();
            let mut texts = Vec::new();
            of_kind(view.tree(), "ui.Text", &mut texts);
            assert!(
                texts
                    .iter()
                    .any(|text| text.props.get("value").and_then(Value::as_text)
                        == Some("Speaker notes")),
                "the presenter's view offers the speaker's notes: {}",
                dump(view.tree())
            );
        }

        phase a_picture_the_workspace_holds_goes_onto_a_slide;
        {
            let s = Slides::new();
            let device = Files::default();
            s.rt.set_blobs(device.clone());
            let slide = s.slide(0);
            let picture = device.keeping("logo.png", "image/png", LOGO);
            let url = picture.url();
            s.call_with(
                "add_picture",
                &[
                    ("s", Value::resource(&slide)),
                    ("file", Value::file(picture)),
                ],
            );
            let made = s.elements(&slide).pop().expect("the picture landed");
            assert_eq!(
                s.rt.read(&made, "kind").unwrap(),
                s.case("ElementKind", "ElementKind.image"),
                "a picture is an image element"
            );
            assert_eq!(
                s.rt.read(&made, "src").unwrap(),
                Value::text(&url),
                "it stands by the address the content store gave it"
            );

            // The window draws it as a picture, wherever the slide shows.
            let view = s.window();
            let mut images = Vec::new();
            of_kind(view.tree(), "ui.Image", &mut images);
            assert!(
                !images.is_empty(),
                "the slide's picture reaches the stage: {}",
                dump(view.tree())
            );
        }

        phase lists_written_in_a_box_survive_the_round_trip;
        {
            let s = Slides::new();
            s.rt.set_blobs(Files::default());
            let first = s.slide(0);
            s.call(
                "set_text",
                vec![
                    Value::resource(&s.deck),
                    Value::resource(&first),
                    Value::text("Packing"),
                    Value::text("- socks\n- maps"),
                ],
            );
            let body = s.rt.read(&s.elements(&first)[1], "body").unwrap();
            let Value::Rich(written) = &body else {
                panic!("a body is rich text: {body:?}");
            };
            assert_eq!(
                written
                    .blocks
                    .iter()
                    .filter(|block| block.kind == "list_item")
                    .count(),
                2,
                "the words are two list items: {body:?}"
            );

            // Written as a presentation file and read back, the list is still a list.
            let written = match s.call("export_pptx", vec![Value::resource(&s.deck)]) {
                InvokeOutcome::Done(Value::File(file)) => file,
                other => panic!("export_pptx answered {other:?}"),
            };
            s.call(
                "adopt",
                vec![Value::resource(&s.deck), Value::File(written)],
            );
            let body = s.rt.read(&s.elements(&s.slide(0))[1], "body").unwrap();
            let Value::Rich(back) = &body else {
                panic!("a body is rich text: {body:?}");
            };
            assert_eq!(
                back.blocks
                    .iter()
                    .filter(|block| block.kind == "list_item")
                    .count(),
                2,
                "both items come back as list items: {body:?}"
            );
            assert!(
                back.written_text().contains("socks") && back.written_text().contains("maps"),
                "and their words: {body:?}"
            );
        }

        phase the_presentation_clock_starts_holds_and_runs_on;
        {
            let s = Slides::new();
            s.call("begin_presenting", vec![Value::resource(&s.deck)]);
            assert!(
                matches!(
                    s.rt.read(&s.deck, "presenting_since").unwrap(),
                    Value::Opt(Some(_))
                ),
                "the clock starts when the presentation does"
            );
            assert_eq!(
                s.rt.read(&s.deck, "clock_paused").unwrap(),
                Value::Bool(false)
            );

            s.call("pause_clock", vec![Value::resource(&s.deck)]);
            assert_eq!(
                s.rt.read(&s.deck, "clock_paused").unwrap(),
                Value::Bool(true),
                "pausing holds the clock"
            );

            s.call("resume_clock", vec![Value::resource(&s.deck)]);
            assert_eq!(
                s.rt.read(&s.deck, "clock_paused").unwrap(),
                Value::Bool(false),
                "and running on releases it"
            );

            s.call("end_presenting", vec![Value::resource(&s.deck)]);
            assert!(
                matches!(
                    s.rt.read(&s.deck, "presenting_since").unwrap(),
                    Value::Opt(None)
                ),
                "the clock stops with the presentation"
            );
            assert_eq!(s.rt.read(&s.deck, "clock_held").unwrap(), Value::Int(0));
        }

        phase the_notes_editor_binds_the_slide_that_shows;
        {
            use tilolang_runtime::{BindTarget, Binding};

            let s = Slides::new();
            let shown = s.slide(0);
            let args = s.app.args(
                &s.rt,
                "set_notes",
                &[
                    ("s", Value::resource(&shown)),
                    (
                        "notes",
                        Value::Rich(tilolang_runtime::rich::RichValue::from_text("Say hello")),
                    ),
                ],
            );
            s.call("set_notes", args);

            let view = s.window();
            let mut editors = Vec::new();
            of_kind(view.tree(), "ui.BlockEditor", &mut editors);
            let notes = editors.iter().find(|node| {
                matches!(
                    &node.binding,
                    Some(Binding {
                        target: BindTarget::Field { target, .. },
                        ..
                    }) if target.id_string() == shown.id_string()
                )
            });
            assert!(
                notes.is_some(),
                "the notes editor edits the slide the window shows: {}",
                dump(view.tree())
            );
        }

        phase a_new_text_box_is_the_one_that_takes_the_keyboard;
        {
            use tilolang_runtime::{BindTarget, Binding};

            let s = Slides::new();
            let mut view = s.window();
            // The insert tool the deck's window draws: the deck calls its tools row inside the
            // shell's content part, and the anchor walk reaches it through the views the deck
            // calls, templates included.
            let insert = s.app.anchor("deck", "insert_text");
            assert!(matches!(
                view.press(&insert).unwrap(),
                InvokeOutcome::Done(_)
            ));
            view.poll_patches().unwrap();

            let elements = s.elements(&s.slide(0));
            let made = elements.last().expect("the press made a box");
            assert_eq!(
                view.view_state("chosen"),
                Some(Value::text(made.id_string())),
                "the box the press made is the chosen one"
            );
            assert_eq!(
                state_flag(&view, "editing"),
                Some(true),
                "and it is open for typing"
            );

            // The box it made is the editor the keyboard lands in: the editor the stage places on
            // the slide, bound to that box's words, asks for the keyboard as it is built.
            let mut editors = Vec::new();
            of_kind(view.tree(), "ui.BlockEditor", &mut editors);
            let editor = editors
                .iter()
                .find(|node| {
                    matches!(
                        &node.binding,
                        Some(Binding {
                            target: BindTarget::Field { target, .. },
                            ..
                        }) if target.id_string() == made.id_string()
                    )
                })
                .unwrap_or_else(|| panic!("the made box's editor: {}", dump(view.tree())));
            assert!(
                is_true(editor.props.get("focus")),
                "the box the press made takes the keyboard: {:?}",
                editor.props.get("focus")
            );
        }

        phase an_empty_box_opens_on_the_click_that_chooses_it;
        {
            use tilolang_runtime::{BindTarget, Binding};

            let s = Slides::new();
            let slide = s.slide(0);
            // A box already written on: the first click chooses it, and the next one aims at a word.
            let title = s.elements(&slide)[0].clone();
            s.call(
                "set_text",
                vec![
                    Value::resource(&s.deck),
                    Value::resource(&slide),
                    Value::text("A written title"),
                    Value::text(""),
                ],
            );
            // An empty one, which a person means to write in: it takes the click that chooses it.
            let empty = s.add_element(
                &slide,
                &[
                    ("kind", s.case("ElementKind", "ElementKind.text")),
                    ("x", Value::Int(120)),
                    ("y", Value::Int(420)),
                ],
            );
            let mut view = s.window();
            let stage = {
                let mut stages = Vec::new();
                of_kind(view.tree(), "ui.Stage", &mut stages);
                stages
                    .iter()
                    .find(|node| node.props.get("name") == Some(&Value::text("Slide")))
                    .unwrap_or_else(|| panic!("the slide's stage: {}", dump(view.tree())))
                    .key
                    .clone()
            };
            // The stage's select carries the place's item and the page point it was pressed at,
            // as the parts the event declares.
            let chosen_at = Value::List(vec![
                Value::text(empty.id_string()),
                Value::List(vec![Value::Int(120), Value::Int(420)]),
            ]);
            view.fire_with(&stage, "select", Some(&chosen_at)).unwrap();
            view.poll_patches().unwrap();
            assert_eq!(
                state_flag(&view, "editing"),
                Some(true),
                "the click that chose the empty box opened it for typing"
            );

            // The box's editor, the one the stage places on the slide, asks for the keyboard.
            let mut editors = Vec::new();
            of_kind(view.tree(), "ui.BlockEditor", &mut editors);
            let editor = editors
                .iter()
                .find(|node| {
                    matches!(
                        &node.binding,
                        Some(Binding {
                            target: BindTarget::Field { target, .. },
                            ..
                        }) if target.id_string() == empty.id_string()
                    )
                })
                .unwrap_or_else(|| panic!("the empty box's editor: {}", dump(view.tree())));
            assert!(
                is_true(editor.props.get("focus")),
                "the empty box takes the keyboard on the same click: {:?}",
                editor.props.get("focus")
            );

            // A box with words is only chosen by the first click: the person aims at a word with
            // the next one, or with Enter.
            let chosen_at = Value::List(vec![
                Value::text(title.id_string()),
                Value::List(vec![Value::Int(96), Value::Int(110)]),
            ]);
            view.fire_with(&stage, "select", Some(&chosen_at)).unwrap();
            view.poll_patches().unwrap();
            assert_eq!(
                state_flag(&view, "editing"),
                Some(false),
                "a box that has words waits for the click after the one that chose it"
            );
        }
    }

    tilo_test_env::scenario! {
        fn e2e_slides_2;

        phase add_element_refuses_what_it_cannot_make;
        {
            let s = Slides::new();
            let slide = s.slide(0);
            let before = s.elements(&slide).len();
            let some = |value: Value| Value::Opt(Some(Box::new(value)));
            let text = s.case("ElementKind", "ElementKind.text");
            let image = s.case("ElementKind", "ElementKind.image");

            let why = s.refused(
                "add_element",
                &[("s", Value::resource(&slide)), ("kind", image.clone())],
            );
            assert!(why.contains("A picture needs its source"), "{why}");

            let why = s.refused(
                "add_element",
                &[
                    ("s", Value::resource(&slide)),
                    ("kind", image),
                    (
                        "text",
                        some(Value::Rich(tilolang_runtime::rich::RichValue::from_text(
                            "words",
                        ))),
                    ),
                ],
            );
            assert!(why.contains("Only text takes words"), "{why}");

            let why = s.refused(
                "add_element",
                &[
                    ("s", Value::resource(&slide)),
                    ("kind", text),
                    ("src", some(Value::text("tilo-blob://abc"))),
                ],
            );
            assert!(why.contains("Only a picture takes a source"), "{why}");

            assert_eq!(
                s.elements(&slide).len(),
                before,
                "a refused add makes nothing"
            );
        }

        phase deleting_an_element_is_one_change_and_lands_at_once;
        {
            let s = Slides::new();
            let slide = s.slide(0);
            let held = s.elements(&slide).len();
            let made = s.add_element(
                &slide,
                &[("kind", s.case("ElementKind", "ElementKind.rect"))],
            );
            assert_eq!(s.elements(&slide).len(), held + 1);
            let before = s.changes();

            s.call(
                "delete_element",
                vec![Value::resource(&slide), Value::resource(&made)],
            );
            assert_eq!(s.elements(&slide).len(), held, "the deletion lands at once");

            // Every change the deletion made is one invocation: one step for a person to undo.
            let made = &s.changes()[before.len()..];
            assert!(!made.is_empty(), "the deletion changed the deck");
            let invocation = made[0].invocation.clone();
            assert!(invocation.is_some(), "the deletion is a run of its own");
            assert!(
                made.iter().all(|note| note.invocation == invocation),
                "the deletion is one step: {made:?}"
            );
        }

        phase the_last_slide_cannot_be_deleted;
        {
            let s = Slides::new();
            let only = s.slide(0);
            let why = s.refused(
                "delete_slide",
                &[
                    ("d", Value::resource(&s.deck)),
                    ("s", Value::resource(&only)),
                ],
            );
            assert!(why.contains("A deck keeps at least one slide"), "{why}");
            assert_eq!(s.slides().len(), 1, "a deck keeps its one slide");
        }

        phase a_script_renames_the_deck_through_the_title_edit_the_bar_uses;
        {
            let s = Slides::new();
            let before = s.changes();
            let args = s.app.args(
                &s.rt,
                "set_title",
                &[
                    ("d", Value::resource(&s.deck)),
                    ("title", Value::text("Q3 review")),
                ],
            );
            s.call("set_title", args);
            assert_eq!(
                s.rt.read(&s.deck, "title").unwrap(),
                Value::text("Q3 review")
            );

            let made = &s.changes()[before.len()..];
            assert_eq!(made.len(), 1, "a rename is one change: {made:?}");
            assert_eq!(
                made[0].action,
                s.app.action("set_title"),
                "the change is the action a script and the bar alike call"
            );

            let view = s.window();
            let mut shells = Vec::new();
            of_kind(view.tree(), "ui.NavShell", &mut shells);
            assert!(
                shells
                    .iter()
                    .any(|node| node.props.get("title") == Some(&Value::text("Q3 review"))),
                "the bar names the deck by its new title: {}",
                dump(view.tree())
            );
        }

        phase every_change_reads_as_a_sentence_to_an_agent;
        {
            let s = Slides::new();
            let did = |name: &str| {
                s.app
                    .meta()
                    .actions
                    .iter()
                    .find(|action| action.name == name)
                    .unwrap_or_else(|| panic!("no action {name}"))
                    .did
                    .clone()
            };
            for (name, sentence) in [
                ("add_slide", "added a slide"),
                ("add_slides", "added slides from an outline"),
                ("duplicate_slide", "duplicated a slide"),
                ("delete_slide", "deleted a slide"),
                ("move_slide", "moved a slide"),
                ("set_text", "set the slide's words"),
                ("add_element", "added an object"),
                ("insert_element", "pasted an object"),
                ("delete_element", "deleted an object"),
                ("bring_to_front", "brought an object to the front"),
                ("send_to_back", "sent an object to the back"),
                ("move_element", "moved an object"),
                ("resize_element", "resized an object"),
                ("set_style", "restyled an object"),
                ("set_layout", "changed the slide's layout"),
                ("set_background", "changed the slide's background"),
                ("set_palette", "changed the deck's theme"),
                ("set_look", "changed the deck's look"),
                ("set_title", "renamed the deck"),
                ("set_notes", "wrote the speaker notes"),
                ("add_picture", "inserted a picture"),
                ("open_presentation", "opened a presentation"),
                ("adopt", "opened a presentation"),
                ("begin_presenting", "started the presentation"),
            ] {
                assert_eq!(
                    did(name).as_deref(),
                    Some(sentence),
                    "history reads `{name}` as a sentence an agent and a person both read"
                );
            }
            // A read names no change: it has nothing to say.
            assert_eq!(did("read_deck"), None, "a read declares no change");
        }

        phase the_help_sheet_is_a_dialog_that_answers_its_own_dismiss;
        {
            let s = Slides::new();
            let mut view = s.window();
            view.set_view_state("help", Value::Bool(true));
            view.poll_patches().unwrap();

            let mut dialogs = Vec::new();
            of_kind(view.tree(), "ui.ModalDialog", &mut dialogs);
            let dialog = *dialogs
                .first()
                .unwrap_or_else(|| panic!("the keyboard reference: {}", dump(view.tree())));
            assert!(
                matches!(dialog.props.get("open"), Some(Value::Bool(true))),
                "the reference is open over the editor: {:?}",
                dialog.props
            );
            assert!(
                dialog.events.contains_key("dismiss"),
                "the dialog takes the Escape the reference lists: {:?}",
                dialog.events.keys()
            );
            view.fire(&dialog.key, "dismiss").unwrap();
            view.poll_patches().unwrap();
            assert_eq!(
                state_flag(&view, "help"),
                Some(false),
                "dismissing the dialog closes the reference"
            );
        }

        phase a_compact_window_shows_the_speakers_notes_under_the_slide;
        {
            use tilolang_runtime::{BindTarget, Binding};

            let s = Slides::new();
            let shown = s.slide(0);
            let args = s.app.args(
                &s.rt,
                "set_notes",
                &[
                    ("s", Value::resource(&shown)),
                    (
                        "notes",
                        Value::Rich(tilolang_runtime::rich::RichValue::from_text("Say hello")),
                    ),
                ],
            );
            s.call("set_notes", args);
            let notes_editors = |view: &ViewInstance| {
                let mut editors = Vec::new();
                of_kind(view.tree(), "ui.BlockEditor", &mut editors);
                editors
                    .iter()
                    .filter(|node| {
                        matches!(
                            &node.binding,
                            Some(Binding {
                                target: BindTarget::Field { target, .. },
                                ..
                            }) if target.id_string() == shown.id_string()
                        )
                    })
                    .count()
            };

            let mut view = s.window();
            assert_eq!(
                notes_editors(&view),
                1,
                "a wide window keeps the notes in the inspector alone"
            );
            // The compact width is the shell's own: just under its boundary the notes stand under
            // the slide too, and just over it they are the inspector's alone.
            assert!(
                view.set_space("", Space::from_rem(29.0, 40.0)),
                "the window narrowed to under the shell's compact width"
            );
            view.poll_patches().unwrap();
            assert_eq!(
                notes_editors(&view),
                1,
                "under the shell's compact width the notes stand under the slide"
            );
            // There the properties are a drawer over the slide: the window keeps the slide whole
            // until the person pulls them in, and the columns' own state stays as it was.
            assert_eq!(
                prop_flag(nav_shell(&view), "inspector_open"),
                Some(false),
                "a narrow window opens with no drawer over the slide"
            );
            let toggle = button_named(&view, "Properties").key.clone();
            view.press(&toggle).unwrap();
            view.poll_patches().unwrap();
            assert_eq!(
                prop_flag(nav_shell(&view), "inspector_open"),
                Some(true),
                "the button pulls the properties in over the slide"
            );
            assert_eq!(
                notes_editors(&view),
                2,
                "and the drawer holds the notes too"
            );
            assert_eq!(
                state_flag(&view, "properties_drawer"),
                Some(true),
                "the drawer keeps its own state, beside the docked column's"
            );
            assert!(
                view.set_space("", Space::from_rem(31.0, 40.0)),
                "the window widened past it"
            );
            view.poll_patches().unwrap();
            assert_eq!(
                notes_editors(&view),
                1,
                "over it the inspector's notes serve alone"
            );
        }

        phase the_slide_list_toggle_opens_and_closes_the_rail;
        {
            let s = Slides::new();
            let mut view = s.window();
            let shell = nav_shell(&view);
            assert_eq!(
                shell.props.get("sidebar_collapse"),
                Some(&Value::text("drawer")),
                "a narrow window lays the rail over the slide as a drawer"
            );
            assert_eq!(
                prop_flag(shell, "sidebar_open"),
                Some(true),
                "the rail is open as the window opens"
            );

            let toggle = button_named(&view, "Slide list").key.clone();
            view.press(&toggle).unwrap();
            view.poll_patches().unwrap();
            assert_eq!(
                state_flag(&view, "rail_open"),
                Some(false),
                "the button hides the rail"
            );
            assert_eq!(
                prop_flag(nav_shell(&view), "sidebar_open"),
                Some(false),
                "the shell closes the rail it was asked to"
            );

            view.press(&toggle).unwrap();
            view.poll_patches().unwrap();
            assert_eq!(
                state_flag(&view, "rail_open"),
                Some(true),
                "and shows it again"
            );
            assert_eq!(
                prop_flag(nav_shell(&view), "sidebar_open"),
                Some(true),
                "the shell shows the rail again"
            );
        }

        phase the_properties_toggle_opens_and_closes_the_inspector_drawer;
        {
            let s = Slides::new();
            let mut view = s.window();
            let shell = nav_shell(&view);
            assert_eq!(
                shell.props.get("inspector_collapse"),
                Some(&Value::text("drawer")),
                "a narrow window lays the properties over the slide, from its trailing edge"
            );
            assert_eq!(
                prop_flag(shell, "inspector_open"),
                Some(true),
                "the properties are open as the window opens"
            );

            let toggle = button_named(&view, "Properties").key.clone();
            view.press(&toggle).unwrap();
            view.poll_patches().unwrap();
            assert_eq!(
                state_flag(&view, "properties"),
                Some(false),
                "the button hides the properties"
            );
            assert_eq!(
                prop_flag(nav_shell(&view), "inspector_open"),
                Some(false),
                "the shell closes the drawer it was asked to"
            );

            view.press(&toggle).unwrap();
            view.poll_patches().unwrap();
            assert_eq!(
                state_flag(&view, "properties"),
                Some(true),
                "and shows them again"
            );
            assert_eq!(
                prop_flag(nav_shell(&view), "inspector_open"),
                Some(true),
                "the shell opens the drawer again"
            );
        }

        phase the_notes_follow_the_slide_the_deck_shows_and_never_a_deleted_one;
        {
            let s = Slides::new();
            // Two slides someone made: the deck's emptied starter gives way to the first, so a ref
            // kept to it names a slide that is no longer in the deck.
            let first = returned_ref(s.call_with(
                "add_slide",
                &[
                    ("d", Value::resource(&s.deck)),
                    ("title", Value::text("First")),
                ],
            ));
            let second = returned_ref(s.call_with(
                "add_slide",
                &[
                    ("d", Value::resource(&s.deck)),
                    ("title", Value::text("Second")),
                ],
            ));
            let write = |slide: &ResourceRef, words: &str| {
                let args = s.app.args(
                    &s.rt,
                    "set_notes",
                    &[
                        ("s", Value::resource(slide)),
                        (
                            "notes",
                            Value::Rich(tilolang_runtime::rich::RichValue::from_text(words)),
                        ),
                    ],
                );
                s.call("set_notes", args);
            };
            write(&first, "the first slide's words");
            write(&second, "the second slide's words");

            let mut view = s.window();
            view.set_view_state("current", Value::text(second.id_string()));
            view.poll_patches().unwrap();
            assert_eq!(
                notes_binders(&view, &second),
                1,
                "the notes editor binds the slide the deck shows: {}",
                dump(view.tree())
            );
            assert_eq!(notes_binders(&view, &first), 0);

            // The shown slide goes, as the rail's Delete takes it: the deck lands on the slide it
            // still holds, and its notes are the ones the editor binds. Nothing edits the gone
            // slide's notes any more.
            s.call(
                "delete_slide",
                vec![Value::resource(&s.deck), Value::resource(&second)],
            );
            view.poll_patches().unwrap();
            assert_eq!(
                notes_binders(&view, &second),
                0,
                "the notes of a deleted slide close: {}",
                dump(view.tree())
            );
            assert_eq!(
                notes_binders(&view, &first),
                1,
                "the notes editor follows the slide that is shown now"
            );
        }

        phase a_slide_change_rebinds_the_notes_and_the_other_slides_words_stay;
        {
            let s = Slides::new();
            // Two slides someone made: the first add replaces the deck's emptied starter.
            let first = returned_ref(s.call_with(
                "add_slide",
                &[
                    ("d", Value::resource(&s.deck)),
                    ("title", Value::text("First")),
                ],
            ));
            let second = returned_ref(s.call_with(
                "add_slide",
                &[
                    ("d", Value::resource(&s.deck)),
                    ("title", Value::text("Second")),
                ],
            ));
            let mut view = s.window();
            assert_eq!(notes_binders(&view, &first), 1);
            assert_eq!(notes_binders(&view, &second), 0);

            view.set_view_state("current", Value::text(second.id_string()));
            view.poll_patches().unwrap();
            assert_eq!(
                notes_binders(&view, &second),
                1,
                "a slide change moves the notes editor to the new slide"
            );
            assert_eq!(notes_binders(&view, &first), 0);

            // Writing the notes the window shows lands on the slide it shows, and the slide that
            // was left keeps its words.
            let args = s.app.args(
                &s.rt,
                "set_notes",
                &[
                    ("s", Value::resource(&second)),
                    (
                        "notes",
                        Value::Rich(tilolang_runtime::rich::RichValue::from_text("new words")),
                    ),
                ],
            );
            s.call("set_notes", args);
            let read = |slide: &ResourceRef| match s.rt.read(slide, "notes").unwrap() {
                Value::Rich(rich) => rich.written_text(),
                other => panic!("notes read as {other:?}"),
            };
            assert_eq!(read(&second), "new words");
            assert_eq!(read(&first), "", "the slide left behind keeps its words");
        }

        phase a_file_that_does_not_open_says_why_and_the_window_holds_it;
        {
            let s = Slides::new();
            let device = Files::default();
            s.rt.set_blobs(device.clone());
            let slides_before = s.slides().len();
            let broken = Value::file(device.keeping(
                "notes.pptx",
                "application/vnd.openxmlformats-officedocument.presentationml.presentation",
                b"not a presentation at all",
            ));
            s.call("adopt", vec![Value::resource(&s.deck), broken]);
            let notice = match s.rt.read(&s.deck, "notice").unwrap() {
                Value::Text(notice) => notice,
                other => panic!("the notice reads as {other:?}"),
            };
            assert!(
                !notice.is_empty(),
                "a file that did not open says why it did not"
            );
            assert_eq!(
                s.slides().len(),
                slides_before,
                "a file that did not open leaves the deck as it was"
            );
            let view = s.window();
            let mut banners = Vec::new();
            of_kind(view.tree(), "ui.Banner", &mut banners);
            assert_eq!(banners.len(), 1, "the window holds one message");
            let shown = Value::Text(notice);
            assert_eq!(
                banners[0].props.get("title"),
                Some(&shown),
                "the message is the one the deck holds"
            );
            s.call("clear_notice", vec![Value::resource(&s.deck)]);
            assert_eq!(
                s.rt.read(&s.deck, "notice").unwrap(),
                Value::text(""),
                "closing the message puts it away"
            );
            let view = s.window();
            let mut banners = Vec::new();
            of_kind(view.tree(), "ui.Banner", &mut banners);
            assert!(banners.is_empty(), "the window says nothing now");
        }

        phase an_export_refuses_a_deck_too_large_to_carry;
        {
            let s = Slides::new();
            let slide = s.slide(0);
            // A deck is inside the bounds a presentation file carries until its words pass two
            // million characters.
            let huge = "x".repeat(2_000_001);
            let args = s.app.args(
                &s.rt,
                "set_notes",
                &[
                    ("s", Value::resource(&slide)),
                    (
                        "notes",
                        Value::Rich(tilolang_runtime::rich::RichValue::from_text(&huge)),
                    ),
                ],
            );
            s.call("set_notes", args);
            for action in ["export_pptx", "export_odp"] {
                let refused = s.refused(action, &[("d", Value::resource(&s.deck))]);
                assert!(
                    refused.contains("too large to export"),
                    "{action} says the deck is too large: {refused}"
                );
            }
            // The deck inside the bounds writes its file.
            let small = Slides::new();
            small.rt.set_blobs(Files::default());
            match small.call("export_pptx", vec![Value::resource(&small.deck)]) {
                InvokeOutcome::Done(Value::File(file)) => assert_eq!(file.name, "Untitled.pptx"),
                other => panic!("a deck inside the bounds exports: {other:?}"),
            }
        }

        phase a_file_that_is_not_a_picture_is_refused;
        {
            let s = Slides::new();
            let device = Files::default();
            s.rt.set_blobs(device.clone());
            let slide = s.slide(0);
            let elements = s.elements(&slide).len();
            let words = Value::file(device.keeping("notes.txt", "text/plain", b"just words"));
            let refused = s.refused(
                "add_picture",
                &[("s", Value::resource(&slide)), ("file", words)],
            );
            assert!(
                refused.contains("not a picture"),
                "a file that is no picture says so: {refused}"
            );
            assert_eq!(
                s.elements(&slide).len(),
                elements,
                "nothing stands on the slide"
            );
        }

        phase an_open_says_what_went_wrong_in_its_own_words;
        {
            let s = Slides::new();
            let device = Files::default();
            s.rt.set_blobs(device.clone());
            let broken = Value::file(device.keeping(
                "notes.pptx",
                "application/vnd.openxmlformats-officedocument.presentationml.presentation",
                b"not a presentation at all",
            ));
            s.call("adopt", vec![Value::resource(&s.deck), broken]);
            let notice = match s.rt.read(&s.deck, "notice").unwrap() {
                Value::Text(notice) => notice,
                other => panic!("the notice reads as {other:?}"),
            };
            assert!(
                notice.contains("notes.pptx") && notice.contains("is not a presentation"),
                "a file that does not read as a presentation names itself: {notice}"
            );
            // A file that opens leaves nothing to say.
            let good = match s.call("export_pptx", vec![Value::resource(&s.deck)]) {
                InvokeOutcome::Done(Value::File(file)) => file,
                other => panic!("the deck exports: {other:?}"),
            };
            s.call("adopt", vec![Value::resource(&s.deck), Value::File(good)]);
            assert_eq!(
                s.rt.read(&s.deck, "notice").unwrap(),
                Value::text(""),
                "a presentation that opened says nothing"
            );
        }

        phase a_rails_row_carries_its_commands;
        {
            let s = Slides::new();
            s.call_with(
                "add_slide",
                &[
                    ("d", Value::resource(&s.deck)),
                    ("title", Value::text("One")),
                ],
            );
            s.call_with(
                "add_slide",
                &[
                    ("d", Value::resource(&s.deck)),
                    ("title", Value::text("Two")),
                ],
            );
            let view = s.window();
            let mut items = Vec::new();
            of_kind(view.tree(), "ui.MenuItem", &mut items);
            let labels: Vec<String> = items
                .iter()
                .filter_map(|node| match node.props.get("label") {
                    Some(Value::Text(label)) => Some(label.clone()),
                    _ => None,
                })
                .collect();
            for wanted in [
                "Open",
                "Duplicate",
                "Move the slide up",
                "Move the slide down",
                "Delete",
            ] {
                assert!(
                    labels.iter().any(|label| label == wanted),
                    "a rail row offers `{wanted}`: {labels:?}"
                );
            }
        }
    }
}

#[cfg(test)]
mod slides_search {
    //! A search scoped to a deck finds its slides, their speaker notes and their text boxes, and
    //! choosing one opens the deck on the slide it found, the notes editor bound to that slide.

    use std::rc::Rc;
    use std::sync::Arc;

    use crate::window_reads::reveals;
    use crate::window_reads::sent;
    use tilo_desktop_search::indexed::IndexedContent;
    use tilo_desktop_search::model::{OPEN_ANCHOR, Source as _, Target};
    use tilo_render_protocol::patch::local::{End, pair};
    use tilo_resource::search_index::{IndexState, Publisher};
    use tilo_workspace_search::{AppContentIndex, IndexSearch};
    use tilolang_runtime::value::{ResourceRef, Value};
    use tilolang_runtime::{Actor, InvokeOutcome};
    use tilolang_tilo::OpenEffect;
    use tilolang_tilo::background::Waker;
    use tilolang_tilo::host::{Host, RootView};
    use tilolang_tilo::instance::{Config, Instance, Mode, Platform};
    use tilolang_tilo::runtime::NameHost;
    use tilolang_tilo::runtime::ids::MemberId;

    const SLIDES: (&str, &str) = (
        include_str!("../../../../apps/tl/slides/app.tl"),
        include_str!("../../../../apps/tl/slides/app.ids"),
    );
    const APP: &str = "so.tilo.slides";
    const WORKSPACE: &str = "workspace";
    const OUTLINE: &str = r#"[
  {"title": "The route", "body": "Lunch is at the harbour."},
  {"title": "Budget", "notes": "Bread and milk.\n\nThe budget is for bread."}
]"#;

    struct Slides;

    impl Platform for Slides {
        fn load(&self, host: &Host) -> u64 {
            host.load_builtin(SLIDES.0, SLIDES.1).unwrap();
            0
        }

        fn phrase(&self, id: &str, _args: &[(String, String)]) -> String {
            id.to_owned()
        }

        fn now(&self) -> String {
            "2026-11-23T09:00:00Z".to_owned()
        }

        fn waker(&self) -> Waker {
            Arc::new(|| {})
        }
    }

    struct Alone;

    impl NameHost for Alone {
        fn name(&self, who: &Actor) -> String {
            who.id().to_owned()
        }
    }

    /// Ada's Slides window, and the window's end of what it sends.
    fn window() -> (Instance, End) {
        let (app_end, window_end) = pair();
        let mut instance = Instance::new(
            Config {
                app: APP.to_owned(),
                me: "ada".into(),
                mode: Mode::Live,
                device: None,
                store: tilolang_tilo::resources::ResourceStore::in_memory(),
                root: RootView::default(),
                sink: Some(Box::new(tilolang_tilo::runtime::MemorySink::new())),
                link_home: None,
            },
            Rc::new(Slides),
            Rc::new(Alone),
            Box::new(app_end),
        );
        instance.sync();
        (instance, window_end)
    }

    /// What a slides action answered, run by Ada.
    fn call(host: &Host, action: &str, args: Vec<Value>) -> Value {
        let id = host
            .package(APP)
            .expect("the slides package")
            .meta
            .actions
            .iter()
            .find(|held| held.name == action)
            .unwrap_or_else(|| panic!("the action `{action}`"))
            .id
            .clone();
        let ada = Actor::from(MemberId::person("ada"));
        match host.runtime().invoke_action(&ada, (id.as_str(), args)) {
            Ok(InvokeOutcome::Done(value)) => value,
            other => panic!("`{action}` answered {other:?}"),
        }
    }

    /// The resource the window's editor of the `field` of a resource is bound to, as the tree it
    /// was sent holds it: the published id of each slide whose notes an editor edits.
    fn notes_bound_to(host: &Host, tree: &tilolang_runtime::UiNode) -> Vec<String> {
        let field = host
            .package(APP)
            .expect("the slides package")
            .meta
            .types
            .iter()
            .find(|declared| declared.name == "Slide")
            .expect("the Slide type")
            .fields
            .iter()
            .find(|field| field.name == "notes")
            .expect("a slide's notes field")
            .id
            .clone();
        let mut out = Vec::new();
        let mut pending = vec![tree];
        while let Some(node) = pending.pop() {
            if let Some((target, name)) = node.binding.as_ref().and_then(|binding| binding.field())
                && *name == field
            {
                out.push(tilolang_tilo::naming::resource_id(APP, &target.id_string()));
            }
            pending.extend(&node.children);
        }
        out
    }

    /// The deck Ada's window shows, and the slides it holds after the outline's two.
    fn deck(host: &Host) -> (ResourceRef, Vec<ResourceRef>) {
        let deck = host.root_of(APP).expect("the deck");
        call(
            host,
            "add_slides",
            vec![Value::resource(&deck), Value::text(OUTLINE), Value::none()],
        );
        let slides = match host
            .runtime()
            .read(&deck, "slides")
            .expect("the deck's slides")
        {
            Value::List(items) => items
                .into_iter()
                .filter_map(|item| match item {
                    Value::Ref(held) => Some((*held.target).clone()),
                    _ => None,
                })
                .collect(),
            other => panic!("a deck's slides are a list: {other:?}"),
        };
        (deck, slides)
    }

    /// The slide of `slides` whose speaker notes say `words`.
    fn slide_saying(host: &Host, slides: &[ResourceRef], words: &str) -> ResourceRef {
        slides
            .iter()
            .find(|slide| match host.runtime().read(slide, "notes") {
                Ok(Value::Rich(rich)) => rich.written_text().contains(words),
                _ => false,
            })
            .cloned()
            .unwrap_or_else(|| panic!("a slide whose notes say {words}"))
    }

    /// The box of `slide` whose words say `words`, by its id.
    fn box_saying(host: &Host, slide: &ResourceRef, words: &str) -> String {
        match host
            .runtime()
            .read(slide, "elements")
            .expect("the slide's elements")
        {
            Value::List(items) => items.into_iter().find_map(|item| match item {
                Value::Ref(element) => match host.runtime().read(&element.target, "body") {
                    Ok(Value::Rich(rich)) if rich.written_text().contains(words) => {
                        Some(element.target.id_string())
                    }
                    _ => None,
                },
                _ => None,
            }),
            other => panic!("a slide's elements are a list: {other:?}"),
        }
        .unwrap_or_else(|| panic!("a box saying {words}"))
    }

    /// The box the window's stage has chosen, as the stage was sent: the element its `chosen` prop
    /// names.
    fn chosen_box(tree: &tilolang_runtime::UiNode) -> Option<String> {
        fn text(value: &Value) -> Option<&str> {
            match value {
                Value::Text(text) => Some(text.as_str()),
                Value::Opt(Some(inner)) => text(inner),
                _ => None,
            }
        }
        let mut pending = vec![tree];
        while let Some(node) = pending.pop() {
            if node.kind == "ui.Stage" && node.props.get("name").and_then(text) == Some("Slide") {
                return node.props.get("chosen").and_then(text).map(str::to_owned);
            }
            pending.extend(&node.children);
        }
        None
    }

    /// The slide of `slides` that holds a text box saying `words`.
    fn slide_holding(host: &Host, slides: &[ResourceRef], words: &str) -> ResourceRef {
        slides
            .iter()
            .find(|slide| match host.runtime().read(slide, "elements") {
                Ok(Value::List(items)) => items.iter().any(|item| match item {
                    Value::Ref(element) => match host.runtime().read(&element.target, "body") {
                        Ok(Value::Rich(rich)) => rich.written_text().contains(words),
                        _ => false,
                    },
                    _ => false,
                }),
                _ => false,
            })
            .cloned()
            .unwrap_or_else(|| panic!("a slide holding a text box saying {words}"))
    }

    /// What system search lists for `needle` of what `host` publishes to the session's index, kept
    /// and searched as the session does, narrowed to the deck a window's search button scopes to.
    fn search(host: &Host, needle: &str, deck: &ResourceRef) -> Vec<tilo_desktop_search::Hit> {
        let index = AppContentIndex::in_memory();
        let published = tilolang_tilo::search::publish_whole(
            Publisher::default(),
            IndexState {
                generation: 1,
                secrets_unlocked: None,
            },
            tilolang_tilo::search::whole(host),
        );
        for delta in &published.deltas {
            index
                .publish(WORKSPACE, APP, "deck", delta)
                .expect("the index takes what the window publishes");
        }
        let search = IndexSearch::new(
            Arc::new(index),
            tilo_workspace_search::deciding(|_, _| true),
        );
        let content = IndexedContent::new(
            Arc::new(search),
            tilo_actions::remote::Caller::local_person("ada"),
            str::to_owned,
            "ada",
            Arc::new(|| {}),
        );
        let scope = tilolang_tilo::naming::resource_id(APP, &deck.id_string());
        content.for_app(APP, Some(scope)).query(needle)
    }

    /// The anchor a hit opens, and the place its row stands.
    fn anchor_of(hit: &tilo_desktop_search::Hit) -> String {
        let Target::Invoke(open) = &hit.target else {
            panic!("a hit opens its deck: {:?}", hit.target);
        };
        assert_eq!(open.address.action, "open");
        open.arguments
            .get(OPEN_ANCHOR.name.as_ref())
            .and_then(serde_json::Value::as_str)
            .expect("the row names what it opens")
            .to_owned()
    }

    /// What the window was told to show in the settle after `anchor` was opened.
    fn open(window: &mut Instance, window_end: &mut End, anchor: &str) -> Vec<String> {
        window.open_requests().borrow_mut().push(OpenEffect::Open {
            anchor: anchor.to_owned(),
        });
        let mut asked = Vec::new();
        for _ in 0..4 {
            window.update();
            window.sync();
            asked.extend(reveals(&sent(window_end)));
            if !asked.is_empty() {
                break;
            }
        }
        asked
    }

    #[test]
    fn a_search_inside_one_deck_finds_its_slides_and_opens_the_one_chosen() {
        let (mut window, mut window_end) = window();
        let host = window.host().expect("the window opened");
        let (deck, slides) = deck(&host);
        window.update();
        window.sync();
        sent(&mut window_end);
        let budget = slide_saying(&host, &slides, "budget");

        // The speaker notes' paragraph is a row of its own, anchored at the slide it is on.
        let hits = search(&host, "budget", &deck);
        let paragraph = hits
            .iter()
            .find(|hit| hit.title == "The budget is for bread.")
            .unwrap_or_else(|| panic!("the note's paragraph is a row: {hits:#?}"));
        let anchor = anchor_of(paragraph);
        assert!(
            anchor.contains('#'),
            "the hit is anchored at the paragraph, not the slide: {anchor}"
        );
        assert!(
            !hits.iter().any(|hit| hit.title.contains("harbour")),
            "a text box of another slide is not this sentence: {hits:#?}"
        );

        // Choosing it opens the deck on the slide the paragraph is on, the notes editor bound to
        // that slide's notes, showing the paragraph.
        let told = open(&mut window, &mut window_end, &anchor);
        let notes = match host.runtime().read(&budget, "notes").expect("the notes") {
            Value::Rich(rich) => rich,
            other => panic!("a slide's notes are rich text: {other:?}"),
        };
        let place = notes
            .blocks
            .iter()
            .position(|block| block.text.contains("budget"))
            .expect("the paragraph is in the notes");
        assert_eq!(
            told,
            [format!("¶{place}:1")],
            "the notes editor shows the paragraph the hit named"
        );
        let budget_id = tilolang_tilo::naming::resource_id(APP, &budget.id_string());
        assert_eq!(
            notes_bound_to(&host, &window.root_tree().expect("the window's tree")),
            [budget_id],
            "the notes editor is bound to the slide the hit opened, not the one shown before"
        );
    }

    #[test]
    fn a_text_box_is_found_and_opening_it_shows_its_slide() {
        let (mut window, mut window_end) = window();
        let host = window.host().expect("the window opened");
        let (deck, slides) = deck(&host);
        window.update();
        window.sync();
        sent(&mut window_end);
        let route = slide_holding(&host, &slides, "harbour");

        let hits = search(&host, "harbour", &deck);
        let element = hits
            .iter()
            .find(|hit| hit.title == "Lunch is at the harbour.")
            .unwrap_or_else(|| panic!("the text box is a row: {hits:#?}"));
        let anchor = anchor_of(element);
        assert!(
            !anchor.contains('#'),
            "the hit is anchored at the text box itself: {anchor}"
        );

        open(&mut window, &mut window_end, &anchor);
        let tree = window.root_tree().expect("the window's tree");
        let route_id = tilolang_tilo::naming::resource_id(APP, &route.id_string());
        assert_eq!(
            notes_bound_to(&host, &tree),
            [route_id],
            "opening the text box shows the slide it stands on"
        );
        let box_id = box_saying(&host, &route, "harbour");
        assert_eq!(
            chosen_box(&tree).as_deref(),
            Some(box_id.as_str()),
            "and the box the hit named is the chosen one, not just its slide"
        );
    }
}
