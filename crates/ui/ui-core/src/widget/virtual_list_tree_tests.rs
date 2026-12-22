//! How a list's rows stand as a tree, and how folding a row hides what is under it.
use super::test_support::*;

use super::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use automerge::AutoCommit;

use tilo_ui_base::{reorder::DropPlacement, reorder::DropTarget};

tilo_test_env::scenario! {
    fn a_tree_indents_folds_and_keeps_its_rows;

    phase a_list_indents_a_row_under_the_row_it_names_and_folds_it_away;
    {
        let marks = Rc::new(TreeMarks::default());
        let mut list = nested().with_tree(Rc::clone(&marks));
        let _ = super::test_support::lay_out(&mut list, 300.0);
        assert_eq!(
            shape(&list, &marks),
            vec![
                (0, 0, true, false),
                (1, 1, true, true),
                (2, 2, false, true),
                (3, 0, false, false),
                // The list keeps its order: a row whose parent the sort put elsewhere stands on
                // its own and names it, rather than indenting under nothing.
                (4, 0, false, false),
            ],
            "what stands under what"
        );
        let row = 20.0;
        assert!((list.viewport.content_extent() - 5.0 * row).abs() < 0.5);

        assert!(list.fold_row(&0, true), "the row has subtasks to fold");
        let (taffy, node) = super::test_support::lay_out(&mut list, 300.0);
        assert!(list.row_folded(&0));
        assert!((list.viewport.content_extent() - 3.0 * row).abs() < 0.5);
        assert_eq!(list.viewport.item_height(1), Some(0.0));
        assert_eq!(list.viewport.item_height(2), Some(0.0), "the whole chain");
        assert_eq!(list.viewport.item_height(3), Some(row));

        let at = list
            .disclosure_rect(&0)
            .expect("the folded row shows its disclosure")
            .center();
        press(&mut list, at.x, at.y, &taffy, node);
        let (taffy, node) = super::test_support::lay_out(&mut list, 300.0);
        assert!(!list.row_folded(&0), "the press unfolded it");
        assert!((list.viewport.content_extent() - 5.0 * row).abs() < 0.5);

        let at = list
            .disclosure_rect(&1)
            .expect("the branch one depth in shows its disclosure")
            .center();
        press(&mut list, at.x, at.y, &taffy, node);
        let _ = super::test_support::lay_out(&mut list, 300.0);
        assert!(
            list.row_folded(&1) && !list.row_folded(&0),
            "the press read the row it stands on"
        );
        assert!((list.viewport.content_extent() - 4.0 * row).abs() < 0.5);
    }


    phase a_row_held_open_folds_its_branch_and_closing_it_brings_the_rows_back;
    {
        let marks = Rc::new(TreeMarks::default());
        let list = OpenableTree {
            keys: vec![0, 1, 2, 3],
            parents: HashMap::from([(1, 0), (2, 1)]),
        };
        let mut list = VirtualList::new(list, 20.0, |_, _, key| {
            Box::new(super::test_support::ProbeRow::new(
                key.to_string(),
                20.0,
                false,
                Rc::new(Cell::new(0)),
            ))
        })
        .with_viewport_height(400.0)
        .with_tree(Rc::clone(&marks));
        let _ = super::test_support::lay_out(&mut list, 300.0);
        let row = 20.0;
        assert!(
            (list.viewport.content_extent() - 4.0 * row).abs() < 0.5,
            "every row shows before anything opens"
        );

        list.set_open(Some(0));
        let _ = super::test_support::lay_out(&mut list, 300.0);
        assert_eq!(
            list.viewport.item_height(1),
            Some(0.0),
            "the branch folds under the row held open"
        );
        assert_eq!(
            list.viewport.item_height(2),
            Some(0.0),
            "all the way down its chain"
        );
        assert_eq!(
            list.viewport.item_height(3),
            Some(row),
            "a row beside the open one shows"
        );

        list.set_open(None);
        let _ = super::test_support::lay_out(&mut list, 300.0);
        assert_eq!(
            list.viewport.item_height(1),
            Some(row),
            "closing the row brings its branch back"
        );
        assert_eq!(
            list.viewport.item_height(2),
            Some(row),
            "as deep as it stood"
        );
        assert!(
            (list.viewport.content_extent() - 4.0 * row).abs() < 0.5,
            "the whole list stands as it did"
        );
    }

    phase a_model_change_keeps_the_rows_where_they_stood;
    // A model change is read as the rows stand: the column the tree's first level keeps is what it
    // showed before, so a rename that re-reads every row moves none of them sideways for a frame.
    {
        let probe = |_: &OpenableTree, _: usize, key: &u64| -> Element {
            Box::new(super::test_support::ProbeRow::new(
                key.to_string(),
                20.0,
                false,
                Rc::new(Cell::new(0)),
            ))
        };
        let mut list = VirtualList::new(
            OpenableTree {
                keys: vec![0, 1],
                parents: HashMap::new(),
            },
            20.0,
            probe,
        )
        .with_viewport_height(200.0)
        .with_tree(Rc::new(TreeMarks::default()));
        let _ = super::test_support::lay_out(&mut list, 300.0);
        let column = list.lead;
        assert!(
            column.abs() < 0.5,
            "nothing of the first level folds, so its rows keep no column: {column} in from the edge"
        );

        list.update_model(|model| model.keys = vec![0, 1, 2]);
        // The frame settles its rows' column before the rows it re-reads are mounted: the column
        // stands where the tree showed it, not where a first level nobody has read yet would put it.
        list.settle_lead();
        assert!(
            (list.lead - column).abs() < 0.5,
            "a model change moves no row sideways: {} against {column}",
            list.lead
        );
    }

    phase a_tree_reads_as_a_tree_and_says_how_deep_each_row_stands;
    {
        use tilo_ui_base::a11y::Role;

        let marks = Rc::new(TreeMarks::default());
        let mut list = nested().with_tree(Rc::clone(&marks));
        let _ = super::test_support::lay_out(&mut list, 300.0);
        let semantics = list.accessibility().expect("the list has a node");
        assert_eq!(semantics.role, Role::Tree);
        let rows: Vec<_> = semantics.children.iter().collect();
        assert!(
            rows.iter().all(|row| row.role == Role::TreeItem),
            "each row is a tree item"
        );
        assert_eq!(
            rows.iter()
                .map(|row| row.level.expect("every row says its depth"))
                .collect::<Vec<_>>(),
            vec![1, 2, 3, 1, 1],
            "one level deeper for each step under a row"
        );
        assert_eq!(
            rows[0].state.expanded,
            Some(true),
            "it shows what is under it"
        );
        assert_eq!(rows[1].state.expanded, Some(true));
        assert_eq!(
            rows[2].state.expanded, None,
            "a row with nothing under it has no disclosure"
        );

        assert!(list.fold_row(&0, true));
        let _ = super::test_support::lay_out(&mut list, 300.0);
        let semantics = list.accessibility().expect("the list has a node");
        assert_eq!(
            semantics.children.len(),
            3,
            "only the rows that show stand in the tree"
        );
        assert_eq!(semantics.children[0].state.expanded, Some(false));
    }

    phase a_pointer_resting_on_a_folded_branch_shows_what_it_holds;
    {
        let marks = Rc::new(TreeMarks::default());
        let mut list = movable(vec![0, 1, 2], &[(1, 0)])
            .with_tree(Rc::clone(&marks))
            .with_reorder(|_, source, target| source != &target.key, land);
        let (taffy, node) = super::test_support::lay_out(&mut list, 300.0);
        let laid_out = (&taffy, node);
        assert!(list.fold_row(&0, true));
        let _ = super::test_support::lay_out(&mut list, 300.0);
        list.reorder = tilo_ui_base::reorder::ReorderController::new()
            .with_drag_threshold(0.0)
            .with_hover_expand_delay(tilo_process_services::time::Duration::ZERO);

        send(
            &mut list,
            &tilo_ui_base::synthetic_input::cursor_moved(20.0, 30.0),
            laid_out,
        );
        send(&mut list, &tilo_ui_base::synthetic_input::mouse_press(), laid_out);
        send(
            &mut list,
            &tilo_ui_base::synthetic_input::cursor_moved(20.0, 10.0),
            laid_out,
        );
        assert_eq!(
            list.reorder_target(),
            Some(DropTarget::new(0, DropPlacement::Inside))
        );
        let doc = AutoCommit::new();
        assert!(
            list.update(&doc, &automerge::ROOT),
            "the rest brings its rows into view"
        );
        assert!(!list.row_folded(&0), "what it holds comes into view");
    }
}

tilo_test_env::scenario! {
    fn keys_and_drops_move_rows_through_the_tree;

    phase the_left_and_right_keys_fold_a_branch_and_step_in_and_out_of_it;
    {
        let marks = Rc::new(TreeMarks::default());
        let mut list = nested().with_tree(Rc::clone(&marks));
        let _ = super::test_support::lay_out(&mut list, 300.0);
        let key = |named| Key::Named(named);
        assert!(list.on_key(&key(NamedKey::ArrowDown), false, false, None, None));
        assert_eq!(
            list.focused_key(),
            Some(&0),
            "the keyboard starts on the first row"
        );

        assert!(list.on_key(&key(NamedKey::ArrowRight), false, false, None, None));
        assert_eq!(list.focused_key(), Some(&1));
        assert!(list.on_key(&key(NamedKey::ArrowRight), false, false, None, None));
        assert_eq!(list.focused_key(), Some(&2));
        assert!(
            !list.on_key(&key(NamedKey::ArrowRight), false, false, None, None),
            "a row with nothing under it has nowhere to step"
        );

        assert!(list.on_key(&key(NamedKey::ArrowLeft), false, false, None, None));
        assert_eq!(list.focused_key(), Some(&1));
        assert!(list.on_key(&key(NamedKey::ArrowLeft), false, false, None, None));
        assert!(list.row_folded(&1), "the branch folded its subtask away");
        assert_eq!(
            list.focused_key(),
            Some(&1),
            "the folded row keeps the keyboard"
        );
        assert!(list.on_key(&key(NamedKey::ArrowRight), false, false, None, None));
        assert!(!list.row_folded(&1), "right shows what it folded away");
    }

    phase tab_indents_the_focused_row_into_the_row_above_it_and_shift_tab_steps_it_back_out;
    {
        let marks = Rc::new(TreeMarks::default());
        let mut list = movable(vec![0, 1, 2], &[])
            .tab_indents(true)
            .with_tree(Rc::clone(&marks))
            .with_reorder(|_, source, target| source != &target.key, land);
        let (taffy, node) = super::test_support::lay_out(&mut list, 300.0);
        let laid_out = (&taffy, node);
        list.set_focus(true);
        assert!(list.reveal(&2));
        assert_eq!(list.focused_key(), Some(&2));

        assert!(send(
            &mut list,
            &tilo_ui_base::synthetic_input::named_key(NamedKey::Tab),
            laid_out
        ));
        assert_eq!(
            list.model().parents.get(&2),
            Some(&1),
            "under the row above"
        );
        let _ = super::test_support::lay_out(&mut list, 300.0);
        assert_eq!(marks.depth(&2), 1, "one step deeper");
        assert_eq!(
            list.focused_key(),
            Some(&2),
            "the moved row keeps the keyboard"
        );

        assert!(send_with(
            &mut list,
            &tilo_ui_base::synthetic_input::named_key(NamedKey::Tab),
            winit::keyboard::ModifiersState::SHIFT,
            laid_out,
        ));
        assert_eq!(list.model().parents.get(&2), None, "out of it again");
        assert_eq!(
            list.model().keys,
            vec![0, 1, 2],
            "beside the row it stood under"
        );
        let _ = super::test_support::lay_out(&mut list, 300.0);
        assert_eq!(marks.depth(&2), 0);
    }

    phase a_tab_that_cannot_move_the_row_is_left_to_focus_traversal;
    {
        let marks = Rc::new(TreeMarks::default());
        let mut list = movable(vec![0, 1], &[])
            .tab_indents(true)
            .with_tree(Rc::clone(&marks))
            .with_reorder(|_, source, target| source != &target.key, land);
        let (taffy, node) = super::test_support::lay_out(&mut list, 300.0);
        list.set_focus(true);
        assert!(list.reveal(&0));
        assert!(
            !send(
                &mut list,
                &tilo_ui_base::synthetic_input::named_key(NamedKey::Tab),
                (&taffy, node)
            ),
            "a top row has no row above to indent into"
        );
        assert_eq!(list.model().parents.get(&0), None);
    }

    phase the_alt_arrows_move_a_row_through_its_tree_and_ctrl_moves_it_beside_its_siblings;
    {
        let marks = Rc::new(TreeMarks::default());
        let mut list = movable(vec![0, 1, 2], &[(1, 0)])
            .with_tree(Rc::clone(&marks))
            .with_reorder(|_, source, target| source != &target.key, land);
        let (taffy, node) = super::test_support::lay_out(&mut list, 300.0);
        let laid_out = (&taffy, node);
        list.set_focus(true);
        let alt = winit::keyboard::ModifiersState::ALT;
        let ctrl = winit::keyboard::ModifiersState::CONTROL;

        assert!(list.reveal(&2));
        assert!(send_with(
            &mut list,
            &tilo_ui_base::synthetic_input::named_key(NamedKey::ArrowRight),
            alt,
            laid_out
        ));
        assert_eq!(
            list.model().parents.get(&2),
            Some(&0),
            "under the row above it"
        );
        assert!(send_with(
            &mut list,
            &tilo_ui_base::synthetic_input::named_key(NamedKey::ArrowLeft),
            alt,
            laid_out
        ));
        assert_eq!(list.model().parents.get(&2), None);

        // Ctrl+Up moves it up through its own depth, never into the branch it passes: row 1
        // stands under row 0, and row 2 passes both to stand above them, still a top row.
        assert!(send_with(
            &mut list,
            &tilo_ui_base::synthetic_input::named_key(NamedKey::ArrowUp),
            ctrl,
            laid_out
        ));
        assert_eq!(list.model().parents.get(&2), None, "still a top row");
        assert_eq!(list.model().keys, vec![2, 0, 1]);
        assert_eq!(list.focused_key(), Some(&2));
    }

    phase a_drop_into_the_middle_of_a_row_lands_the_dragged_row_inside_it;
    {
        let marks = Rc::new(TreeMarks::default());
        let mut list = movable(vec![0, 1, 2], &[])
            .with_tree(Rc::clone(&marks))
            .with_reorder(|_, source, target| source != &target.key, land);
        let (taffy, node) = super::test_support::lay_out(&mut list, 300.0);
        let laid_out = (&taffy, node);

        send(
            &mut list,
            &tilo_ui_base::synthetic_input::cursor_moved(20.0, 50.0),
            laid_out,
        );
        send(&mut list, &tilo_ui_base::synthetic_input::mouse_press(), laid_out);
        send(
            &mut list,
            &tilo_ui_base::synthetic_input::cursor_moved(20.0, 10.0),
            laid_out,
        );
        assert_eq!(
            list.reorder_target(),
            Some(DropTarget::new(0, DropPlacement::Inside)),
            "the middle of a row that takes subtasks takes the row into it"
        );
        assert!(list.reorder_preview().is_some());
        send(
            &mut list,
            &tilo_ui_base::synthetic_input::mouse_release(),
            laid_out,
        );

        assert_eq!(list.model().parents.get(&2), Some(&0), "it landed inside");
        let _ = super::test_support::lay_out(&mut list, 300.0);
        assert_eq!(marks.depth(&2), 1);
        assert!(marks.is_branch(&0), "the row it landed in holds subtasks");
    }

    phase the_boundary_below_an_open_branch_lands_at_the_first_row_it_holds;
    {
        let marks = Rc::new(TreeMarks::default());
        let mut list = movable(vec![0, 1, 2], &[(1, 0)])
            .with_tree(Rc::clone(&marks))
            .with_reorder(|_, source, target| source != &target.key, land);
        let (taffy, node) = super::test_support::lay_out(&mut list, 300.0);
        let laid_out = (&taffy, node);

        send(
            &mut list,
            &tilo_ui_base::synthetic_input::cursor_moved(20.0, 50.0),
            laid_out,
        );
        send(&mut list, &tilo_ui_base::synthetic_input::mouse_press(), laid_out);
        send(
            &mut list,
            &tilo_ui_base::synthetic_input::cursor_moved(20.0, 18.0),
            laid_out,
        );
        assert_eq!(
            list.reorder_target(),
            Some(DropTarget::new(1, DropPlacement::Before))
        );
        let preview = list.reorder_preview().expect("a line where it lands");
        assert!(
            (preview.center().y - 20.0).abs() < 2.0,
            "above the row it holds: {preview:?}"
        );
    }
}

tilo_test_env::scenario! {
    fn a_tree_row_is_renamed_and_deleted_through_its_host;

    phase delete_asks_the_host_and_removes_no_row_itself;
    {
        let removed: Rc<RefCell<Vec<u64>>> = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&removed);
        let mut list = movable(vec![0, 1], &[]).on_delete(move |key| seen.borrow_mut().push(key));
        let (taffy, node) = super::test_support::lay_out(&mut list, 300.0);
        let laid_out = (&taffy, node);
        list.set_focus(true);
        assert!(send(
            &mut list,
            &tilo_ui_base::synthetic_input::named_key(NamedKey::ArrowDown),
            laid_out
        ));
        assert_eq!(list.focused_key(), Some(&0));
        assert!(send(
            &mut list,
            &tilo_ui_base::synthetic_input::named_key(NamedKey::Delete),
            laid_out
        ));
        assert_eq!(
            *removed.borrow(),
            vec![0],
            "the focused row, for the host to remove"
        );
        assert_eq!(list.model().len(), 2, "the list removes nothing itself");
    }

    phase f2_renames_the_focused_row_in_place_and_reports_the_trimmed_title;
    {
        let renamed: Rc<RefCell<Vec<(u64, String)>>> = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&renamed);
        let mut list =
            movable(vec![0, 1], &[]).on_rename(move |key, title| seen.borrow_mut().push((key, title)));
        let (taffy, node) = super::test_support::lay_out(&mut list, 300.0);
        let laid_out = (&taffy, node);
        list.set_focus(true);
        assert!(send(
            &mut list,
            &tilo_ui_base::synthetic_input::named_key(NamedKey::ArrowDown),
            laid_out
        ));

        assert!(send(
            &mut list,
            &tilo_ui_base::synthetic_input::named_key(NamedKey::F2),
            laid_out
        ));
        assert_eq!(list.renaming(), Some(&0));
        let field = list.rename_field().expect("the field stands over the row");
        assert_eq!(field.value(), "row 0", "the row's own title to change");
        let row = list.row_box(0).expect("the row stands somewhere");
        assert!(
            field.get_rect().y0 >= row.y0 - 0.5 && field.get_rect().y1 <= row.y1 + 0.5,
            "the field sits on the row: {:?} in {row:?}",
            field.get_rect()
        );

        // Typing goes into the field, never the list's type-ahead, and Enter commits.
        assert!(send(
            &mut list,
            &tilo_ui_base::synthetic_input::char_key("!"),
            laid_out
        ));
        let semantics = list.accessibility().expect("the list has a node");
        let field = semantics.children[0]
            .children
            .iter()
            .find(|child| child.role == tilo_ui_base::a11y::Role::TextInput)
            .expect("the row carries the field over its label, for a reader to reach");
        assert_eq!(field.value.as_deref(), Some("row 0!"));
        assert!(send(
            &mut list,
            &tilo_ui_base::synthetic_input::named_key(NamedKey::Enter),
            laid_out
        ));
        assert_eq!(list.renaming(), None, "the field closed");
        assert_eq!(*renamed.borrow(), vec![(0, "row 0!".to_owned())]);
    }

    phase escape_cancels_a_rename_and_a_press_elsewhere_commits_it;
    {
        let renamed: Rc<RefCell<Vec<(u64, String)>>> = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&renamed);
        let mut list =
            movable(vec![0, 1], &[]).on_rename(move |key, title| seen.borrow_mut().push((key, title)));
        let (taffy, node) = super::test_support::lay_out(&mut list, 300.0);
        let laid_out = (&taffy, node);
        list.set_focus(true);
        assert!(list.begin_rename(&0));
        assert!(send(
            &mut list,
            &tilo_ui_base::synthetic_input::char_key("x"),
            laid_out
        ));
        assert!(send(
            &mut list,
            &tilo_ui_base::synthetic_input::named_key(NamedKey::Escape),
            laid_out
        ));
        assert_eq!(list.renaming(), None);
        assert!(
            renamed.borrow().is_empty(),
            "a cancelled rename reports nothing"
        );

        assert!(list.begin_rename(&0));
        assert!(send(
            &mut list,
            &tilo_ui_base::synthetic_input::char_key("y"),
            laid_out
        ));
        send(
            &mut list,
            &tilo_ui_base::synthetic_input::cursor_moved(20.0, 30.0),
            laid_out,
        );
        send(&mut list, &tilo_ui_base::synthetic_input::mouse_press(), laid_out);
        send(
            &mut list,
            &tilo_ui_base::synthetic_input::mouse_release(),
            laid_out,
        );
        assert_eq!(*renamed.borrow(), vec![(0, "row 0y".to_owned())]);
        assert_eq!(
            list.focused_key(),
            Some(&1),
            "the press chose the row below"
        );
    }

    phase a_double_click_renames_the_row_it_lands_on_instead_of_opening_it;
    {
        let renamed: Rc<RefCell<Vec<(u64, String)>>> = Rc::new(RefCell::new(Vec::new()));
        let opened: Rc<RefCell<Vec<u64>>> = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&renamed);
        let chosen = Rc::clone(&opened);
        let mut list = movable(vec![0, 1], &[])
            .on_rename(move |key, title| seen.borrow_mut().push((key, title)))
            .rename_on_double_click()
            .on_activate(move |key| chosen.borrow_mut().push(key));
        let (taffy, node) = super::test_support::lay_out(&mut list, 300.0);
        press(&mut list, 20.0, 10.0, &taffy, node);
        press(&mut list, 20.0, 10.0, &taffy, node);

        assert_eq!(
            list.renaming(),
            Some(&0),
            "the second click renames the row"
        );
        assert!(opened.borrow().is_empty(), "and does not open it");
        assert_eq!(
            list.focused_key(),
            Some(&0),
            "the row it renames holds the keyboard"
        );
        assert_eq!(
            list.rename_field().map(|field| field.value()),
            Some("row 0")
        );
    }
}

tilo_test_env::scenario! {
    fn the_keys_reach_every_row_of_a_tree_with_a_tall_row;

    phase a_tree_row_keeps_its_own_height_and_the_ends_and_pages_reach_its_rows;
    {
        let marks = Rc::new(TreeMarks::default());
        let model = Movable {
            labels: (0..3).map(|key| (key, format!("row {key}"))).collect(),
            keys: vec![0, 1, 2],
            parents: [(1, 0)].into_iter().collect(),
            takes_children: (0..3).collect(),
        };
        let mut list = VirtualList::new(model, 20.0, |_, _, key| {
            let height = if *key == 1 { 44.0 } else { 20.0 };
            Box::new(super::test_support::ProbeRow::new(
                key.to_string(),
                height,
                false,
                Rc::new(Cell::new(0)),
            ))
        })
        .with_viewport_height(200.0)
        .with_tree(Rc::clone(&marks));
        let _ = super::test_support::lay_out(&mut list, 300.0);
        // The taller row keeps its height indented under row 0, and the row below it clears it.
        assert_eq!(marks.depth(&1), 1);
        assert_eq!(list.viewport.item_height(1), Some(f64::from(44.0_f32)));
        assert_eq!(
            list.row_box(2).map(|row| row.y0),
            Some(64.0),
            "row 2 starts under row 1's full height"
        );

        let key = |named| Key::Named(named);
        assert!(list.on_key(&key(NamedKey::End), false, false, None, None));
        assert_eq!(list.focused_key(), Some(&2), "End reaches the last row");
        assert!(list.on_key(&key(NamedKey::Home), false, false, None, None));
        assert_eq!(list.focused_key(), Some(&0), "Home the first");
        assert!(list.on_key(&key(NamedKey::PageDown), false, false, None, None));
        assert_eq!(list.focused_key(), Some(&2), "a page down the flat rows");
    }
}

#[test]
fn folding_turns_only_the_branch_and_reverses_in_place() {
    use crate::test_support::present_widget;
    use tilo_process_services::time::Duration;
    use tilo_ui_base::motion::{note_source, pin_frame_at};
    use tilo_ui_base::tokens::MotionSource;

    let theme = Theme::dark();
    let mut list = nested()
        .with_tree(Rc::new(TreeMarks::default()))
        .with_indent_guides();
    let (tree, node) = lay_out(&mut list, 300.0);
    present_widget(&mut list, &theme);
    let at = list.disclosure_rect(&0).unwrap().center();
    let key = ListKey::new(0_u64);
    let start = tilo_process_services::time::now();
    {
        let _frame = pin_frame_at(start);
        note_source(MotionSource::Pointer);
        press(&mut list, at.x, at.y, &tree, node);
        assert!(list.row_folded(&0));
        assert!(list.needs_animation_frame());
    }
    let midway = start + Duration::from_millis(40);
    {
        let _frame = pin_frame_at(midway);
        let (tree, node) = lay_out(&mut list, 300.0);
        present_widget(&mut list, &theme);
        assert!(list.groups.turn_damage.iter().any(|area| area.contains(at)));
        let angle = list.groups.branches[&key].get(midway);
        assert!(angle > 0.0 && angle < 1.0);
        press(&mut list, at.x, at.y, &tree, node);
        assert!(!list.row_folded(&0));
        assert!((list.groups.branches[&key].get(midway) - angle).abs() < 0.001);
    }
    let _frame = pin_frame_at(start + Duration::from_secs(1));
    let (tree, node) = lay_out(&mut list, 300.0);
    present_widget(&mut list, &theme);
    assert!(list.groups.branches.is_empty());
    present_widget(&mut list, &theme.with_reduce_motion(true));
    press(&mut list, at.x, at.y, &tree, node);
    assert!(list.row_folded(&0));
    assert!(list.groups.branches.is_empty());
}
