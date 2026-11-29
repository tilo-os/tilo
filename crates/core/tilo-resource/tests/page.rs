//! A page of a resource's lists: the page's rows, each row's text cut where a row is for
//! recognising an item and not reading it — the same short row every reader of a resource gets,
//! and a list that fits the page cut the same.

use serde_json::json;
use tilo_resource::read::{PAGE_ROW_TEXT_CHARS, PAGE_SIZE, page};

/// A row's long body: past a row's short text, so every page shows it cut.
fn long_body() -> String {
    "x".repeat(PAGE_ROW_TEXT_CHARS * 3)
}

#[test]
fn a_page_cuts_each_row_to_a_rows_text_and_says_what_it_cut() {
    let rows: Vec<serde_json::Value> = (0..=PAGE_SIZE)
        .map(|index| json!({"title": format!("row {index}"), "body": long_body(), "kept": true}))
        .collect();
    let answered = page(
        json!({"kind": "test.page", "title": "A resource", "items": rows}),
        None,
        None,
    )
    .unwrap();
    let items = answered["items"].as_array().unwrap();
    assert_eq!(items.len(), PAGE_SIZE, "a page holds the page's rows");
    assert_eq!(
        answered["totals"]["items"],
        json!(PAGE_SIZE + 1),
        "a page that left rows says how many the list holds"
    );
    assert!(
        answered.get("next_cursor").is_some(),
        "a page that left rows says where the next starts"
    );
    for row in items {
        let body = &row["body"];
        assert_eq!(body["truncated"], json!(true), "{row:#}");
        assert_eq!(body["chars"], json!(PAGE_ROW_TEXT_CHARS * 3));
        assert_eq!(
            body["text"].as_str().unwrap().chars().count(),
            PAGE_ROW_TEXT_CHARS
        );
        assert_eq!(
            row["kept"],
            json!(true),
            "a row's other fields stay as they are"
        );
    }
    assert_eq!(
        answered["title"],
        json!("A resource"),
        "the resource's own text is no row"
    );
    let bytes = serde_json::to_vec(&answered).unwrap().len();
    assert!(
        bytes < 200 * 1024,
        "a page of {PAGE_SIZE} long rows answers {bytes} bytes"
    );
}

#[test]
fn a_list_that_fits_the_page_is_cut_the_same() {
    let answered = page(
        json!({"things": [{"body": "y".repeat(PAGE_ROW_TEXT_CHARS + 1)}]}),
        None,
        None,
    )
    .unwrap();
    let body = &answered["things"][0]["body"];
    assert_eq!(body["truncated"], json!(true));
    assert_eq!(body["chars"], json!(PAGE_ROW_TEXT_CHARS + 1));
    assert!(
        answered.get("totals").is_none(),
        "a list within the page is no page's cut"
    );
}
