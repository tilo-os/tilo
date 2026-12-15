//! The language a hosted window reads in: the person's, as their session names it with the
//! instance and again when they choose another in Settings.

use super::*;

use tilo_formats::{NumberStyle, RegionFormats};

/// A person whose desktop speaks German reads every hosted window's words in German: the instance
/// runs in a host whose own process speaks the source language (a host is sandboxed with only the
/// locale its launcher happened to carry, and cannot read the person's settings), and the language
/// their session names is what the window speaks, so every word it paints — its app's own, an
/// action's name, another app's place, the standard library's frames — comes from a catalogue in
/// that language, in a window of any app.
#[test]
fn a_hosted_windows_own_words_read_in_its_language() {
    // Today ships German: its own button, its title and its frames read in it.
    let mut today = Session::in_language(TODAY, "ada", "de-DE");
    let shown = today.shown();
    assert!(
        shown.iter().any(|word| word.starts_with("Morgenroutine")),
        "Today's morning cleanup reads in German: {shown:?}"
    );
    assert!(
        !shown.iter().any(|word| word.starts_with("Morning cleanup")),
        "no word Today's package has in German is left in its source language: {shown:?}"
    );
    assert!(
        shown.iter().any(|word| word == "Heute"),
        "Today's own page reads in German: {shown:?}"
    );
    // The places its page draws are the labels of the apps that hold them, in the language the
    // window speaks: Notes' pinned place, Tasks' Today place and Chat's unread place each read the
    // word their own package gives in German, though Today's instance draws them.
    assert!(
        shown.iter().any(|word| word == "Angeheftet"),
        "Notes' place reads in German in Today's window: {shown:?}"
    );
    assert!(
        shown.iter().any(|word| word == "Ungelesen"),
        "Chat's place reads in German in Today's window: {shown:?}"
    );
    assert!(
        !shown.iter().any(|word| word == "Today" || word == "Unread"),
        "no card names another app's place in the source language: {shown:?}"
    );

    // Notes ships German too: its own new note reads in it, in a window of its own.
    let mut notes = Session::in_language(NOTES, "ada", "de-DE");
    let shown = notes.shown();
    assert!(
        shown.iter().any(|word| word.starts_with("Neue Notiz")),
        "Notes' new note reads in German: {shown:?}"
    );

    // Tasks' window reads German throughout: its action, the places it lists, its frames.
    let mut tasks = Session::in_language(TASKS, "ada", "de-DE");
    let shown = tasks.shown();
    assert!(
        shown.iter().any(|word| word.starts_with("Neue Aufgabe")),
        "Tasks' own action reads in German: {shown:?}"
    );
    assert!(
        shown
            .iter()
            .any(|word| word.starts_with("Heute") || word == "Aufgaben"),
        "Tasks' places and pages read in German: {shown:?}"
    );
    assert!(
        !shown.iter().any(|word| word.starts_with("New task")),
        "no word Tasks' package has in German is left in its source language: {shown:?}"
    );

    // Chat's window: its sidebar and the first workspace's empty state read German.
    let mut chat = Session::in_language(CHAT, "ada", "de-DE");
    let shown = chat.shown();
    for word in ["Kanäle", "Noch keine Kanäle"] {
        assert!(
            shown.iter().any(|shown| shown == word),
            "Chat reads {word:?} in German: {shown:?}"
        );
    }
    assert!(
        !shown.iter().any(|word| word == "Channels"),
        "no word Chat's package has in German is left in its source language: {shown:?}"
    );
}

/// The Store's sidebar reads in German and keeps its glyphs. The icon its "All apps" place is
/// given is a glyph's name, the same in every language: a catalogue that translated it named no
/// glyph, and the place stood without one for anyone whose desktop speaks German.
#[test]
fn the_stores_places_keep_their_glyph_in_german() {
    fn nav_item<'a>(
        node: &'a tilo_app_window::UiNode,
        label: &str,
    ) -> Option<&'a tilo_app_window::UiNode> {
        if node.kind == "ui.NavItem"
            && node.props.get("label") == Some(&tilo_app_window::Value::text(label))
        {
            return Some(node);
        }
        node.children
            .iter()
            .find_map(|child| nav_item(child, label))
    }
    let mut store = Session::in_language("so.tilo.store", "ada", "de-DE");
    let shell = store
        .hosted()
        .view()
        .and_then(tilo_app_window::AppWindow::composed)
        .cloned()
        .expect("the Store's window composed its shell");
    let all = nav_item(&shell, "Alle Apps").expect("the Store's sidebar reads in German");
    assert_eq!(
        all.props
            .get("icon")
            .map(tilo_app_window::reconcile::display)
            .as_deref(),
        Some("package"),
        "the place keeps its glyph's own name: {all:?}"
    );
}

/// A size an app shows reads in the person's number style, through the toolkit's one size
/// formatter: a German window reads `38,4 MB` where an English one reads `38.4 MB`. A language or
/// number style chosen while the window is open redraws the size where it stands, as every other
/// thing the person reads is redrawn.
#[test]
fn a_size_reads_in_the_persons_number_style() {
    let mut german = Session::in_language(SIZES, "ada", "de-DE");
    let shown = german.shown();
    assert!(
        shown.iter().any(|text| text == "38,4 MB / 92,2 MB"),
        "a German window reads its sizes with a comma: {shown:?}"
    );
    assert!(
        shown.iter().any(|text| text == "38,4 MB von 92,2 MB"),
        "and says what a size is of in its own words: {shown:?}"
    );
    assert!(
        shown.iter().any(|text| text == "36,6 MiB von 87,9 MiB"),
        "and reads memory in the units it is kept in: {shown:?}"
    );
    assert!(
        shown.iter().any(|text| text == "6,7 MB/s"),
        "and a rate with the comma its sizes use: {shown:?}"
    );

    // A window open in English follows the person's language when they pick German, without
    // opening again: the size is read in the view's own frame, past the standard library's call.
    let mut open = Session::in_language(SIZES, "ada", "en-US");
    let shown = open.shown();
    assert!(
        shown.iter().any(|text| text == "38.4 MB / 92.2 MB"),
        "an English window reads its sizes with a full stop: {shown:?}"
    );
    assert!(
        shown.iter().any(|text| text == "38.4 MB of 92.2 MB"),
        "and says what a size is of in English: {shown:?}"
    );
    let language = tilolang_process::Locale {
        formats: open.host.formats().get(),
        language: "de-DE".to_owned(),
        zone: None,
    };
    assert!(
        open.host.set_locale(&language),
        "another language is a change"
    );
    open.settle();
    let shown = open.shown();
    assert!(
        shown.iter().any(|text| text == "38,4 MB / 92,2 MB"),
        "a language chosen while the window is open redraws its sizes: {shown:?}"
    );
    assert!(
        shown.iter().any(|text| text == "38,4 MB von 92,2 MB"),
        "and the words a size is of, where they stand: {shown:?}"
    );
    assert!(
        shown.iter().any(|text| text == "36,6 MiB von 87,9 MiB"),
        "and the memory readings, where they stand: {shown:?}"
    );
    assert!(
        shown.iter().any(|text| text == "6,7 MB/s"),
        "and the rate, where it stands: {shown:?}"
    );

    // A number style chosen on its own moves the size back, whatever the language says.
    assert!(
        open.host.set_formats(RegionFormats {
            number: Some(NumberStyle::DecimalPoint),
            ..open.host.formats().get()
        }),
        "another number style is a change"
    );
    open.settle();
    let shown = open.shown();
    assert!(
        shown.iter().any(|text| text == "38.4 MB / 92.2 MB"),
        "a number style chosen while the window is open redraws its sizes: {shown:?}"
    );
    assert!(
        shown.iter().any(|text| text == "38.4 MB von 92.2 MB"),
        "the sizes a size is of follow the number style, in the language still chosen: {shown:?}"
    );
    assert!(
        shown.iter().any(|text| text == "36.6 MiB von 87.9 MiB"),
        "and the memory readings with them: {shown:?}"
    );
    assert!(
        shown.iter().any(|text| text == "6.7 MB/s"),
        "and the rate with them: {shown:?}"
    );
}

/// A rate reads in the same language and number style as the size beside it. The window's
/// language is the one its words read in, the package's source where it ships none for the
/// person; a rate formatted on the person's own language instead would put a comma in `6,7 MB/s`
/// beside the dot in `38.4 MB`.
#[test]
fn a_rate_reads_with_the_same_separator_as_the_size_beside_it() {
    // The person's desktop speaks French; Sizes ships English and German, so its window reads
    // English and its sizes read with a dot.
    let mut french = Session::in_language(SIZES, "ada", "fr-FR");
    let shown = french.shown();
    assert!(
        shown.iter().any(|text| text == "38.4 MB / 92.2 MB"),
        "the window reads its sizes in its own language: {shown:?}"
    );
    assert!(
        shown.iter().any(|text| text == "6.7 MB/s"),
        "and the rate beside them with the same separator: {shown:?}"
    );
    assert!(
        !shown.iter().any(|text| text == "6,7 MB/s"),
        "never a rate in a number style the size beside it does not use: {shown:?}"
    );
}

/// A language the person chooses in Settings while hosted windows are open relabels them where
/// they stand, all of them: the session says their language on every host's api, as it says their
/// formats, and every word each window paints reads in it on the next frame, without a window
/// opening again. A place one app's card names reads in the language of the window drawing it.
#[test]
fn a_language_chosen_while_hosted_windows_are_open_relabels_them() {
    let mut today = Session::in_language(TODAY, "ada", "en-US");
    let mut tasks = Session::in_language(TASKS, "ada", "en-US");
    let shown = today.shown();
    assert!(
        shown.iter().any(|word| word.starts_with("Morning cleanup")),
        "Today opens in English: {shown:?}"
    );
    assert!(
        shown.iter().any(|word| word == "Today"),
        "Tasks' Today place reads English in Today's card: {shown:?}"
    );
    let shown = tasks.shown();
    assert!(
        shown.iter().any(|word| word.starts_with("New task")),
        "Tasks opens in English: {shown:?}"
    );

    // The person picks German once: the one locale their session says on the API of every host
    // it runs, each of which speaks it to every instance it holds.
    let german = tilolang_process::Locale {
        formats: today.host.formats().get(),
        language: "de-DE".to_owned(),
        zone: None,
    };
    assert!(
        today.host.set_locale(&german),
        "another language is a change"
    );
    assert!(
        tasks.host.set_locale(&german),
        "another language is a change"
    );
    today.settle();
    tasks.settle();

    let shown = today.shown();
    assert!(
        shown.iter().any(|word| word.starts_with("Morgenroutine")),
        "Today's button reads German where it stands: {shown:?}"
    );
    assert!(
        shown.iter().any(|word| word == "Heute"),
        "Today's page reads German where it stands: {shown:?}"
    );
    assert!(
        !shown.iter().any(|word| word == "Today" || word == "Unread"),
        "the card naming Tasks' place and the one naming Chat's read German where they stand: {shown:?}"
    );
    assert!(
        !shown.iter().any(|word| word.starts_with("Morning cleanup")),
        "no English word is left in Today's window: {shown:?}"
    );

    let shown = tasks.shown();
    assert!(
        shown.iter().any(|word| word.starts_with("Neue Aufgabe")),
        "Tasks' window relabels where it stands: {shown:?}"
    );
    assert!(
        !shown.iter().any(|word| word.starts_with("New task")),
        "no English word is left in Tasks' window: {shown:?}"
    );
}

/// A person whose desktop speaks German presses New task in Tasks' Today, types a task and
/// presses Enter: the task is made, due today, and stands in Today's list, as it does in English.
#[test]
fn a_task_typed_into_todays_entry_in_german_stands_in_today() {
    use ui::winit::keyboard::NamedKey;

    let mut tasks = Session::in_language(TASKS, "ada", "de-DE");
    let mut pressed = Vec::new();
    named(tasks.window.root(), "Neue Aufgabe", &mut pressed);
    let new_task = *pressed.first().expect("the bar's New task reads in German");
    tasks
        .window
        .click_at(new_task.center().x, new_task.center().y);
    tasks.window.type_text("Pflanzen giessen");
    tasks.window.press_key(NamedKey::Enter);
    tasks.settle();
    let titles = tasks.titles();
    assert!(
        titles.iter().any(|title| title == "Pflanzen giessen"),
        "the task typed in Today stands in Today's list: {titles:?}"
    );
}

/// The toolkit's own controls a hosted window draws read as words, in the language the window
/// speaks: the bar's overflow button, the sidebar's hide and resize controls, and the
/// conversation's unread divider. The toolkit's catalogue is what says them, and one message it
/// cannot read refuses the whole catalogue: every one of them then shows its message key
/// (`window-toolbar-more`, `conversation-new-messages`) where a person expects the words.
#[test]
fn a_hosted_windows_toolkit_controls_read_in_words() {
    for (language, more, hide, resize, unread) in [
        (
            "en-US",
            "More actions",
            "Hide sidebar",
            "Resize sidebar",
            "New messages",
        ),
        (
            "de-DE",
            "Weitere Aktionen",
            "Seitenleiste ausblenden",
            "Breite der Seitenleiste ändern",
            "Neue Nachrichten",
        ),
    ] {
        // What the window's process does before its first frame: it installs the toolkit's own
        // words and speaks the language its package ships for the person
        // (`tilolang_process::window::i18n::ensure`).
        let catalogues = package(package_of(NOTES)).catalogues();
        let _ = ui::i18n::set_person_locale(Some(language));
        tilo_app_window::i18n::ensure();
        ui::i18n::speak_window_language(&catalogues);
        let mut session = Session::new(NOTES, "ada");
        let names: Vec<String> = session
            .window
            .a11y()
            .into_iter()
            .filter_map(|(_, node)| node.label().map(str::to_owned))
            .collect();
        for word in [more, hide, resize] {
            assert!(
                names.iter().any(|name| name == word),
                "the {language} window's toolkit control reads {word:?}: {names:?}"
            );
        }
        assert_eq!(
            ui::widget::section_divider::unread_label(),
            unread,
            "the {language} window's unread divider says its words"
        );
    }
}
