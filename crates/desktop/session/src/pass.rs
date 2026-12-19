//! The loop's pass: the turn it takes, when it may sleep, and what the login's first frame closes.
//! [`Session::run`] is the loop and [`Session::step`] one turn of it: wait for clients, devices and
//! the session's own due work, then carry out what the session asked and draw. What this file holds is
//! what a turn answers apart from drawing — the shortest wait its own clocks ask for, the session's
//! share of the frame's timings, the runs and services it fed, everything asked since the last look
//! ([`Session::settle`]), and the end of the startup measure.

use std::time::{Duration, Instant};

use crate::app_stores::StoreMoveTurn;
use crate::window_share::peer::PeerViews as _;
use crate::{Session, quick_settings};
use tilo_compositor::Compositor;

use crate::Error;

/// How long the session's own bookkeeping may wait for a turn that draws nothing: a session that keeps
/// drawing is read this often all the same.
const KEEP_INTERVAL: Duration = Duration::from_millis(100);

/// How long a pass of the session's loop may work before the stall watch says what it was doing:
/// a pass is a frame, and a wait this long is one a person sees as a frozen desktop.
pub(crate) const LOOP_STALL: Duration = Duration::from_secs(5);

/// How long until the loop looks again at a search that still fills in: an application's answer
/// arrives on its own clock, at the search's own answer pace, and the pass that takes it in is the
/// one that stops the card saying it is searching. `None` once every source that owed a row has
/// answered: an over search holds no pass of its own.
fn search_poll(search_expecting: bool, now: Instant) -> Option<Instant> {
    search_expecting
        .then(|| now.checked_add(tilo_session_core::desktop::state::SEARCH_ANSWER_POLL))
        .flatten()
}

impl Session {
    /// How long this pass may sleep: no longer than `timeout` , and no longer than the next thing
    /// that is due on a clock of its own — a held direction repeating, or a profile the owner asked
    /// for ending.
    pub(super) fn wait(&self, timeout: Option<Duration>) -> Option<Duration> {
        let now = Instant::now();
        // A held direction repeats on its own clock, and a controller with more waiting than one
        // pass read is read again at once.
        let controller = self
            .controllers
            .as_ref()
            .and_then(|controllers| controllers.next_deadline(now))
            .map(|due| due.saturating_duration_since(now));
        // A package's trigger at the instant it names: the pass that runs it is due then,
        // whether or not a window of its app is open.
        let service = self.shared.services.borrow().wakes_in();
        let controller = match (controller, service) {
            (Some(controller), Some(service)) => Some(controller.min(service)),
            (controller, service) => controller.or(service),
        };
        let timeout = match (timeout, controller) {
            (Some(timeout), Some(due)) => Some(timeout.min(due)),
            (timeout, due) => timeout.or(due),
        };
        // A profile the owner asked for ends on time even while nothing else wakes the loop.
        match (timeout, tilo_frame_metrics::profile::deadline()) {
            (timeout, None) => timeout,
            (Some(timeout), Some(due)) => Some(timeout.min(due.saturating_duration_since(now))),
            (None, Some(due)) => Some(due.saturating_duration_since(now)),
        }
    }

    /// Give a mapped window its first frame before the move can spend a wait on each of
    /// many store commands. Wake the next turn and never yield twice in a row, even if a
    /// window stays hidden. The move then checks the current workspace as usual.
    fn follow_store_move(&mut self) {
        if self.store_move_turn == StoreMoveTurn::MayYield
            && !self.apps_kept_in_workspace()
            && !tilo_startup_metrics::launches_awaiting_first_present().is_empty()
        {
            self.store_move_turn = StoreMoveTurn::MustPoll;
            (self.shared.wake_handle)();
            return;
        }
        self.store_move_turn = StoreMoveTurn::MayYield;
        // The apps' resources the services run over are the workspace's, once the session holds it.
        let dispatch = self
            .app_wire
            .as_ref()
            .and_then(|wire| wire.dispatch.clone());
        self.shared.keep_app_stores(
            self.automation_runtime.handle(),
            dispatch
                .as_deref()
                .map(|dispatch| dispatch as &dyn crate::app_wire::WorkspaceActions),
        );
    }

    /// What this pass's services did: an agent's turns fed, the services polled, so the surfaces
    /// below show what they published.
    pub(super) fn serve_agent_runs_and_services(
        &mut self,
        steps: &mut tilo_frame_metrics::SlowestStep,
    ) {
        // What the session's own resources read, before the services poll the readings this pass
        // hands them.
        self.read_controls();
        steps.step("controls");
        self.shared.feed_agents();
        steps.step("agents");
        self.shared.follow_recipients();
        steps.step("recipients");
        // What the apps' hosts said they play since the last pass, as the desktop's media
        // controls show it.
        self.shared.table.follow_media();
        steps.step("media");
        self.follow_store_move();
        steps.step("app stores");
        let mut services = self.shared.services.borrow_mut();
        // What the records the services keep themselves reference: each record's content, kept in
        // the store of the workspace it stands in and offered on its route, so a device of the
        // workspace fetches a part from where the record is. An agent's change too large to record
        // whole is recorded rather than refused, and reads back here and on the person's devices.
        self.lend_record_content(&mut services);
        // Where the workspace's resources open on the web, as the session lends it to a tilolang
        // window's host: the session's own services mint their `share-link` under the same page.
        self.lend_link_home(&mut services);
        steps.step("lent content");
        // What the packages the session runs itself (the shell) wrote into the records their parts
        // share, published with every app's before the API answers this pass.
        if let Err(error) = services.follow_shared() {
            tracing::error!(%error, "a package's records are not followed");
        }
        steps.step("shared records");
        // What moved in the records since the last pass, as the services read them again: a
        // replay of what this device already held is no news.
        #[cfg(target_os = "linux")]
        services.records_moved(
            &self
                .shared
                .records_moved
                .try_iter()
                .filter(|changed| !changed.replayed)
                .map(|changed| changed.record)
                .collect(),
        );
        steps.step("records moved");
        // What the workspace's store answered that a pass went on without, which the services
        // read again: what they publish says what a read of the record does.
        services.store_answered(&self.shared.store_answers.take_for_services());
        services.poll();
        steps.step("services poll");
        // What the sound service heard of the microphone and of who captures, handed to privacy
        // on the pass it published it: a camera that starts recording shows at once.
        #[cfg(target_os = "linux")]
        if let Some(desktop) = &self.desktop {
            desktop.heard().follow(&mut services);
        }
        steps.step("privacy heard");
        // The page of what they publish, made again where it moved, and what the device's
        // dispatch asked of them since the last pass: a press of one of their actions, and the
        // person's answer to the question it asked.
        self.shared.served_services.offer(&services);
        steps.step("offered services");
        self.shared.served_services.serve(&mut services);
        steps.step("served services");
        // A press the dispatch refused, where it was held for the services to be offered, is the
        // person's to see: what it said, as a notice on the shell rather than a log line.
        for reason in self.shared.served_services.take_refused() {
            self.shared
                .notifications
                .borrow()
                .tell(&crate::notices::press_refused_notice(&reason));
        }
        if let Some(app_wire) = &self.app_wire {
            app_wire.link.serve(&mut services);
        }
        steps.step("app wire");
        // A follow of a reading reads again once what the services publish moved.
        #[cfg(target_os = "linux")]
        self.shared
            .session_services
            .readings_moved(services.revision());
        steps.step("readings");
    }

    /// Lend the session's own services the page the active workspace's resources open on the
    /// web, as the session lends it to a tilolang window's host: where a resource they publish
    /// is a browser page's, its `share-link` mints under it.
    fn lend_link_home(&self, services: &mut tilo_service::Services) {
        let workspace = self
            .shared
            .handle
            .read(|tree| tree.active_workspace().map(|space| space.id().to_string()));
        let home = workspace
            .as_deref()
            .and_then(|workspace| self.shared.link_home_json(workspace));
        services.lend_link_home(home.as_deref());
    }

    /// Keep each record the services keep themselves in the content store of the workspace it
    /// stands in: the session's own records' large parts are kept on the device's one content
    /// shelf, where the workspace's devices fetch them, sealed under the secret its members hold
    /// ([`crate::record_content::RecordContent::store`]).
    fn lend_record_content(&self, services: &mut tilo_service::Services) {
        let Some(workspace) = self
            .shared
            .handle
            .read(|tree| tree.active_workspace().map(|space| space.id().to_string()))
        else {
            return;
        };
        let content = &self.content;
        services.lend_content(&mut |app| content.store(&workspace, app));
    }

    /// The person's login is over once a frame reaches the display: the startup is measured and
    /// closed, and the heap it left is reported.
    pub(super) fn first_frame_presented(&mut self) {
        if !self.life.starting() || self.compositor.frames_presented() == 0 {
            return;
        }
        tilo_startup_metrics::mark("first-frame-presented");
        tilo_compositor::heap_trim::log_milestone("first-frame");
        tilo_startup_metrics::close_startup();
        self.life = crate::assembly::Life::Running;
    }

    /// The desktop is usable, and says so once: every enabled output has shown its first frame —
    /// the lock surface when this session starts locked, which is what that frame draws — and the
    /// windows this device left open are being asked for. What this publishes is what the update
    /// service waits for before it calls a restarted desktop back.
    pub(super) fn desktop_ready(&mut self) {
        let Some(ready) = &mut self.ready else {
            return;
        };
        if ready.published() {
            return;
        }
        let outputs = self.compositor.outputs();
        let mut enabled = outputs.iter().filter(|output| output.enabled).peekable();
        if enabled.peek().is_none()
            || !enabled.all(|output| self.compositor.output_has_presented(&output.name))
        {
            return;
        }
        if !self.shared.restore.borrow().started() {
            return;
        }
        if let Err(error) = ready.publish() {
            tracing::warn!(%error, "the desktop's ready record is not published");
        }
    }

    /// One turn of the loop: wait up to `timeout` for clients and devices,
    /// carry out what the desktop asked, and draw. What arrives on a socket,
    /// a controller or a surface ends the wait however long `timeout` is;
    /// `None` waits for one of them with no limit.
    ///
    /// A frame the displays owe is drawn at their next blank, and what
    /// arrives before it is carried out with it, so a turn can run up to one
    /// refresh past `timeout` while a frame is held for its blank.
    ///
    /// # Errors
    /// The compositor failed.
    pub fn step(&mut self, timeout: impl Into<Option<Duration>>) -> Result<(), Error> {
        // This thread draws the desktop for the length of the pass: a search that would wait for a
        // source here is caught where it is called in a development build, rather than freezing
        // the desktop as it did on 2026-11-13 (`tilo_desktop_search::the_loop`).
        // Nor does it wait on the device's daemon: a read of it asked here is refused, and stops a
        // development build where it was asked. The loop follows what it reads instead, and takes
        // the latest answer.
        let _pass = tilo_session_client::daemon_documents::OnTheLoop::mark();
        tilo_desktop_search::the_loop(|| self.pass(timeout.into()))
    }

    /// One pass, with the loop's marker already set by [`Self::step`].
    /// What the session itself does before the frame: the session, the apps and the overlays
    /// this pass lays out, timed for the frame trace.
    fn pump(&mut self) -> Result<(), Error> {
        let pass = Instant::now();
        // Which part of it took longest, for the frame trace.
        let mut steps = tilo_frame_metrics::SlowestStep::starting_at(pass);
        // The person's language, before this pass resolves any of its words.
        self.follow_language();
        // The dates, clocks and weeks they write, as their region now says them.
        self.follow_formats();
        steps.step("formats");
        // What the person is in the middle of, as the session may not move under it (shell.md §1).
        let tilo_compositor::Underway { gesture, typing } = self.compositor.underway();
        let underway = tilo_session_core::layout::Busy { gesture, typing };
        self.shared.underway.set(underway);
        self.shared.typed_at.set(self.compositor.typed_at());
        // What each window shows, as its app holds the record: the note this pass's session, layout
        // and layout are read from.
        self.read_window_notes();
        steps.step("window notes");
        self.shared.follow_layout(underway);
        steps.step("layout");
        self.follow_controllers()?;
        steps.step("controllers");
        self.follow_displays()?;
        steps.step("displays");
        self.follow_overlays();
        steps.step("overlays");
        self.follow_setup();
        steps.step("setup");
        self.serve_agent_runs_and_services(&mut steps);
        // The staged system update, finished on its own clock: the desktop restarts onto it once
        // the person is away, which ends this process and comes back on the new interface.
        self.follow_update();
        self.follow_backup_reminder();
        // What the services published this pass is what every surface of the machine shows.
        self.shared.follow_status();
        steps.step("status");
        // A control pressed on the player's live row goes to the player.
        crate::live_list::press_player(&self.shared.live, &mut self.shared.services.borrow_mut());
        // A due event the apps published is announced once, on the pass it arrived in.
        self.shared.activities.announce(&*self.shared.telling());
        self.follow_readout();
        self.shared.show_answered_readouts();
        self.follow_readout_over_lock();
        steps.step("readouts");
        // The daemon is reached again after a restart: the shell says so while it asks, over the
        // desktop it keeps showing.
        #[cfg(unix)]
        self.shared.follow_daemon_link();
        steps.step("daemon link");
        // The surface apps are answered after the services took in what their devices did, so a
        // panel is sent the reading of this pass.
        self.surfaces.poll();
        self.surfaces.serve(&mut self.shared.published);
        self.surfaces.place(&self.compositor);
        steps.step("surface apps");
        // The windows shared with the workspaces: what the person asked,
        // what the live session brought, and the frames of the ones on screen.
        self.follow_window_shares();
        steps.step("window shares");
        self.follow_text_inputs();
        steps.step("text inputs");
        self.follow_notifications();
        self.shared.open_notifications();
        // What the person did on a notice of their log, and what they opened from one, goes to
        // the daemon in the pass that took it.
        self.shared.follow_telling();
        steps.step("notifications");
        // A search a source still owes rows is looked at by the desktop's pass, where its palette
        // takes in an answer or stops waiting on a source that has waited long enough: the loop's
        // own clock brings this pass ([`search_poll`]), and nothing else asks for the desktop's.
        if self.shared.handle.search_expecting() {
            self.shared.desktop.ask();
        }
        // What Super alone asked for: the search of a tap, and the keys a hold shows or takes
        // away, before the pass that runs the chord ending them.
        self.shared.follow_super_tap(self.compositor.locked());
        self.settle()?;
        steps.step("settle");
        self.follow_switcher();
        steps.step("switcher");
        self.follow_shell()?;
        steps.step("shell");
        // What the person typed in the same breath as the search chord reaches its field on the
        // pass that drew it.
        self.follow_search_keys()?;
        steps.step("search keys");
        // What the shell held for a launch as it served the person's press starts now, on this
        // pass: the desktop's pass applies the place it held, and the window begins in this
        // turn's frame instead of after another pass of the loop.
        self.shared.desktop.apply_queued();
        if let Some(launch) = &self.shared.launch {
            launch.follow_awaited_workspace(self.shared.awaited_workspace());
            launch.start_asked_now();
        }
        self.follow_part_views()?;
        steps.step("part views");
        // The toolkit's clock, which a capture pins the frame's instant on.
        let now = tilo_process_services::time::now();
        self.windows.step(&mut self.compositor, now);
        steps.step("windows");
        // Where each window stands now: a view that pictures one (the overview, the switcher)
        // flies its picture from there rather than showing it appear.
        if let Some(shell) = &self.shell {
            let places: Vec<(u64, (i32, i32, i32, i32))> = self
                .compositor
                .windows()
                .into_iter()
                .map(|(info, rect)| (info.id, rect))
                .collect();
            shell.set_window_places(&places);
        }
        // The session this pass laid out is published before it is drawn: whoever reads the session's
        // state reads the session the frame about to be presented shows, not the one before it.
        self.control.publish(&session(
            &self.shared,
            &self.compositor,
            self.shell.as_ref(),
        ));
        steps.step("publish");
        self.compositor.mark_pump_step(steps);
        self.compositor.mark_pump(pass.elapsed());
        Ok(())
    }

    /// The keys typed before the search opened reach its field once the shell draws it: the keys
    /// kept them a turn or two, and that is the gap between a person's chord and the word they
    /// type with it. A search that never came gives them up rather than typing them into
    /// whatever takes the keyboard later.
    fn follow_search_keys(&mut self) -> Result<(), Error> {
        let open = self.shared.handle.search_open();
        let typing = open && self.shell_takes_typing();
        self.shared.shell_typing.set(typing);
        if !typing && (open || self.shared.handle.search_coming()) {
            // Still coming up: no field stands to take them yet.
            return Ok(());
        }
        let waiting: Vec<(u32, bool, bool)> =
            std::mem::take(&mut *self.shared.waiting_keys.borrow_mut());
        for (keycode, pressed, person) in waiting {
            // Only the person's own key is their press again: one the session typed for a caller,
            // or one from another device, is not made theirs by having waited.
            if person {
                self.compositor
                    .input(tilo_compositor::InputEvent::Key { keycode, pressed })?;
            } else {
                self.compositor.press_for_caller(keycode, pressed)?;
            }
        }
        Ok(())
    }

    fn pass(&mut self, timeout: Option<Duration>) -> Result<(), Error> {
        self.compositor.begin_tick();
        let timeout = self.wait(timeout);
        tilo_frame_metrics::profile::expire(Instant::now());
        tilo_startup_metrics::launch_present_phase("wait");
        self.compositor.dispatch(timeout)?;
        tilo_startup_metrics::launch_present_phase("dispatch");
        // From here to the end of the pass the loop works rather than waits: a pass that does not
        // end is named by the stall watch, with every thread's stack.
        let _working = tilo_rt::stall::doing("a pass of the session's loop");
        self.take_input()?;
        // What stands over the desktop and takes the keys of its own: while setup is drawn, the
        // shell's own controls stay behind it. Every other sheet is the shell's own view, drawn
        // in its part, which takes the keys itself.
        self.shared.sheet_up.set(self.setup_up());
        // Whether the desktop's focus is the shell's views: with no client holding or awaiting
        // the keyboard, the shell's bar, dock and surfaces answer it, so a keyboard or a
        // controller reaches them from an empty desktop and leaves them for a window. A window
        // that is behind the shell's own ring keeps the keyboard it goes back to, so the shell's
        // focus is the ring's while it has one.
        self.shared
            .shell_seat
            .set(!self.compositor.locked() && !self.compositor.keyboard_client());
        self.follow_logout_request();
        // A step asked while the loop slept is answered before the pass's own work: the services'
        // turn and the shell's asks take hundreds of milliseconds on a busy machine, and the
        // caller waits on none of it.
        self.answer_asked_steps();
        tilo_startup_metrics::launch_present_phase("input");
        self.pump()?;
        tilo_startup_metrics::launch_present_phase("pump");
        // The session's windows are drawn as far as they have come; an animated switch owns its frames
        // until they rest.
        self.compositor.set_switch_holding(self.windows.animating());
        // What the pass laid out went out before it is drawn: a client that answers it at once — a
        // window committing the frame it was placed in, an app acking the configure — is in this
        // frame, not in the next one.
        self.compositor.catch_up()?;
        tilo_startup_metrics::launch_present_phase("catch up");
        let drawn = self.compositor.frames_presented();
        self.compositor.render()?;
        tilo_startup_metrics::launch_present_phase("render");
        if self.compositor.frames_presented() == drawn {
            // The session stayed as it was: a compositor that has gone quiet after work gets freed
            // heap back once it stays quiet a moment.
            tilo_compositor::heap_trim::request_when_quiet();
        }
        // What arrived while the frame was drawn — the first pixels of a window that just opened —
        // is drawn in this turn too, so a first frame never waits a whole turn of the loop for it.
        // A turn answers at most a frame or two of arrivals and leaves the rest to the next.
        for _ in 0..2 {
            if !self.compositor.catch_up()? {
                break;
            }
            self.compositor.render()?;
            tilo_startup_metrics::launch_present_phase("arrivals");
        }
        // A step asked while the frame was drawn is answered as it is out, not on the next pass
        // after that pass's own work: drawing in software holds the loop for a frame at a time.
        self.answer_asked_steps();
        self.first_frame_presented();
        self.desktop_ready();
        // What the session does once the frame is out, the control socket's answer aside (its own
        // `testctl_us`): the turn's `after_us`.
        let after = Instant::now();
        let answering = self.serve_drawn_frame();
        tilo_startup_metrics::launch_present_phase("served");
        self.follow_shell_over_frame()?;
        tilo_startup_metrics::launch_present_phase("shell over frame");
        // A notification the person handed to their agent, and a send taken since this pass's
        // settle — a tool's, answered over the frame just drawn, or the canvas's, asked as the
        // shell was read over it — go to Chat now: a message never waits for the next wake of the
        // loop, nor for the frame that wake draws.
        self.shared.deliver_hands();
        self.shared.deliver_sends(Some(self.content.as_ref()));
        tilo_startup_metrics::launch_present_phase("delivered");
        // The spare windows an open took are replaced once the frame is out: starting one is a
        // process spawn, which never stands between a press and the frame that answers it.
        #[cfg(target_os = "linux")]
        if let Some(launch) = &self.shared.launch {
            launch.keep_spares();
        }
        // What search and the session's steps read of what the session publishes is read once the
        // frame is out: a key's turn draws what it opens before anything is read, and the reading
        // never delays a frame. A session that keeps drawing is still read, every tenth of a second.
        if !self.compositor.owes_frame() || self.kept_at.elapsed() >= KEEP_INTERVAL {
            self.kept_at = Instant::now();
            self.shared.observe();
            tilo_startup_metrics::launch_present_phase("observed");
            self.follow_session_actions();
            self.follow_settings_steps();
        }
        tilo_startup_metrics::launch_present_phase("after");
        self.compositor
            .mark_after(after.elapsed().saturating_sub(answering));
        self.compositor.end_tick();
        Ok(())
    }

    /// Answer the steps connections asked of the session since it last looked.
    fn answer_asked_steps(&mut self) {
        self.shared.answer_asked_steps(&mut crate::look::look(
            &mut self.compositor,
            Some(&self.content),
        ));
    }

    /// Take the input this pass carries: a tool's, and the keyboard and pointer of another of the
    /// person's devices, where a device's own input reaches the session. A launch asked since the
    /// last pass starts before the wait for the frame, and again each time that wait is woken, so
    /// the app's own start runs beside the frame the session draws rather than after it.
    fn take_input(&mut self) -> Result<(), Error> {
        let launch = self.shared.launch.clone();
        if let Some(launch) = &launch {
            launch.follow_render_node(|| self.compositor.render_node(), !self.life.starting());
            launch.follow_awaited_workspace(self.shared.awaited_workspace());
            launch.start_asked_now();
            self.follow_windows_identities(launch);
        }
        // What a tool handed the session's input is taken where a device's own input reaches the session:
        // here, and each time the wait for the frame below is woken, so the frame carries it as it
        // carries a key the person pressed.
        let mut tool_input = serve_tool_input(
            &self.control,
            &self.shared,
            self.shell.as_ref(),
            &mut self.compositor,
        );
        // So is what the keyboard and pointer of another of the person's devices sent this one.
        serve_driven_input(&self.shared, &mut self.compositor);
        // A frame that is owed is shown at the display's next blank: what arrives before that blank
        // joins the frame it is shown in, so the session below is laid out once per refresh however
        // fast events come.
        self.compositor.await_frame_arrivals(|compositor| {
            if let Some(launch) = &launch {
                launch.start_waiting();
            }
            tool_input = tool_input.saturating_add(serve_tool_input(
                &self.control,
                &self.shared,
                self.shell.as_ref(),
                compositor,
            ));
            serve_driven_input(&self.shared, compositor);
        })?;
        self.tool_input = tool_input;
        Ok(())
    }

    /// The windows shared with the workspaces: what the person asked, what the live session brought, and
    /// the frames of the ones on screen.
    fn follow_window_shares(&mut self) {
        // Pictures the decoder finished since the last pass reach their tabs first, so the shares
        // read this pass's picture.
        self.shared.handle.follow_peer_streams();
        let sync = self.shared.sync.clone();
        let displays = &self.displays_service;
        self.shared.window_shares.borrow_mut().step(
            &mut self.compositor,
            &self.shared.handle,
            displays,
            sync.as_deref(),
            self.shared.view.as_ref(),
            &self.shared.pages,
            Instant::now(),
        );
        // A page's scroll or an arriving image changes no layout or resource. Its well
        // still needs this frame, even if the display has otherwise come to rest.
        let changed = self.shared.handle.changed_peer_tabs();
        if !changed.is_empty()
            && let Some(shell) = &self.shell
        {
            shell.windows_changed(&changed);
        }
    }

    /// The person's own presses, as the compositor delivered them, go to the device's daemon over
    /// its shell link, each under the tab of the window it reached and at the point in it where it
    /// was: what a call an app's window makes names to run as the person, and where a question it
    /// raises stands ([`tilo_compositor::presses`]).
    #[cfg(target_os = "linux")]
    fn deliver_person_presses(&self) {
        for press in self.compositor.person_presses().take() {
            // A press on the compositor's own surfaces (the palette, a menu, a shortcut's key)
            // proves the person's own call their shell makes with it.
            if press.window == tilo_compositor::presses::SHELL {
                self.shared.daemon.press(
                    runtime_collab::wire::shell::SHELL_SURFACES,
                    press.serial,
                    None,
                );
                continue;
            }
            let Some(tab) = self.shared.desktop.tab_of(press.window) else {
                // A press in something that is no window of the layout (a layer, the lock screen):
                // nothing an app's call names.
                continue;
            };
            let at = press
                .at
                .map(|(x, y)| tilo_actions::remote::asked::PressPoint { x, y });
            self.shared.daemon.press(tab, press.serial, at);
        }
    }

    /// No compositor records a press on a platform without one.
    #[cfg(not(target_os = "linux"))]
    fn deliver_person_presses(&self) {}

    /// A Windows program's window names the class its saved tab reopens with: what makes the next
    /// start find the program again after a reboot.
    fn follow_windows_identities(&self, launch: &crate::apps::Apps) {
        if !launch.windows_wanted() {
            return;
        }
        let windows: Vec<(u32, String)> = self
            .compositor
            .windows()
            .into_iter()
            .filter_map(|(window, _)| Some((window.pid?, window.app_id?)))
            .collect();
        launch.note_windows_identities(&windows);
    }

    /// End a walk the session cannot keep: the session locked, or the walk has no window left to
    /// reach. The shell shows the walk it reads; a walk shorter than its reveal delay shows nothing.
    fn follow_switcher(&self) {
        let shared = &self.shared;
        let walk = &shared.overlays;
        if self.compositor.locked()
            || (walk.switcher_up() && crate::windows::switcher_walk_empty(&shared.handle, walk))
        {
            walk.forget_walk();
            walk.hide(tilo_session_core::desktop::overlays::Overlay::Switcher);
        }
    }

    /// What the frame just drawn asked of the session: the control socket's answer, what assistive
    /// technology reads of it, a live projection and a call it is shared to. Answers how long the
    /// control socket's answer took.
    fn serve_drawn_frame(&mut self) -> Duration {
        // A tile showing another device's window took its picture while the session built this frame,
        // after this turn's pass of the shares asked it: the shares ask their tiles again, so what
        // they say of a window is what the frame just drawn shows of it.
        self.shared
            .window_shares
            .borrow_mut()
            .follow_drawn(&self.shared.handle);
        let answering = Instant::now();
        // What `tilo-control` asks of the frame just drawn.
        let session = session(&self.shared, &self.compositor, self.shell.as_ref());
        self.control.serve(&mut self.compositor, &session);
        // A control the socket pressed in a window's bar or content is written to its app now:
        // the input the person makes after it is served into what the press opened, never ahead
        // of it.
        #[cfg(target_os = "linux")]
        if let Some(tabs) = &self.tabs {
            tabs.deliver_presses_now(&self.shared.desktop, &self.compositor);
        }
        let answered = answering.elapsed();
        self.compositor
            .mark_testctl(answered.saturating_add(self.tool_input));
        // What assistive technology reads of the frame just drawn, and what it asked of it:
        // the session's own surfaces, and the windows apps draw in processes of their own at
        // the instance the desktop works in.
        let focused_app = self
            .shared
            .desktop
            .with_policy(|policy| policy.focused_tab());
        let mut windows = self.shared.windows.borrow_mut();
        self.a11y
            .step(&self.shared.published, &mut windows, focused_app);
        drop(windows);
        // What a client of the export asked of one of those windows is written to it now, so an
        // idle desktop answers without waiting for the next input.
        #[cfg(target_os = "linux")]
        if let Some(tabs) = &self.tabs {
            tabs.deliver_accessibility_now(
                &self.shared.desktop,
                &self.compositor,
                &self.shared.windows,
            );
        }
        // A live projection is sent the desktop as the pass just drew it.
        let video = self.display_sheet.video_stream();
        self.projection_video
            .follow(&mut self.compositor, video.as_ref());
        // A call shares the same pass: it takes the frame when it wants one,
        // and a locked desktop hands it nothing.
        crate::calls::share_screen(&mut self.compositor);
        answered
    }

    /// What the session reads of the frame just drawn: the shell and the parts laid out again, what
    /// their records say, and the picture of the workspace in front.
    fn follow_shell_over_frame(&mut self) -> Result<(), Error> {
        self.follow_shell()?;
        self.follow_part_views()?;
        // Nothing settles again here: what the frame drew asked the session in the two calls
        // above, and each settles what it asked. The pass's own settle ran before the frame.
        // The session this turn drew is the session kept: its records are written here, where a change
        // made by this turn's layout goes with it.
        self.shared.keep_layout();
        // The picture is the workspace in front's, which a change covering one workspace lands on.
        let active = self.shared.handle.read(|tree| {
            tree.active_workspace()
                .map(tilo_desktop_model::Workspace::id)
        });
        self.shared
            .wallpapers
            .set_active(active.map(|workspace| workspace.to_string()));
        // A program's question no workspace runs is asked in the workspace in front, once a device
        // holds one: until then it waits, as it does with none in front.
        self.shared.program_notices.in_front(
            self.shared
                .workspace_in_front()
                .map(|workspace| workspace.to_string()),
        );
        // The picture the workspace in front shows, as the shell's views draw it under everything:
        // decoded once for all its hosts and handed to the thread that lays the views out.
        self.shared.wallpaper.set(
            active.and_then(|workspace| self.shared.wallpapers.picture(&workspace.to_string())),
        );
        tilo_ui_base::part_paint::wallpaper::install(Some(self.shared.wallpaper.clone()));
        // A command the person starts here joins the workspace in front, once a device holds one:
        // the file is written on the switch, never read for on a clock of its own.
        self.published_workspace
            .follow(self.shared.workspace_in_front());
        // A workspace in front that changed is a switch the person made; its frames are timed until
        // the session rests.
        if self
            .active_workspace
            .is_some_and(|before| Some(before) != active)
        {
            self.compositor.workspace_switched();
        }
        self.active_workspace = active;
        Ok(())
    }

    /// When something of the session's next needs a pass with no event in
    /// between: a frame a projection or a shared screen is due, a minute of
    /// the session's clock, a banner leaving, a presence beat, a listing asked
    /// again, a frame of a recording, a probe of a device being woken, a
    /// saved window giving up, a schedule's tick, a sample of the
    /// accelerometer, a shared window's next frame, a screen share's next
    /// frame, a readout no device answered yet, the warmth a schedule changes,
    /// the next look for an update to finish.
    /// `None` when nothing does, and the loop waits for an event alone.
    pub fn next_deadline(&self) -> Option<Instant> {
        let locked = self.compositor.locked();
        let stream = self.display_sheet.video_stream();
        let video = (!locked)
            .then(|| self.projection_video.next_deadline(stream.as_ref()))
            .flatten();
        let shared_screen = (!locked).then(crate::calls::next_screen_frame).flatten();
        // A night light that follows a schedule and a panel that follows the light in the room both
        // come and go on their own: the loop looks at the clock rather than waiting for someone to
        // touch something.
        let now = Instant::now();
        let night_light = self
            .night_light
            .wait()
            .and_then(|wait| now.checked_add(wait));
        let ambient = self
            .auto_brightness
            .wait()
            .and_then(|wait| now.checked_add(wait));
        let deadlines = vec![
            video,
            shared_screen,
            night_light,
            ambient,
            self.shared.notifications.borrow().next_deadline(),
            self.shared
                .sync
                .as_ref()
                .and_then(|sync| sync.next_deadline()),
            self.shared.activity.next_deadline(),
            self.surfaces.next_deadline(),
            // Alt+Tab's panel comes up while Alt stays held: the one instant it is due at, so
            // nothing draws before it.
            self.shared.overlays.deadline(now),
            self.shared.restore.borrow().next_deadline(),
            self.shared.waking.next_deadline(),
            self.capture_studio
                .as_ref()
                .and_then(crate::captures::CaptureStudio::next_deadline),
            self.automation.next_deadline(),
            self.rotation.next_deadline(),
            self.shared.window_shares.borrow().next_deadline(),
            // A join still settling: its row says where it is at the join's own start plus
            // the hold the report waits, gathered here with every other deadline.
            self.shared
                .directory_store
                .next_deadline(crate::workspaces::JOIN_REPORT_AFTER),
            self.shared.handle.next_peer_wake(),
            self.portal
                .as_ref()
                .and_then(|portal| portal.next_deadline(locked)),
            crate::platform::keys::next_readout_deadline(&self.shared.waiting.borrow()),
            // A Super held alone turns into the keys at one instant, whatever else is due.
            self.shared.super_tap_deadline(),
            self.compositor.layer_settle_deadline(),
            Some(self.update_finish.next_deadline()),
            Some(self.backup_reminder.next_deadline()),
            // A search still filling in: an application's answer arrives on its own clock, so the
            // loop looks again at the search's pace. Without this the pass that takes the answer
            // in waits for some other event, and the card keeps saying it is searching after the
            // answer came.
            search_poll(self.shared.handle.search_expecting(), now),
        ];
        deadlines.into_iter().flatten().min()
    }

    /// Run until `stop` holds or the backend is done.
    ///
    /// A run asked to last a measured interval (`TILO_RUN_SECONDS`, as the frame instrumentation
    /// documents it) ends by itself, cleanly, once it is over: the trace and the summary of the
    /// run are written on the way out.
    ///
    /// # Errors
    /// The compositor failed.
    pub fn run(&mut self, mut stop: impl FnMut(&Compositor) -> bool) -> Result<(), Error> {
        // Everything from here to the first frame is what the person waits for after the session is
        // built.
        tilo_startup_metrics::mark("render-worker-start");
        // The session's own actions are offered before the loop answers anything: a control
        // socket, an agent or a program that reaches the session as soon as it is ready finds
        // them, not a session that has drawn nothing yet. A pass offers them again whenever what
        // they offer moves.
        self.follow_session_actions();
        let measured = tilo_frame_metrics::run_seconds_from_env()
            .and_then(|seconds| std::time::Instant::now().checked_add(seconds));
        let measured_over = || measured.is_some_and(|over| std::time::Instant::now() >= over);
        while self.life != crate::assembly::Life::Ended
            && !self.compositor.closed()
            && !measured_over()
            && !stop(&self.compositor)
        {
            // Whatever comes first: a client, a device, a due frame of the compositor's own, or an
            // instant something of the session's needs a pass for. With nothing due, the loop waits
            // for the person — or for the end of a measured run.
            let timeout = match (self.compositor.next_wait(), self.next_deadline()) {
                (Some(frame), Some(due)) => {
                    Some(frame.min(due.saturating_duration_since(std::time::Instant::now())))
                }
                (frame, due) => frame.or_else(|| {
                    due.map(|due| due.saturating_duration_since(std::time::Instant::now()))
                }),
            };
            let timeout = match (timeout, measured) {
                (Some(due), Some(over)) => {
                    Some(due.min(over.saturating_duration_since(std::time::Instant::now())))
                }
                (due, over) => due.or_else(|| {
                    over.map(|over| over.saturating_duration_since(std::time::Instant::now()))
                }),
            };
            self.step(timeout)?;
        }
        self.shared.keep_layout_now();
        // Nothing of this session outlives it: an ordered end publishes the lock state the next one
        // recovers, and one that ends any other way keeps the armed record, which recovers locked.
        if let Some(recovery) = self.recovery.take()
            && let Err(error) = recovery.finish(self.compositor.session_locked())
        {
            tracing::error!(
                %error,
                "the login's lock record was not written: the next start recovers locked"
            );
        }
        Ok(())
    }

    /// What the person is writing with besides the keyboard: dictation and the emoji picker, both
    /// through the field they are typing in.
    fn follow_text_inputs(&mut self) {
        // Dictation writes into the field the person is typing in, so it runs before the frame
        // rather than with the sheets.
        let locked = self.compositor.locked();
        self.shared.dictation.step(
            &mut self.compositor,
            &self.shared.handle,
            &self.shared.clipboard,
            locked,
            Instant::now(),
        );
        quick_settings::follow_dictation(&self.shared);
        // The picker's picks go into the field the person was typing in,
        // through the same text-input API dictation writes through.
        let origin = self.shared.desktop.origin();
        self.shared
            .emoji
            .step(&mut self.compositor, origin, Instant::now());
        self.follow_readout_place();
    }

    /// Stand the readout on the display the person works on where it names none, and clear of the
    /// line the person types on: its foot, or its top while the caret stands where it would be.
    fn follow_readout_place(&self) {
        if !self.shared.osd.borrow().is_standing() {
            return;
        }
        let caret = self.compositor.text_caret().map(|caret| {
            tilo_ui_base::kurbo::Rect::new(
                caret.x,
                caret.y,
                caret.x + caret.width,
                caret.y + caret.height,
            )
        });
        let outputs: Vec<crate::shell::osd::OutputPlace> = self
            .compositor
            .outputs()
            .into_iter()
            .filter(|output| output.enabled)
            .map(|output| (output.name, output.rect))
            .collect();
        let working = self.working_output().map(|output| output.name);
        self.shared
            .osd
            .borrow_mut()
            .follow_caret(caret, &outputs, working.as_deref());
    }

    /// A logout asked through the login wrapper's channel, by the power menu or by a service of
    /// this session, ends it in order: the wrapper tears the login down once this process is gone.
    /// The request file already says the logout was asked for, so none is written again.
    fn follow_logout_request(&mut self) {
        if os_actions::take_logout_request() && self.life != crate::assembly::Life::Ended {
            tracing::info!("the logout asked for through the login wrapper ends this session");
            if let Some(desktop) = &self.desktop {
                desktop.end();
            }
            self.life = crate::assembly::Life::Ended;
        }
    }

    /// The notifications that arrived this pass, and the flash a person who asked for visual alerts
    /// sees for them.
    fn follow_notifications(&mut self) {
        let compositor = &mut self.compositor;
        let appeared = self
            .shared
            .notifications
            .borrow_mut()
            .step(&mut || Some(compositor.activation_token()));
        // What the person was just told flashes the screen when they asked for a visual alert: a
        // person who cannot hear the alert sound is told of it the same way.
        if appeared && compositor.a11y().visual_alerts {
            compositor.flash();
        }
    }

    /// Carry out everything asked since the last look: the desktop's asks,
    /// the gestures it took, the actions keys asked for, and what those
    /// asked in turn.
    #[expect(
        clippy::too_many_lines,
        reason = "one ordered pass: what was asked, in the order the session, its panels and its hosted surfaces must see it"
    )]
    pub(super) fn settle(&mut self) -> Result<(), Error> {
        // The person's own presses, as the compositor saw them, reach the device's daemon before
        // anything else: a call an app's window makes names the serial one carried, and runs as
        // the person once.
        self.deliver_person_presses();
        // What the history wrote back reaches the session before anything reads it, and what the
        // person opened from it starts from here.
        self.shared.serve_activity();
        self.shared.serve_mentions();
        self.follow_collaboration();
        tilo_startup_metrics::launch_present_phase("collaboration");
        // A workspace's strips and windows are the workspace's: what its members put there —
        // before this device joined, and since — is this device too, and what this device
        // arranges there is theirs to see. A session with no one else on it writes its workspaces'
        // layouts through the same records.
        self.shared.follow_layouts();
        self.follow_automation();
        tilo_startup_metrics::launch_present_phase("layouts");
        // The person's list takes in the workspaces of theirs the device's daemon holds on hosts.
        self.shared.follow_records();
        tilo_startup_metrics::launch_present_phase("records");
        // The person's settings follow them between their devices in the workspace whose only
        // member is them, and the device's are kept in its owner's: what was set since the last
        // pass is written there, and what another device or an agent set there is taken in.
        // The device's certificate is the one the session read as it started, never asked of the
        // daemon again here: a pass that waited on the daemon's answer would stop the loop that
        // reads what the daemon sends it.
        let view = self.shared.view.as_deref();
        let identity = view.and(self.shared.owner_devices.as_ref()).map(|devices| {
            let cert = devices.cert();
            (cert.user_public_key, cert.device_public_key)
        });
        // Whether a write to a workspace is sealed yet: the device's daemon seals what it keeps,
        // so until it keeps the workspace, a setting is kept on the device. The daemon's own
        // reading of what it holds, followed: the loop reads no store of the daemon to learn it.
        let sealing = |workspace: &str| {
            view.zip(tilo_desktop_model::WorkspaceId::parse(workspace))
                .is_some_and(|(view, id)| view.holds(id))
        };
        self.shared.settings.follow(
            &self.shared.daemon,
            identity,
            &sealing,
            &self.shared.wake_handle,
        );
        tilo_startup_metrics::launch_present_phase("settings");
        // A setting that could not be left for this computer's own programs is said where the
        // person changed it, not only logged: they may still act on what was set before.
        if self.shared.settings.take_failure().is_some() {
            self.shared
                .notifications
                .borrow()
                .tell(&crate::notices::settings_not_shared_notice());
        }
        // Report explicit changes and undo even when the result could not be confirmed.
        for refused in self.shared.settings.take_refused() {
            let notice = crate::notices::settings_not_changed_notice(
                &refused,
                &self.shared.services.borrow(),
            );
            self.shared.notifications.borrow().tell(&notice);
        }
        // What was handed to an agent, and what was sent since the last look, by a box, an agent
        // or a script.
        self.shared.deliver_hands();
        self.shared.deliver_sends(Some(self.content.as_ref()));
        // Setup standing over the shell has no person behind it to unlock as: it is never locked.
        self.compositor.hold_lock(self.setup_up());
        self.follow_power()?;
        if let Some(comforts) = &mut self.comforts {
            comforts.observe();
        }
        self.follow_owner_session()?;
        self.follow_lock()?;
        self.follow_pad_map();
        self.follow_keyboard();
        // The engine of the active source, after the on-screen keyboard gave up the seat: one input
        // method owns it.
        self.follow_input_method();
        if let Some(captures) = &mut self.captures {
            captures.serve(
                &mut self.compositor,
                self.capture_studio.as_mut(),
                &self.capture_io,
            );
        }
        if let Some(studio) = &mut self.capture_studio {
            // The room the shell's dock takes at the foot: the bar stands above it.
            studio
                .presentation()
                .set_foot(dock_room(self.shared.overlays.dock_height()));
            // The control the pointer stands on, where one does: an editor a press opened
            // arrives from it, as a view comes from the thing it opened. A pointer standing
            // where it last was read stands over the control already read: an idle pass reads
            // no window's controls, which lays the shell's tree out again for a rect nothing
            // opens from.
            let (px, py) = self.compositor.pointer_location();
            if studio.pointer_moved_since_read(px, py) {
                let pressed = self
                    .shared
                    .published
                    .controls()
                    .into_iter()
                    .rev()
                    .find(|control| {
                        let (x, y, width, height) = control.rect;
                        px >= x && px <= x + width && py >= y && py <= y + height
                    })
                    .map(|control| control.rect);
                studio.opening_from(pressed);
                studio.read_control_at(px, py);
            }
            studio.serve(&mut self.compositor);
        }
        tilo_startup_metrics::launch_present_phase("captures");
        if let Some(portal) = &mut self.portal {
            portal.serve(&mut self.compositor, &self.shared.handle, &self.launches);
        }
        self.feed_portal();
        self.feed_capabilities();
        self.feed_window_artwork();
        tilo_startup_metrics::launch_present_phase("portal");
        // What Files copied goes on the desktop's clipboard, as a file manager's copy does: the
        // person pastes it into any app.
        if let Some(app_wire) = &self.app_wire {
            for files in app_wire.file_clipboard.take_published() {
                crate::clipboard::offer_files(&mut self.compositor, &files);
            }
        }
        // What the apps copied since the last pass joins the history; a copy chosen in it is pasted
        // once the panel let the keyboard go.
        self.shared.clipboard.follow(&mut self.compositor);
        tilo_startup_metrics::launch_present_phase("clipboard history");
        // What the tilolang apps copied goes on the clipboard as the person's own copy, and what
        // they paste is read off the selection: their processes hold no display to do it on.
        if let Some(clipboard) = self.shared.table.clipboard() {
            clipboard.follow(&self.shared.clipboard, &mut self.compositor);
        }
        tilo_startup_metrics::launch_present_phase("clipboard");
        // The question about a display change, before the sheets are placed: one that just opened
        // stands on this pass's displays.
        {
            let notices = self.shared.telling();
            self.confirmation
                .follow(&mut self.compositor, &self.displays, &*notices);
        }
        // The question logging out or shutting down asks while an app holds unsaved work: the
        // effect the person asked for, carried out once they said it may go ahead.
        if let Some(effect) = self.shared.power_asking.follow() {
            self.shared.carry_out_power(effect);
        }
        self.display_sheet.follow(
            &self.compositor.outputs(),
            self.displays.awaiting_confirmation().is_some(),
            &self.shared.invocations,
        );
        self.place_captures();
        // What the async work this session started answered since the last pass.
        self.shared.landings.land();
        tilo_startup_metrics::launch_present_phase("landings");
        self.settle_asks()?;
        tilo_startup_metrics::launch_present_phase("asks");
        // Who each workspace on the shell is whose, once this pass has opened the ones it was asked
        // for: the person's own are theirs, and one joined keeps its host's owner. A workspace the
        // session shows is claimed in the pass that shows it, never a pass later — a person's action in
        // it is decided against that ownership.
        self.shared.own_workspaces();
        // What the bar and the session's roles asked of the chrome is carried out: the session
        // this pass lays out and publishes names it, not the one after.
        self.shared.follow_intents();
        tilo_startup_metrics::launch_present_phase("intents");
        // Which apps stopped answering reaches the session, and the person's Wait or Force quit
        // reaches the compositor.
        self.follow_app_liveness();
        tilo_startup_metrics::launch_present_phase("liveness");
        // The apps the person can see keep the foreground tier; the ones they cannot give memory
        // back first when the machine runs low.
        self.follow_app_tiers();
        tilo_startup_metrics::launch_present_phase("tiers");
        // The menu the reading says is up has its view over the shell, and the view goes when the
        // menu does.
        self.follow_window_menu();
        tilo_startup_metrics::launch_present_phase("window menu");
        // Each open window takes the temperature of the workspace it is in, as this pass left it.
        self.follow_window_warmth();
        tilo_startup_metrics::launch_present_phase("windows");
        self.serve_clipboard_asks();
        // A paste of files runs on its own thread; the loop only asks whether it is over and tells
        // the person how it went.
        for notice in self.shared.clipboard.step_files() {
            self.shared.notifications.borrow().tell(&notice);
        }
        // What was copied here reaches the person's other devices, and what they copied there joins
        // the clipboard here: the device's daemon carries both, and this session shares and reads
        // them over its link to it.
        self.shared.clipboard.sync_continuity();
        tilo_startup_metrics::launch_present_phase("continuity");
        // What became of each saved network's password the person shared with their devices, in
        // the words the Devices section names them by.
        self.shared.tell_wifi_notices();
        if let Some(fabric) = &self.shared.fabric {
            let media_enabled = fabric.require_media().is_ok();
            // What the person's other devices sent this one since the last pass: the clocks that
            // keep their audio in time, and the routes, consents and calibrations they are for.
            let send =
                |peer: &crate::platform::fabric::DeviceId,
                 action: tilo_network_actor::fabric::PersonalFabricAction| {
                    fabric
                        .try_send_personal_fabric_action(peer, action)
                        .map(|_| ())
                        .map_err(|_| ())
                };
            for (peer, envelope, received_us) in fabric.take_heard() {
                use tilo_network_actor::fabric::PersonalFabricAction;
                if matches!(
                    &envelope.action,
                    PersonalFabricAction::RequestPage { .. }
                        | PersonalFabricAction::PageAnswer { .. }
                ) {
                    self.shared
                        .receive_page(&peer, &envelope, self.compositor.locked());
                    continue;
                }
                if tilo_network_actor::fabric::clock::arrived_at(
                    &peer,
                    &envelope.action,
                    received_us,
                    &send,
                ) {
                    continue;
                }
                let handled =
                    tilo_speaker_service::remote_audio::handle_action(fabric.as_ref(), &envelope)
                        || tilo_speaker_service::groups::handle_action(fabric.as_ref(), &envelope);
                if !handled {
                    // A session another of the person's devices hands this one is the continuity
                    // the app in front already travels by: offered at the bar's chip, asked about
                    // when nobody is at a locked device to take it.
                    if matches!(
                        &envelope.action,
                        tilo_network_actor::fabric::PersonalFabricAction::ResumeMedia { .. }
                    ) {
                        self.shared.continuity.borrow_mut().receive_media(
                            &self.shared,
                            fabric,
                            &envelope,
                            self.compositor.locked(),
                        );
                        continue;
                    }
                    tracing::debug!(
                        device = %peer.as_str(),
                        "an action the person's other device sent is none this session serves"
                    );
                }
            }
            // The clocks of the devices something here plays in time with, probed through the
            // same link.
            tilo_network_actor::fabric::clock::pump(
                media_enabled,
                fabric
                    .local_device_fabric_identity()
                    .map(|(device, _)| device)
                    .as_ref(),
                &fabric.online_device_ids(),
                &send,
            );
            // The person's speaker groups, remote audio and the view Settings asks of them move on
            // the same fabric, on the same pass: a device arriving, a group being created or a
            // calibration progressing is what the next snapshot shows.
            tilo_speaker_service::remote_audio::pump(fabric.as_ref(), media_enabled, None);
            tilo_speaker_service::groups::pump(fabric.as_ref(), media_enabled);
            tilo_speaker_service::settings::observe(fabric.as_ref());
            // A Bluetooth accessory the person moved to another of their devices, and what came of
            // the moves under way.
            self.shared.bluetooth.pump(&self.shared, fabric);
            // A connection one of the person's devices shares with another, and the shares under
            // way.
            self.shared.tethering.pump(&self.shared, fabric);
            // A camera, microphone, scanner or game controller one of the person's devices uses
            // of another, and the uses under way.
            self.shared.remote_uses.pump(&self.shared, fabric);
            // How the wakes of the person's sleeping devices this device asked ended.
            self.shared.waking.follow(&self.shared);
            self.shared.follow_device_vpn(fabric);
        }
        // The keyboard and pointer of the person's other devices that drive this one, on the pass
        // their actions were routed in.
        if let Some(shared_input) = &self.shared.keyboard_and_pointer {
            // A drag carried between the person's devices keeps its content in the workspace's,
            // sealed under the secret its members hold, as a record the session keeps itself does.
            let content = &self.content;
            let store = |workspace: &str| {
                tilo_desktop_model::WorkspaceId::parse(workspace)?;
                Some(content.store(workspace, tilo_desktop_model::ownership::DESKTOP_APP))
            };
            let session = crate::shared_input::Shell {
                handle: &self.shared.handle,
                content: &store,
            };
            let handover = shared_input.follow(&mut self.compositor, &session);
            // The clipboard follows them: what was copied last is what pastes where they are.
            self.shared
                .clipboard
                .follow_control(handover.arrived, &handover.partners);
        }
        Ok(())
    }
}

/// The session's input a tool handed the loop since it last looked, served where a device's input is:
/// before the pass lays its frame out, so the frame carries it. How long answering it took.
fn serve_tool_input(
    control: &crate::test_control::Control,
    shared: &crate::Shared,
    shell: Option<&crate::shell::Shell>,
    compositor: &mut Compositor,
) -> std::time::Duration {
    let answering = Instant::now();
    let session = session(shared, compositor, shell);
    control.serve_input(compositor, &session);
    answering.elapsed()
}

/// What the keyboard and pointer of the person's other devices sent this one, handed to the session the
/// moment it arrived rather than on the pass that routes the rest of what their devices sent.
fn serve_driven_input(shared: &crate::Shared, compositor: &mut Compositor) {
    let Some(shared_input) = &shared.keyboard_and_pointer else {
        return;
    };
    shared_input.hear();
    shared_input.inject(compositor, None);
}

/// The session as the control socket's answers read it now.
fn session<'a>(
    shared: &'a crate::Shared,
    compositor: &Compositor,
    shell: Option<&'a crate::shell::Shell>,
) -> crate::test_control::Session<'a> {
    crate::test_control::Session {
        published: &shared.published,
        shell,
        windows: &shared.windows,
        apps_kept: *shared.app_stores.borrow() == crate::app_stores::AppStores::Kept,
        apps_in_workspace: shared.app_stores.borrow().to_string(),
        handle: &shared.handle,
        desktop: &shared.desktop,
        overlays: &shared.overlays,
        overview: &shared.overview,
        view: shared.view.as_deref(),
        agent_sessions: &shared.agent_sessions,
        sync: shared.sync.as_deref(),
        shares: &shared.window_shares,
        locked: match (compositor.locked(), compositor.lock_drawn()) {
            (true, true) => crate::test_control::Locked::Drawn,
            (true, false) => crate::test_control::Locked::Yes,
            _ => crate::test_control::Locked::No,
        },
        lock: &shared.lock,
        pointer: compositor.pointer_location(),
        pointer_shown: compositor.pointer_shown(),
        clipboard: &shared.clipboard,
        shared_input: shared.keyboard_and_pointer.as_deref(),
        layout: &shared.layout,
        notifications: shared.notifications.borrow().desktop(),
        #[cfg(unix)]
        link: shared.link.as_ref(),
    }
}

#[cfg(test)]
mod search_poll_tests {
    use super::search_poll;
    use std::time::Instant;

    /// A search still filling in is looked at at the answer pace, so the pass that takes an
    /// application's answer in is the loop's own; a search every source answered holds no pass.
    #[test]
    fn a_search_still_filling_in_is_looked_at_at_its_answer_pace() {
        let now = Instant::now();
        let due = search_poll(true, now).expect("a search still filling in is due");
        assert!(
            due.saturating_duration_since(now)
                <= tilo_session_core::desktop::state::SEARCH_ANSWER_POLL,
            "the loop looks again at the search's own pace"
        );
        assert!(
            search_poll(false, now).is_none(),
            "a search every source answered holds no pass of its own"
        );
    }
}

/// The room the shell's dock takes at the foot of a display, in whole logical pixels: none where
/// the shell measured none.
#[expect(
    clippy::cast_possible_truncation,
    reason = "chrome measured in logical pixels, far inside an integer"
)]
fn dock_room(height: Option<f32>) -> i32 {
    height.unwrap_or(0.0).round().max(0.0) as i32
}

#[cfg(all(test, target_os = "linux"))]
#[path = "deferred_daemon_tests.rs"]
mod deferred_daemon_tests;
