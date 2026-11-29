//! `screen "Name"`: the root-surface declaration of a view a display fills whole, with no
//! app-window frame around it, beside `window "Name"` for a view shown in a window's frame.

use crate::common::{codes, compile_body as compile};
use tilolang::{parse, print_module};

fn print_of(src: &str) -> String {
    print_module(&parse(src).unwrap_or_else(|d| panic!("{d:#?}")))
}

tilo_test_env::scenario! {
    /// `screen "Name"` parses, prints back and reaches the view's metadata.
    fn a_view_screen_is_declared_and_published;

    phase a_screen_view_is_printable_canonically;
    {
        let src = "app t.x \"X\"\n\ntype T {\n    n: Int\n}\n\nview desktop(t: T) screen \"Desktop shell\" {\n    text(\"{t.n}\")\n}\n";
        assert_eq!(print_of(src), src, "the declaration prints where it is written");
        assert_eq!(print_of(&print_of(src)), src);
    }

    phase a_window_view_prints_its_window_name;
    {
        let src = "app t.x \"X\"\n\ntype T {\n    n: Int\n}\n\nview note(t: T) window \"Note\" {\n    text(\"{t.n}\")\n}\n";
        assert_eq!(print_of(src), src, "the window declaration still prints");
        assert_eq!(print_of(&print_of(src)), src);
    }

    phase the_views_metadata_carries_the_surface_its_declaration_names;
    {
        let compiled = compile(
            "type T {\n    n: Int\n}\n\nview desktop(t: T) screen \"Desktop shell\" {\n    text(\"{t.n}\")\n}\n\nview note(t: T) window \"Note\" {\n    text(\"{t.n}\")\n}\n\nview plain(t: T) {\n    text(\"{t.n}\")\n}\n",
        );
        let view = |name: &str| {
            compiled
                .meta
                .views
                .iter()
                .find(|view| view.name == name)
                .unwrap_or_else(|| panic!("{name} is published"))
        };
        let desktop = view("desktop");
        assert_eq!(desktop.screen.as_deref(), Some("Desktop shell"));
        assert_eq!(desktop.window, None);
        assert!(desktop.is_screen(), "a screen declares a whole surface");
        assert_eq!(desktop.surface_name(), Some("Desktop shell"));

        let note = view("note");
        assert_eq!(note.window.as_deref(), Some("Note"));
        assert_eq!(note.screen, None);
        assert!(!note.is_screen());
        assert_eq!(note.surface_name(), Some("Note"));

        let plain = view("plain");
        assert_eq!(plain.window, None);
        assert_eq!(plain.screen, None);
        assert!(!plain.is_screen());
        assert_eq!(
            plain.surface_name(),
            None,
            "a view that names no surface reads as its own name"
        );
    }

    phase a_view_fills_a_window_or_a_screen_never_both;
    {
        assert_eq!(
            codes(
                "type T {\n    n: Int\n}\nview v(t: T) window \"A\" screen \"B\" {\n    text(\"{t.n}\")\n}\n",
            ),
            vec!["E151"]
        );
        assert_eq!(
            codes(
                "type T {\n    n: Int\n}\nview v(t: T) screen \"B\" window \"A\" {\n    text(\"{t.n}\")\n}\n",
            ),
            vec!["E151"]
        );
    }
}
