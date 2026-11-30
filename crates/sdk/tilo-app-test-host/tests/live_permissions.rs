//! A role or grant change while the app runs reaches views, surfaces, controls and the
//! dispatcher without reopening the app.

use std::cell::RefCell;
use std::rc::Rc;
use tilo_app::widget::TaffyTreeExt;
use tilo_app_test_host::TestApp;

use tilo_app::framework::harness_device::HarnessDevice;
use tilo_app::framework::testing::TEST_WORKSPACE;
use tilo_app::permissions::{KindSet, LOCAL_USER, TreePath, policy};
use tilo_app::prelude::*;

use tilo_app::advanced::{NodeId, TaffyTree};
#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct Memo {
    pub title: String,
    pub lines: Collection<String>,
    pub remarks: Collection<String>,
}

#[resource(
    kind = "test.memo",
    app = "so.tilo.test-memo",
    catalogue = "tests/locales"
)]
impl Memo {
    /// Retitle the memo.
    #[action(field = "title")]
    pub fn retitle(&mut self, title: String) {
        self.title = title;
    }

    /// Add a line.
    #[action]
    pub fn add_line(&mut self, cx: &mut ActionCx, line: String) {
        self.lines.push(cx.id(), line);
    }

    /// Remark on the memo: someone who may only comment may.
    #[action(field = "comments")]
    pub fn remark(&mut self, cx: &mut ActionCx, remark: String) {
        self.remarks.push(cx.id(), remark);
    }

    /// Configure the memo.
    #[action]
    pub fn configure(&mut self, title: String) {
        self.title = title;
    }
}

type Changes = Rc<RefCell<Vec<bool>>>;

thread_local! {
    static PROBE_CHANGES: RefCell<Option<Changes>> = const { RefCell::new(None) };
    static PROBE_DISPATCHER: RefCell<Option<Dispatcher<Memo>>> = const { RefCell::new(None) };
}

struct MemoApp;

impl ResourceApp for MemoApp {
    type Resource = Memo;
    const ID: &'static str = "so.tilo.test-memo";
    const TITLE: &'static str = "Memo";

    fn view(cx: &mut ViewCx<Memo>) -> Element {
        let admin = cx.govern_state();
        let owner_panel = cx.switch(&admin, |cx, allowed| {
            if *allowed {
                Box::new(
                    Column::new()
                        .with_intrinsic_height()
                        .with_no_padding()
                        .with_id("owner-panel")
                        .push(Box::new(cx.button(
                            "owner-configure",
                            Memo::CONFIGURE.with("Configured"),
                        ))),
                )
            } else {
                Box::new(
                    Column::new()
                        .with_intrinsic_height()
                        .with_no_padding()
                        .with_id("no-owner-panel"),
                )
            }
        });
        Box::new(
            Column::new()
                .push(owner_panel)
                .push(Box::new(
                    cx.button("add-line", Memo::ADD_LINE.with("from the button")),
                ))
                .push(Box::new(cx.control_with(
                    |shown| TextInput::from_state(shown).with_id("title"),
                    |memo| memo.title.clone(),
                    Memo::RETITLE,
                )))
                .push(Box::new(
                    Text::from_state(&cx.read_only_state(), |read_only| {
                        if *read_only { "View only" } else { "Editing" }.to_owned()
                    })
                    .with_id("access"),
                ))
                .push(cx.surface(AccessProbe::default())),
        )
    }
}

tilo_test_env::scenario! {
    fn a_role_is_followed_live_by_panes_actions_and_edits;

    phase a_granted_control_acts_at_once_a_refused_one_says_why_and_a_revoked_grant_flips_it;
    // What the device decided stands at each control the moment the window shows it: a control
    // the person may use acts on the press, a refused one says why at the control, and a grant
    // the owner takes back while the window is open refuses the next press without reopening.
    {
        use policy::{Answer, Grant, Grantee};
        let mut app = TestApp::<MemoApp>::with_role(tilo_app::Role::Viewer).unwrap();
        // Said where the person reads it: at the control they pressed, or in the window's bar
        // where nothing marks the control.
        let refused_at_the_control = |app: &mut TestApp<MemoApp>| {
            let notice = app
                .harness()
                .control_notice()
                .map(|notice| notice.text.clone())
                .or_else(|| tilo_app::window_toolbar::notice().map(|notice| notice.text))
                .expect("the refusal is said");
            assert_ne!(notice, tilo_actions::shown::CHECKING, "the device has answered");
            assert!(!notice.is_empty());
        };

        app.harness().click_named("add-line").unwrap();
        refused_at_the_control(&mut app);
        assert!(app.state().lines.is_empty(), "a viewer's press writes nothing");

        let viewing = app.access();
        let mut granted = viewing.clone();
        let workspace = TreePath::workspace(&granted.policy.workspace);
        let person = Grantee::person(granted.person_id().unwrap_or_default());
        std::sync::Arc::make_mut(&mut granted.policy)
            .grants
            .push(Grant::new(
                "lines",
                person,
                workspace.app(MemoApp::ID),
                KindSet::UNDOABLE,
                Answer::Allow,
                Grantee::person("owner"),
            ));
        app.set_access(granted);
        app.harness().click_named("add-line").unwrap();
        assert_eq!(app.state().lines.len(), 1, "the granted press acts at once");
        assert_eq!(app.harness().control_notice(), None);

        app.set_access(viewing);
        app.harness().click_named("add-line").unwrap();
        refused_at_the_control(&mut app);
        assert_eq!(app.state().lines.len(), 1, "the revoked grant writes nothing");
    }

    phase permission_bound_panes_follow_revocation_without_document_or_write_changes;
    {
        let mut app = TestApp::<MemoApp>::new().unwrap();
        let dispatcher = PROBE_DISPATCHER
            .with(|probe| probe.borrow().clone())
            .unwrap();
        let admin = dispatcher.govern_state();
        let comment = dispatcher.permission_state(ActionNeed::comments());
        assert!(admin.get());
        assert!(
            app.harness()
                .semantic_owner_instance("owner-panel")
                .is_some()
        );
        let unchanged = app.state();

        app.set_role(tilo_action_policy::Role::Editor);
        assert!(!dispatcher.read_only(), "writing remains allowed");
        assert!(!admin.get(), "admin access is separately revoked");
        assert!(comment.get());
        assert!(
            app.harness()
                .semantic_owner_instance("owner-panel")
                .is_none()
        );
        assert!(
            app.harness()
                .semantic_owner_instance("no-owner-panel")
                .is_some()
        );
        assert_eq!(
            app.state(),
            unchanged,
            "a role change never edits the resource"
        );

        app.set_role(tilo_action_policy::Role::Viewer);
        assert!(!comment.get());
        assert!(app.invoke(Memo::CONFIGURE.with("Denied")).is_err());
        app.set_role(tilo_action_policy::Role::Commenter);
        assert!(
            comment.get(),
            "comment access updates while writing remains denied"
        );
        assert!(!admin.get());
        app.set_role(tilo_action_policy::Role::Owner);
        assert!(admin.get());
        assert!(
            app.harness()
                .semantic_owner_instance("owner-panel")
                .is_some()
        );
        app.invoke(Memo::CONFIGURE.with("Configured")).unwrap();
        assert_eq!(app.state().title, "Configured");
    }

    phase an_unprivileged_first_frame_never_presents_the_owner_pane;
    {
        let mut app = TestApp::<MemoApp>::with_role(tilo_action_policy::Role::Viewer).unwrap();
        assert!(
            app.harness()
                .semantic_owner_instance("owner-panel")
                .is_none()
        );
        assert!(
            app.harness()
                .semantic_owner_instance("no-owner-panel")
                .is_some()
        );
        app.set_role(tilo_action_policy::Role::Owner);
        assert!(
            app.harness()
                .semantic_owner_instance("owner-panel")
                .is_some()
        );
    }

    phase history_draws_permission_bound_panes_without_live_owner_authority;
    {
        let mut app = TestApp::<MemoApp>::new().unwrap();
        app.invoke(Memo::RETITLE.with("Before")).unwrap();
        let heads = app.read_document(|doc| doc.clone().get_heads());
        app.invoke(Memo::RETITLE.with("After")).unwrap();
        let past = app.past_version(&heads).unwrap();
        assert_eq!(past.state().title, "Before");
        let texts = past.texts();
        assert!(texts.iter().any(|text| text.contains("Before")));
        assert!(!texts.iter().any(|text| text.contains("owner-configure")));
        assert!(
            app.harness()
                .semantic_owner_instance("owner-panel")
                .is_some()
        );
    }

    phase a_role_change_takes_effect_while_the_app_runs;
    {
        let mut app = TestApp::<MemoApp>::new().unwrap();
        let changes = PROBE_CHANGES.with(|probe| probe.borrow().clone()).unwrap();
        assert!(
            app.harness()
                .semantic_owner_instance("access-probe")
                .is_some(),
            "a surface is addressed by name like any widget"
        );
        app.invoke(Memo::ADD_LINE.with("milk")).unwrap();
        assert!(app.harness().inspection_json().unwrap().contains("Editing"));

        // The owner makes this member a viewer while the app is open.
        app.set_role(tilo_action_policy::Role::Viewer);
        assert!(
            app.harness()
                .inspection_json()
                .unwrap()
                .contains("View only")
        );
        assert_eq!(*changes.borrow(), [true], "the surface is told");
        assert!(app.invoke(Memo::ADD_LINE.with("sneaky")).is_err());
        app.harness().click_named("title").unwrap();
        app.harness().type_text("typed while viewing");
        assert_eq!(app.state().title, "");
        assert_eq!(app.state().lines.len(), 1);

        // And back: editing works again without reopening the app.
        app.set_role(tilo_action_policy::Role::Editor);
        assert!(app.harness().inspection_json().unwrap().contains("Editing"));
        assert_eq!(*changes.borrow(), [true, false]);
        app.invoke(Memo::ADD_LINE.with("eggs")).unwrap();
        app.harness().click_named("title").unwrap();
        app.harness().type_text("Groceries");
        assert_eq!(app.state().title, "Groceries");
        assert_eq!(app.state().lines.len(), 2);
    }

    phase a_commenter_may_take_the_actions_that_need_only_commenting;
    {
        let mut app = TestApp::<MemoApp>::new().unwrap();
        let dispatcher = PROBE_DISPATCHER
            .with(|probe| probe.borrow().clone())
            .unwrap();
        app.set_role(tilo_action_policy::Role::Commenter);
        assert!(dispatcher.read_only(), "a commenter may not write");

        app.invoke(Memo::REMARK.with("looks good"))
            .expect("a commenter remarks through the API");
        assert!(
            app.invoke(Memo::ADD_LINE.with("sneaky")).is_err(),
            "but adds no line"
        );
        assert_eq!(app.state().remarks.len(), 1);
        assert!(app.state().lines.is_empty());

        // A surface asks the dispatcher what this member may apply, and an
        // immediate edit follows the action's own level.
        let remark = Memo::REMARK.with("typed").build(0).unwrap();
        let line = Memo::ADD_LINE.with("typed").build(0).unwrap();
        assert!(dispatcher.may_apply(&remark));
        assert!(!dispatcher.may_apply(&line));
        assert!(dispatcher.may(&ActionNeed::comments()));
        assert!(!dispatcher.may(&ActionNeed::of(ActionKind::Undoable)));

        // A viewer may do neither.
        app.set_role(tilo_action_policy::Role::Viewer);
        assert!(app.invoke(Memo::REMARK.with("no")).is_err());
        assert!(!dispatcher.may_apply(&remark));
    }

    phase a_commenters_typed_edit_needs_what_its_value_needs;
    {
        // Through the window's API: a commenter's typed remark is admitted,
        // and the typed line only a fuller role reaches is refused.
        let mut app = TestApp::<MemoApp>::new().unwrap();
        app.set_role(tilo_action_policy::Role::Commenter);
        app.invoke(Memo::REMARK.with("typed remark"))
            .expect("a commenter's typed remark is admitted");
        assert!(
            app.invoke(Memo::ADD_LINE.with("typed line")).is_err(),
            "a commenter's typed line is refused"
        );
        let group = Invoke::<Memo>::group([
            Memo::REMARK.with("a grouped remark"),
            Memo::ADD_LINE.with("a grouped line"),
        ]);
        assert!(
            app.invoke(group).is_err(),
            "a group needs what its most demanding member needs"
        );
        assert_eq!(app.state().remarks.len(), 1);
        assert!(app.state().lines.is_empty());

        // Through the app's view for an agent without a window, by the same
        // rule.
        let definition = tilo_app::framework::definition::<MemoApp>();
        let commenting = HarnessDevice::agent_granted(
            TEST_WORKSPACE,
            &tilo_app::tilo_resource::MemberId::person(LOCAL_USER),
            "scribe",
            std::slice::from_ref(&TreePath::root()
                .app(MemoApp::ID)
                .rest()
                .field(policy::roles::COMMENTS_FIELD)),
            KindSet::READ_UNDOABLE,
        );
        let mut view = tilo_app::framework::AttachedView::open(
            definition,
            TEST_WORKSPACE,
            tilo_app::resource::DocumentCheckout::new(app.record().clone(), definition.resource_type.clone()),
            app.read_document(|doc| doc.clone().save()),
            &tilo_app::tilo_resource::MemberId::person("scribe"),
            commenting,
            false,
        )
        .unwrap();
        let remark = Memo::REMARK.with("an agent's remark").build(0).unwrap();
        let line = Memo::ADD_LINE.with("an agent's line").build(0).unwrap();
        view.invoke_typed(&Invoke::<Memo>::apply(&remark).unwrap(), None)
            .expect("the agent remarks");
        assert!(
            view.invoke_typed(&Invoke::<Memo>::apply(&line).unwrap(), None)
                .is_err()
        );
        let memo = view
            .read(|doc| <Memo as tilo_resource::Resource>::read(doc).unwrap())
            .unwrap();
        assert_eq!(memo.remarks.len(), 2);
        assert!(memo.lines.is_empty());
    }

    phase an_agents_view_writes_only_what_its_grant_lets_it_write;
    {
        // An agent its person let write one field is offered the typed edit and
        // the group, and each one it sends is decided by the value it carries:
        // its own field goes through, another field is refused and written
        // nowhere.
        let app = TestApp::<MemoApp>::new().unwrap();
        let definition = tilo_app::framework::definition::<MemoApp>();
        let titled = HarnessDevice::agent_granted(
            TEST_WORKSPACE,
            &tilo_app::tilo_resource::MemberId::person(LOCAL_USER),
            "scribe",
            std::slice::from_ref(&TreePath::root().app(MemoApp::ID).rest().field("title")),
            KindSet::READ_UNDOABLE,
        );
        let mut view = tilo_app::framework::AttachedView::open(
            definition,
            TEST_WORKSPACE,
            tilo_app::resource::DocumentCheckout::new(
                app.checkout().id.clone(),
                definition.resource_type.clone(),
            ),
            app.read_document(|doc| doc.clone().save()),
            &tilo_app::tilo_resource::MemberId::person("scribe"),
            titled,
            false,
        )
        .unwrap();
        let mine = Memo::RETITLE.with("Mine").build(0).unwrap();
        let other = Memo::ADD_LINE.with("sneaky").build(0).unwrap();
        let memo = |view: &tilo_app::framework::AttachedView| {
            view.read(|doc| <Memo as tilo_resource::Resource>::read(doc).unwrap())
                .unwrap()
        };

        view.invoke_typed(&Invoke::<Memo>::apply(&mine).unwrap(), None)
            .expect("the field its person let it write");
        assert_eq!(memo(&view).title, "Mine");

        // The same typed edit, another field: refused as a permission the
        // workspace does not give, and it writes nothing.
        let refused = view
            .invoke_typed(&Invoke::<Memo>::apply(&other).unwrap(), None)
            .expect_err("another field");
        assert!(
            matches!(
                &refused,
                tilo_actions::api::ApiError::Unavailable { code, .. } if code == "permission_denied"
            ),
            "{refused:?}"
        );
        let after = memo(&view);
        assert_eq!(after.title, "Mine", "the refused call wrote nothing");
        assert!(after.lines.is_empty(), "and added no line");

        // A field edit carrying another field is refused the same way.
        let elsewhere = Invoke::<Memo>::edit(
            &Memo::paths().lines.insert(0, &"sneaky".to_owned()),
        )
        .unwrap();
        let refused = view
            .invoke_typed(&elsewhere, None)
            .expect_err("a field edit of another field");
        assert!(
            matches!(
                &refused,
                tilo_actions::api::ApiError::Unavailable { code, .. } if code == "permission_denied"
            ),
            "{refused:?}"
        );
        assert_eq!(memo(&view).title, "Mine");
        assert!(memo(&view).lines.is_empty(), "no line was written");

        // A member the workspace lets write the whole document edits that field
        // through the same call: the refusal above is the grant, not the call.
        let mut whole = tilo_app::framework::AttachedView::open(
            definition,
            TEST_WORKSPACE,
            tilo_app::resource::DocumentCheckout::new(
                app.checkout().id.clone(),
                definition.resource_type.clone(),
            ),
            app.read_document(|doc| doc.clone().save()),
            &tilo_app::tilo_resource::MemberId::person("writer"),
            HarnessDevice::agent_granted(
            TEST_WORKSPACE,
            &tilo_app::tilo_resource::MemberId::person(LOCAL_USER),
            "writer",
            std::slice::from_ref(&TreePath::root().app(MemoApp::ID)),
            KindSet::READ_UNDOABLE,
        ),
            false,
        )
        .unwrap();
        whole.invoke_typed(&elsewhere, None).expect("a writer");
        assert_eq!(memo(&whole).lines.len(), 1);
    }
}

/// A custom surface that records what it was told about permissions.
#[derive(Default)]
struct AccessProbe {
    rect: Rect,
    changes: Changes,
}

impl Widget for AccessProbe {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _: &Theme,
        node_map: &mut std::collections::HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        taffy.widget_leaf(tilo_app::taffy::Style::default(), node_map, self)
    }

    fn apply_layout(&mut self, _: &TaffyTree<()>, _: NodeId, origin: Point) {
        self.rect = Rect::from_origin_size(origin, Size::ZERO);
    }

    fn name(&self) -> &'static str {
        "AccessProbe"
    }

    fn test_id(&self) -> Option<&str> {
        Some("access-probe")
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }
}

impl ResourceSurface<Memo> for AccessProbe {
    fn present(&mut self, _: &Rc<Memo>) {}

    fn attach(&mut self, cx: SurfaceCx<Memo>) {
        PROBE_CHANGES.with(|probe| *probe.borrow_mut() = Some(self.changes.clone()));
        PROBE_DISPATCHER.with(|probe| *probe.borrow_mut() = Some(cx.dispatcher()));
    }

    fn read_only_changed(&mut self, read_only: bool) {
        self.changes.borrow_mut().push(read_only);
    }
}
