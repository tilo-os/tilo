//! Shared test fixtures for the app runner and host-chrome tests.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::wildcard_imports,
    reason = "test fixture helpers"
)]

#[cfg(feature = "native")]
use super::*;
use crate::State;
use automerge::{ROOT, transaction::Transactable};

#[cfg(feature = "native")]
pub fn app() -> App {
    app_on(historical_state())
}

pub fn historical_state() -> State {
    let mut state = State::new();
    state.doc.put(ROOT, "body", "old").unwrap();
    state.commit_action(None, None);
    state.doc.put(ROOT, "body", "live").unwrap();
    state.commit_action(None, None);
    state
}

#[cfg(feature = "native")]
pub fn app_on(state: State) -> App {
    app_with_root(state, Box::new(crate::widget::Column::new()))
}

#[cfg(feature = "native")]
pub fn app_with_root(state: State, root: Box<dyn tilo_ui_base::widget::Widget>) -> App {
    App::new_with_controlled_inputs(state, root)
}

#[cfg(feature = "native")]
pub fn layout(app: &mut App) {
    app.init_layout();
    let root = app.layout.root_node.unwrap();
    assert!(run_layout_pass(app, root, 900, 650, 1.0, true, None).is_some());
    let mut scene = vello::Scene::new();
    draw_frame_content(app, &mut scene, 900, 650, 1.0, None);
    complete_native_frame_content(app, |_| {});
}

#[cfg(feature = "native")]
pub fn native_chrome_app() -> App {
    #[cfg(feature = "model")]
    let mut app = document_window(historical_state(), Box::new(crate::widget::Column::new()));
    #[cfg(not(feature = "model"))]
    let mut app = app();
    app.present_history_in_header();
    layout(&mut app);
    app
}

#[cfg(feature = "native")]
pub fn draw_prepared_component_test_frame(app: &mut App) {
    super::draw_prepared_component_test_frame(app);
}

/// A document window, with the root that owns History just as a mounted
/// window does. The menu and the window bar both drive its real timeline.
#[cfg(all(feature = "native", feature = "model"))]
pub(super) fn document_window(state: State, body: Box<dyn Widget>) -> App {
    let timeline = crate::widget::ActivityTimeline::with_entries(
        crate::HistorySource::new().entries(&mut state.doc.clone()),
    );
    app_with_root(
        state,
        Box::new(DocumentWindow {
            body: crate::widget::Column::new().push(body),
            timeline: Box::new(timeline),
            open: false,
            changed: false,
            can_open: true,
            requested: Vec::new(),
        }),
    )
}

#[cfg(all(feature = "native", feature = "model"))]
struct DocumentWindow {
    body: crate::widget::Column,
    timeline: Box<crate::widget::ActivityTimeline>,
    open: bool,
    changed: bool,
    can_open: bool,
    requested: Vec<crate::history_api::HistoryCommand>,
}

#[cfg(all(feature = "native", feature = "model"))]
impl tilo_ui_base::widget::Decorator for DocumentWindow {
    type Inner = dyn Widget;

    tilo_ui_base::provides!(dyn crate::widget::WindowHistory, dyn crate::widget::resources::PublishesResources, dyn tilo_ui_base::widget::ResourceOperations; decorated);

    fn inner(&self) -> &(dyn Widget + 'static) {
        if self.open {
            self.timeline.as_ref()
        } else {
            &self.body
        }
    }
    fn inner_mut(&mut self) -> &mut (dyn Widget + 'static) {
        if self.open {
            self.timeline.as_mut()
        } else {
            &mut self.body
        }
    }
    fn take_structure_dirty(&mut self) -> bool {
        std::mem::take(&mut self.changed) || self.inner_mut().take_structure_dirty()
    }
}

#[cfg(all(feature = "native", feature = "model"))]
impl crate::widget::WindowHistory for DocumentWindow {
    fn set_window_presents_history(&mut self, _: bool) {}

    fn window_history_control(&self) -> Option<crate::history_api::HistoryControl> {
        Some(crate::history_api::HistoryControl::of(self.open))
    }

    fn invoke_window_history_control(
        &mut self,
        control: crate::history_api::HistoryControl,
    ) -> Result<(), String> {
        if control.is_open() != self.open {
            return Err("stale History control".into());
        }
        self.open = !self.open;
        self.changed = true;
        Ok(())
    }
}

#[cfg(all(feature = "native", feature = "model"))]
impl crate::widget::resources::PublishesResources for DocumentWindow {
    fn resources(&self, _: &automerge::AutoCommit) -> Vec<tilo_actions::ResourceSpec> {
        vec![crate::history_api::history_resource(
            self.can_open,
            self.open,
        )]
    }
}

#[cfg(all(feature = "native", feature = "model"))]
impl tilo_ui_base::widget::ResourceOperations for DocumentWindow {
    fn local_resource_operation_handlers(&self) -> &'static [&'static str] {
        &[crate::history_api::HISTORY_OPERATION]
    }

    fn start_operation(
        &mut self,
        op: &tilo_ui_base::widget::ResourceOperation<'_>,
        doc: &mut tilo_ui_base::widget::Edits<'_>,
        _: &automerge::ObjId,
    ) -> Result<Option<tilo_ui_base::widget::ResourceOperationStart>, String> {
        use crate::history_api::{HistoryCommand, HistoryControl};
        use crate::widget::WindowHistory;
        let request = op.request();
        if request.type_id != crate::history_api::HISTORY_OPERATION {
            return Ok(None);
        }
        let command: HistoryCommand =
            serde_json::from_slice(request.payload).map_err(|e| e.to_string())?;
        self.requested.push(command.clone());
        if let HistoryCommand::OpenAt { entry } = &command {
            let id = crate::history_api::decode_entry(entry).ok_or("invalid change")?;
            self.timeline
                .set_entries(crate::HistorySource::new().entries(doc.document_mut()));
            self.timeline.set_all_expanded(true);
            let row = (0..self.timeline.row_count())
                .find(|&row| {
                    self.timeline
                        .row_entry(row)
                        .is_some_and(|entry| entry.id == id)
                })
                .ok_or("unknown change")?;
            if !self.timeline.activate_row(row) {
                return Err("change could not be activated".into());
            }
        }
        if self.open == matches!(command, HistoryCommand::Hide) {
            self.invoke_window_history_control(HistoryControl::of(self.open))?;
        }
        Ok(Some(
            tilo_ui_base::widget::ResourceOperationStart::Completed(
                tilo_actions::ActionOutput::default(),
            ),
        ))
    }
}

#[cfg(all(test, feature = "native", feature = "model"))]
fn document(window: &App) -> &DocumentWindow {
    window
        .root_widget
        .as_any()
        .unwrap()
        .downcast_ref::<DocumentWindow>()
        .unwrap()
}

#[cfg(all(test, feature = "native", feature = "model"))]
fn history_menu_choice(window: &mut App, index: usize) -> tilo_actions::ControlInvocation {
    use crate::host_chrome::header_bar::{HeaderBar, HeaderRequest};
    let commands = window.host_commands(true);
    let mut driver = crate::headless::Driver::for_root(
        State::new(),
        HeaderBar::new("Notes", &commands),
        (900, 120),
        tilo_ui_base::theme::Theme::light(),
    );
    driver
        .root_mut::<HeaderBar>()
        .set_viewport(vello::kurbo::Rect::new(0.0, 0.0, 900.0, 600.0));
    driver.relayout();
    driver.click_named("host-header-history").unwrap();
    let menu = &driver.root::<HeaderBar>().menu;
    assert!(menu.is_open());
    let point = menu.item_rect(index).unwrap().center();
    driver.click_at(point.x, point.y);
    let requests = driver.root::<HeaderBar>().take_requests();
    assert_eq!(requests.len(), 1, "one request for a History menu press");
    requests
        .into_iter()
        .find_map(|request| match request {
            HeaderRequest::Command(choice) => Some(choice),
            _ => None,
        })
        .expect("the History row issued a command")
}

#[cfg(all(test, feature = "native", feature = "model"))]
#[test]
fn the_history_menu_selects_the_named_change_only_in_its_document() {
    use crate::host_chrome::model::CommandGroup;
    use automerge::ReadDoc as _;
    let mut window = native_chrome_app();
    let before = window.state.doc.get_heads();
    // The menu lists the newest change first, after the toggle and separator.
    // Read each selection back from its committed version, independently of
    // the command model and of the order the timeline displays its entries.
    for (row, body) in [(3, "old"), (2, "live")] {
        let change = history_menu_choice(&mut window, row);
        assert_eq!(change.address.action, "open_at");
        let id =
            crate::history_api::decode_entry(change.arguments["entry"].as_str().unwrap()).unwrap();
        assert!(window.invoke_host_command(&change));
        layout(&mut window);
        let timeline = &document(&window).timeline;
        let (first, last) = timeline.selection().expect("a change is selected");
        assert_eq!(first, last);
        let selected = timeline.entries()[first].id;
        assert_eq!(selected, id);
        assert_eq!(timeline.focused_entry().unwrap().id, id);
        assert!(
            timeline
                .row_rect(timeline.focused_row().unwrap())
                .unwrap()
                .area()
                > 0.0
        );
        assert!(
            timeline.get_rect().area() > 0.0,
            "the timeline is displayed"
        );
        let heads = crate::heads_for_entry(&mut window.state.doc, &selected).unwrap();
        let value = window
            .state
            .doc
            .get_at(ROOT, "body", &heads)
            .unwrap()
            .unwrap()
            .0;
        assert_eq!(value.as_str(), Some(body));
        assert_eq!(window.state.doc.get_heads(), before);
    }

    let change = history_menu_choice(&mut window, 2);
    let mut different = historical_state();
    different.doc.put(ROOT, "body", "unrelated").unwrap();
    different.commit_action(None, None);
    let mut foreign = document_window(different, Box::new(crate::widget::Column::new()));
    layout(&mut foreign);
    let wrong = history_menu_choice(&mut foreign, 2);
    assert_ne!(wrong.arguments, change.arguments);
    assert!(!window.invoke_host_command(&wrong));
    assert_eq!(
        document(&window).requested.len(),
        2,
        "a foreign id never reached the action"
    );
    let timeline = &document(&window).timeline;
    let (selected, _) = timeline.selection().expect("the last selection remains");
    assert_eq!(
        crate::history_api::encode_entry(timeline.entries()[selected].id),
        change.arguments["entry"]
    );
    assert_eq!(window.state.doc.get_heads(), before);
    let mut other = app();
    other.present_history_in_header();
    layout(&mut other);
    assert!(other.host_commands(true).iter().all(|cmd| !matches!(
        cmd.group,
        CommandGroup::History | CommandGroup::RecentChanges
    )));
    assert!(!other.invoke_host_command(&change));
}

#[cfg(all(test, feature = "native", feature = "model"))]
#[test]
fn unavailable_history_leaves_the_shortcut_and_selection_alone() {
    use crate::host_chrome::model::CommandGroup;
    use tilo_ui_base::platform::HostShortcut;
    let mut window = native_chrome_app();
    let show = history_menu_choice(&mut window, 0);
    let change = history_menu_choice(&mut window, 2);
    window
        .root_widget
        .as_any_mut()
        .unwrap()
        .downcast_mut::<DocumentWindow>()
        .unwrap()
        .can_open = false;
    window.invalidate_widget_resource_cache();
    let commands = window.host_commands(true);
    assert!(
        commands
            .iter()
            .any(|cmd| cmd.group == CommandGroup::History && !cmd.enabled)
    );
    assert!(
        !commands
            .iter()
            .any(|cmd| cmd.group == CommandGroup::RecentChanges)
    );
    assert!(!window.invoke_host_shortcut(HostShortcut::History));
    assert!(!window.invoke_host_command(&show));
    assert!(!window.invoke_host_command(&change));
    assert!(document(&window).requested.is_empty());
    assert!(!document(&window).open);
    assert!(document(&window).timeline.selection().is_none());
}

#[cfg(all(test, feature = "native", feature = "model"))]
#[test]
fn history_declared_without_a_handler_cannot_offer_a_command() {
    use crate::history_api::{HistoryControl, history_control_button, history_resource};
    use crate::host_chrome::model::CommandGroup;
    let (publisher, log, resources) =
        super::control_fixture_tests::fixture(tilo_actions::ConfirmationPolicy::None);
    resources.borrow_mut().push(history_resource(true, false));
    let root = crate::widget::Column::new()
        .push(publisher)
        .push(Box::new(history_control_button(
            "invalid-history",
            HistoryControl::Closed,
        )));
    let mut driver = crate::headless::Driver::new(historical_state(), Box::new(root), (600, 400));
    let show = history_menu_choice(&mut native_chrome_app(), 0);
    assert!(!driver.app_mut().invoke_host_command(&show));
    assert!(log.borrow().is_empty());
    assert!(driver.app_mut().host_commands(true).iter().all(|cmd| {
        !matches!(
            cmd.group,
            CommandGroup::History | CommandGroup::RecentChanges
        ) || !cmd.enabled
    }));
    assert!(driver.native_app_audit().issues.iter().any(|issue| {
        issue.control == "invalid-history" && issue.code == "stale-action-binding"
    }));
}

#[cfg(all(test, feature = "native", feature = "model"))]
#[test]
fn a_delegated_history_menu_only_toggles_the_inner_document() {
    use crate::history_api::HistoryControl;
    use crate::host_chrome::model::CommandGroup;
    let mut inner = native_chrome_app();
    let entry = history_menu_choice(&mut inner, 2);
    let embedded = EmbeddedApp::new(inner, |_| {}).unwrap();
    let mut window = app_with_root(historical_state(), Box::new(embedded));
    layout(&mut window);
    assert!(
        window
            .host_commands(true)
            .iter()
            .all(|cmd| cmd.group != CommandGroup::RecentChanges)
    );
    assert!(!window.invoke_host_command(&entry));
    let show = history_menu_choice(&mut window, 0);
    assert_eq!(show.address.action, "open");
    assert!(window.invoke_host_command(&show));
    layout(&mut window);
    assert_eq!(window.window_history_control(), Some(HistoryControl::Open));
    assert!(
        !window.invoke_host_command(&show),
        "a stale Open cannot hide it"
    );
    let hide = history_menu_choice(&mut window, 0);
    assert_eq!(hide.address.action, "hide");
    assert!(window.invoke_host_command(&hide));
    layout(&mut window);
    assert_eq!(
        window.window_history_control(),
        Some(HistoryControl::Closed)
    );
    assert!(!window.invoke_host_command(&hide));
}

#[cfg(all(test, feature = "native", feature = "model"))]
#[test]
fn a_history_button_without_an_owner_is_stale_and_cannot_open_history() {
    use crate::history_api::{HistoryControl, history_control_button};
    let button = history_control_button("missing-history", HistoryControl::Closed);
    let mut driver = crate::headless::Driver::new(State::new(), Box::new(button), (600, 400));
    let show = history_menu_choice(&mut native_chrome_app(), 0);
    assert!(!driver.app_mut().invoke_host_command(&show));
    assert!(driver.app().window_history_control().is_none());
    assert!(driver.app().control_action_coverage().iter().any(|entry| {
        entry.binding.control_id == "missing-history"
            && entry.status == ControlBindingStatus::StaleAddress
    }));
    assert!(driver.native_app_audit().issues.iter().any(|issue| {
        issue.control == "missing-history" && issue.code == "stale-action-binding"
    }));
}
