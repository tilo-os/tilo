use super::*;

impl InstallerPreview {
    fn shows_host_requirement(&self) -> bool {
        self.journey.page == Page::Destination
            && !self.guided_host_available()
            && !self.windows_setup()
    }

    pub(super) fn body(&self, theme: &Theme) -> ui::widget::Column {
        let j = &self.journey;
        let key = if j.page == Page::Storage {
            match j.destination {
                Some(Destination::Another) => "disk",
                Some(Destination::Desktop) => "desktop",
                _ if !self.direct_route_enabled() => "storage-usb-fallback",
                _ => "storage",
            }
        } else {
            j.page.key()
        };
        let compact = self.rect.width() < self.profile_breakpoint;
        let large_text_in_compact_view = compact && theme.text_scale > 1.25;
        let heading_role = if large_text_in_compact_view {
            TextRole::Title
        } else if j.page == Page::Destination && compact {
            TextRole::LargeTitle
        } else if matches!(j.page, Page::Destination | Page::Password) {
            TextRole::Display
        } else {
            TextRole::LargeTitle
        };
        let migration = (j.page == Page::Migrate).then(|| self.sign_in.page_copy());
        let imported = j.page == Page::Target && self.target.report().is_some();
        let heading = if key == "storage" && self.storage.shortfall().is_some() {
            t("installer-storage-shortfall-heading")
        } else if imported {
            self.target.report_heading()
        } else if let Some((heading, _)) = migration {
            t(heading)
        } else if j.page == Page::Devices && j.destination == Some(Destination::Another) {
            t("installer-preview-devices-another-heading")
        } else {
            t(&format!("installer-preview-{key}-heading"))
        };
        let intro = if imported || (j.page == Page::Target && self.target.choosing()) {
            String::new()
        } else if key == "storage" {
            if let Some(Ok(plan)) = &self.storage.plan {
                direct::partition_effect(plan)
            } else if let Some((error, _)) = self.storage.shortfall() {
                super::super::internal_install_flow::plan_error(error)
            } else {
                String::new()
            }
        } else if self.shows_host_requirement() {
            t("installer-guided-host-unavailable")
        } else if let Some((_, intro)) = migration {
            t(intro)
        } else if j.page == Page::Devices && j.destination == Some(Destination::Another) {
            t("installer-preview-devices-another-intro")
        } else if j.page == Page::Password && j.destination == Some(Destination::Desktop) {
            t("installer-desktop-password-intro")
        } else {
            t(&format!("installer-preview-{key}-intro"))
        };
        let heading = Text::new(&heading)
            .with_id("installer.heading")
            .with_align(tilo_ui_base::ParagraphAlign::Start)
            .with_role(heading_role)
            .with_heading_level(1);
        let heading = if j.page == Page::Destination || large_text_in_compact_view {
            heading
        } else {
            heading.with_balanced_wrap()
        };
        let mut title = layout::stack().push(Box::new(heading));
        if !matches!(
            j.page,
            Page::Migrate | Page::Password | Page::Devices | Page::Storage
        ) && compact
            && !large_text_in_compact_view
        {
            title =
                title.with_horizontal_padding(0.0, theme.tokens.spacing.rhythm.get(Rhythm::Group));
        }
        let mut header = layout::related();
        let direct_storage = key == "storage";
        if j.page == Page::Migrate
            && !self.sign_in.signed_in
            && self.room_for_illustration()
            && theme.text_scale <= 1.25
        {
            header = header.push(Box::new(illustration::SetupArt::workspace()));
        }
        header = header.push(Box::new(title));
        if !intro.is_empty() {
            let intro = Text::new(&intro)
                .with_id("installer.intro")
                .with_align(tilo_ui_base::ParagraphAlign::Start)
                .with_role(TextRole::Body);
            header = header.push(Box::new(intro));
        }
        let mut body = layout::stack()
            .with_rhythm(if j.page == Page::Migrate || direct_storage {
                Rhythm::Section
            } else {
                Rhythm::Sibling
            })
            .push(Box::new(header));
        match j.page {
            Page::Destination => {
                if self.guided_host_available() || self.windows_setup() {
                    body =
                        body.push(Box::new(
                            self.choice("computer", j.destination == Some(Destination::Computer)),
                        ))
                        .push(Box::new(
                            self.choice("another", j.destination == Some(Destination::Another)),
                        ));
                }
                if j.destination == Some(Destination::Another) && !self.windows_setup() {
                    body = body.push(Box::new(self.plan_os()));
                }
                if self.linux {
                    body = body.push(Box::new(
                        self.choice("desktop", j.destination == Some(Destination::Desktop)),
                    ));
                }
                if !self.machine.waiting.is_empty() {
                    body = body.push(Box::new(self.waiting_machines()));
                }
                if self.live && !self.demo {
                    body = body.push(Box::new(self.report_export_control()));
                }
            }
            Page::Migrate => {
                body = body.push(Box::new(self.migrate_content()));
            }
            Page::Target => {
                body = body.push(Box::new(self.target.page(&self.commands)));
            }
            Page::Password => {
                // The walk through the setup never reaches this page: the normal
                // login password belongs to the destination's first boot. Only
                // an explicit edit of the review's password section opens it.
                body = body
                    .push(Box::new(self.field(
                        "password",
                        &j.password,
                        TextInputKind::Password,
                    )))
                    .push(Box::new(self.field(
                        "confirmation",
                        &j.confirmation,
                        TextInputKind::Password,
                    )));
            }
            Page::Devices => {
                body = body.push(Box::new(self.device_name_form()));
            }
            Page::Purpose => {
                body = body
                    .push(Box::new(self.purpose_choice("computer")))
                    .push(Box::new(self.purpose_choice("server")));
            }
            Page::Storage => {
                let destination = j.destination.unwrap_or(Destination::Computer);
                if destination == Destination::Computer {
                    body = body.push(Box::new(self.storage_content()));
                } else if destination == Destination::Another {
                    body = body.push(Box::new(self.disk_choice()));
                }
            }
            Page::Method => {
                body = body.push(Box::new(self.plan_choice(
                    "installer.plan.delivery",
                    "installer-preview-delivery-heading",
                    true,
                    &[
                        ("usb", j.plan.delivery == machine::Delivery::Usb),
                        ("netboot", j.plan.delivery == machine::Delivery::Netboot),
                        ("alongside", j.plan.delivery == machine::Delivery::Alongside),
                    ],
                )));
            }
            Page::Machine => {
                body = body
                    .with_rhythm(Rhythm::Section)
                    .push(Box::new(self.plan_name_field()))
                    .push(Box::new(self.plan_choice(
                        "installer.plan.network",
                        "installer-preview-network-heading",
                        true,
                        &[
                            ("network-dhcp", j.plan.network.is_some()),
                            ("network-open", j.plan.network.is_none()),
                        ],
                    )))
                    .push(Box::new(self.plan_choice(
                        "installer.plan.unlock",
                        "installer-preview-unlock-heading",
                        true,
                        &[
                            (
                                "unlock-tpm",
                                j.plan.unlock == Some(machine::Unlock::Hardware),
                            ),
                            (
                                "unlock-owner-device",
                                j.plan.unlock == Some(machine::Unlock::OwnerDevice),
                            ),
                            (
                                "unlock-passphrase",
                                j.plan.unlock == Some(machine::Unlock::Passphrase),
                            ),
                            ("unlock-open", j.plan.unlock.is_none()),
                        ],
                    )))
                    .push(Box::new(self.plan_choice(
                        "installer.plan.updates",
                        "installer-preview-updates-heading",
                        true,
                        &[
                            (
                                "updates-stable",
                                j.plan.updates == Some(machine::Updates::Stable),
                            ),
                            (
                                "updates-dev",
                                j.plan.updates == Some(machine::Updates::Development),
                            ),
                            ("updates-open", j.plan.updates.is_none()),
                        ],
                    )));
                if j.plan.os() == machine::Os::TiloServer {
                    body = body.push(Box::new(self.plan_choice(
                        "installer.plan.hosting",
                        "installer-preview-hosting-heading",
                        true,
                        &[
                            (
                                "hosting-none",
                                j.plan.hosting == Some(machine::Hosting::HoldsNone),
                            ),
                            (
                                "hosting-open",
                                j.plan.hosting != Some(machine::Hosting::HoldsNone),
                            ),
                        ],
                    )));
                }
            }
            Page::Review => {
                if self.review_needs_backup() {
                    body = body.push(Box::new(self.backup_reminder()));
                }
                let computer_usb_fallback =
                    j.destination == Some(Destination::Computer) && !self.direct_route_enabled();
                if self.live
                    && (computer_usb_fallback
                        || (j.destination == Some(Destination::Another)
                            && !self.usb_backend_available()))
                {
                    body = body.push(Box::new(
                        Text::new(&t(if self.usb_backend_available() {
                            "installer-review-usb-fallback"
                        } else {
                            "installer-review-installation-unavailable"
                        }))
                        .with_id("installer.review.usb-fallback"),
                    ));
                }
                let destination = j.destination.unwrap_or(Destination::Computer);
                let plan_server =
                    destination == Destination::Another && j.plan.os() == machine::Os::TiloServer;
                let mut setup = layout::related().push(Box::new(
                    Text::new(&t("installer-review-setup"))
                        .with_role(TextRole::Subheading)
                        .with_heading_level(2),
                ));
                if destination != Destination::Another {
                    setup = setup.push(Box::new(self.review_device_row()));
                }
                setup = setup.push(Box::new(
                    self.review_row(
                        "destination",
                        t(&format!("installer-preview-{}-title", destination.key())),
                        t(
                            if destination == Destination::Computer && !self.direct_route_enabled()
                            {
                                "installer-preview-computer-usb-body"
                            } else {
                                match destination {
                                    Destination::Computer => "installer-preview-computer-body",
                                    Destination::Another => "installer-preview-another-body",
                                    Destination::Desktop => "installer-preview-desktop-body",
                                }
                            },
                        ),
                    )
                    .icon(match destination {
                        Destination::Computer => Icon::Monitor,
                        Destination::Another => Icon::Usb,
                        Destination::Desktop => Icon::MonitorSmartphone,
                    }),
                ));
                if destination == Destination::Another {
                    setup = setup.push(Box::new(self.plan_name_row()));
                    setup = setup.push(Box::new(
                        self.review_selection_row(
                            "target",
                            "target",
                            t("installer-preview-target-model-label"),
                            self.target.review_plan_summary(),
                        )
                        .icon(Icon::Monitor),
                    ));
                    setup = setup.push(Box::new(self.plan_review_rows()));
                }
                if destination != Destination::Desktop && !j.password.is_empty() {
                    setup = setup.push(Box::new(self.review_selection_row(
                        "purpose",
                        "purpose",
                        t(&format!("installer-preview-purpose-{}-title", j.purpose)),
                        t(&format!("installer-preview-purpose-{}-body", j.purpose)),
                    )));
                }
                if destination == Destination::Computer && self.direct_route_enabled() {
                    let impact = self.review_storage_summary();
                    let allocation = if impact.is_some() {
                        t_args(
                            "installer-review-allocation",
                            &[(
                                "size",
                                Formats::current().count(self.storage.selected()).into(),
                            )],
                        )
                    } else {
                        t("installer-review-storage-pending")
                    };
                    setup = setup.push(Box::new(
                        self.review_row(
                            "storage",
                            t("installer-preview-storage-size-label"),
                            allocation,
                        )
                        .icon(Icon::HardDrive),
                    ));
                    // A list row can elide its secondary text. Always show the full disk change.
                    if let Some(impact) = impact {
                        setup = setup.push(Box::new(
                            Text::new(&impact).with_id("installer.review.impact"),
                        ));
                    }
                }
                if destination != Destination::Desktop && self.sensitive_handoff_deferred() {
                    setup = setup.push(Box::new(
                        Text::new(&t(if plan_server {
                            "installer-preview-deferred-handoff-server"
                        } else if self.review_needs_backup() {
                            "installer-review-restore-backup"
                        } else if self.sign_in.signed_in {
                            "installer-preview-restore-handoff"
                        } else {
                            "installer-preview-deferred-handoff"
                        }))
                        .with_id("installer.review.handoff"),
                    ));
                }
                body = body.with_rhythm(Rhythm::Group).push(Box::new(setup));
            }
            Page::Ready => {
                body = body.push(Box::new(IconWidget::new(Icon::Check).accent()));
                if self.journey.destination == Some(Destination::Another)
                    && let Some(created) = &self.machine.created
                {
                    let mut plan = layout::related().push(Box::new(
                        Text::new(&t("installer-plan-heading"))
                            .with_role(TextRole::Subheading)
                            .with_heading_level(2)
                            .with_id("installer.plan.heading"),
                    ));
                    let token = created.token_file.display().to_string();
                    plan = plan.push(Box::new(
                        Text::new(&t_args(
                            "installer-plan-token",
                            &[("token", token.as_str().into())],
                        ))
                        .with_id("installer.plan.token"),
                    ));
                    if let Some(hours) = machine::hours_left(created.plan.token.expires_at_ns) {
                        let hours = hours.to_string();
                        plan = plan.push(Box::new(
                            Text::new(&t_args(
                                "installer-plan-expiry",
                                &[("hours", hours.as_str().into())],
                            ))
                            .with_id("installer.plan.expiry"),
                        ));
                    }
                    let (label, command) = match self.journey.plan.delivery {
                        machine::Delivery::Usb => {
                            ("installer-plan-carry-usb", &created.commands.medium)
                        }
                        machine::Delivery::Netboot => {
                            ("installer-plan-carry-netboot", &created.commands.netboot)
                        }
                        machine::Delivery::Alongside => (
                            "installer-plan-carry-alongside",
                            &created.commands.alongside,
                        ),
                    };
                    plan = plan
                        .push(Box::new(
                            Text::new(&t(label)).with_id("installer.plan.carry"),
                        ))
                        .push(Box::new(
                            Text::new(command).with_id("installer.plan.command"),
                        ));
                    let questions = machine::questions(&created.plan);
                    if !questions.is_empty() {
                        plan = plan.push(Box::new(
                            Text::new(&t("installer-plan-open-heading"))
                                .with_role(TextRole::Subheading)
                                .with_heading_level(2),
                        ));
                        for question in questions {
                            plan = plan.push(Box::new(
                                Text::new(&question.text)
                                    .with_id(format!("installer.plan.open.{}", question.choice)),
                            ));
                        }
                    }
                    body = body.push(Box::new(plan));
                }
            }
        }
        body
    }

    /// What the other computer installs: Tilo OS or Tilo Server, two destination
    /// OSes, never a purpose question.
    fn plan_os(&self) -> ui::widget::Column {
        self.plan_choice(
            "installer.plan.os",
            "installer-preview-plan-os-heading",
            true,
            &[
                ("os", self.journey.plan.os() == machine::Os::TiloOs),
                ("server", self.journey.plan.os() == machine::Os::TiloServer),
            ],
        )
    }

    /// Which drive the other computer installs to: a rule, because its real
    /// drives are only known when it installs.
    fn disk_choice(&self) -> ui::widget::Column {
        self.plan_choice(
            "installer.plan.disk",
            "installer-preview-disk-heading",
            false,
            &[
                (
                    "disk-largest",
                    self.journey.plan.disk == Some(machine::Disks::Largest),
                ),
                (
                    "disk-empty",
                    self.journey.plan.disk == Some(machine::Disks::Empty),
                ),
                (
                    "disk-only",
                    self.journey.plan.disk == Some(machine::Disks::Only),
                ),
                ("disk-open", self.journey.plan.disk.is_none()),
            ],
        )
    }

    /// The other computer's name: the name the plan carries, and the way to
    /// leave it for the computer to answer when it installs.
    fn plan_name_field(&self) -> ui::widget::Column {
        let mut section = layout::related().push(Box::new(self.field(
            "device-name",
            &self.journey.device_name,
            TextInputKind::Name,
        )));
        if self.journey.device_name.trim().is_empty() {
            section = section.push(Box::new(
                Text::new(&t("installer-preview-name-open-body"))
                    .with_id("installer.plan.name-open"),
            ));
        }
        section
    }

    /// The computers this person planned and has not installed, each with what
    /// it still asks answered against the hardware it reported.
    fn waiting_machines(&self) -> ui::widget::Column {
        let mut section = layout::related().push(Box::new(
            Text::new(&t("installer-plan-waiting-heading"))
                .with_role(TextRole::Title)
                .with_heading_level(2)
                .with_id("installer.waiting.heading"),
        ));
        for (index, waiting) in self.machine.waiting.iter().enumerate() {
            let mut machine = layout::related().push(Box::new(
                Text::new(&waiting.title())
                    .with_role(TextRole::Subheading)
                    .with_heading_level(3)
                    .with_id(format!("installer.waiting.{index}")),
            ));
            machine = machine.push(Box::new(
                Text::new(&waiting.destination).with_role(TextRole::Caption),
            ));
            for question in &waiting.questions {
                machine = machine.push(Box::new(
                    Text::new(&question.text)
                        .with_id(format!("installer.waiting.{index}.{}", question.choice)),
                ));
            }
            if let Some(answer) = &waiting.disk_answer {
                machine = machine.push(Box::new(
                    Text::new(answer).with_id(format!("installer.waiting.{index}.disk-answer")),
                ));
            }
            if waiting.questions.is_empty() {
                machine = machine.push(Box::new(Text::new(&t(
                    "installer-plan-waiting-everything-answered",
                ))));
            }
            section = section.push(Box::new(machine));
        }
        section.push(Box::new(
            Text::new(&t("installer-plan-waiting-intro")).with_role(TextRole::Caption),
        ))
    }

    pub(super) fn composition(&self, theme: &Theme) -> Box<dyn Widget> {
        if let Some(native) = &self.native {
            return self.native_page(native);
        }
        let mut actions = Row::new();
        if (self.journey.page != Page::Destination || self.journey.cancels_edit())
            && self.journey.page != Page::Ready
        {
            actions = actions.push(Box::new(
                self.button(
                    "installer.back",
                    if self.journey.cancels_edit() {
                        "installer-preview-cancel"
                    } else {
                        "installer-preview-back"
                    },
                    InstallerPreviewEffect::BackInPreview,
                )
                .role(ButtonRole::Plain),
            ));
        }
        actions = actions.push(Box::new(Spacer::new()));
        if self.live
            && self.journey.page == Page::Review
            && !self.journey.editing_destination()
            && (self.usb_backend_available()
                || (self.journey.destination == Some(Destination::Another)
                    && self.journey.plan.delivery != machine::Delivery::Usb))
            && matches!(
                self.journey.destination,
                Some(Destination::Computer | Destination::Another)
            )
        {
            actions = actions.push(Box::new(
                self.button(
                    "installer.prepare-usb",
                    if self.journey.destination == Some(Destination::Another)
                        && self.journey.plan.delivery != machine::Delivery::Usb
                    {
                        "installer-plan-make"
                    } else if self.journey.destination == Some(Destination::Another) {
                        "installer-plan-make-and-medium"
                    } else {
                        "installer-preview-prepare-usb"
                    },
                    InstallerPreviewEffect::PrepareUsb,
                )
                .role(
                    if self.journey.destination == Some(Destination::Computer)
                        && self.direct_route_enabled()
                    {
                        ButtonRole::Plain
                    } else {
                        ButtonRole::Primary
                    },
                ),
            ));
        }
        if self.live
            && self.journey.page == Page::Review
            && !self.journey.editing_destination()
            && self.journey.destination == Some(Destination::Computer)
            && self.direct_route_enabled()
        {
            actions = actions.push(Box::new(
                self.button(
                    "installer.prepare-direct",
                    "installer-preview-prepare-direct",
                    InstallerPreviewEffect::PrepareDirectInstallation,
                )
                .role(ButtonRole::Primary)
                .with_enabled(self.direct_available()),
            ));
        }
        if self.live
            && self.journey.page == Page::Review
            && !self.journey.editing_destination()
            && self.journey.destination == Some(Destination::Desktop)
        {
            actions = actions.push(Box::new(
                self.button(
                    "installer.prepare-desktop",
                    "installer-desktop-prepare",
                    InstallerPreviewEffect::PrepareDesktopInstallation,
                )
                .role(ButtonRole::Primary)
                .with_enabled(!self.busy()),
            ));
        }
        let (label, effect) = match self.journey.page {
            _ if self.journey.saving_edit() => (
                "installer-preview-save",
                InstallerPreviewEffect::ContinuePreview,
            ),
            Page::Migrate if !self.sign_in.signed_in => (
                "installer-migrate-later",
                InstallerPreviewEffect::ContinuePreview,
            ),
            Page::Review if self.live => (
                "installer-preview-continue",
                InstallerPreviewEffect::ContinuePreview,
            ),
            Page::Ready => (
                "installer-preview-restart",
                InstallerPreviewEffect::RestartPreview,
            ),
            Page::Review if self.journey.destination == Some(Destination::Another) => (
                "installer-plan-make",
                InstallerPreviewEffect::ContinuePreview,
            ),
            Page::Review => (
                "installer-preview-finish",
                InstallerPreviewEffect::ContinuePreview,
            ),
            _ => (
                "installer-preview-continue",
                InstallerPreviewEffect::ContinuePreview,
            ),
        };
        let chooses_path =
            self.journey.page == Page::Destination && !self.journey.editing_destination();
        if self.needs_space_recheck() {
            actions = actions.push(Box::new(
                self.space_recheck_button().role(ButtonRole::Primary),
            ));
        } else if !chooses_path
            && !(self.journey.page == Page::Target
                && (self.target.choosing() || self.target.blocking_reason().is_some()))
            && !(self.journey.page == Page::Ready
                && self.journey.destination == Some(Destination::Another))
            && !(self.live && self.journey.page == Page::Review && !self.journey.editing_choices())
        {
            actions = actions.push(Box::new(self.button("installer.next", label, effect).role(
                if self.in_login_form() {
                    ButtonRole::Plain
                } else {
                    ButtonRole::Primary
                },
            )));
        }
        let mut content = layout::stack()
            .with_rhythm(Rhythm::Group)
            .push(Box::new(self.body(theme)));
        let narrow_migration =
            self.journey.page == Page::Migrate && self.rect.width() < self.profile_breakpoint;
        let disk_picker =
            self.journey.page == Page::Storage && matches!(self.storage.plan, Some(Ok(_)));
        if (narrow_migration || disk_picker)
            && self.room_for_illustration()
            && theme.text_scale <= 1.25
        {
            content = content
                .with_extra_top_padding(2.0 * theme.tokens.spacing.rhythm.get(Rhythm::Section));
        }
        if let Some(error) = self.draft_error {
            content = content.push(Box::new(
                ui::widget::Banner::info(t(error)).with_id("installer.draft-error"),
            ));
        }
        if let Some(error) = self.error
            && self.password_validation().is_none()
            // The destination introduction already explains this refusal.
            && !(self.shows_host_requirement() && error == "installer-guided-host-unavailable")
        {
            content = content.push(Box::new(
                ui::widget::Banner::error(t(error)).with_id("installer.error"),
            ));
        }
        if matches!(
            self.journey.page,
            Page::Migrate | Page::Password | Page::Devices
        ) {
            content = layout::stack().push(Box::new(
                Container::new()
                    .with_no_padding()
                    .with_centered_max_width(theme.tokens.metrics.content_min_width)
                    .with_child(Box::new(content)),
            ));
        }
        let frame = GuidedPage::new(content).cursor(self.cursor);
        let frame = if matches!(self.journey.page, Page::Devices | Page::Review)
            || narrow_migration
            || disk_picker
        {
            // Keep the heading in place when a choice opens fields.
            frame
        } else {
            frame.center_short_body()
        };
        let review_blocker = (self.live
            && self.journey.page == Page::Review
            && self.journey.destination == Some(Destination::Computer)
            && self.direct_route_enabled())
        .then(|| self.direct_blocker())
        .flatten();
        let notice = if self.demo || review_blocker.is_some() {
            let mut notice = layout::related();
            if self.demo {
                notice = notice.push(Box::new(
                    ui::widget::Banner::info(t("installer-demo-notice-title"))
                        .with_message(t("installer-demo-notice-body"))
                        .with_id("installer.demo-notice"),
                ));
            }
            if let Some(reason) = review_blocker {
                notice = notice.push(Box::new(
                    Text::new(&reason).with_id("installer.review.blocker"),
                ));
            }
            Some(Box::new(notice) as Box<dyn Widget>)
        } else {
            None
        };
        let frame = frame.maybe_notice(notice);
        if self.journey.page == Page::Destination && !self.journey.cancels_edit() {
            if !self.windows_setup() {
                return frame.build();
            }
            actions = actions.push(Box::new(
                self.button(
                    "installer.choose-image",
                    "installer-preview-own-image",
                    InstallerPreviewEffect::PrepareUsb,
                )
                .role(ButtonRole::Plain),
            ));
        }
        frame.actions(actions).build()
    }
}
