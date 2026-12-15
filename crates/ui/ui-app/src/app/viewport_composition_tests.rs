use super::*;
use crate::widget::Button;
use std::cell::Cell;
use std::rc::Rc;
use tilo_ui_base::widget::Element;
use tilo_ui_base::widget::TaffyTreeExt;

/// Legacy composition deliberately does not report its breakpoint changes.
struct ResponsiveRoot {
    rect: KurboRect,
    children: Vec<Element>,
    nodes: Vec<NodeId>,
    builds: Rc<Cell<usize>>,
    editing: bool,
    trap: bool,
    modal_on_narrow: bool,
    default_on_narrow: bool,
    native_calls: Option<Rc<std::cell::RefCell<Vec<NativeCall>>>>,
    scroll: Rc<Cell<(f32, f32)>>,
    oscillate: Rc<Cell<bool>>,
    paints: Rc<Cell<usize>>,
}
fn body_editor(path: Vec<tilo_ui_base::presence::PathSegment>, id: &str) -> Element {
    Box::new(crate::testing::OwnedText::new(
        "body",
        crate::widget::TextInput::new(path).with_id(id),
    ))
}
impl ResponsiveRoot {
    fn new(builds: Rc<Cell<usize>>) -> Self {
        Self {
            rect: KurboRect::ZERO,
            children: vec![],
            nodes: vec![].into(),
            builds,
            editing: false,
            trap: false,
            modal_on_narrow: false,
            default_on_narrow: false,
            native_calls: None,
            scroll: Rc::new(Cell::new((0.0, 120.0))),
            oscillate: Rc::default(),
            paints: Rc::default(),
        }
    }
}
impl Widget for ResponsiveRoot {
    fn name(&self) -> &'static str {
        "ResponsiveRoot"
    }
    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        for (child, node) in self.children.iter_mut().zip(&self.nodes) {
            child.handle_event(event, &mut ctx.reborrow(ctx.path, *node));
        }
    }
    fn composition_follows_allocation(&self) -> bool {
        true
    }
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        map: &mut std::collections::HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.builds.set(self.builds.get().saturating_add(1));
        let count = if self.rect.width() >= 1100.0 {
            3
        } else if self.rect.width() >= 800.0 {
            2
        } else {
            1
        };
        self.children = (0..count)
            .map(|index| Box::new(Button::new(&format!("action-{index}"), "Action")) as Element)
            .collect();
        if self.editing {
            self.children = vec![
                body_editor(
                    vec![tilo_ui_base::presence::PathSegment::Field("body".into())],
                    "editor",
                ),
                Box::new(Button::new("other", "Other")),
            ];
            if self.rect.width() < 1100.0 {
                if self.default_on_narrow {
                    self.children[1] = Box::new(Button::new("other", "Save").with_default_focus());
                }
                self.children.reverse();
            }
            self.children.push(Box::new(
                crate::widget::Scrollable::new_vertical()
                    .with_height(100.0)
                    .with_persisted_offset(self.scroll.clone())
                    .with_child(Box::new(
                        crate::widget::Container::new()
                            .with_no_padding()
                            .with_height(1000.0),
                    )),
            ));
        }
        if self.modal_on_narrow {
            // This fixture opens a modal whose fallback is another editor,
            // so accidental transfer of the outside selection is observable.
            if self.rect.width() < 1100.0 {
                self.children.swap(0, 1);
            }
            let mut body = crate::widget::Column::new();
            for child in self.children.drain(..2) {
                body = body.push(child);
            }
            let mut modal = crate::widget::ModalDialog::new("Modal", body);
            modal.set_open(self.rect.width() < 1100.0);
            self.children = vec![body_editor(vec![], "outside"), Box::new(modal)];
        }
        if let Some(calls) = &self.native_calls {
            self.children = vec![Box::new(tilo_ui_base::widget::NativeView::new(
                "Native",
                CountingNativeBackend {
                    generation: self.builds.get(),
                    calls: calls.clone(),
                },
            ))];
        }
        self.nodes = self
            .children
            .iter_mut()
            .map(|child| child.build_layout(taffy, theme, map))
            .collect();
        let style = taffy::Style {
            flex_direction: taffy::FlexDirection::Column,
            size: taffy::Size {
                width: taffy::Dimension::percent(1.0),
                height: taffy::Dimension::length(if self.editing {
                    400.0
                } else if self.oscillate.get() && self.rect.height() == 100.0 {
                    101.0
                } else {
                    100.0
                }),
            },
            ..Default::default()
        };
        let node = taffy.parent_node(style, &self.nodes);
        map.insert(node, std::ptr::from_mut::<dyn Widget>(self));
        node
    }
    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: vello::kurbo::Point) {
        let layout = taffy.layout(node).unwrap();
        self.rect = KurboRect::from_origin_size(
            origin,
            (f64::from(layout.size.width), f64::from(layout.size.height)),
        );
        for (child, node) in self.children.iter_mut().zip(&self.nodes) {
            child.apply_layout(taffy, *node, origin);
        }
    }
    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, affine, text, theme, mut env) = ctx.parts();
        self.paints.set(self.paints.get().saturating_add(1));
        for child in &mut self.children {
            child.draw(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                affine,
                text,
                theme,
                env.clone(),
            ));
        }
    }
    fn get_rect(&self) -> KurboRect {
        self.rect
    }
    fn children(&self) -> Vec<&dyn Widget> {
        self.children.iter().map(AsRef::as_ref).collect()
    }
    fn children_mut(&mut self) -> Vec<&mut dyn Widget> {
        self.children
            .iter_mut()
            .map(|child| child.as_mut() as &mut dyn Widget)
            .collect()
    }
    fn traps_focus(&self) -> bool {
        self.trap
    }
    fn layout_needs_measure(&self) -> bool {
        false
    }
}
fn frame(app: &mut App, width: u32) {
    app.layout.layout_dirty = true;
    run_layout_pass(
        app,
        app.layout.root_node.unwrap(),
        width,
        400,
        1.0,
        false,
        None,
    )
    .unwrap();
}
#[test]
fn viewport_changes_recompose_like_a_fresh_app_before_paint() {
    {
        let builds = Rc::new(Cell::new(0));
        let mut app = App::new_with_controlled_inputs(
            State::new(),
            Box::new(ResponsiveRoot::new(builds.clone())),
        );
        app.init_layout();
        for (width, count) in [(1200, 3), (920, 2), (600, 1), (1200, 3), (920, 2)] {
            frame(&mut app, width);
            assert_eq!(app.root_widget.children().len(), count, "viewport {width}");
            let mut fresh = App::new_with_controlled_inputs(
                State::new(),
                Box::new(ResponsiveRoot::new(Rc::new(Cell::new(0)))),
            );
            fresh.init_layout();
            frame(&mut fresh, width);
            assert_eq!(
                app.root_widget
                    .children()
                    .iter()
                    .map(|child| child.get_rect())
                    .collect::<Vec<_>>(),
                fresh
                    .root_widget
                    .children()
                    .iter()
                    .map(|child| child.get_rect())
                    .collect::<Vec<_>>()
            );
        }
        let before = builds.get();
        frame(&mut app, 920);
        assert_eq!(
            builds.get(),
            before,
            "translation-only frames do not rebuild composition"
        );
        run_layout_pass(&mut app, NodeId::from(0usize), 920, 400, 1.0, false, None).unwrap();
        assert_eq!(
            builds.get(),
            before,
            "paint-only frames do not rebuild composition"
        );
    }

    {
        let builds = Rc::new(Cell::new(0));
        let mut app = App::new_with_controlled_inputs(
            State::new(),
            Box::new(ResponsiveRoot::new(builds.clone())),
        );
        app.init_layout();
        frame(&mut app, 1200);
        let node = app.layout.root_node.unwrap();
        run_layout_pass(&mut app, node, 1200, 400, 2.0, false, None).unwrap();
        assert_eq!(app.root_widget.children().len(), 1);
        let before = builds.get();
        let node = app.layout.root_node.unwrap();
        app.layout.layout_dirty = true;
        run_layout_pass(&mut app, node, 600, 200, 1.0, false, None).unwrap();
        assert_eq!(
            builds.get(),
            before,
            "equal logical viewport does not recompose"
        );
    }

    {
        let mut app = App::new_with_controlled_inputs(
            State::new(),
            Box::new(ResponsiveRoot::new(Rc::default())),
        );
        app.init_layout();
        frame(&mut app, 1200);
        app.layout.structure_dirty = true;
        frame(&mut app, 1200);
        assert_eq!(app.root_widget.get_rect().width(), 1200.0);
        assert!(
            app.root_widget
                .children()
                .iter()
                .all(|child| child.get_rect().height() > 0.0)
        );
    }

    {
        let root = ResponsiveRoot::new(Rc::default());
        let oscillate = root.oscillate.clone();
        let paints = root.paints.clone();
        let builds = root.builds.clone();
        let mut driver = harness(State::new(), root, 1200);
        oscillate.set(true);
        let before = builds.get();
        let painted = paints.get();
        // A frame whose composition does not settle is skipped, never painted; the surface
        // keeps asking for the frame that settles it.
        driver.resize((920, 400)).unwrap();
        // Every settle attempt the surface makes may build the fresh tree again: the bound is
        // the app's own per-pass bound over the surface's settle attempts.
        let bound = 8 * tilo_ui_base::widget::SETTLE_FRAMES;
        assert!(builds.get() - before <= bound);
        assert_eq!(
            paints.get(),
            painted,
            "failed settlement never reaches paint"
        );
        oscillate.set(false);
        driver.relayout();
        assert_eq!(paints.get(), painted + 1);

        let root = ResponsiveRoot::new(Rc::default());
        root.oscillate.set(true);
        let builds = root.builds.clone();
        let mut app = App::new_with_controlled_inputs(State::new(), Box::new(root));
        app.init_layout();
        let root = app.layout.root_node.unwrap();
        assert!(run_layout_pass(&mut app, root, 1200, 400, 1.0, false, None).is_none());
        assert!(builds.get() <= 8);
        assert!(app.layout.last_layout_logical.is_none());
    }

    {
        let root = ResponsiveRoot::new(Rc::default());
        let oscillate = root.oscillate.clone();
        let mut driver = harness(State::new(), root, 1200);
        oscillate.set(true);
        // The resize whose composition does not settle paints nothing.
        driver.resize((920, 400)).unwrap();
        oscillate.set(false);
        driver.resize((1200, 400)).unwrap();
        assert_eq!(driver.inspection().viewport, [1200, 400]);
        assert_eq!(driver.inspection().root.children.len(), 3);
        assert_eq!(driver.inspection().root.rect[2], 1200.0);
        driver.resize((920, 400)).unwrap();
        assert_eq!(driver.inspection().root.children.len(), 2);
    }

    {
        let mut root = ResponsiveRoot::new(Rc::default());
        let calls = Rc::new(std::cell::RefCell::new(Vec::new()));
        root.native_calls = Some(calls.clone());
        let builds = root.builds.clone();
        let oscillate = root.oscillate.clone();
        let mut app = App::new_with_controlled_inputs(State::new(), Box::new(root));
        app.init_layout();
        let host = tilo_ui_base::widget::NativeViewHost::headless(app.input.platform, 1.0);
        tilo_ui_base::widget::mount_native_views(app.root_widget.as_mut(), &host);
        for width in [1200, 920] {
            let mounts = calls
                .borrow()
                .iter()
                .filter(|call| matches!(call, NativeCall::Mount(_)))
                .count();
            app.layout.layout_dirty = true;
            let node = app.layout.root_node.unwrap();
            run_layout_pass(&mut app, node, width, 400, 1.0, false, Some(&host)).unwrap();
            let final_generation = builds.get();
            assert_eq!(
                calls
                    .borrow()
                    .iter()
                    .filter(|call| matches!(call, NativeCall::Mount(_)))
                    .count(),
                mounts + 1,
                "mount final composition exactly once"
            );
            assert!(
                calls
                    .borrow()
                    .contains(&NativeCall::Mount(final_generation))
            );
            assert!(calls.borrow().iter().any(|call| matches!(call, NativeCall::Geometry(generation, rect) if *generation == final_generation && rect.width() == f64::from(width))));
            let mut scene = Scene::new();
            app.root_widget.draw(&mut tilo_ui_base::draw::DrawCtx::new(
                &mut scene,
                Affine::IDENTITY,
                &mut app.text_renderer,
                &app.theme,
                PresenceCtx::default().draw_env(),
            ));
            assert!(
                calls
                    .borrow()
                    .contains(&NativeCall::Visible(final_generation, true))
            );
        }
        let mounts = calls
            .borrow()
            .iter()
            .filter(|call| matches!(call, NativeCall::Mount(_)))
            .count();
        oscillate.set(true);
        app.layout.layout_dirty = true;
        let node = app.layout.root_node.unwrap();
        assert!(run_layout_pass(&mut app, node, 600, 400, 1.0, false, Some(&host)).is_none());
        assert_eq!(
            calls
                .borrow()
                .iter()
                .filter(|call| matches!(call, NativeCall::Mount(_)))
                .count(),
            mounts,
            "failed intermediate compositions never attach"
        );
        oscillate.set(false);
        let node = app.layout.root_node.unwrap();
        run_layout_pass(&mut app, node, 920, 400, 1.0, false, Some(&host)).unwrap();
        assert_eq!(
            app.root_widget.get_rect().width(),
            920.0,
            "live recovery also invalidates failed geometry"
        );
    }
}

fn editing_fixture() -> (State, ResponsiveRoot) {
    use automerge::transaction::Transactable;
    let mut state = State::new();
    let body = state
        .doc
        .put_object(&automerge::ROOT, "body", automerge::ObjType::Text)
        .unwrap();
    state.doc.splice_text(&body, 0, 0, "hello world").unwrap();
    let mut root = ResponsiveRoot::new(Rc::default());
    root.editing = true;
    (state, root)
}

#[test]
fn typing_in_the_initial_dialog_field_survives_a_new_default_action() {
    let (state, mut root) = editing_fixture();
    root.trap = true;
    root.default_on_narrow = true;
    let mut driver = harness(state, root, 1200);
    driver.type_text("Keep");
    // Rebuild once with the same default before another action becomes available.
    driver.resize((1160, 400)).unwrap();
    driver.resize((920, 400)).unwrap();
    driver.type_text(" this");
    let field = driver
        .focused_access_node()
        .expect("keyboard remains in the dialog");
    assert_eq!(field.semantic_key.as_deref(), Some("editor"));
    assert!(field.value.unwrap().contains("Keep this"));
}

#[test]
fn resize_restores_editor_identity_selection_and_focus() {
    {
        let (state, root) = editing_fixture();
        let scroll = root.scroll.clone();
        let mut app = App::new_with_controlled_inputs(state, Box::new(root));
        app.init_layout();
        frame(&mut app, 1200);
        app.set_focused_node(Some(app.focusable_order[0]));
        app.mutate_node(app.focused_node.unwrap(), |widget| {
            tilo_ui_base::widget::undo_points::set_state(widget, "5:b:1");
        })
        .unwrap();
        for width in [920, 600, 1200] {
            frame(&mut app, width);
            let node = app.focused_node.expect("editor remains focused");
            let expected_index = usize::from(width < 1100);
            assert_eq!(
                node, app.focusable_order[expected_index],
                "focus follows identity across reordered controls"
            );
            assert_eq!(
                app.inspect_node(node, |widget| widget.accessibility().unwrap().semantic_key)
                    .unwrap()
                    .as_deref(),
                Some("editor")
            );
            assert_eq!(
                app.inspect_node(node, |widget| tilo_ui_base::widget::undo_points::get_state(
                    widget
                ))
                .unwrap()
                .as_deref(),
                Some("5:b:1")
            );
            assert_eq!(
                app.inspect_node(node, |widget| widget.accessibility().unwrap().value)
                    .unwrap()
                    .as_deref(),
                Some("hello world")
            );
            assert_eq!(scroll.get(), (0.0, 120.0));
            assert!(
                app.inspect_node(node, |widget| widget.get_rect().width())
                    .unwrap()
                    > 0.0
            );
        }
    }

    {
        let builds = Rc::new(Cell::new(0));
        let mut driver = harness(State::new(), ResponsiveRoot::new(builds.clone()), 1200);
        for width in [920, 600, 1200] {
            driver.resize((width, 400)).unwrap();
            let fresh = harness(State::new(), ResponsiveRoot::new(Rc::default()), width);
            assert_eq!(driver.inspection().root.rect, fresh.inspection().root.rect);
            assert_eq!(
                driver
                    .inspection()
                    .root
                    .children
                    .iter()
                    .map(|child| child.rect)
                    .collect::<Vec<_>>(),
                fresh
                    .inspection()
                    .root
                    .children
                    .iter()
                    .map(|child| child.rect)
                    .collect::<Vec<_>>()
            );
        }
        let before = builds.get();
        driver.resize((1200, 400)).unwrap();
        assert_eq!(builds.get(), before);

        let (state, root) = editing_fixture();
        let scroll = root.scroll.clone();
        let mut editor = harness(state, root, 1200);
        editor.tab(false).expect("the editor is the first tab stop");
        editor.set_modifiers(&["ctrl".into()]);
        editor.key("a");
        editor.set_modifiers(&[]);
        editor.resize((920, 400)).unwrap();
        assert_eq!(
            editor
                .focused_access_node()
                .unwrap()
                .semantic_key
                .as_deref(),
            Some("editor")
        );
        assert_eq!(scroll.get(), (0.0, 120.0));
        editor.type_text("X");
        assert_eq!(
            editor.focused_access_node().unwrap().value.as_deref(),
            Some("X"),
            "typing replaces the selection retained across fresh composition"
        );
    }

    {
        let (state, mut root) = editing_fixture();
        root.trap = true;
        let mut app = App::new_with_controlled_inputs(state, Box::new(root));
        app.init_layout();
        frame(&mut app, 1200);
        let editor = app.focusable_order[0];
        app.set_focused_node(Some(editor));
        app.mutate_node(editor, |widget| {
            tilo_ui_base::widget::undo_points::set_state(widget, "5:b:1")
        })
        .unwrap();
        for width in [920, 600, 1200] {
            frame(&mut app, width);
            assert!(app.accessibility.focus_trap_active);
            let focused = app.focused_node.expect("modal editor remains focused");
            assert!(app.focusable_order.contains(&focused));
            assert_eq!(
                app.inspect_node(focused, |widget| widget
                    .accessibility()
                    .unwrap()
                    .semantic_key)
                    .unwrap()
                    .as_deref(),
                Some("editor")
            );
            assert!(
                app.inspect_node(focused, |widget| widget.is_focused())
                    .unwrap()
            );
            assert_eq!(
                app.inspect_node(focused, |widget| {
                    tilo_ui_base::widget::undo_points::get_state(widget)
                })
                .unwrap()
                .as_deref(),
                Some("5:b:1")
            );
        }
    }

    {
        let (state, mut root) = editing_fixture();
        root.modal_on_narrow = true;
        let mut app = App::new_with_controlled_inputs(state, Box::new(root));
        app.init_layout();
        frame(&mut app, 1200);
        assert!(!app.accessibility.focus_trap_active);
        let outside = app.focusable_order[0];
        app.set_focused_node(Some(outside));
        app.mutate_node(outside, |widget| {
            tilo_ui_base::widget::undo_points::set_state(widget, "5:b:1")
        })
        .unwrap();
        frame(&mut app, 920);
        assert!(app.accessibility.focus_trap_active);
        let focused = app.focused_node.expect("modal owns focus");
        assert!(app.focusable_order.contains(&focused));
        assert!(
            app.inspect_node(focused, |widget| widget.is_focused())
                .unwrap()
        );
        assert_ne!(
            app.inspect_node(focused, |widget| widget
                .accessibility()
                .unwrap()
                .semantic_key)
                .unwrap()
                .as_deref(),
            Some("outside")
        );
        assert_eq!(
            app.inspect_node(focused, |widget| {
                tilo_ui_base::widget::undo_points::get_state(widget)
            })
            .unwrap()
            .as_deref(),
            // The fallback editor took the keyboard before it held its text: an empty field keeps
            // no place, so the caret stands after the words it was given, never at the outside
            // editor's selection.
            Some("11"),
            "fallback editor keeps its own caret and no selection"
        );
        let outside = app
            .layout
            .node_map
            .keys()
            .copied()
            .find(|&node| {
                app.inspect_node(node, |widget| {
                    widget
                        .accessibility()
                        .and_then(|access| access.semantic_key)
                        .as_deref()
                        == Some("outside")
                })
                .unwrap_or(false)
            })
            .unwrap();
        assert!(
            !app.inspect_node(outside, |widget| widget.is_focused())
                .unwrap()
        );
    }
}

fn harness(state: State, root: ResponsiveRoot, width: u32) -> crate::headless::Driver {
    crate::headless::Driver::new_with_controlled_inputs(
        state,
        Box::new(root),
        (width, 400),
        Theme::dark(),
        tilo_ui_base::font_catalog::fixture_renderer(),
        tilo_ui_base::permissions::MemberId::person("resize-test"),
    )
}

#[derive(Clone, Debug, PartialEq)]
enum NativeCall {
    Mount(usize),
    Unmount(usize),
    Geometry(usize, KurboRect),
    Visible(usize, bool),
}
struct CountingNativeBackend {
    generation: usize,
    calls: Rc<std::cell::RefCell<Vec<NativeCall>>>,
}
impl tilo_ui_base::widget::NativeViewBackend for CountingNativeBackend {
    fn mount(&mut self, _: &tilo_ui_base::widget::NativeViewHost<'_>) -> Result<(), String> {
        self.calls
            .borrow_mut()
            .push(NativeCall::Mount(self.generation));
        Ok(())
    }
    fn unmount(&mut self) {
        self.calls
            .borrow_mut()
            .push(NativeCall::Unmount(self.generation));
    }
    fn set_geometry(&mut self, geometry: tilo_ui_base::widget::NativeViewGeometry) {
        self.calls
            .borrow_mut()
            .push(NativeCall::Geometry(self.generation, geometry.logical));
    }
    fn set_visible(&mut self, visible: bool) {
        self.calls
            .borrow_mut()
            .push(NativeCall::Visible(self.generation, visible));
    }
    fn set_focus(&mut self, _: bool) {}
    fn set_enabled(&mut self, _: bool) {}
}

#[test]
fn native_slider_rebuilds_its_target_style_when_input_capabilities_change() {
    let value = tilo_ui_base::LocalState::new(0.5);
    let mut app = App::new_with_controlled_inputs(
        State::new(),
        Box::new(crate::widget::Slider::from_state(&value)),
    );
    app.init_layout();
    frame(&mut app, 600);
    for environment in [
        tilo_ui_base::InteractionEnvironment::TOUCH,
        tilo_ui_base::InteractionEnvironment::POINTER,
    ] {
        app.set_interaction_environment(environment);
        frame(&mut app, 600);
        assert_eq!(
            app.root_widget.get_rect().height(),
            f64::from(environment.minimum_target()),
            "the native host applies the current input target, not its old cached style"
        );
        assert!(!app.root_widget.layout_needs_measure());
        assert_eq!(value.get(), 0.5, "layout never changes the value");
    }
}
