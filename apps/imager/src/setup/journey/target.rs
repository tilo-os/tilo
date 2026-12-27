//! Compatibility for an OS prepared on another computer: its architecture, its
//! report, and what the person said it is.

use std::path::Path;
use std::sync::mpsc::TryRecvError;

use hardware_report::{MAX_REPORT_BYTES, MacGuide, ReportSource, SupportReport};
use tilo_process_services::portal::{OpenFileChannel, OpenFileOutcome, OpenedFile, PickRequest};
use tilo_ui_base::icons::Icon;
use tilo_ui_base::{tokens::Rhythm, tokens::TextRole};
use tilo_ui_base::{widget::LabelPlacement, widget::Widget};
use tilo_ui_input_widgets::Link;
use ui::{
    widget::Button, widget::ButtonRole, widget::Column, widget::Field, widget::ListRow,
    widget::QrWidget, widget::Row, widget::Section, widget::SectionHeader, widget::Text,
    widget::TextInput, widget::TextInputKind,
};

use super::{Commands, InstallerPreviewEffect};
use crate::layout;
use crate::release::{T14S_LCD, T14S_OLED, XPS_9345, YOGA_7X};
use crate::setup::strings::{t, t_args};
use crate::setup::support_report_view::{mac_heading, model_label};

pub(super) const DEDICATED_MEDIA: &str = "installer-preview-target-dedicated-media";
pub(super) const CHECK_PANEL: &str = "installer-preview-check-thinkpad-panel";
pub(super) const PANEL_NEEDED: &str = "installer-preview-target-thinkpad-panel";
const SNAPDRAGON_ARCH: &str = "installer-preview-target-snapdragon-architecture";
const MAC_NO_DISK: &str = "installer-preview-target-mac-no-disk";
const NO_IMAGE: &str = "installer-preview-target-payload-missing";

#[derive(Clone, Copy)]
enum SnapdragonGuide {
    ChoosePanel,
    Disk(&'static str),
}

// Only catalogue keys can enter the QR code. This is an informational
// handoff, independent of the signed media checks that enable installation.
pub(super) fn model_guide(reason: &str, report: &SupportReport) -> Option<Column> {
    let family = match reason {
        "installer-preview-target-apple-silicon" | MAC_NO_DISK => "os-mac",
        "installer-preview-target-sd-board" => "os-sbc",
        "installer-preview-target-snapdragon" | NO_IMAGE | DEDICATED_MEDIA | CHECK_PANEL => {
            "os-snapdragon"
        }
        _ => return None,
    };
    let board = match reason {
        NO_IMAGE | DEDICATED_MEDIA => match report_profile(report) {
            Ok(profile @ (YOGA_7X | XPS_9345 | T14S_LCD | T14S_OLED)) => Some(profile.to_owned()),
            _ => None,
        },
        "installer-preview-target-apple-silicon" | "installer-preview-target-sd-board"
            if report.architecture.as_deref() == Some("aarch64") =>
        {
            report.identity.development_guide()
        }
        _ => None,
    };
    let mut guide = layout::stack().with_rhythm(Rhythm::Sibling);
    let mut label = "installer-preview-target-open-guide";
    let url = if let Some(key) = board {
        format!("https://tilo.so/docs/install/#disk={key}")
    } else if reason == "installer-preview-target-snapdragon"
        && let Some(profile) = report.firmware_guide()
    {
        guide = guide.push(Box::new(Text::new(&t(
            "installer-preview-target-export-hint",
        ))));
        label = "installer-preview-target-open-export";
        format!("https://tilo.so/docs/install/#firmware={profile}")
    } else if reason == MAC_NO_DISK
        && let Some(model) = report.identity.mac_identifier()
    {
        format!("https://tilo.so/docs/install/#mac={model}")
    } else {
        format!("https://tilo.so/docs/install/?mode=os&family={family}")
    };
    let link = guide_link(&url, label);
    let code = QrWidget::new(url.as_bytes())
        .with_id("installer.target.guide-code")
        .with_width_at_most(156)
        .with_alt(url);
    Some(guide.push(Box::new(link)).push(Box::new(code)))
}

fn guide_link(url: &str, label: &str) -> Link {
    Link::new(url)
        .with_label(&t(label))
        .with_id("installer.target.guide-link")
}

fn target_choices(
    commands: &Commands,
    field: &str,
    options: impl IntoIterator<Item = &'static str>,
    current: &str,
    choose: fn(&str) -> InstallerPreviewEffect,
) -> Row {
    let mut row = Row::new().no_wrap();
    for option in options {
        let select = commands.clone();
        let selected = current.trim().eq_ignore_ascii_case(option);
        row = row.push(Box::new(
            Button::new(&format!("installer.target.{field}.{option}"), option)
                .role(if selected {
                    ButtonRole::Primary
                } else {
                    ButtonRole::Plain
                })
                .on_click(move || select.borrow_mut().push(choose(option))),
        ));
    }
    row
}

const FIELD_IDS: [(&str, &str); 5] = [
    ("model", "installer.target.model"),
    ("manufacturer", "installer.target.manufacturer"),
    ("variant", "installer.target.variant"),
    ("board", "installer.target.board"),
    ("sku", "installer.target.sku"),
];

/// Local and imported observations narrow the catalog in the same way.
/// Only the firmware product ID selects the Yoga image.
pub(super) fn report_profile(report: &SupportReport) -> Result<&'static str, &'static str> {
    if report.architecture.as_deref() == Some("aarch64")
        && report.identity.mac_identifier().is_some()
        && report.identity.development_guide().is_none()
    {
        return Err(MAC_NO_DISK);
    }
    select_profile(
        report.architecture.as_deref().unwrap_or_default(),
        report.identity.manufacturer.as_deref().unwrap_or_default(),
        report.identity.model.as_deref().unwrap_or_default(),
        report.identity.variant.as_deref().unwrap_or_default(),
        report.identity.board.as_deref().unwrap_or_default(),
        report.identity.sku.as_deref().unwrap_or_default(),
    )
}

fn select_profile(
    architecture: &str,
    vendor: &str,
    model: &str,
    variant: &str,
    board: &str,
    sku: &str,
) -> Result<&'static str, &'static str> {
    let vendor = vendor.trim();
    let model = model.trim();
    let lenovo = vendor.eq_ignore_ascii_case("Lenovo");
    // The architecture can still default to the host that writes the drive.
    // A known board must not fall through to that host's generic image.
    let board_id = board.trim().to_ascii_lowercase();
    if hardware_report::requires_board_media(vendor, model, &board_id) {
        return Err("installer-preview-target-sd-board");
    }
    if hardware_report::is_apple_silicon(architecture, vendor, model, variant)
        || hardware_report::is_apple_silicon(architecture, vendor, board, sku)
    {
        return Err("installer-preview-target-apple-silicon");
    }
    let dell = vendor.eq_ignore_ascii_case("Dell") || vendor.eq_ignore_ascii_case("Dell Inc.");
    let yoga = lenovo && model.eq_ignore_ascii_case("83ED");
    let thinkpad = lenovo && model.eq_ignore_ascii_case("21N1");
    let xps = dell && model.eq_ignore_ascii_case("XPS 13 9345");
    if yoga || thinkpad || xps {
        if architecture != "aarch64" {
            return Err(SNAPDRAGON_ARCH);
        }
        // A running device tree is not evidence of the installed panel.
        // Require an explicit variant and reject conflicting board identities.
        let (profile, compatible) = if yoga {
            (YOGA_7X, "lenovo,yoga-slim7x")
        } else if xps {
            (XPS_9345, "dell,xps13-9345")
        } else if variant.trim().eq_ignore_ascii_case("LCD") {
            (T14S_LCD, "lenovo,thinkpad-t14s-lcd")
        } else if variant.trim().eq_ignore_ascii_case("OLED") {
            (T14S_OLED, "lenovo,thinkpad-t14s-oled")
        } else {
            return Err(PANEL_NEEDED);
        };
        if board_id.contains(',') && board_id != compatible {
            return Err("installer-preview-target-board-conflict");
        }
        return Ok(profile);
    }

    // The product alone can rule out generic media. Only an exact
    // firmware identity above can select a board image.
    if needs_snapdragon_image(architecture, vendor, model)
        || [model, variant, board, sku].iter().any(|s| {
            hardware_report::names_snapdragon_x(s)
                || (architecture == "aarch64" && s.to_ascii_lowercase().contains("snapdragon"))
        })
    {
        return Err("installer-preview-target-snapdragon");
    }
    Ok("generic")
}

fn needs_snapdragon_image(architecture: &str, vendor: &str, model: &str) -> bool {
    let vendor = vendor.to_ascii_lowercase();
    let brand = match vendor.as_str() {
        "dell inc." => "dell",
        "microsoft corporation" => "microsoft",
        "samsung electronics co., ltd." => "samsung",
        other => other,
    };
    // People often paste the full product name into the model field.
    let product = match model.split_once(' ') {
        Some((prefix, name)) if prefix.eq_ignore_ascii_case(brand) => name.trim_start(),
        _ => model,
    };
    // Windows may append an edition, screen size or panel to the family
    // name. On ARM64 the family alone rules out generic boot files, but
    // never selects a panel. Intel versions share these names.
    if architecture == "aarch64" {
        let product = product.to_ascii_lowercase();
        let mut words = product
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty());
        if matches!(
            (brand, words.next(), words.next()),
            ("microsoft", Some("surface"), Some("laptop" | "pro"))
                | ("lenovo", Some("thinkpad"), Some("t14s"))
        ) {
            return true;
        }
    }
    let names: &[&str] = match brand {
        "dell" => &["XPS 13 9345", "Latitude 7455", "Inspiron 14 Plus 7441"],
        "hp" => &[
            "OmniBook X 14-fe0",
            "OmniBook X 14-fe0xxx",
            "EliteBook Ultra G1q",
            "EliteBook Ultra G1q 14 inch Notebook PC",
        ],
        "medion" => &["SPRCHRGD 14 S1"],
        "samsung" => &["Galaxy Book4 Edge", "Galaxy Book 4 Edge"],
        "acer" if architecture == "aarch64" => &["Swift 14 AI"],
        "lenovo" => &["21N1", "83ED", "Yoga Slim 7x"],
        _ => &[],
    };
    // Some SMBIOS products append a configuration code to the machine type.
    // Never treat those as generic, or infer the panel from that suffix.
    if brand == "lenovo"
        && product.get(..4).is_some_and(|prefix| {
            prefix.eq_ignore_ascii_case("21N1") || prefix.eq_ignore_ascii_case("83ED")
        })
    {
        return true;
    }
    names.iter().any(|name| product.eq_ignore_ascii_case(name))
}

pub(super) struct Target {
    manufacturer: tilo_ui_base::LocalState<String>,
    model: tilo_ui_base::LocalState<String>,
    variant: tilo_ui_base::LocalState<String>,
    board: tilo_ui_base::LocalState<String>,
    sku: tilo_ui_base::LocalState<String>,
    architecture: String,
    report: Option<SupportReport>,
    picker: Option<OpenFileChannel>,
    error: Option<String>,
    manual: bool,
    submitted: bool,
}

impl Default for Target {
    fn default() -> Self {
        Self {
            manufacturer: tilo_ui_base::LocalState::new(String::new()),
            model: tilo_ui_base::LocalState::new(String::new()),
            variant: tilo_ui_base::LocalState::new(String::new()),
            board: tilo_ui_base::LocalState::new(String::new()),
            sku: tilo_ui_base::LocalState::new(String::new()),
            architecture: host_architecture().to_owned(),
            report: None,
            picker: None,
            error: None,
            manual: false,
            submitted: false,
        }
    }
}

impl Target {
    pub(super) fn choosing(&self) -> bool {
        self.report.is_none() && !self.manual
    }

    pub(super) fn ready(&self) -> bool {
        !self.architecture().is_empty()
            && self.blocking_reason().is_none()
            && (self.report.is_some() || self.declared().is_some())
    }

    fn declared(&self) -> Option<SupportReport> {
        let manufacturer = self.manufacturer.get();
        let model = self.model.get();
        let variant = self.variant.get();
        let board = self.board.get();
        let sku = self.sku.get();
        SupportReport::declared_model_with(
            &manufacturer,
            &model,
            &variant,
            optional(&board),
            optional(&sku),
        )
        .ok()
    }

    pub(super) fn architecture(&self) -> &str {
        self.report
            .as_ref()
            .and_then(|report| report.architecture.as_deref())
            .unwrap_or(&self.architecture)
    }

    pub(super) fn set_architecture(&mut self, architecture: String) -> Result<(), &'static str> {
        if let Some(boundary) = crate::release::unqualified_architecture(&architecture) {
            self.error = Some(t(boundary));
            return Err("installer-preview-target-report-unsupported-architecture");
        }
        if let Some(report) = &self.report {
            if report.architecture.as_deref() != Some(architecture.as_str()) {
                return Err("installer-preview-target-report-architecture-fixed");
            }
            return Ok(());
        }
        self.manual = true;
        self.architecture = architecture;
        self.error = None;
        Ok(())
    }

    pub(super) fn media_profile(&self) -> Result<&'static str, &'static str> {
        match &self.report {
            Some(report) => report_profile(report),
            None => select_profile(
                self.architecture(),
                &self.manufacturer(),
                &self.model(),
                &self.variant(),
                &self.board(),
                &self.sku(),
            ),
        }
    }

    // Resolve dedicated media before collecting setup details. Don't ask
    // someone to inspect their panel if neither image is in this release.
    pub(super) fn media_destination(&self) -> Result<super::MediaDestination, &'static str> {
        let architecture = self.architecture();
        let requested = self.media_profile();
        let profiles: &[&str] = match requested {
            Ok("generic") => &[],
            Ok(ref profile) => std::slice::from_ref(profile),
            Err(PANEL_NEEDED) => &[T14S_LCD, T14S_OLED],
            Err(reason) => return Err(reason),
        };
        if !profiles.is_empty() && !crate::release::has_media(architecture, profiles)? {
            return Err(NO_IMAGE);
        }
        Ok(super::MediaDestination::Target {
            architecture: architecture.to_owned(),
            profile: requested?,
        })
    }

    pub(super) fn check_payload(
        &self,
        delivery: super::machine::Delivery,
    ) -> Result<(), &'static str> {
        let destination = self.media_destination()?;
        // Dedicated media were checked above. A local image remains an
        // option for an ordinary native installation.
        if self.architecture() == host_architecture()
            || !matches!(
                destination,
                super::MediaDestination::Target {
                    profile: "generic",
                    ..
                }
            )
        {
            return Ok(());
        }
        let unsupported = "installer-preview-target-report-unsupported-architecture";
        if !destination.releases().map_err(|_| unsupported)?.is_empty() {
            return Ok(());
        }
        if delivery != super::machine::Delivery::Usb {
            let internal = crate::release::bundled_internal_releases_for_arch(self.architecture())
                .map_err(|_| unsupported)?;
            if !internal.is_empty() {
                return Ok(());
            }
        }
        Err(NO_IMAGE)
    }

    pub(super) fn effective_report(&self) -> Option<SupportReport> {
        self.report.clone().or_else(|| self.declared())
    }

    pub(super) fn blocking_reason(&self) -> Option<&'static str> {
        if let Err(reason) = self.media_destination() {
            return Some(reason);
        }
        self.report
            .as_ref()
            .is_some_and(SupportReport::blocks_install)
            .then_some("installer-preview-target-blocking")
    }

    pub(super) fn manufacturer(&self) -> String {
        self.manufacturer.get()
    }

    pub(super) fn model(&self) -> String {
        self.model.get()
    }

    pub(super) fn variant(&self) -> String {
        self.variant.get()
    }

    pub(super) fn board(&self) -> String {
        self.board.get()
    }

    pub(super) fn sku(&self) -> String {
        self.sku.get()
    }

    /// The report the person imported, not the one their named model stands for.
    pub(super) fn report(&self) -> Option<&SupportReport> {
        self.report.as_ref()
    }

    pub(super) fn set_fields(
        &mut self,
        manufacturer: &str,
        model: &str,
        variant: &str,
        board: &str,
        sku: &str,
    ) {
        self.manual = [manufacturer, model, variant, board, sku]
            .iter()
            .any(|s| !s.is_empty());
        self.manufacturer.set(manufacturer.to_owned());
        self.model.set(model.to_owned());
        self.variant.set(variant.to_owned());
        self.board.set(board.to_owned());
        self.sku.set(sku.to_owned());
    }

    /// The manual choice survives importing and removing a report.
    pub(super) fn manual_architecture(&self) -> &str {
        &self.architecture
    }

    pub(super) fn set_field(&mut self, field: &str, value: String) -> Result<(), &'static str> {
        match field {
            "manufacturer" => self.manufacturer.set(value),
            "model" => self.model.set(value),
            "variant" => self.variant.set(value),
            "board" => self.board.set(value),
            "sku" => self.sku.set(value),
            _ => return Err("installer-preview-invalid-choice"),
        }
        self.manual = true;
        self.error = None;
        Ok(())
    }

    pub(super) fn choose_report(&mut self) -> Result<(), &'static str> {
        if self.picker.is_some() {
            return Err("installer-preview-target-busy");
        }
        let request = PickRequest::open(
            &t("installer-preview-target-file-title"),
            &t("installer-preview-target-file-accept"),
        )
        .filter(crate::report_export::report_filter())
        .all_files()
        .max_contents_bytes(MAX_REPORT_BYTES);
        self.picker = Some(request.send_open_handle());
        self.error = None;
        Ok(())
    }

    pub(super) fn import_file(&mut self, path: &Path) -> Result<(), &'static str> {
        if !path.is_file() {
            self.error = Some(t("installer-preview-target-report-unreadable"));
            return Err("installer-preview-target-report-unreadable");
        }
        let bytes = match std::fs::metadata(path) {
            Ok(metadata) if metadata.len() <= MAX_REPORT_BYTES as u64 => std::fs::read(path),
            _ => Err(std::io::Error::other("report is too large")),
        };
        if let Ok(bytes) = bytes {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned());
            self.import_bytes(name, &bytes)
        } else {
            self.error = Some(t("installer-preview-target-report-unreadable"));
            Err("installer-preview-target-report-unreadable")
        }
    }

    pub(super) fn import_bytes(
        &mut self,
        _name: Option<String>,
        bytes: &[u8],
    ) -> Result<(), &'static str> {
        let report = match SupportReport::import_json(bytes) {
            Ok(report) => report,
            Err(error) => {
                self.error = Some(error);
                return Err("installer-preview-target-report-invalid");
            }
        };
        self.accept(report)?;
        self.error = None;
        Ok(())
    }

    pub(super) fn accept(&mut self, report: SupportReport) -> Result<(), &'static str> {
        if report.identity.source != ReportSource::Imported {
            self.error = Some(t("installer-preview-target-report-invalid"));
            return Err("installer-preview-target-report-invalid");
        }
        let Some(architecture) = report.architecture.as_deref() else {
            self.error = Some(t("installer-preview-target-report-missing-architecture"));
            return Err("installer-preview-target-report-missing-architecture");
        };
        if let Some(boundary) = crate::release::unqualified_architecture(architecture) {
            self.error = Some(t(boundary));
            return Err("installer-preview-target-report-unsupported-architecture");
        }
        self.report = Some(report);
        Ok(())
    }

    pub(super) fn clear_report(&mut self) {
        self.manual = true;
        self.report = None;
        self.error = None;
    }

    pub(super) fn recheck(&mut self) -> Result<(), &'static str> {
        let Some(report) = self.report.clone() else {
            if self.declared().is_some() {
                self.error = None;
                return Ok(());
            }
            self.error = Some(t("installer-preview-target-incomplete-detail"));
            return Err("installer-preview-target-incomplete");
        };
        if let Err(error) = report.validate() {
            self.error = Some(error);
            return Err("installer-preview-target-report-invalid");
        }
        self.accept(report)
    }

    pub(super) fn poll(&mut self) -> bool {
        let Some(picker) = &self.picker else {
            return false;
        };
        match picker.try_recv() {
            Ok(OpenFileOutcome::Opened(opened)) => {
                self.picker = None;
                let name = opened.display_name().to_owned();
                match read_report(opened) {
                    Ok(bytes) => {
                        let _ = self.import_bytes(Some(name), &bytes);
                    }
                    Err(()) => {
                        self.error = Some(t("installer-preview-target-report-unreadable"));
                    }
                }
                true
            }
            Ok(OpenFileOutcome::Cancelled) => {
                self.picker = None;
                true
            }
            Ok(OpenFileOutcome::Failed(_)) | Err(TryRecvError::Disconnected) => {
                self.picker = None;
                self.error = Some(t("installer-preview-target-report-unreadable"));
                true
            }
            Err(TryRecvError::Empty) => false,
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.picker.is_some()
    }

    pub(super) fn mark_submitted(&mut self) {
        self.manual = true;
        self.submitted = true;
    }

    // Never hide other details someone has entered, or treat a partial
    // declaration as a scan. The identifier alone can open documentation.
    fn manual_mac(&self) -> Option<MacGuide> {
        let mac = MacGuide::for_identifier(&self.model())?;
        let manufacturer = self.manufacturer();
        if self.report.is_some()
            || !self.variant().trim().is_empty()
            || !self.board().trim().is_empty()
            || !self.sku().trim().is_empty()
            || !["", "Apple", "Apple Inc.", "Apple Inc"]
                .iter()
                .any(|vendor| manufacturer.trim().eq_ignore_ascii_case(vendor))
        {
            return None;
        }
        Some(mac)
    }

    // The writing computer may be x86. Look up the guide independently,
    // without changing the architecture or authorizing the generic writer.
    fn manual_snapdragon_guide(&self) -> Option<SnapdragonGuide> {
        if self.report.is_some() || !self.board().trim().is_empty() || !self.sku().trim().is_empty()
        {
            return None;
        }
        match select_profile(
            "aarch64",
            &self.manufacturer(),
            &self.model(),
            &self.variant(),
            "",
            "",
        ) {
            Err(PANEL_NEEDED) => Some(SnapdragonGuide::ChoosePanel),
            Ok(profile @ (T14S_LCD | T14S_OLED)) => Some(SnapdragonGuide::Disk(profile)),
            Ok(profile @ (XPS_9345 | YOGA_7X)) if self.variant().trim().is_empty() => {
                Some(SnapdragonGuide::Disk(profile))
            }
            _ => None,
        }
    }

    fn field_missing(&self, field: &str) -> bool {
        if self.manual_mac().is_some() {
            return false;
        }
        match field {
            "manufacturer" => self.manufacturer.get().trim().is_empty(),
            "model" => self.model.get().trim().is_empty(),
            "variant" => {
                self.variant.get().trim().is_empty()
                    && self.board.get().trim().is_empty()
                    && self.sku.get().trim().is_empty()
            }
            _ => false,
        }
    }

    pub(super) fn first_invalid_focus(&self) -> Option<String> {
        if self.report.is_some() {
            return None;
        }
        FIELD_IDS
            .iter()
            .find(|(field, _)| self.field_missing(field))
            .map(|(_, id)| (*id).to_string())
    }

    /// The name a plan suggests for that computer: the model the person named,
    /// or nothing when they named none, so the plan leaves the name to the
    /// computer.
    pub(super) fn suggested_name(&self) -> String {
        let report = self.effective_report();
        let label = report.as_ref().and_then(model_label);
        label.map_or_else(String::new, |label| {
            label.chars().take(64).collect::<String>().trim().to_owned()
        })
    }

    /// What the plan says about that computer's hardware: what the person
    /// named or reported, and that the computer checks it when it installs.
    pub(super) fn review_plan_summary(&self) -> String {
        if let Some(report) = &self.report {
            if report.blocks_install() {
                return t("installer-preview-target-review-blocking");
            }
            let summary = report.summary();
            let counts = [
                ("supported", summary.supported.into()),
                ("limited", summary.limited.into()),
                ("unsupported", summary.unsupported.into()),
                ("unverified", summary.unverified.into()),
            ];
            return match model_label(report) {
                Some(model) => {
                    let mut arguments = vec![("model", model.into())];
                    arguments.extend(counts);
                    t_args("installer-preview-target-review-imported", &arguments)
                }
                None => t_args("installer-preview-target-review-imported-unnamed", &counts),
            };
        }
        match self.declared().as_ref().and_then(model_label) {
            Some(model) => t_args(
                "installer-preview-target-review-named",
                &[("model", model.into())],
            ),
            None => t("installer-preview-target-review-nameless"),
        }
    }

    pub(super) fn projection(&self) -> serde_json::Value {
        let report = self.effective_report();
        serde_json::json!({
            "ready": self.ready(),
            "source": report.as_ref().map(|report| report.identity.source).map(|source| match source {
                ReportSource::LocalScan => "local-scan",
                ReportSource::Imported => "imported",
                ReportSource::DeclaredModel => "declared-model",
            }),
            "report": report.as_ref().map(crate::setup::actions::HardwareProjection::from_report),
            "architecture": self.architecture(),
            "blocks_preparation": self.blocking_reason().is_some(),
            "destination_check_required": true,
            "error": self.error.as_deref(),
        })
    }

    pub(super) fn report_heading(&self) -> String {
        if let Some(report) = &self.report
            && self.media_destination().is_err()
            && let Some(name) = mac_heading(report).or_else(|| model_label(report))
        {
            return name;
        }
        t("installer-preview-target-report-heading")
    }

    pub(super) fn page(&self, commands: &Commands) -> Column {
        let mut body = layout::stack().with_rhythm(Rhythm::Sibling);
        let media = self.media_destination();
        let manual = self.report.is_none() && !self.choosing();
        let snapdragon = match media {
            Err(NO_IMAGE | SNAPDRAGON_ARCH) => self.manual_snapdragon_guide(),
            _ => None,
        };
        if manual {
            body = body.push(Box::new(self.identity_section(commands, snapdragon)));
        }
        if let Err(reason) = media {
            let mac = self.manual_mac();
            let reason = match mac {
                Some(mac) if !mac.has_external_disk() => MAC_NO_DISK,
                Some(_) => "installer-preview-target-mac-external",
                None if matches!(snapdragon, Some(SnapdragonGuide::ChoosePanel)) => {
                    "installer-preview-target-display-hint"
                }
                None if snapdragon.is_some() => "installer-preview-target-snapdragon-external",
                None => reason,
            };
            if let Some(mac) = mac {
                body = body.push(Box::new(
                    Text::new(&t_args(
                        "installer-hardware-model-with-variant",
                        &[("model", mac.product.into()), ("variant", mac.chip.into())],
                    ))
                    .with_role(TextRole::Subheading),
                ));
            }
            body = body.push(Box::new(
                Text::new(&t(reason))
                    .with_id("installer.target.media-unavailable")
                    .with_live(tilo_ui_base::a11y::Politeness::Polite),
            ));
            if let Some(report) = self.report()
                && let Some(guide) = model_guide(reason, report)
            {
                body = body.push(Box::new(guide));
            } else if let Some(mac) = mac {
                body = body.push(Box::new(guide_link(
                    &format!("https://tilo.so/docs/install/#mac={}", mac.identifier),
                    "installer-preview-target-open-guide",
                )));
            } else if let Some(SnapdragonGuide::Disk(profile)) = snapdragon {
                body = body.push(Box::new(guide_link(
                    &format!("https://tilo.so/docs/install/#disk={profile}"),
                    "installer-preview-target-ssd-guide",
                )));
            }
        }
        body = body.push(self.actions(commands));
        if let Some(error) = &self.error {
            body = body.push(Box::new(
                Text::new(error)
                    .with_role(TextRole::Caption)
                    .with_id("installer.target.error")
                    .with_live(tilo_ui_base::a11y::Politeness::Assertive),
            ));
        }
        if self.choosing() {
            return body;
        }
        // Individual components can all work under the current OS even when
        // no Tilo image can boot. Don't offer that as a second verdict.
        if media.is_err() {
            return body;
        }
        if let Some(report) = self.effective_report() {
            for section in crate::setup::support_report_view::sections(
                &report,
                crate::setup::support_report_view::Placement::AnotherComputer,
            ) {
                body = body.push(section);
            }
        }
        body.push(Box::new(self.destination_check_section()))
    }

    fn identity_section(
        &self,
        commands: &Commands,
        snapdragon: Option<SnapdragonGuide>,
    ) -> Section {
        let mut rows: Vec<Box<dyn Widget>> = Vec::new();
        let mac = self.manual_mac().is_some();
        for (field, id) in FIELD_IDS {
            if mac
                && (field == "variant"
                    || (field == "manufacturer" && self.manufacturer().is_empty()))
            {
                return Section::new(rows);
            }
            if field == "variant"
                && let Some(guide) = snapdragon
            {
                if matches!(
                    guide,
                    SnapdragonGuide::ChoosePanel | SnapdragonGuide::Disk(T14S_LCD | T14S_OLED)
                ) {
                    rows.push(Box::new(Text::new(&t("installer-preview-target-display"))));
                    rows.push(Box::new(target_choices(
                        commands,
                        "panel",
                        ["LCD", "OLED"],
                        &self.variant(),
                        |panel| InstallerPreviewEffect::SetTargetIdentityField {
                            field: "variant".into(),
                            value: panel.into(),
                        },
                    )));
                }
                return Section::new(rows);
            }
            let field_name = field;
            let input = super::submits(
                commands,
                super::changes(
                    commands,
                    TextInput::from_state(self.field_state(field))
                        .with_id(id)
                        .with_kind(TextInputKind::Name),
                    move |value| InstallerPreviewEffect::SetTargetIdentityField {
                        field: field.to_owned(),
                        value,
                    },
                ),
            );
            let field = Field::new(self.field_label(field), input)
                .with_label_placement(Some(LabelPlacement::Above));
            rows.push(Box::new(
                if self.submitted && self.field_missing(field_name) {
                    field.with_error_live(
                        t("installer-preview-target-required"),
                        tilo_ui_base::a11y::Politeness::Assertive,
                    )
                } else {
                    field
                },
            ));
        }
        rows.push(Box::new(
            Text::new(&t("installer-preview-target-architecture-label"))
                .with_role(TextRole::Caption)
                .dimmed(),
        ));
        rows.push(Box::new(target_choices(
            commands,
            "architecture",
            crate::release::SUPPORTED_ARCHITECTURES,
            self.architecture(),
            |architecture| InstallerPreviewEffect::SetTargetArchitecture {
                architecture: architecture.into(),
            },
        )));
        if let Some(boundary) = crate::release::unqualified_architecture(self.architecture()) {
            rows.push(Box::new(
                Text::new(&t(boundary))
                    .with_id("installer.target.architecture-boundary")
                    .with_live(tilo_ui_base::a11y::Politeness::Polite),
            ));
        }
        Section::new(rows)
    }

    fn field_state(&self, field: &str) -> &tilo_ui_base::LocalState<String> {
        match field {
            "manufacturer" => &self.manufacturer,
            "model" => &self.model,
            "variant" => &self.variant,
            "board" => &self.board,
            _ => &self.sku,
        }
    }

    fn field_label(&self, field: &str) -> String {
        let key = match field {
            "manufacturer" => "installer-preview-target-manufacturer-label",
            "model" => "installer-preview-target-model-label",
            "variant" => "installer-preview-target-variant-label",
            "board" => "installer-preview-target-board-label",
            _ => "installer-preview-target-sku-label",
        };
        t(key)
    }

    fn actions(&self, commands: &Commands) -> Box<dyn Widget> {
        let choose = commands.clone();
        let import = move || {
            choose
                .borrow_mut()
                .push(InstallerPreviewEffect::ChooseTargetHardwareReport)
        };
        let clear = commands.clone();
        let manual = move || {
            clear
                .borrow_mut()
                .push(InstallerPreviewEffect::ClearTargetHardwareReport)
        };
        let file = t(if self.report.is_some() {
            "installer-preview-target-replace"
        } else {
            "installer-preview-target-import"
        });
        let enter = t("installer-preview-target-use-model");
        if self.choosing() {
            let option = |id, title: String, icon, hint| {
                ListRow::new(id, title)
                    .icon(icon)
                    .two_line_title()
                    .secondary(t(hint))
                    .secondary_lines(4)
                    .emphasized(true)
                    .disclosure()
                    .with_enabled(!self.busy())
            };
            return Box::new(
                layout::stack()
                    .push(Box::new(
                        option(
                            "installer.target.import",
                            file,
                            Icon::HardDrive,
                            "installer-preview-target-file-hint",
                        )
                        .on_activate(import),
                    ))
                    .push(Box::new(
                        option(
                            "installer.target.use-model",
                            enter,
                            Icon::Keyboard,
                            "installer-preview-target-manual-hint",
                        )
                        .on_activate(manual),
                    )),
            );
        }
        let mut row = Row::new().push(Box::new(
            Button::new("installer.target.import", &file)
                .role(ButtonRole::Secondary)
                .with_enabled(!self.busy())
                .on_click(import),
        ));
        if self.report.is_some() {
            row = row.push(Box::new(
                Button::new("installer.target.use-model", &enter)
                    .role(ButtonRole::Plain)
                    .on_click(manual),
            ));
        }
        Box::new(row)
    }

    fn destination_check_section(&self) -> Section {
        let rows = [
            (
                "installer.target.check.boot",
                "installer-preview-target-check-boot",
                "installer-preview-target-check-boot-body",
                Icon::Shield,
            ),
            (
                "installer.target.check.storage",
                "installer-preview-target-check-storage",
                "installer-preview-target-check-storage-body",
                Icon::HardDrive,
            ),
            (
                "installer.target.check.protection",
                "installer-preview-target-check-protection",
                "installer-preview-target-check-protection-body",
                Icon::Lock,
            ),
        ]
        .into_iter()
        .map(|(id, title, body, icon)| {
            Box::new(
                ListRow::new(id, t(title))
                    .secondary(t(body))
                    .two_line_secondary()
                    .icon(icon),
            ) as Box<dyn Widget>
        })
        .chain(std::iter::once(Box::new(
            Text::new(&t("installer-preview-target-check-note"))
                .with_role(TextRole::Caption)
                .dimmed()
                .with_id("installer.target.check.note"),
        ) as Box<dyn Widget>))
        .collect::<Vec<_>>();
        Section::new(rows).with_header(SectionHeader::heading(t(
            "installer-preview-target-check-heading",
        )))
    }
}

pub(super) fn host_architecture() -> &'static str {
    // Another computer can still be prepared if the local probe fails.
    // Leave the choice open until the user or the target report supplies it.
    match hardware_report::native_architecture() {
        Ok(Some(architecture)) => architecture,
        Ok(None) | Err(_) => "",
    }
}

fn optional(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

/// The report a chooser answered, read through its descriptor within the report bound.
fn read_report(opened: OpenedFile) -> Result<Vec<u8>, ()> {
    let mut file = opened.into_file();
    if !file
        .metadata()
        .is_ok_and(|metadata| metadata.len() <= MAX_REPORT_BYTES as u64)
    {
        return Err(());
    }
    let mut bytes = Vec::new();
    let mut limited = std::io::Read::take(&mut file, MAX_REPORT_BYTES as u64 + 1);
    std::io::Read::read_to_end(&mut limited, &mut bytes).map_err(|_| ())?;
    (bytes.len() <= MAX_REPORT_BYTES).then_some(bytes).ok_or(())
}
