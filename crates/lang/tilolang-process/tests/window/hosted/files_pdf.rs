//! The PDF reader opened on the file handed over by Files.

use super::{RouteSpec, Session, json_map, package, package_of, spec_of};
use runtime_portal::process_link::Shows;
use std::rc::Rc;
use tilolang_process::testing::Bus;
use tilolang_tilo::runtime::Value;

const PDF: &str = "so.tilo.pdf-viewer";

/// The document handler returns the library item. The reader opens that same item on a new
/// instance, before its first frame, as the session does for an app with document items.
fn reader(content: &tilo_content::ContentStore, bytes: &[u8]) -> (Session, Session, String) {
    let bus = Rc::new(Bus::default());
    let route = RouteSpec::app(PDF, uuid::Uuid::new_v4());
    let spec = spec_of(&route, "ada").showing(Shows::Nothing);
    let mut handler = Session::on_bus(&bus, &route, spec);
    let bundle = package(package_of(PDF));
    let meta = &bundle.meta;
    assert!(!meta.document_items.is_empty());
    let action = tilolang_tilo::meta::action_opening(meta, Some("walk.pdf"), "application/pdf")
        .expect("a handler for PDFs");
    let root = tilolang_tilo::meta::opening_root(meta, action).unwrap();
    let address = tilolang_tilo::naming::resource_id(PDF, &format!("root-{}", root.id));
    let verb = tilolang_tilo::meta::published_name(action);
    assert_eq!(verb, "open_pdf");
    let hash = content.put(bytes).unwrap();
    let args = json_map(serde_json::json!({"file": {"hash": hash, "name": "walk.pdf"}}));
    let answer = handler.invoke(None, None, &address, verb, &args).unwrap();
    assert!(handler.asks.is_empty());
    let host = handler.instance_host();
    let library = host.root_of(PDF).unwrap();
    let Value::List(docs) = host.runtime().read(&library, "documents").unwrap() else {
        panic!("no library");
    };
    let [Value::Ref(doc)] = docs.as_slice() else {
        panic!("expected just the document opened");
    };
    let item = tilolang_tilo::naming::resource_id(PDF, &doc.target.id_string());
    assert_eq!(answer.resources.first(), Some(&item));
    assert_eq!(
        host.runtime().read(&doc.target, "source").unwrap(),
        Value::Text(format!("tilo-blob://{hash}"))
    );
    let mut spec = spec_of(&route, "ada");
    spec.instance = 2;
    let mut session = Session::opened_on_bus(&bus, &route, spec);
    session.instance_mut().reveal(item.clone());
    session.settle();
    (handler, session, item)
}

/// A width change can schedule another frame. At a fixed window size the rail and the
/// page must stop resizing each other, even when the page alone would fit both ways.
fn resize(session: &mut Session, size: (u32, u32)) {
    session.window.harness().resize(size).unwrap();
    let mut quiet = 0;
    let mut widths = Vec::new();
    for _ in 0..32 {
        let changed = session.host.turn();
        let window = session.window.harness();
        let work = changed || window.frame_schedule().queued_work;
        if changed {
            window.relayout();
        } else {
            window.poll_frame().unwrap();
        }
        quiet = if work { 0 } else { quiet + 1 };
        if quiet == 3 {
            break;
        }
        for control in window.app_mut().window_controls() {
            if control.name == "PdfWalk 1" {
                widths.push(control.rect.2);
            }
        }
    }
    assert_eq!(
        quiet, 3,
        "the reader kept reflowing at {size:?}: {widths:?}"
    );
    session.settle();
}

fn page(session: &mut Session, item: &str) {
    assert!(session.asks.is_empty());
    assert_eq!(
        session.instance().instance().front_resource().as_deref(),
        Some(item)
    );
    let window = session.window.harness();
    let controls = window.app_mut().window_controls();
    let mut rows = controls.iter().filter(|c| c.name.starts_with("PdfWalk"));
    let row = rows.next().expect("the page is offered to the shell");
    assert_eq!(row.name, "PdfWalk 1");
    assert!(row.shown.is_some() && rows.next().is_none());
    let tree = window.inspection();
    let [x, y, w, h] = tree
        .root
        .nodes()
        .into_iter()
        .find(|n| {
            n.widget == "Image"
                && n.semantics.as_ref().and_then(|s| s.name.as_deref()) == Some("PdfWalk 1")
        })
        .expect("the page image carries its words")
        .rect;
    // The line is 72 points in from the top left of a 612 by 792 point sheet.
    let stride = window.device_size().0 as usize;
    let pixels = window.render_rgba();
    let mut ink = 0;
    let mut paper = 0;
    for line in (y + h * 0.067) as usize..(y + h * 0.10) as usize {
        for col in (x + w * 0.105) as usize..(x + w * 0.24) as usize {
            let at = (line * stride + col) * 4;
            let rgb = &pixels[at..at + 3];
            ink += usize::from(rgb.iter().all(|c| *c < 160));
            paper += usize::from(rgb.iter().all(|c| *c > 244));
        }
    }
    assert!(
        ink > 10 && paper > 100,
        "page has {ink} ink and {paper} paper pixels"
    );
}

#[test]
fn a_pdf_opened_from_files_draws_and_names_its_page() {
    // The in-process window borrows the same store as the document handler.
    struct Loan;
    impl Drop for Loan {
        fn drop(&mut self) {
            ui_core::pictures::lend_content(None);
        }
    }
    let content = tilolang_process::hosted::memory_content();
    Session::keeping_files_in(&content);
    ui_core::pictures::lend_content(Some(content.clone()));
    let _loan = Loan;
    let (_handler, mut session, item) = reader(&content, WALK);
    page(&mut session, &item);
    for size in [(640, 640), (390, 640), (1280, 800)] {
        resize(&mut session, size);
        page(&mut session, &item);
    }
    session.window.press_named("Hide sidebar");
    session.settle();
    page(&mut session, &item);
    session.window.press_named("Show sidebar");
    session.settle();
    page(&mut session, &item);
}

#[test]
fn a_new_reader_paints_after_the_previous_window_closes() {
    // Bind the in-memory device store once, as the launcher does. No detached
    // picture request precedes the first window on this drawing thread.
    let content = tilolang_process::hosted::memory_content();
    Session::keeping_files_in(&content);
    ui_core::content::bind_window_store(Some(content.clone()));
    let closed = {
        let (_handler, mut first, item) = reader(&content, WALK);
        page(&mut first, &item);
        first.window.harness().wake_handle()
    };
    assert!(!closed.is_active());

    let (_handler, mut second, item) = reader(&content, WALK);
    let current = second.window.harness().wake_handle();
    assert!(current.is_active());
    page(&mut second, &item);
    resize(&mut second, (640, 640));
    page(&mut second, &item);
}

#[test]
fn an_unreadable_pdf_reports_the_problem_instead_of_a_page() {
    let content = tilolang_process::hosted::memory_content();
    Session::keeping_files_in(&content);
    let (_handler, mut session, _) = reader(&content, b"unreadable");
    let controls = session.window.harness().app_mut().window_controls();
    for label in ["This PDF cannot be opened", "Try again"] {
        assert!(
            controls
                .iter()
                .any(|c| c.name == label && c.shown.is_some())
        );
    }
    assert!(!controls.iter().any(|c| c.name.starts_with("PdfWalk")));
    assert!(session.asks.is_empty());
}

// Unmodified output of pdf_with_pages("PdfWalk", 1) from the Files walk.
const WALK: &[u8] = concat!(
    "%PDF-1.4\n",
    "1 0 obj\n",
    "<< /Type /Catalog /Pages 2 0 R >>\n",
    "endobj\n",
    "2 0 obj\n",
    "<< /Type /Pages /Kids [5 0 R] /Count 1 >>\n",
    "endobj\n",
    "3 0 obj\n",
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>\n",
    "endobj\n",
    "4 0 obj\n",
    "<< /Length 49 >>\n",
    "stream\n",
    "BT /F1 12 Tf 72 720 Td 14 TL\n",
    "(PdfWalk 1) Tj T*\n",
    "ET\n",
    "endstream\n",
    "endobj\n",
    "5 0 obj\n",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents 4 0 R >>\n",
    "endobj\n",
    "xref\n",
    "0 6\n",
    "0000000000 65535 f \n",
    "0000000009 00000 n \n",
    "0000000058 00000 n \n",
    "0000000115 00000 n \n",
    "0000000212 00000 n \n",
    "0000000311 00000 n \n",
    "trailer\n",
    "<< /Size 6 /Root 1 0 R >>\n",
    "startxref\n",
    "437\n",
    "%%EOF\n",
)
.as_bytes();
