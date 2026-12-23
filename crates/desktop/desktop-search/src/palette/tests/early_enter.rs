//! An Enter pressed before the search answered what was typed: it waits for the typed query's rows
//! and takes their top row, never a row of the query before, and nothing that has not answered
//! holds it.
use super::*;

tilo_test_env::scenario! {
    fn an_early_enter_waits_for_the_typed_rows_and_opens_their_top_row;

    phase enter_right_after_typing_opens_what_was_typed;
    // Enter pressed in the same batch of input as the keys before it, before a frame answered
    // them, opens the top result of what was typed, never a row of the query before.
    {
        let mut search = DesktopSearch::new();
        search.open(data());
        search.set_query("sheets");
        settled(&mut search);
        // "notes", then Enter, with no frame between them.
        search.palette_mut().set_query("notes");
        search.palette_mut().activate_selected();
        search.observe();
        assert!(
            search.take_choice().is_none(),
            "nothing is opened from the earlier rows"
        );
        settled(&mut search);
        let chosen = format!("{:?}", search.take_choice().expect("Enter chose a row"));
        assert!(
            chosen.contains("notes") && !chosen.contains("sheets"),
            "Enter after typing \"notes\" chose {chosen}"
        );
    }

    phase an_early_enter_opens_the_typed_rows_while_an_app_still_answers;
    // An Enter that waited for the typed query's rows opens their top row once they stand, though
    // an app's answer to the query is still coming: the rows shown are the search's answer, as
    // the shell publishes it, and an app that never answers must not hold the key for ever.
    {
        let (mut search, arrived) = with_a_late_app(data());
        search.palette_mut().set_query("notes");
        search.palette_mut().activate_selected();
        search.observe();
        assert!(
            search.take_choice().is_none(),
            "nothing from the earlier rows"
        );
        settled(&mut search);
        assert!(!arrived.get(), "the app has not answered");
        assert!(
            !search.is_open(),
            "the typed query's rows let Enter choose, and search ended"
        );
        let chosen = format!(
            "{:?}",
            search
                .take_choice()
                .expect("Enter chose the top row without the app's answer")
        );
        assert!(
            chosen.contains("notes"),
            "Enter after \"notes\" chose {chosen}"
        );
    }

    phase an_early_enter_opens_once_the_typed_rows_stand;
    // An Enter pressed in the same batch as the keys before it opens in the first pass whose rows
    // answer what was typed, as an Enter on rows already shown does: the search's slower sources
    // still answering must not cost the open the frames they take.
    {
        let mut search = DesktopSearch::new();
        search.open(data());
        search.set_query("sheets");
        settled(&mut search);
        search.palette_mut().set_query("notes");
        search.palette_mut().activate_selected();
        search.observe();
        // The shell's passes after the batch, up to the first that shows the rows of the desktop's
        // own sources for "notes": they answer at once, and the row a name is for is among them.
        // Allow the worker the same deadline as settled(), but stop on the first
        // answer. An extra refresh here would hide a one-frame delay in closing.
        let now = tilo_process_services::time::now();
        let deadline = now.checked_add(crate::tests::SETTLE).unwrap_or(now);
        loop {
            search.refresh();
            if !search.is_open()
                || (search.shown_query.as_deref() == Some("notes")
                    && !search.rows.is_empty()
                    && !search.own_sources_owe())
            {
                break;
            }
            assert!(
                tilo_process_services::time::now() < deadline,
                "desktop sources did not present notes in time (shown {:?}, {} rows, own sources pending {})",
                search.shown_query,
                search.rows.len(),
                search.own_sources_owe(),
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        // The pass that chose also leaves search: the shell reads that in the same pass, and a shell with
        // nothing left to draw may take no other to notice it later.
        assert!(
            !search.is_open(),
            "the held Enter chose, and search is still open"
        );
        let chosen = format!(
            "{:?}",
            search
                .take_choice()
                .expect("Enter chose a row in the pass that showed the typed rows")
        );
        assert!(
            chosen.contains("notes"),
            "Enter after \"notes\" chose {chosen}"
        );
    }
}
