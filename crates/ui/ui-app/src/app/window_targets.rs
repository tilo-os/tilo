// What a window's own content offers the shell by name, and the press that
// comes back (`crate::window_targets`).
//
// A window drawn by another process publishes nothing of the shell's: the app
// describes its controls over its `shell-ui` connection and answers a press on
// one through `App::dispatch_a11y_action`, which is the path an assistive
// technology's activation takes in the same window. One path, so a control a
// person presses, a screen reader activates and a session names are the same
// control.

#[cfg(feature = "native")]
use crate::window_targets::{MAX_TARGETS, TargetAction, WindowTarget};

/// What a read of the window's tree is good for, as far as what the tree is read from tells: the
/// marks of a change to it ([`App::mark_semantic_tree_stale`]), its layout passes, the widgets'
/// presentation epoch, and the frames drawn while it moved. Two reads at one `ReadAt` find the
/// same controls in the same places.
type ReadAt = [u64; 4];

impl App {
    /// The controls the window shows, as the frame on the screen placed them: what a listing
    /// names is what the person sees, never a tree a press has already moved and no frame has
    /// drawn ([`Self::keep_drawn_frame_targets`]). A listing before any frame has kept them reads
    /// the window afresh rather than answering nothing.
    #[cfg(feature = "native")]
    fn window_targets(&mut self) -> Vec<WindowTarget> {
        if self.accessibility.presented_at.is_none() {
            self.keep_now();
        }
        self.accessibility.presented_targets.clone()
    }

    /// What the window's tree stands at now ([`ReadAt`]), whatever a frame still owes it.
    #[cfg(feature = "native")]
    fn drawn_at(&self) -> ReadAt {
        [
            self.accessibility.semantic_tree_marks,
            self.layout.layouts,
            tilo_ui_base::widget::resource_presentation_epoch(),
            self.accessibility.moving_frames,
        ]
    }

    /// [`Self::drawn_at`] for a read between frames: `None` while the tree holds a change no frame
    /// has laid out (a sync, a rebuild, a relayout), which only a read of its own sees.
    #[cfg(feature = "native")]
    fn read_at(&self) -> Option<ReadAt> {
        (!self.needs_sync && !self.layout.structure_dirty && !self.layout.layout_dirty)
            .then(|| self.drawn_at())
    }

    /// Read the window as it stands and keep it as the frame on the screen, unless it is the
    /// frame already kept.
    #[cfg(feature = "native")]
    fn keep_now(&mut self) {
        let at = self.drawn_at();
        if self.accessibility.presented_at == Some(at) {
            return;
        }
        // The pass that told the shell these names read the same tree: the frame keeps what it
        // read, and neither walks the tree a second time.
        let shared = match &self.floating.press_names_sent {
            Told::Was(told) if self.floating.press_names_told == Some(at) => Some(told.clone()),
            _ => None,
        };
        let update = self.build_a11y_controls(1.0).0;
        self.accessibility.presented_points = Pointable::of(&update);
        let targets = shared.unwrap_or_else(|| Self::targets_of(self.shown_nodes(update)));
        self.accessibility.presented_targets = targets;
        self.accessibility.presented_at = Some(at);
    }

    /// Keep the controls the frame just drawn shows, for the listings read before the next one
    /// and for the person's presses made before it ([`Self::aim_at`]): called as the frame is
    /// completed, before the shell is told what it drew. A change the frame left undrawn is the
    /// next frame's, never this list's.
    ///
    /// Every frame of a moving window — a scroll's glide, a spinner, a sheet sliding in — and the
    /// frame its motion ends on places the controls anew though nothing marked them, so each is
    /// read; a frame that changed nothing (a caret blinking) reads nothing. The read is of what
    /// the window draws, never of the resources it publishes beside it, which grow with the rows
    /// a list has shown and none of which stands anywhere.
    #[cfg(feature = "native")]
    pub(super) fn keep_drawn_frame_targets(&mut self) {
        let moving = self.surface_moving(tilo_process_services::time::now())
            || self.semantic_tree_untracked();
        if moving || self.accessibility.moved {
            self.accessibility.moving_frames = self.accessibility.moving_frames.wrapping_add(1);
        }
        self.accessibility.moved = moving;
        self.keep_now();
    }

    /// The controls of this window's content as its accessibility tree
    /// exports them now, in reading order, each with where it stands in
    /// logical pixels and how wide and tall it is, and what it does
    /// ([`WindowTarget::identity`]) when it runs an app action: what a
    /// surface of the session names and presses, a sheet's and an app's
    /// window alike.
    ///
    /// The same list [`Self::window_targets`] hands a window's own app to
    /// the shell, read with one rule.
    #[cfg(feature = "native")]
    #[must_use]
    pub fn window_controls(&mut self) -> Vec<crate::window_targets::WindowControl> {
        self.window_targets()
            .into_iter()
            .map(|target| {
                let [x0, y0, x1, y1] = target.rect;
                let pressable = target.pressable();
                crate::window_targets::WindowControl {
                    name: target.name,
                    identity: target.identity,
                    rect: (x0, y0, x1 - x0, y1 - y0),
                    shown: target
                        .shown
                        .map(|[x0, y0, x1, y1]| (x0, y0, x1 - x0, y1 - y0)),
                    level: target.level,
                    selected: target.selected,
                    pressable,
                }
            })
            .collect()
    }

    /// The controls of this window's content as its accessibility tree
    /// exports them now, in reading order: named ones, with where each is
    /// drawn and what it answers.
    ///
    /// Read from the tree itself, so a control the window does not draw, one
    /// it hides, and one it answers nothing on is never offered.
    ///
    /// What the window says beside its controls — a status line, whose seat
    /// is the person's, a heading — and the regions it names, as a map of the
    /// world stands in the Maps window, follow them, as far as the room left
    /// allows: a person reads it there, and so does an agent or a test that
    /// asks what the window shows. The controls come first, so a long page of
    /// words never crowds out one of them; and a control's own words are not
    /// said again.
    #[cfg(feature = "native")]
    fn fresh_window_targets(&mut self) -> Vec<WindowTarget> {
        let update = self.build_a11y_controls(1.0).0;
        Self::targets_of(self.shown_nodes(update))
    }

    /// The nodes a window shows ([`seen`]) that a caller may point at, each with the part of it a
    /// scroll shows and whether the scrolls hold it wholly out of view: a control past an edge is
    /// listed as out of view with no part on the screen, so a caller finds it by its words and
    /// presses it by what it does.
    #[cfg(feature = "native")]
    fn shown_nodes(
        &self,
        update: tilo_ui_base::accesskit::TreeUpdate,
    ) -> Vec<(
        tilo_ui_base::accesskit::NodeId,
        tilo_ui_base::accesskit::Node,
        tilo_ui_base::accesskit::Rect,
        Option<tilo_ui_base::accesskit::Rect>,
    )> {
        let (nodes, mut seen_part) = seen(update);
        nodes
            .into_iter()
            .filter_map(|(node_id, described, bounds)| {
                let standing = bounds.or_else(|| self.standing_at(node_id))?;
                // The part a scroll shows is the part of the control a person sees: `None` when
                // the scrolls hold it wholly past their edge. The place its widget laid it out
                // in, and whether any scroll cuts it at all, stays with it either way.
                let cut = seen_part.remove(&node_id);
                let shown = cut.map_or(Some(standing), area);
                Some((node_id, described, standing, shown))
            })
            .collect()
    }

    /// Where the control `node` stands, for one the accessibility tree gives no bounds of: a row
    /// a scroll holds wholly past its edge keeps the place its widget laid it out in, so a caller
    /// finds it where it stands; whether any part of it shows, and where a press lands, is
    /// [`seen`]'s to say.
    #[cfg(feature = "native")]
    fn standing_at(
        &self,
        node: tilo_ui_base::accesskit::NodeId,
    ) -> Option<tilo_ui_base::accesskit::Rect> {
        // A widget's node is one past the taffy node it was laid out at (the bridge's
        // `widget_node_id`); one the tree made for a widget with none is no such node.
        let laid_out = taffy::NodeId::from(node.0.checked_sub(1)?);
        let rect = self
            .inspect_node(laid_out, |widget| widget.get_rect())
            .ok()?;
        area(tilo_ui_base::accesskit::Rect::new(
            rect.x0, rect.y0, rect.x1, rect.y1,
        ))
    }

    /// The controls, and then the words, of the nodes a window shows ([`seen`]), as
    /// [`Self::fresh_window_targets`] lists them.
    #[cfg(feature = "native")]
    fn targets_of(
        shown: Vec<(
            tilo_ui_base::accesskit::NodeId,
            tilo_ui_base::accesskit::Node,
            tilo_ui_base::accesskit::Rect,
            Option<tilo_ui_base::accesskit::Rect>,
        )>,
    ) -> Vec<WindowTarget> {
        let mut targets = Vec::new();
        let mut words: Vec<WindowTarget> = Vec::new();
        for (_, described, bounds, shown) in shown {
            let visible = shown.map(|shown| [shown.x0, shown.y0, shown.x1, shown.y1]);
            if targets.len() == MAX_TARGETS {
                break;
            }
            // A control is known by its name, or — where it invokes an app action or edits a
            // field and the toolkit gives it no words of its own — by what it does.
            let identity = described
                .author_id()
                .map(str::trim)
                .filter(|identity| !identity.is_empty());
            // Words the window says carry them as their value where they have no label; a
            // region it names says what stands there (the map of the world, a board).
            let says = matches!(
                described.role(),
                tilo_ui_base::accesskit::Role::Label
                    | tilo_ui_base::accesskit::Role::Paragraph
                    | tilo_ui_base::accesskit::Role::Heading
                    | tilo_ui_base::accesskit::Role::Group
            );
            let name = described
                .label()
                .or_else(|| says.then(|| described.value()).flatten())
                .map(str::trim)
                .filter(|name| !name.is_empty());
            let actions: Vec<TargetAction> =
                [TargetAction::Activate, TargetAction::ShowContextMenu]
                    .into_iter()
                    .filter(|action| takes_action(&described, *action))
                    .collect();
            // What a field holds, or the hint it shows while it is empty, stands inside it where
            // a person reads it: a caller finds those words too, as it does the words a region
            // says. A field's value is what a screen reader reads of it; its hint is the
            // description beside that value. The words are the field itself: a press on them
            // lands in the field, as a person's pointer on them does.
            //
            // A table's cell is named by its column and shows its value: the words a person reads
            // in the row are found as the cell's, as a field's typed words are.
            if matches!(
                described.role(),
                crate::accesskit::Role::TextInput
                    | crate::accesskit::Role::MultilineTextInput
                    | crate::accesskit::Role::Cell
            ) {
                // A single-line field's typed words are its value; a wrapping field's body is
                // read in the field, not as a control of its own. Either shows its hint while
                // it is empty.
                let value = if described.role() == crate::accesskit::Role::MultilineTextInput {
                    None
                } else {
                    described
                        .value()
                        .map(str::trim)
                        .filter(|shown| !shown.is_empty())
                };
                let shown = value
                    .or_else(|| {
                        described
                            .placeholder()
                            .map(str::trim)
                            .filter(|hint| !hint.is_empty())
                    })
                    .or_else(|| {
                        described
                            .description()
                            .map(str::trim)
                            .filter(|hint| !hint.is_empty())
                    });
                if let Some(shown) = shown
                    .filter(|shown| Some(*shown) != name)
                    .filter(|_| !described.is_read_only())
                {
                    words.push(WindowTarget {
                        role: format!("{:?}", described.role()),
                        name: shown.to_owned(),
                        identity: None,
                        rect: [bounds.x0, bounds.y0, bounds.x1, bounds.y1],
                        actions: actions.clone(),
                        level: described.level(),
                        selected: false,
                        shown: visible,
                    });
                }
            } else if written_in(&described)
                && let Some(shown) = described
                    .placeholder()
                    .map(str::trim)
                    .filter(|hint| !hint.is_empty())
                && Some(shown) != name
            {
                // A document a person writes in shows its hint where they type while it is empty:
                // those are the words a person reads there, so a caller finds them too and a press
                // on them puts the keyboard in the editor rather than beside it.
                words.push(WindowTarget {
                    role: format!("{:?}", described.role()),
                    name: shown.to_owned(),
                    identity: None,
                    rect: [bounds.x0, bounds.y0, bounds.x1, bounds.y1],
                    actions: actions.clone(),
                    level: described.level(),
                    selected: false,
                    shown: visible,
                });
            }
            if name.is_none() && identity.is_none() {
                continue;
            }
            // A container the view answers on (a drop target, the window's root) that has no
            // name and takes no press is no control a person or an agent can operate: listed, it
            // would be a nameless entry a caller has to reason around. A document the person
            // writes in (a note's body, a page) is the field it edits: a press there puts the
            // caret in it.
            if name.is_none()
                && actions.is_empty()
                && is_container(described.role())
                && !written_in(&described)
            {
                continue;
            }
            // What a region says — a heading, a sentence, a place that holds nothing — is words
            // however it is reached: a region that can hold the focus is still no control, and
            // its line under the title is what a person reads there.
            if identity.is_none() && says {
                if let Some(name) = name {
                    words.push(WindowTarget {
                        role: format!("{:?}", described.role()),
                        name: name.to_owned(),
                        identity: None,
                        rect: [bounds.x0, bounds.y0, bounds.x1, bounds.y1],
                        actions: Vec::new(),
                        level: described.level(),
                        selected: false,
                        shown: visible,
                    });
                    // What a region says stands there beyond its name — an empty state's
                    // message under its title — is what a person reads there, so a caller
                    // reads it too.
                    if let Some(said) = described.description() {
                        let said = said.trim();
                        if !said.is_empty() && said != name {
                            words.push(WindowTarget {
                                role: format!("{:?}", described.role()),
                                name: said.to_owned(),
                                identity: None,
                                rect: [bounds.x0, bounds.y0, bounds.x1, bounds.y1],
                                actions: Vec::new(),
                                level: described.level(),
                                selected: false,
                                shown: visible,
                            });
                        }
                    }
                }
                continue;
            }
            // Every control the window draws is one to name, however many run one action: a
            // table's six Sit here buttons each seat someone in another seat (each says its seat
            // in what it does), a composer's field sends on Enter and its Send button on a press,
            // and a person, a screen reader and an agent each reach the one they mean. The same
            // control offered twice — the bar's primary and the empty state presenting it, one
            // call under one name and role — is one control: it is listed once, where the window
            // reads it first.
            let role = format!("{:?}", described.role());
            let name = name.unwrap_or_default();
            if let Some(identity) = identity
                && targets.iter().any(|known: &WindowTarget| {
                    known.identity.as_deref() == Some(identity)
                        && known.role == role
                        && known.name == name
                })
            {
                continue;
            }
            targets.push(WindowTarget {
                role,
                name: name.to_owned(),
                identity: identity.map(str::to_owned),
                rect: [bounds.x0, bounds.y0, bounds.x1, bounds.y1],
                actions,
                level: described.level(),
                // A strip's chosen segment carries its choice as a toggle's on state, a swatch as
                // a list item's selected one: both mean the same to a caller, that this control
                // is the chosen one.
                shown: visible,
                selected: described.is_selected().unwrap_or(false)
                    || matches!(
                        described.toggled(),
                        Some(tilo_ui_base::accesskit::Toggled::True)
                    ),
            });
        }
        for said in words {
            if targets.len() == MAX_TARGETS {
                break;
            }
            // The words a control carries are its name already: a button's label is the
            // button, not a line of its own beside it.
            let [x0, y0, x1, y1] = said.rect;
            let carried = targets.iter().any(|control: &WindowTarget| {
                let [cx0, cy0, cx1, cy1] = control.rect;
                control.name == said.name && x0 >= cx0 && y0 >= cy0 && x1 <= cx1 && y1 <= cy1
            });
            if !carried {
                targets.push(said);
            }
        }
        targets
    }

    /// Act on the control `name` of this window's content, of `role`, as
    /// `action` says, through the assistive technology path: a control that
    /// does not handle it itself is pressed where it is drawn, as the app's
    /// own window answers a screen reader. A control the window no longer
    /// shows acts nothing.
    ///
    /// It is found in the tree as it stands now, not by an id a description
    /// handed out earlier: a layout between the two renumbers the window's
    /// nodes, and the name it goes by is what the person and the session see.
    /// A caller that names it by `identity` names what it does instead, which
    /// the window's composition does not move and no language renames.
    /// The nodes a press by `name`, `role` or `identity` reaches, in the order a press takes
    /// them: what the window's content offers now. An open dialog is the window a person works
    /// in: what it holds by `name` answers before a control of the chrome behind it that goes
    /// by the same words, whatever identity the press carried.
    #[cfg(feature = "native")]
    fn pressable_matching(
        &mut self,
        name: &str,
        role: &str,
        identity: Option<&str>,
        action: TargetAction,
    ) -> Vec<(
        tilo_ui_base::accesskit::NodeId,
        tilo_ui_base::accesskit::Node,
    )> {
        // What the window shows stands laid out before a press finds it by name: a widget the
        // composition replaced since the last frame leaves the layout's node map behind the
        // tree, and a node found in that map is not one the action below can act on — the press
        // runs nothing, silently. The build a frame makes before input reaches the window runs
        // now, as it does for input handed between frames.
        let mut damage = crate::app::SurfaceDamage::default();
        self.surface_build_tree(&mut damage);
        // The name a caller reads is the one described, trimmed as it was listed, so a
        // description padded around its text still presses. What it does names it on its own:
        // the role is the caller's reading of it, and a control that does one thing is the one
        // control.
        let shows = |described: &tilo_ui_base::accesskit::Node| {
            let known = if let Some(identity) = identity {
                described.author_id() == Some(identity)
            } else {
                // A press the shell held for this window names no role: the window's own tree is
                // what finds the control, by the words the person and the shell read.
                let matches_role = role.is_empty() || format!("{:?}", described.role()) == role;
                // A field is also reached by the words it shows a person: the hint while it
                // is empty, or the text it holds. Those words stand in the field, so a press
                // on them is a press on the field itself.
                let shows_words = shows_words_in(described, name);
                matches_role && (described.label().map(str::trim) == Some(name) || shows_words)
            };
            known && takes_action(described, action)
        };
        // The same words, named without an identity: the control a person sees by that name,
        // wherever a press by an identity the chrome gave is aimed.
        let shows_by_name = |described: &tilo_ui_base::accesskit::Node| {
            let matches_role = role.is_empty() || format!("{:?}", described.role()) == role;
            let shows_words = shows_words_in(described, name);
            matches_role
                && (described.label().map(str::trim) == Some(name) || shows_words)
                && (described.is_disabled() || takes_action(described, action))
        };
        let tree = self.build_a11y_tree_update(1.0);
        let in_dialog = under_open_dialogs(&tree.nodes);
        // A control a scroll holds out of view is listed, so a caller finds it by its words, and
        // a press by name takes its action, where it has no place to point at. A node the tree
        // gives no bounds of and no scroll holds is none a press by name reaches.
        let (nodes, seen_part) = seen(tree);
        let shown: Vec<(
            tilo_ui_base::accesskit::NodeId,
            tilo_ui_base::accesskit::Node,
        )> = nodes
            .into_iter()
            .filter_map(|(id, mut described, bounds)| {
                // A control a scroll holds wholly past its edge is still listed, and a press on
                // its name goes through its action: it has no place on the screen to point at.
                let stranded = bounds.is_none()
                    && (described.is_hidden()
                        || described.role() == tilo_ui_base::accesskit::Role::Window
                        || !seen_part.contains_key(&id));
                if stranded {
                    return None;
                }
                if let Some(part) = seen_part.get(&id) {
                    // The part a person sees is the only place a press lands: a control the
                    // scrolls cut away, or the window's own edge does, keeps no place at all.
                    described.set_bounds(pressed_area(*part).unwrap_or_default());
                }
                Some((id, described))
            })
            .collect();
        if !in_dialog.is_empty() {
            let in_dialog_by_name: Vec<(
                tilo_ui_base::accesskit::NodeId,
                tilo_ui_base::accesskit::Node,
            )> = shown
                .iter()
                .filter(|(id, described)| in_dialog.contains(id) && shows_by_name(described))
                .cloned()
                .collect();
            if !in_dialog_by_name.is_empty() {
                // A disabled answer still owns its name. Never redirect it
                // to an enabled namesake behind the dialog.
                return in_dialog_by_name
                    .into_iter()
                    .filter(|(_, node)| !node.is_disabled())
                    .collect();
            }
        }
        shown
            .into_iter()
            .filter(|(_, described)| shows(described))
            .collect()
    }

    /// Press the control the window offers by `name` and `role`, or by `identity`, as `action`
    /// says. `press` is the serial the compositor issued for it as the person's, when the shell
    /// pressed for them: a call the press makes names it, and is theirs.
    #[cfg(feature = "native")]
    fn press_window_target(
        &mut self,
        name: &str,
        role: &str,
        identity: Option<&str>,
        action: TargetAction,
        press: Option<u32>,
    ) -> bool {
        let verb = match action {
            TargetAction::Activate => tilo_ui_base::a11y::Action::Activate,
            TargetAction::ShowContextMenu => tilo_ui_base::a11y::Action::ShowContextMenu,
        };
        let nodes = self.pressable_matching(name, role, identity, action);
        // A field and the button that saves it share the identity of the action they serve: the
        // button runs it, and pressing what a control does is the button's, where the field
        // answers only where no other control does.
        let editing = |described: &tilo_ui_base::accesskit::Node| {
            matches!(
                described.role(),
                tilo_ui_base::accesskit::Role::TextInput
                    | tilo_ui_base::accesskit::Role::MultilineTextInput
            )
        };
        let mut ordered: Vec<(
            tilo_ui_base::accesskit::NodeId,
            tilo_ui_base::accesskit::Node,
        )> = Vec::with_capacity(nodes.len());
        if identity.is_some() {
            ordered.extend(
                nodes
                    .iter()
                    .filter(|(_, described)| !editing(described))
                    .cloned(),
            );
            ordered.extend(
                nodes
                    .iter()
                    .filter(|(_, described)| editing(described))
                    .cloned(),
            );
        } else {
            ordered.extend(nodes.iter().cloned());
        }
        if ordered.is_empty() {
            return false;
        }
        // One name can stand on more than one node in reading order: the list's row and the row
        // a view draws inside it. The first node that handles the action is the one pressed; a
        // node that leaves it to the pointer is clicked where it stands only when no node
        // handles it, so a press is never only a select beside the control it meant.
        let mut pointer = None;
        for (node, described) in ordered {
            match self.dispatch_a11y_action_pressed(node, &verb, press) {
                Ok(None) => return true,
                Ok(Some(_)) => {
                    // A press that falls back to the pointer lands on the part a person sees.
                    if let Some(shown) = described.bounds().and_then(area) {
                        pointer.get_or_insert((
                            (shown.x0 + shown.x1) / 2.0,
                            (shown.y0 + shown.y1) / 2.0,
                        ));
                    }
                }
                Err(_) => {}
            }
        }
        let Some((x, y)) = pointer else {
            return false;
        };
        self.dispatch_semantic_click(x, y);
        true
    }

    /// Act on the control that does `identity` in this window's content, as
    /// `action` says: the one route [`Self::press_window_target`] takes, found
    /// by what the control does.
    #[cfg(feature = "native")]
    pub fn press_window_control(&mut self, identity: &str, action: TargetAction) -> bool {
        self.press_window_target("", "", Some(identity), action, None)
    }

    /// [`Self::press_window_control`], as the press `press` of the person's when it names one:
    /// the call the control makes is theirs, and the input typed straight after the press waits
    /// for what it opened.
    #[cfg(feature = "native")]
    pub fn press_window_control_pressed(
        &mut self,
        identity: &str,
        action: TargetAction,
        press: Option<u32>,
    ) -> bool {
        self.press_window_target("", "", Some(identity), action, press)
    }

    /// Tell the shell what the window's content offers by name, when the tree
    /// it is read from changed: a pass that changed nothing sends nothing and
    /// walks nothing.
    #[cfg(feature = "native")]
    fn send_window_targets(
        &mut self,
        client: &mut FloatingSurfaceServiceClient,
        instance: Option<u64>,
    ) -> Result<(), String> {
        let Some(targets) = self.window_press_names_to_tell() else {
            return Ok(());
        };
        client.send(
            &crate::floating_surface::FloatingSurfaceClientMessage::WindowPressNames {
                targets,
                instance,
            },
        )
    }

    /// Tell the shell what assistive technology reads of this window, when the tree it is read
    /// from changed ([`ReadAt`]): a pass that changed nothing sends nothing and walks nothing. The
    /// session publishes it for this window over AT-SPI and sends back what a client asks
    /// ([`Self::receive_accessibility_action`]); off a session the window publishes it itself,
    /// through the platform adapter.
    ///
    /// What goes is what changed since the tree last told: the session keeps the rest. The
    /// resources the window publishes beside its controls go again only when they changed, so a
    /// scroll's glide over a list whose rows published thousands of actions tells the rows it
    /// moved, not the actions.
    #[cfg(feature = "native")]
    fn send_accessibility_tree(
        &mut self,
        client: &mut FloatingSurfaceServiceClient,
        instance: Option<u64>,
    ) -> Result<(), String> {
        let at = self.read_at();
        let name = self
            .window
            .shown_title
            .clone()
            .or_else(|| self.window.title.clone())
            .unwrap_or_default();
        if at.is_some()
            && self.floating.accessibility_told == at
            && self
                .floating
                .accessibility_name_told
                .as_ref()
                .is_some_and(|(told, _)| *told == name)
        {
            return Ok(());
        }
        self.floating.accessibility_told = at;
        let (mut tree, publishes) = self.build_a11y_controls(self.accessibility.export_scale);
        let mut published = Vec::new();
        if publishes {
            let now = [
                self.actions.resource_generation.get(),
                tilo_ui_base::i18n::I18nManager::revision(),
            ];
            let (at, mut top, mut told) = self.floating.resources_told.take().unwrap_or_default();
            if at != Some(now) {
                let (nodes, holds) = tilo_ui_base::accesskit_bridge::resource_nodes(
                    &self.collect_declared_resources(),
                );
                published = changed_since(&mut told, nodes);
                top = holds;
            }
            publish_beside(&mut tree, (Vec::new(), top.clone()));
            self.floating.resources_told = Some((Some(now), top, told));
        } else {
            self.floating.resources_told = None;
        }
        if !name.is_empty() {
            tilo_ui_base::accesskit_bridge::name_window(&mut tree, &name);
        }
        let mut nodes = changed_since(
            &mut self.floating.accessibility_nodes,
            std::mem::take(&mut tree.nodes),
        );
        nodes.append(&mut published);
        let said = Some((name.clone(), tree.focus));
        if nodes.is_empty() && self.floating.accessibility_name_told == said {
            return Ok(());
        }
        self.floating.accessibility_name_told = said;
        tree.nodes = nodes;
        client.send(
            &crate::floating_surface::FloatingSurfaceClientMessage::AccessibilityTree {
                tree,
                name,
                instance,
            },
        )
    }

    /// What this window's content offers by name, when it differs from what
    /// the shell was told last: `None` for a pass whose tree and placement changed nothing. What
    /// it answers is what the shell is told from now on.
    ///
    /// The controls a press by name reaches, drawn or not: the controls the frame draws, and any
    /// the window's tree holds that no frame draws yet, standing nowhere. This is the one place
    /// such a control is added — a list's row past its edge or not laid out, a dialog's control
    /// before its frame — and every one added here is reachable by name and by what it does, and
    /// never listed: the listing is the frame on the screen ([`Self::tell_shell_the_drawn_frame`]).
    #[cfg(feature = "native")]
    fn press_names(&mut self) -> Vec<WindowTarget> {
        self.fresh_window_targets()
    }

    /// The names of the controls the window's tree holds now, drawn or not: what a press by name
    /// reaches before the frame that draws the control, which the window holds until it draws it.
    /// A listing never reads these; it reads the frame on the screen
    /// ([`Self::tell_shell_the_drawn_frame`]).
    #[cfg(feature = "native")]
    fn window_press_names_to_tell(&mut self) -> Option<Vec<WindowTarget>> {
        // What the window shows is its tree as the layout last placed it: a control stands
        // where that pass put it. A pass that laid the tree out again is read again, though the
        // tree says the same words: the shell is told what the window shows, never what it
        // showed before the paint.
        let at = self.read_at();
        if at.is_some() && self.floating.press_names_told == at {
            return None;
        }
        // What this window's own controls are, as they stand at `at`: the kept frame's list where
        // the frame read the same tree, so neither walks it a second time.
        let targets = if at.is_some() && self.accessibility.presented_at == at {
            self.accessibility.presented_targets.clone()
        } else {
            self.press_names()
        };
        self.floating.press_names_told = at;
        if self.floating.press_names_sent.was(&targets) {
            return None;
        }
        self.floating.press_names_sent = Told::Was(targets.clone());
        Some(targets)
    }

    /// What this window's content offers by name, once a frame has drawn the tree it is read from
    /// ([`Self::window_press_names_to_tell`]): a surface app's window, which the session places where
    /// it says and presses a control where it stands, keeps the controls of the frame the person
    /// sees until a frame draws this tree.
    #[cfg(feature = "native")]
    #[cfg_attr(
        not(all(feature = "model", feature = "local-daemons")),
        allow(
            dead_code,
            reason = "only a surface app's window, which Tilo's model runs, keeps its drawn frame's controls"
        )
    )]
    fn window_targets_to_tell_drawn(&mut self) -> Option<Vec<WindowTarget>> {
        let at = self.accessibility.presented_at?;
        if self.floating.window_targets_told == Some(at) {
            return None;
        }
        self.floating.window_targets_told = Some(at);
        let targets = self.accessibility.presented_targets.clone();
        if self.floating.window_targets_sent.was(&targets) {
            return None;
        }
        self.floating.window_targets_sent = Told::Was(targets.clone());
        Some(targets)
    }

    /// Tell the shell what the frame just drawn shows of this window: the controls it offers where
    /// that frame placed them, and the tree assistive technology reads of it. A pass that sends
    /// between frames runs before the next paint, so a window that only told the shell then was
    /// always a frame behind: the page it listed was the one before the one on screen.
    ///
    /// The tree is read as the frame drew it. A sync still owed belongs to the next frame, which
    /// tells again, so a pending change never holds back what this frame presented.
    #[cfg(feature = "native")]
    pub(super) fn tell_shell_the_drawn_frame(&mut self) {
        // The frame was completed and its controls kept ([`Self::keep_drawn_frame_targets`]): a
        // frame that moved nothing says what the shell was already told.
        let Some(at) = self.accessibility.presented_at else {
            return;
        };
        if self.floating.window_targets_told == Some(at) {
            return;
        }
        let Some(mut client) = self.floating.client.take() else {
            return;
        };
        let instance = self
            .window
            .instance
            .or_else(crate::shell_tabs::launch_instance);
        let targets = self.accessibility.presented_targets.clone();
        let told = if self.floating.window_targets_sent.was(&targets) {
            Ok(())
        } else {
            self.floating.window_targets_sent = Told::Was(targets.clone());
            client.send(
                &crate::floating_surface::FloatingSurfaceClientMessage::WindowTargets {
                    targets,
                    instance,
                },
            )
        };
        let told = told.and_then(|()| self.send_accessibility_tree(&mut client, instance));
        if let Err(error) = told {
            tracing::warn!(%error, "the window could not tell the shell what it drew");
            self.reattach_after_floating_service_loss();
            return;
        }
        self.floating.window_targets_told = Some(at);
        self.floating.client = Some(client);
    }

    /// A surface app's window, which the session places itself and reaches
    /// over the surface's actions socket rather than a `shell-ui` connection
    /// ([`crate::surface_peer`]): it is told what the window offers by name,
    /// and the presses it asked of those controls are acted on here, as a
    /// desktop window acts on the shell's. Whether a press changed anything.
    #[cfg(all(feature = "native", feature = "model", feature = "local-daemons"))]
    pub(super) fn serve_surface_window(&mut self) -> bool {
        if !crate::surface_peer::hosted() {
            return false;
        }
        let mut pressed = false;
        for press in crate::surface_peer::take_presses() {
            // A press comes after the input the session sent before it: a save pressed as the
            // person's typing is still on its way reads every character typed, and runs behind
            // the presses before it.
            self.receive_press(
                &press.name,
                &press.role,
                press.identity.as_deref(),
                press.action,
                // A surface app's press came over its own socket, from no compositor that saw
                // the person make it: its calls are the app's own.
                (press.after_input, None),
            );
            pressed = true;
        }
        if let Some(targets) = self.window_targets_to_tell_drawn() {
            crate::surface_peer::publish_targets(targets);
        }
        pressed
    }

    /// A surface app's window tells the session the controls the frame it just drew shows, as a
    /// window tells its shell ([`Self::tell_shell_the_drawn_frame`]): the pass that serves the
    /// surface runs between frames, when a change the next frame draws already stands, so a
    /// surface told only there listed the frame before the one on screen — the sheet it drew
    /// after a press never listed until nothing was left to draw.
    #[cfg(all(feature = "native", feature = "model", feature = "local-daemons"))]
    pub(super) fn tell_surface_the_drawn_frame(&mut self) {
        if !crate::surface_peer::hosted() {
            return;
        }
        if let Some(targets) = self.window_targets_to_tell_drawn() {
            crate::surface_peer::publish_targets(targets);
        }
    }
}

/// The nodes of `nodes` that differ from what `told` holds, which holds `nodes` from now on: what
/// a tree told before needs to be told of them.
#[cfg(feature = "native")]
fn changed_since(
    told: &mut std::collections::HashMap<
        tilo_ui_base::accesskit::NodeId,
        tilo_ui_base::accesskit::Node,
    >,
    nodes: Vec<(
        tilo_ui_base::accesskit::NodeId,
        tilo_ui_base::accesskit::Node,
    )>,
) -> Vec<(
    tilo_ui_base::accesskit::NodeId,
    tilo_ui_base::accesskit::Node,
)> {
    let before = std::mem::take(told);
    let mut changed = Vec::new();
    for (id, node) in nodes {
        if before.get(&id) != Some(&node) {
            changed.push((id, node.clone()));
        }
        told.insert(id, node);
    }
    changed
}

/// The nodes inside the window's open dialogs, by id: a press by name reaches what a dialog
/// holds before the chrome behind it, where the two go by the same words.
#[cfg(feature = "native")]
fn under_open_dialogs(
    nodes: &[(
        tilo_ui_base::accesskit::NodeId,
        tilo_ui_base::accesskit::Node,
    )],
) -> std::collections::HashSet<tilo_ui_base::accesskit::NodeId> {
    use std::collections::{HashMap, HashSet};
    let by_id: HashMap<_, _> = nodes.iter().map(|(id, node)| (*id, node)).collect();
    let mut inside: HashSet<_> = HashSet::new();
    let mut open: Vec<_> = nodes
        .iter()
        .filter(|(_, node)| node.role() == tilo_ui_base::accesskit::Role::Dialog && node.is_modal())
        .map(|(id, _)| *id)
        .collect();
    while let Some(id) = open.pop() {
        if !inside.insert(id) {
            continue;
        }
        if let Some(node) = by_id.get(&id) {
            open.extend(node.children());
        }
    }
    inside
}

/// Where `described` stands when a person can point at it: the area the tree gives it, `None`
/// for the window itself, a hidden node, and a control drawn nowhere. A control a scroll holds
/// wholly past an edge keeps the place it was laid out in, above the window's top too, so a
/// caller finds it where it stands; the part a person sees, and whether any of it shows, is
/// [`seen`]'s to say.
#[cfg(feature = "native")]
fn pressable(described: &tilo_ui_base::accesskit::Node) -> Option<tilo_ui_base::accesskit::Rect> {
    if described.role() == tilo_ui_base::accesskit::Role::Window || described.is_hidden() {
        return None;
    }
    described.bounds().and_then(area)
}

/// `bounds` when it is a rectangle with an area: where a control stands, as it was laid out,
/// whether or not the window shows that place.
#[cfg(feature = "native")]
fn area(bounds: tilo_ui_base::accesskit::Rect) -> Option<tilo_ui_base::accesskit::Rect> {
    (bounds.x0.is_finite()
        && bounds.y0.is_finite()
        && bounds.x1.is_finite()
        && bounds.y1.is_finite()
        && bounds.x1 > bounds.x0
        && bounds.y1 > bounds.y0)
        .then_some(bounds)
}

/// What a window holds: the nodes of `update` a person can point at, in reading order, each with
/// the area the tree gives it ([`pressable`]) — a row a scroll holds wholly past its edge has
/// none, and stands where its widget laid it out (`App::standing_at`); and, for each node a scroll
/// cuts, the part of it the scroll shows, whose absence says the scroll holds it out of view. A
/// menu, a dialog or a tooltip is drawn over the window wherever it opens, so the scrolls around
/// where it opened from cut nothing of it.
#[cfg(feature = "native")]
fn seen(
    update: tilo_ui_base::accesskit::TreeUpdate,
) -> (
    Vec<(
        tilo_ui_base::accesskit::NodeId,
        tilo_ui_base::accesskit::Node,
        Option<tilo_ui_base::accesskit::Rect>,
    )>,
    std::collections::HashMap<tilo_ui_base::accesskit::NodeId, tilo_ui_base::accesskit::Rect>,
) {
    let (shown, seen_part) = seen_at(&update);
    let ids: std::collections::HashMap<usize, tilo_ui_base::accesskit::NodeId> = update
        .nodes
        .iter()
        .enumerate()
        .map(|(at, (id, _))| (at, *id))
        .collect();
    let mut nodes: Vec<_> = update.nodes.into_iter().map(Some).collect();
    let nodes = shown
        .into_iter()
        .filter_map(|(at, bounds)| {
            let (id, node) = nodes.get_mut(at)?.take()?;
            Some((id, node, bounds))
        })
        .collect();
    let seen_part = seen_part
        .into_iter()
        .filter_map(|(at, part)| Some((*ids.get(&at)?, part)))
        .collect();
    (nodes, seen_part)
}

/// [`seen`], as where each node stands in `update.nodes`, for a caller that reads the nodes in
/// place; and the part of it each scroll shows, for the ones a scroll cuts.
#[cfg(feature = "native")]
fn seen_at(
    update: &tilo_ui_base::accesskit::TreeUpdate,
) -> (
    Vec<(usize, Option<tilo_ui_base::accesskit::Rect>)>,
    std::collections::HashMap<usize, tilo_ui_base::accesskit::Rect>,
) {
    use tilo_ui_base::accesskit::{NodeId, Rect, Role};
    let index: std::collections::HashMap<NodeId, usize> = update
        .nodes
        .iter()
        .enumerate()
        .map(|(at, (id, _))| (*id, at))
        .collect();
    let held: std::collections::HashSet<NodeId> = update
        .nodes
        .iter()
        .flat_map(|(_, node)| node.children().iter().copied())
        .collect();
    // The part of the window each node may be seen in, from the scrolls around it: `None` for a
    // node not reached yet, `Some(None)` for one no scroll cuts.
    let mut clips: Vec<Option<Option<Rect>>> = vec![None; update.nodes.len()];
    let mut open: Vec<(usize, Option<Rect>)> = update
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, (id, _))| !held.contains(id))
        .map(|(at, _)| (at, None))
        .collect();
    while let Some((at, clip)) = open.pop() {
        if clips[at].is_some() {
            continue;
        }
        clips[at] = Some(clip);
        let node = &update.nodes[at].1;
        let inner = match node.role() {
            Role::Menu
            | Role::MenuBar
            | Role::MenuListPopup
            | Role::Dialog
            | Role::AlertDialog
            | Role::Tooltip => None,
            _ if node.clips_children() => match (clip, node.bounds()) {
                (Some(outer), Some(own)) => Some(outer.intersect(own)),
                (outer, own) => outer.or(own),
            },
            _ => clip,
        };
        open.extend(
            node.children()
                .iter()
                .filter_map(|child| index.get(child))
                .map(|child| (*child, inner)),
        );
    }
    // A control a scroll holds past its edge is still a control the window holds: a reader of
    // the tree finds it by its words. Only the part a scroll shows is a place to point at:
    // `seen_at` keeps that part for each node the scrolls cut, and one with none of it shows is
    // listed as out of view.
    let mut nodes = Vec::with_capacity(update.nodes.len());
    let mut seen_part = std::collections::HashMap::new();
    for (at, ((_, node), clip)) in update.nodes.iter().zip(clips).enumerate() {
        let bounds = pressable(node);
        // Every node a scroll holds stands in its part of the scroll's window; one the tree gives
        // no bounds of its own stands nowhere in it, so no part of it shows.
        if let Some(clip) = clip.flatten() {
            seen_part.insert(at, bounds.unwrap_or(Rect::ZERO).intersect(clip));
        }
        nodes.push((at, bounds));
    }
    (nodes, seen_part)
}

/// Where a control is pressed on the window it is shown in: the part of its described bounds that
/// stands on the window. A row drawn full-bleed past the window's edge — a list row inset to its
/// page's margin — stands on the window from its edge on, and nothing of it lies outside where a
/// press or a reader's point lands. `None` when the bounds are no rectangle, or no part of it is
/// on the window at all.
#[cfg(feature = "native")]
fn pressed_area(bounds: tilo_ui_base::accesskit::Rect) -> Option<tilo_ui_base::accesskit::Rect> {
    if !(bounds.x0.is_finite()
        && bounds.y0.is_finite()
        && bounds.x1.is_finite()
        && bounds.y1.is_finite())
        || bounds.x1 <= bounds.x0
        || bounds.y1 <= bounds.y0
    {
        return None;
    }
    let inside = tilo_ui_base::accesskit::Rect {
        x0: bounds.x0.max(0.0),
        y0: bounds.y0.max(0.0),
        x1: bounds.x1,
        y1: bounds.y1,
    };
    (inside.x1 > inside.x0 && inside.y1 > inside.y0).then_some(inside)
}

#[cfg(all(test, feature = "native"))]
mod pressed_area_tests {
    use super::pressed_area;

    #[test]
    fn a_control_reaches_no_further_than_the_window_it_stands_on() {
        // A list row inset to its page's margin: its background starts eight points left of the
        // window, where the window's edge is what a press can reach.
        let row = tilo_ui_base::accesskit::Rect {
            x0: -8.0,
            y0: 157.0,
            x1: 1288.0,
            y1: 193.0,
        };
        assert_eq!(
            pressed_area(row),
            Some(tilo_ui_base::accesskit::Rect {
                x0: 0.0,
                y0: 157.0,
                x1: 1288.0,
                y1: 193.0
            })
        );
        // A control fully past the window's edge, or none at all, is nothing to press.
        assert_eq!(
            pressed_area(tilo_ui_base::accesskit::Rect {
                x0: -20.0,
                y0: -10.0,
                x1: -8.0,
                y1: -5.0
            }),
            None
        );
        assert_eq!(
            pressed_area(tilo_ui_base::accesskit::Rect {
                x0: 4.0,
                y0: 6.0,
                x1: 4.0,
                y1: 24.0
            }),
            None
        );
        assert_eq!(
            pressed_area(tilo_ui_base::accesskit::Rect {
                x0: f64::NAN,
                y0: 0.0,
                x1: 8.0,
                y1: 8.0
            }),
            None
        );
    }
}

/// Whether `described` is a document the person writes in: one that takes the keyboard and is
/// not read-only.
#[cfg(feature = "native")]
fn written_in(described: &tilo_ui_base::accesskit::Node) -> bool {
    described.role() == crate::accesskit::Role::Document
        && described.supports_action(crate::accesskit::Action::Focus)
        && !described.is_read_only()
}

/// Whether `described` shows the words `name` inside it: a field's hint while it is empty or the
/// text it holds, and a document's hint or the words it holds. A document's description is its
/// keyboard instructions, which are never drawn, so it is not one of its words.
#[cfg(feature = "native")]
fn shows_words_in(described: &tilo_ui_base::accesskit::Node, name: &str) -> bool {
    let words: [Option<&str>; 3] = match described.role() {
        tilo_ui_base::accesskit::Role::TextInput
        | tilo_ui_base::accesskit::Role::MultilineTextInput => {
            // A read-only field takes no press, by its words or otherwise.
            if described.is_read_only() {
                return false;
            }
            [
                described.description(),
                described.value(),
                described.placeholder(),
            ]
        }
        tilo_ui_base::accesskit::Role::Document => {
            [described.placeholder(), described.value(), None]
        }
        _ => return false,
    };
    words
        .into_iter()
        .flatten()
        .any(|shown| shown.trim() == name)
}

/// Whether `described` answers `action`: it supports the accessibility action itself, or — for an
/// activation — it is a written-in document whose hint is the words the caller pressed, which
/// takes the keyboard through its own focus.
#[cfg(feature = "native")]
fn takes_action(described: &tilo_ui_base::accesskit::Node, action: TargetAction) -> bool {
    if described.is_disabled() {
        return false;
    }
    described.supports_action(action.accesskit())
        || (matches!(action, TargetAction::Activate)
            && written_in(described)
            && described
                .placeholder()
                .is_some_and(|hint| !hint.trim().is_empty()))
}

/// Whether `role` is a container rather than a control: what holds controls and words, never
/// pressed or edited itself.
#[cfg(feature = "native")]
fn is_container(role: crate::accesskit::Role) -> bool {
    use crate::accesskit::Role;
    matches!(
        role,
        Role::GenericContainer
            | Role::Group
            | Role::Pane
            | Role::ScrollView
            | Role::List
            | Role::ListBox
            | Role::Tree
            | Role::Grid
            | Role::Table
            | Role::Document
            | Role::Canvas
            | Role::Section
            | Role::Region
            | Role::Unknown
    )
}

/// What a person sees at one place in the window, as its tree describes it: a control, or words,
/// a picture, a dialog. A press is taken by what is drawn topmost where it is made: a control, or
/// the control it stands in, or nothing when what is drawn there takes no press.
#[cfg(feature = "native")]
#[derive(Clone, Debug)]
pub(crate) struct Pointable {
    identity: Option<String>,
    name: String,
    role: String,
    /// The part of it a person sees, in logical pixels.
    rect: [f64; 4],
    /// It stands behind an open dialog, which takes every press made over it.
    behind: bool,
    /// A press on it runs it.
    pressable: bool,
    /// It is a control that takes no press now: a press on it reaches nothing, not what it
    /// stands in.
    disabled: bool,
    /// What it stands in, among the list: a press on words in a button is the button's.
    parent: Option<usize>,
    /// Where it is drawn among the rest: what is drawn later stands over what is drawn before.
    order: usize,
}

#[cfg(feature = "native")]
impl Pointable {
    /// What a person sees in the window `update` describes, in reading order: every node drawn
    /// that is more than a container holding others ([`is_container`]).
    pub(super) fn of(update: &tilo_ui_base::accesskit::TreeUpdate) -> Vec<Self> {
        use std::collections::HashMap;
        let nodes = &update.nodes;
        let index: HashMap<_, _> = nodes
            .iter()
            .enumerate()
            .map(|(at, (id, _))| (*id, at))
            .collect();
        let mut parent: Vec<Option<usize>> = vec![None; nodes.len()];
        for (at, (_, node)) in nodes.iter().enumerate() {
            for child in node.children() {
                if let Some(&child) = index.get(child) {
                    parent[child] = Some(at);
                }
            }
        }
        // The order the window paints in: a node, then each of its children in turn.
        let mut order = vec![usize::MAX; nodes.len()];
        let mut painted = 0;
        let mut open: Vec<usize> = (0..nodes.len())
            .rev()
            .filter(|&at| parent[at].is_none())
            .collect();
        while let Some(at) = open.pop() {
            if order[at] != usize::MAX {
                continue;
            }
            order[at] = painted;
            painted += 1;
            open.extend(
                nodes[at]
                    .1
                    .children()
                    .iter()
                    .rev()
                    .filter_map(|child| index.get(child).copied()),
            );
        }
        let inside = under_open_dialogs(nodes);
        let modal = !inside.is_empty();
        let mut listed: Vec<Option<usize>> = vec![None; nodes.len()];
        let mut points = Vec::new();
        let (shown, seen_part) = seen_at(update);
        for (at, bounds) in shown {
            // A press lands on the part of a control the window shows: one a scroll holds past
            // its edge is no place to point at.
            let bounds = seen_part.get(&at).copied().or(bounds);
            let Some(bounds) = bounds.and_then(pressed_area) else {
                continue;
            };
            let (id, described) = &nodes[at];
            let acts = [TargetAction::Activate, TargetAction::ShowContextMenu]
                .into_iter()
                .any(|action| described.supports_action(action.accesskit()));
            if is_container(described.role()) && !acts {
                continue;
            }
            listed[at] = Some(points.len());
            points.push(Self {
                identity: described
                    .author_id()
                    .map(str::trim)
                    .filter(|identity| !identity.is_empty())
                    .map(str::to_owned),
                name: described
                    .label()
                    .map(str::trim)
                    .unwrap_or_default()
                    .to_owned(),
                role: format!("{:?}", described.role()),
                rect: [bounds.x0, bounds.y0, bounds.x1, bounds.y1],
                behind: modal && !inside.contains(id),
                pressable: acts && !described.is_disabled(),
                disabled: described.is_disabled(),
                parent: None,
                order: order[at],
            });
        }
        for (at, point) in listed.iter().enumerate() {
            let Some(point) = *point else {
                continue;
            };
            let mut up = parent[at];
            while let Some(node) = up {
                if let Some(holder) = listed[node] {
                    points[point].parent = Some(holder);
                    break;
                }
                up = parent[node];
            }
        }
        points
    }

    /// Whether it is the control `aim` names: what it does and what it says, or for a control that
    /// does nothing the app publishes, what it is and what it says.
    fn is(&self, aim: &held_input::Aim) -> bool {
        self.pressable
            && self.identity == aim.identity
            && self.name == aim.name
            && (aim.identity.is_some() || self.role == aim.role)
    }

    fn contains(&self, (x, y): (f64, f64)) -> bool {
        let [x0, y0, x1, y1] = self.rect;
        x1 > x0 && y1 > y0 && (x0..x1).contains(&x) && (y0..y1).contains(&y)
    }
}

/// The control a press at `at` reaches among `points`: what is drawn topmost there, where no open
/// dialog covers it, or the control it stands in. None when that takes no press: words or a
/// picture outside any control, a control that takes no press now, or nothing drawn there.
#[cfg(feature = "native")]
fn reached(points: &[Pointable], at: (f64, f64)) -> Option<usize> {
    let mut point = points
        .iter()
        .enumerate()
        .filter(|(_, point)| !point.behind && point.contains(at))
        .max_by_key(|(_, point)| point.order)
        .map(|(index, _)| index);
    while let Some(index) = point {
        let here = &points[index];
        if here.disabled {
            return None;
        }
        if here.pressable {
            return Some(index);
        }
        point = here.parent;
    }
    None
}

#[cfg(feature = "native")]
impl App {
    /// What the frame on the screen shows: what a press the person makes now was aimed at,
    /// though the tree has changed since and no frame has laid it out. Before any frame, the
    /// window as it stands.
    fn shown_points(&mut self) -> &[Pointable] {
        if self.accessibility.presented_at.is_none() {
            self.keep_now();
        }
        &self.accessibility.presented_points
    }

    /// The control a press at `at`, in the window's pixels at `scale`, reaches in the frame the
    /// person sees: what they aimed at. None when it reaches no control.
    pub(super) fn aim_at(
        &mut self,
        at: winit::dpi::PhysicalPosition<f64>,
        scale: f64,
    ) -> Option<held_input::Aim> {
        let scale = scale.max(f64::EPSILON);
        let at = (at.x / scale, at.y / scale);
        let points = self.shown_points();
        let index = reached(points, at)?;
        let control = &points[index];
        let [x0, y0, x1, y1] = control.rect;
        let mut aim = held_input::Aim {
            role: control.role.clone(),
            name: control.name.clone(),
            identity: control.identity.clone(),
            nth: 0,
            namesakes: 0,
            rect: control.rect,
            within: ((at.0 - x0) / (x1 - x0), (at.1 - y0) / (y1 - y0)),
        };
        aim.nth = points[..index]
            .iter()
            .filter(|other| other.is(&aim))
            .count();
        aim.namesakes = points.iter().filter(|other| other.is(&aim)).count();
        Some(aim)
    }

    /// What the window shows now that a frame stands for what waited: the kept frame when it is
    /// the window as it stands, else the window read afresh (kept for no listing).
    fn standing_points(&mut self) -> std::borrow::Cow<'_, [Pointable]> {
        let at = self.read_at();
        if at.is_some() && self.accessibility.presented_at == at {
            std::borrow::Cow::Borrowed(&self.accessibility.presented_points)
        } else {
            std::borrow::Cow::Owned(Pointable::of(&self.build_a11y_controls(1.0).0))
        }
    }

    /// Where the control `aim` names stands now, in the window's pixels at `scale`, at the same
    /// place in it the press was made. None when the press would not reach it for sure: the
    /// window shows it no more, it is one of several the press cannot tell apart once one of them
    /// moved, or something else is drawn over it there now (a dialog, a menu, a sheet).
    pub(super) fn aimed_at(
        &mut self,
        aim: &held_input::Aim,
        scale: f64,
    ) -> Option<winit::dpi::PhysicalPosition<f64>> {
        let points = self.standing_points();
        let named: Vec<usize> = (0..points.len())
            .filter(|&index| points[index].is(aim))
            .collect();
        let index = if aim.namesakes == 1 {
            // The one control known so: wherever it went.
            (named.len() == 1).then(|| named[0])?
        } else {
            // One of several known the same way: only the one standing where it stood, among as
            // many as there were. A row put in above, or one taken away, leaves which was meant
            // unknown.
            (named.len() == aim.namesakes)
                .then(|| named[aim.nth])
                .filter(|&index| {
                    points[index]
                        .rect
                        .iter()
                        .zip(aim.rect)
                        .all(|(now, then)| (now - then).abs() < 0.5)
                })?
        };
        let [x0, y0, x1, y1] = points[index].rect;
        let (across, down) = aim.within;
        let at = (x0 + across * (x1 - x0), y0 + down * (y1 - y0));
        (reached(&points, at) == Some(index))
            .then(|| winit::dpi::PhysicalPosition::new(at.0 * scale, at.1 * scale))
    }

    /// Whether a press at `at`, in the window's pixels at `scale`, reaches no control now: a press
    /// the person made where none stood goes on only where none stands.
    pub(super) fn reaches_none(
        &mut self,
        at: winit::dpi::PhysicalPosition<f64>,
        scale: f64,
    ) -> bool {
        let scale = scale.max(f64::EPSILON);
        reached(&self.standing_points(), (at.x / scale, at.y / scale)).is_none()
    }
}
