#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a failed unwrap or index in a test is its assertion"
)]
// One test binary instead of one per file; #[path] keeps the files in place.

#[path = "common/mod.rs"]
mod common;

#[path = "abi_parity.rs"]
mod abi_parity;
#[path = "authority.rs"]
mod authority;
#[path = "boundaries.rs"]
mod boundaries;
#[path = "bytes.rs"]
mod bytes;
#[path = "calendar.rs"]
mod calendar;
#[path = "call_by_address.rs"]
mod call_by_address;
#[path = "clipboard.rs"]
mod clipboard;
#[path = "counter.rs"]
mod counter;
#[path = "digest.rs"]
mod digest;
#[path = "e2e_abi.rs"]
mod e2e_abi;
#[path = "e2e_api_tester.rs"]
mod e2e_api_tester;
#[path = "e2e_apps.rs"]
mod e2e_apps;
#[path = "e2e_blocks.rs"]
mod e2e_blocks;
#[path = "e2e_browser.rs"]
mod e2e_browser;
#[path = "e2e_calculator.rs"]
mod e2e_calculator;
#[path = "e2e_call_fn.rs"]
mod e2e_call_fn;
#[path = "e2e_camera.rs"]
mod e2e_camera;
#[path = "e2e_canvas.rs"]
mod e2e_canvas;
#[path = "e2e_carried_rust.rs"]
mod e2e_carried_rust;
#[path = "e2e_chip_design.rs"]
mod e2e_chip_design;
#[path = "e2e_cleanup.rs"]
mod e2e_cleanup;
#[path = "e2e_clocks.rs"]
mod e2e_clocks;
#[path = "e2e_code_editor.rs"]
mod e2e_code_editor;
#[path = "e2e_console.rs"]
mod e2e_console;
#[path = "e2e_counter.rs"]
mod e2e_counter;
#[path = "e2e_db_client.rs"]
mod e2e_db_client;
#[path = "e2e_diffmerge.rs"]
mod e2e_diffmerge;
#[path = "e2e_disk_usage.rs"]
mod e2e_disk_usage;
#[path = "e2e_ebook.rs"]
mod e2e_ebook;
#[path = "e2e_enums.rs"]
mod e2e_enums;
#[path = "e2e_feeds.rs"]
mod e2e_feeds;
#[path = "e2e_file_picker.rs"]
mod e2e_file_picker;
#[path = "e2e_git_client.rs"]
mod e2e_git_client;
#[path = "e2e_handler_answer.rs"]
mod e2e_handler_answer;
#[path = "e2e_hex_editor.rs"]
mod e2e_hex_editor;
#[path = "e2e_layout.rs"]
mod e2e_layout;
#[path = "e2e_mail_files.rs"]
mod e2e_mail_files;
#[path = "e2e_maps.rs"]
mod e2e_maps;
#[path = "e2e_music.rs"]
mod e2e_music;
#[path = "e2e_native.rs"]
mod e2e_native;
#[path = "e2e_native_ui.rs"]
mod e2e_native_ui;
#[path = "e2e_notes.rs"]
mod e2e_notes;
#[path = "e2e_pdf.rs"]
mod e2e_pdf;
#[path = "e2e_photos.rs"]
mod e2e_photos;
#[path = "e2e_poker.rs"]
mod e2e_poker;
#[path = "e2e_publisher.rs"]
mod e2e_publisher;
#[path = "e2e_record_at.rs"]
mod e2e_record_at;
#[path = "e2e_record_values.rs"]
mod e2e_record_values;
#[path = "e2e_remote.rs"]
mod e2e_remote;
#[path = "e2e_removals.rs"]
mod e2e_removals;
#[path = "e2e_scratchpad.rs"]
mod e2e_scratchpad;
#[path = "e2e_sheets.rs"]
mod e2e_sheets;
#[path = "e2e_slides.rs"]
mod e2e_slides;
#[path = "e2e_snippets.rs"]
mod e2e_snippets;
#[path = "e2e_speed_test.rs"]
mod e2e_speed_test;
#[path = "e2e_std.rs"]
mod e2e_std;
#[path = "e2e_stream.rs"]
mod e2e_stream;
#[path = "e2e_terminal.rs"]
mod e2e_terminal;
#[path = "e2e_todo.rs"]
mod e2e_todo;
#[path = "e2e_tool_context.rs"]
mod e2e_tool_context;
#[path = "e2e_totp.rs"]
mod e2e_totp;
#[path = "e2e_video_editor.rs"]
mod e2e_video_editor;
#[path = "e2e_weather.rs"]
mod e2e_weather;
#[path = "e2e_youtube.rs"]
mod e2e_youtube;
#[path = "engine.rs"]
mod engine;
#[path = "guard_clock.rs"]
mod guard_clock;

#[path = "e2e_store.rs"]
mod e2e_store;
#[path = "e2e_typst_editor.rs"]
mod e2e_typst_editor;
#[path = "e2e_word_processor.rs"]
mod e2e_word_processor;
#[path = "effects.rs"]
mod effects;
#[path = "event_values.rs"]
mod event_values;
#[path = "filters.rs"]
mod filters;
#[path = "foreign_readings.rs"]
mod foreign_readings;
#[path = "held_records.rs"]
mod held_records;
#[path = "image.rs"]
mod image;
#[path = "interpolation.rs"]
mod interpolation;
#[path = "invoker_app.rs"]
mod invoker_app;
#[path = "json.rs"]
mod json;
#[path = "list.rs"]
mod list;
#[path = "members.rs"]
mod members;
#[path = "multi_select.rs"]
mod multi_select;
#[path = "names.rs"]
mod names;
mod nested_proposals;
#[path = "outcomes.rs"]
mod outcomes;
#[path = "outside.rs"]
mod outside;
mod page;
#[path = "pdf.rs"]
mod pdf;
#[path = "programs.rs"]
mod programs;
#[path = "props.rs"]
mod props;
#[path = "provenance.rs"]
mod provenance;
#[path = "published_actions.rs"]
mod published_actions;
#[path = "queries.rs"]
mod queries;
#[path = "random.rs"]
mod random;
#[path = "ranked.rs"]
mod ranked;
#[path = "reaches.rs"]
mod reaches;
#[path = "record_lists.rs"]
mod record_lists;
#[path = "rich_text.rs"]
mod rich_text;
#[path = "runs.rs"]
mod runs;
#[path = "save_outcome.rs"]
mod save_outcome;
#[path = "scoped_views.rs"]
mod scoped_views;
#[path = "seeded_ids.rs"]
mod seeded_ids;
#[path = "shown_state.rs"]
mod shown_state;
#[path = "spot_presence.rs"]
mod spot_presence;
#[path = "styles.rs"]
mod styles;
#[path = "sync.rs"]
mod sync;
#[path = "text.rs"]
mod text;
#[path = "text_math.rs"]
mod text_math;
#[path = "time.rs"]
mod time;
#[path = "time_reads.rs"]
mod time_reads;
#[path = "view_arguments.rs"]
mod view_arguments;
#[path = "view_state_seed.rs"]
mod view_state_seed;
#[path = "wall_clock.rs"]
mod wall_clock;
#[path = "web.rs"]
mod web;
#[path = "window_bar.rs"]
mod window_bar;
#[path = "words.rs"]
mod words;
