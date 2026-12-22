//! The glyph that stands for an application where no artwork exists. Tilo apps ship no raster icon, so
//! every surface that lists applications (search palette, switcher, tab strip) asks here and gets the
//! same recognisable symbol per app, falling back by menu category and finally to [`Icon::AppWindow`].
//! It is never a magnifier or a grid: those name the *kind of row*, not the app.

use super::Icon;

/// The glyph for the package `package_id` (`so.tilo.notes`, or a local build's `dev.tilo.notes`) in
/// menu category `category`, if it has one.
#[must_use]
pub fn app_glyph(package_id: &str, category: Option<&str>) -> Icon {
    // A window of an app the machine installed says so by its desktop
    // entry's id (`host:so.tilo.notes.desktop`): the app is the same one
    // whichever way it was opened, so it gets the same glyph.
    let id = package_id.strip_prefix("host:").unwrap_or(package_id);
    let id = id.strip_suffix(".desktop").unwrap_or(id);
    let name = id
        .strip_prefix("so.tilo.")
        .or_else(|| id.strip_prefix("dev.tilo."))
        .unwrap_or(id);
    named(name).unwrap_or_else(|| category.map_or(Icon::AppWindow, category_glyph))
}

fn named(name: &str) -> Option<Icon> {
    Some(match name {
        "calculator" => Icon::Hash,
        "console" => Icon::Bot,
        "discord" => Icon::Discord,
        "lock" => Icon::Lock,
        "osk" => Icon::Keyboard,
        "lang.board" => Icon::Kanban,
        "lang.gallery" => Icon::LayoutDashboard,
        "lang.counter" => Icon::ListOrdered,
        "activity" => Icon::History,
        "assistant" => Icon::Sparkles,
        "connected-accounts" => Icon::Plug,
        "migrate" => Icon::Truck,
        "device" => Icon::Laptop,
        "devices" => Icon::MonitorSmartphone,
        "identity" => Icon::Fingerprint,
        "discussion" | "lang.discussion" => Icon::MessagesSquare,
        "models" => Icon::Bot,
        "browser" => Icon::Globe,
        "file-explorer" => Icon::Folder,
        "notes" => Icon::Notebook,
        "word-processor" => Icon::FileText,
        "scratchpad" => Icon::StickyNote,
        "terminal" => Icon::SquareTerminal,
        "settings" => Icon::Settings,
        "store" => Icon::ShoppingBag,
        "calendar" => Icon::Calendar,
        "tasks" => Icon::ListChecks,
        "mail" => Icon::Mail,
        "contacts" => Icon::Users,
        "chat" => Icon::MessageSquare,
        "messages" => Icon::MessageCircle,
        "sheets" => Icon::Table,
        "db-client" => Icon::Database,
        "slides" => Icon::PictureInPicture2,
        "ebook" => Icon::BookOpen,
        "canvas" => Icon::PenTool,
        "pdf-viewer" => Icon::FilePdf,
        "publisher" => Icon::Upload,
        "typst-editor" => Icon::TextCursor,
        "code-editor" => Icon::FileCode,
        "snippets" => Icon::SquarePen,
        "music" => Icon::Music,
        "tube" => Icon::CirclePlay,
        "video" => Icon::ListVideo,
        "video-editor" => Icon::Film,
        "playback" => Icon::Play,
        "captures" => Icon::ScanLine,
        "hex-editor" => Icon::FileSearch,
        "photos" => Icon::Image,
        "camera" => Icon::Camera,
        "weather" => Icon::Cloud,
        "maps" | "location" => Icon::MapPin,
        "feeds" => Icon::Rss,
        "totp" => Icon::ShieldCheck,
        "passwords" => Icon::Key,
        "clocks" => Icon::Clock,
        "monitor" => Icon::Activity,
        "disks" => Icon::HardDrive,
        "disk-usage" => Icon::ChartPie,
        "logs" => Icon::List,
        "firewall" => Icon::Shield,
        "vpn" => Icon::Lock,
        "remote" => Icon::ScreenShare,
        "backups" => Icon::Archive,
        "imager" => Icon::SdCard,
        "print-centre" => Icon::Printer,
        "shortcuts" => Icon::Zap,
        "speed-test" => Icon::Timer,
        "api-tester" => Icon::Send,
        "containers" => Icon::Box,
        "diffmerge" => Icon::Columns2,
        "git-client" => Icon::GitBranch,
        "chip-design" => Icon::Cpu,
        "cards" => Icon::Layers,
        "lang.today" => Icon::Sun,
        "lang.views" => Icon::Eye,
        "windows" => Icon::AppWindow,
        "onboarding" => Icon::User,
        "poker" => Icon::Trophy,
        _ => return None,
    })
}

fn category_glyph(category: &str) -> Icon {
    match category.to_ascii_lowercase().as_str() {
        "network" => Icon::Globe,
        "office" => Icon::FileText,
        "development" => Icon::Code,
        "multimedia" | "audiovideo" => Icon::Film,
        "system" | "settings" => Icon::Settings,
        "utility" => Icon::Box,
        "graphics" => Icon::Image,
        _ => Icon::AppWindow,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    tilo_test_env::scenario! {
        fn an_app_wears_its_own_glyph_or_its_categorys;

        phase known_apps_get_their_own_glyph_whatever_the_build_prefix;
        {
            assert_eq!(app_glyph("so.tilo.notes", Some("Office")), Icon::Notebook);
            assert_eq!(app_glyph("dev.tilo.terminal", None), Icon::SquareTerminal);
            assert_eq!(app_glyph("so.tilo.browser", None), Icon::Globe);
            assert_eq!(app_glyph("so.tilo.file-explorer", None), Icon::Folder);
        }

        phase unknown_apps_fall_back_by_category_then_to_a_window;
        {
            assert_eq!(app_glyph("org.example.x", Some("Development")), Icon::Code);
            assert_eq!(app_glyph("org.example.x", Some("Weird")), Icon::AppWindow);
            assert_eq!(app_glyph("org.example.x", None), Icon::AppWindow);
        }

        phase a_host_apps_desktop_entry_has_the_glyph_of_the_app_it_opens;
        {
            assert_eq!(
                app_glyph("host:so.tilo.notes", None),
                Icon::Notebook,
                "a window of an app the machine installed shows that app's glyph"
            );
            assert_eq!(
                app_glyph("host:so.tilo.file-explorer.desktop", None),
                Icon::Folder
            );
        }

        phase no_application_glyph_is_a_search_or_generic_grid;
        {
            for id in ["browser", "notes", "terminal", "calendar", "weather"] {
                let glyph = app_glyph(id, None);
                assert!(!matches!(glyph, Icon::Search | Icon::LayoutGrid), "{id}");
            }
        }
    }
}
