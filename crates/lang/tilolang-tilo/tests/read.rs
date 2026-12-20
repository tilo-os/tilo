//! What a reader outside tilolang reads of a resource through the API's `read`, as a window
//! answers it: who made each item, when and from what; a page of a collection matched by its
//! items' fields or by what they were made from, read from the store however large the
//! collection; and never more than the reader's grants let them read, whichever way they ask.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::{Map, Value as Json, json};
use tilo_action_policy::{Answer, Grant, Grantee, MemberAccess, Role, TreePath, WorkspacePolicy};
use tilo_action_types::KindSet;
use tilolang_runtime::origin::OriginWrite;
use tilolang_runtime::value::{ActionRef, ResourceRef};
use tilolang_runtime::{Actor, InvokeOutcome, Meta, Value};
use tilolang_tilo::host::Host;
use tilolang_tilo::meta::MetaExt as _;
use tilolang_tilo::naming::resource_id;
use tilolang_tilo::runtime::ids::MemberId;

use crate::fixtures::{Replica, Workspace, action_id, field_id, type_id};

const SOURCE: &str = r#"app test.read "Read"

type Board {
    posts: Collection<Post>
    asks: Collection<Ask>
    replies: Collection<Reply>
}

type Post {
    text: Text
    pinned: Bool = false
}

type Ask {
    about: Text
}

type Reply {
    ask: Ask
    text: Text
}

root Board

default view board for Board

view board(b: Board) {
    page {
        for p in b.posts {
            text(p.text)
        }
    }
}

action post(b: Board, text: Text) -> Post {
    b.posts.insert(Post(text: text))
}

action ask(b: Board, about: Text) -> Ask {
    b.asks.insert(Ask(about: about))
}

action reply(b: Board, a: Ask, text: Text) -> Reply {
    b.replies.insert(Reply(ask: a, text: text))
}

"#;

const APP: &str = "test.read";
const WORKSPACE: &str = "workspace";

const BROWSER: &str = tilo_app_id::apps::BROWSER;

/// The actual package and a window of each kind, without an engine or a network.
/// The window's incoming data includes a download under a private page and an
/// activity entry under an ordinary one.
fn browser_records() -> (Replica, ResourceRef, ResourceRef, ResourceRef, ResourceRef) {
    let (ada, _) = Replica::new("ada", Workspace::new(), crate::fixtures::BROWSER_SET);
    let root = ada.root(BROWSER);
    let meta = ada.host.package(BROWSER).unwrap().meta;
    let page = |action| made(&ada.call(BROWSER, action, vec![Value::resource(&root)]));
    let ordinary = page("new_page");
    let private = page("new_private_page");
    let title = |target: &ResourceRef, title: &str| OriginWrite::Set {
        target: target.clone(),
        fields: vec![("title".into(), Value::text(title))],
    };
    let made = ada
        .host
        .runtime()
        .write_origin_for("seed", Some(ada.host.viewer().clone()), None, |change| {
            change.write(vec![
                title(&ordinary, "Ordinary title"),
                title(&private, "Withheld title"),
                OriginWrite::Insert {
                    owner: private.clone(),
                    field: field_id(&meta, "Page", "downloads"),
                    ty: type_id(&meta, "Download"),
                    fields: vec![
                        ("name".into(), Value::text("Withheld download")),
                        ("url".into(), Value::text("https://private.invalid/file")),
                    ],
                },
                OriginWrite::Insert {
                    owner: ordinary.clone(),
                    field: field_id(&meta, "Page", "steps"),
                    ty: type_id(&meta, "PageStep"),
                    fields: vec![
                        ("operation".into(), Value::text("navigate")),
                        ("device".into(), Value::text("laptop")),
                        ("at".into(), Value::Int(1)),
                    ],
                },
            ])
        })
        .unwrap();
    ada.commit();
    (
        ada,
        ordinary,
        private,
        made[2].clone().unwrap(),
        made[3].clone().unwrap(),
    )
}

#[test]
fn browser_private_records_stay_out_of_reads_labels_and_search() {
    use tilolang_tilo::{HostEffect, ReadAsk, search};
    let (ada, ordinary, private, download, _) = browser_records();
    let host = &ada.host;
    let meta = host.package(BROWSER).unwrap().meta;
    let root = ada.root(BROWSER);
    let published = |at: &ResourceRef| resource_id(BROWSER, &at.id_string());
    let program = |request: Json| {
        host.answer(
            HostEffect::ReadForProgram {
                request: request.to_string(),
            },
            None,
        )
        .map(|out| out.value.unwrap())
    };
    // An agent's generic read has already been resolved to Ada's identity.
    let read = |at: &ResourceRef| host.answer_read(&json!({"item": published(at)}), host.viewer());
    for (hidden, name) in [(&private, "Page"), (&download, "Download")] {
        assert!(host.private_page_item(hidden));
        let mut mistyped = hidden.clone();
        mistyped.ty.clone_from(&root.ty);
        assert!(host.private_page_item(&mistyped));
        assert!(host.store().first_text(hidden).is_none());
        assert!(host.store().title_value(hidden).is_none());
        assert!(!host.label_at(hidden).contains("Withheld"));
        assert!(read(hidden).is_err());
        assert!(
            host.read_resource(&ReadAsk::of(Some(&published(hidden))), &|_| true)
                .is_err()
        );
        assert!(host.export_reading(hidden, &|_| true).is_err());
        assert_eq!(
            host.read_values(&hidden.id_string()).unwrap(),
            json!({"missing": true})
        );
        assert!(
            program(json!({"read": "read", "app": BROWSER, "ty": name, "id": hidden.id_string()}))
                .is_err()
        );
        assert!(program(json!({"read": "versions", "app": BROWSER, "ty": hidden.ty, "id": hidden.id_string()})).is_err());
        assert!(search::index_entries_at(host, &meta, &hidden.id_string()).is_empty());
    }
    assert!(!host.private_page_item(&ordinary));
    assert_eq!(host.label_at(&ordinary), "Ordinary title");
    assert_eq!(
        read(&ordinary).unwrap()["fields"]["title"],
        "Ordinary title"
    );
    assert_eq!(
        items(&read(&root).unwrap()["fields"]["pages"]),
        [published(&ordinary)]
    );
    let typed = host.read_values(&root.id_string()).unwrap();
    assert_eq!(
        typed["fields"][field_id(&meta, "Browser", "pages")]["items"],
        json!([ordinary.item])
    );
    let export = host.export_reading(&root, &|_| true).unwrap().to_string();
    assert!(export.contains("Ordinary title") && !export.contains("Withheld"));
    let hits = search::whole(host);
    assert!(hits.iter().any(|entry| entry.title == "Ordinary title"));
    assert!(hits.iter().all(|entry| !entry.title.contains("Withheld")));
    let grep = program(json!({"read": "grep", "app": BROWSER, "pattern": "title|Withheld"}))
        .unwrap()
        .to_string();
    assert!(grep.contains("Ordinary title") && !grep.contains("Withheld"));
    let block = |at: &ResourceRef| {
        host.answer(
            HostEffect::RunBlock {
                source: format!("@browser.Page:{}", at.id_string()),
            },
            None,
        )
        .map(|answer| answer.value.unwrap().to_string())
    };
    assert!(block(&ordinary).unwrap().contains("Ordinary title"));
    assert!(!block(&private).unwrap_or_default().contains("Withheld"));
    // A denied program cannot leave the local window under its read scope.
    assert_eq!(ada.read(&private, "title"), Value::text("Withheld title"));
    assert_eq!(
        ada.read(&download, "name"),
        Value::text("Withheld download")
    );
}

#[test]
fn browser_directory_omits_private_items_but_their_window_keeps_its_verbs() {
    use std::sync::Arc;
    use tilolang_tilo::publish::{Planner, Publications};
    let (ada, ordinary, private, download, _) = browser_records();
    let host = &ada.host;
    let published = |at: &ResourceRef| resource_id(BROWSER, &at.id_string());
    let root = published(&ada.root(BROWSER));
    let planner: Arc<dyn Planner> = Arc::new(host.handle());
    let mut publications = Publications::new(host);
    let trees = publications.own(host, &planner, BROWSER);
    let browser = trees.iter().find(|tree| tree.id.as_str() == root).unwrap();
    assert!(
        browser
            .children
            .iter()
            .any(|child| child.id.as_str() == published(&ordinary))
    );
    assert!(
        !browser
            .children
            .iter()
            .any(|child| child.id.as_str() == published(&private))
    );
    let level = publications.level(host, &planner, Some(&root));
    let (rows, _) = level.page(host, (0, 1000), true, &mut |row| Some(row.action));
    for verb in ["read", "read_page", "read_page_record", "click_page"] {
        assert!(
            rows.iter().any(|action| {
                action.address.resource == published(&ordinary)
                    && action.address.action == verb
                    && action.contract.uses_window_page()
            }),
            "the live page owns {verb}"
        );
    }
    assert!(
        !rows
            .iter()
            .any(|action| action.address.resource == published(&private))
    );
    assert!(
        browser
            .actions
            .iter()
            .all(|action| !action.contract.uses_window_page())
    );
    assert!(
        publications
            .held_level(host, &planner, &published(&private))
            .is_none()
    );
    publications.window();
    let shown = publications.reached(host, &planner, BROWSER, &[published(&download)]);
    let page = shown
        .iter()
        .flat_map(|tree| &tree.children)
        .find(|child| child.id.as_str() == published(&private))
        .unwrap();
    assert!(!page.actions.is_empty() && !page.label.contains("Withheld"));
    assert!(page.children.iter().any(
        |child| child.id.as_str() == published(&download) && !child.label.contains("Withheld")
    ));
}

#[test]
fn browser_page_modes_and_recorded_steps_reject_generic_edits() {
    use tilolang_tilo::publish::edit_action;
    use tilolang_tilo::surface::package_surfaces;
    let (ada, ordinary, private, _, step) = browser_records();
    let host = &ada.host;
    let meta = host.package(BROWSER).unwrap().meta;
    let edit = |target: &ResourceRef, field: &str, value: Json| {
        edit_action(
            host.store(),
            &meta,
            &target.ty,
            &target.id_string(),
            field,
            &value,
            Some(host.viewer()),
            &tilolang_runtime::SourceWords,
        )
    };
    for (target, ty, name, value) in [
        (&private, "Page", "private_window", json!(false)),
        (&ordinary, "Page", "visitor", json!(true)),
        (&ordinary, "Page", "private_window", json!(true)),
        (&step, "PageStep", "device", json!("other")),
        (&step, "PageStep", "operation", json!("write")),
        (&step, "PageStep", "ok", json!(false)),
        (&step, "PageStep", "secret", json!(false)),
        (&step, "PageStep", "actor", Json::Null),
    ] {
        assert!(edit(target, name, value.clone()).is_err());
        assert!(edit(target, &field_id(&meta, ty, name), value).is_err());
    }
    assert!(edit(&private, "title", json!("replacement")).is_err());
    assert_eq!(ada.read(&private, "private_window"), Value::Bool(true));
    assert_eq!(ada.read(&ordinary, "visitor"), Value::Bool(false));
    assert_eq!(ada.read(&step, "device"), Value::text("laptop"));
    assert_eq!(ada.read(&step, "operation"), Value::text("navigate"));
    edit(&ordinary, "paused", json!(true)).unwrap();
    assert_eq!(ada.read(&ordinary, "paused"), Value::Bool(true));
    let surfaces = package_surfaces(&meta, &tilolang_runtime::SourceWords);
    let of = |name: &str| {
        surfaces
            .iter()
            .find(|surface| surface.kind == meta.kind_of(name))
            .unwrap()
    };
    assert!(
        !of("PageStep")
            .verbs
            .iter()
            .any(|v| tilolang_tilo::publish::is_direct_edit(&v.id))
    );
    let flags = of("Page")
        .verbs
        .iter()
        .find(|v| v.id == "edit-flag")
        .unwrap();
    let names = flags.params[0].schema["enum"].as_array().unwrap();
    assert!(names.contains(&json!("paused")));
    assert!(!names.contains(&json!("private_window")) && !names.contains(&json!("visitor")));
}

fn call(replica: &Replica, who: &str, action: ActionRef) -> Value {
    match replica
        .host
        .runtime()
        .invoke_action(&Actor::from(MemberId::person(who)), action)
        .unwrap()
    {
        InvokeOutcome::Done(value) => value,
        other => panic!("{other:?}"),
    }
}

fn made(value: &Value) -> ResourceRef {
    match value {
        Value::Ref(made) => (*made.target).clone(),
        other => panic!("the action makes a resource: {other:?}"),
    }
}

/// `read` of `resource` as `who`, through the `read` a window answers: the resource named in the
/// arguments, as the API asks it.
fn read(host: &Host, who: &str, resource: &str, args: Json) -> Result<Json, String> {
    let mut asked: Map<String, Json> = args.as_object().cloned().unwrap_or_default();
    asked.insert("item".to_owned(), Json::String(resource.to_owned()));
    host.answer_read(&Json::Object(asked), &Actor::from(MemberId::person(who)))
}

fn published(at: &ResourceRef) -> String {
    resource_id(APP, &at.id_string())
}

/// The published ids of a page's items.
fn items(page: &Json) -> Vec<String> {
    page["items"]
        .as_array()
        .unwrap_or_else(|| panic!("a page lists items: {page}"))
        .iter()
        .map(|item| item["item"].as_str().unwrap().to_owned())
        .collect()
}

/// Every item of `field` of `resource` in the collection's order, as `who` reads them.
fn every_item(host: &Host, who: &str, resource: &str, field: &str) -> Vec<Json> {
    let mut out = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let mut args = json!({"field": field, "limit": 200});
        if let Some(after) = &after {
            args["after"] = json!(after);
        }
        let page = read(host, who, resource, args).unwrap();
        let page = &page["fields"][field];
        out.extend(page["items"].as_array().unwrap().clone());
        match page.get("next") {
            Some(next) => after = Some(next.as_str().unwrap().to_owned()),
            None => break,
        }
    }
    out
}

/// Ada's board holding `count` posts, every hundredth pinned, written as an origin brings work in.
fn seeded(count: usize) -> (Replica, Meta, ResourceRef) {
    let (ada, packages) = Replica::new("ada", Workspace::new(), &[(SOURCE, "")]);
    let meta = packages[0].meta.clone();
    let board = ada.host.root_of(APP).unwrap();
    ada.commit();
    let post = type_id(&meta, "Post");
    let text = field_id(&meta, "Post", "text");
    let pinned = field_id(&meta, "Post", "pinned");
    let posts = field_id(&meta, "Board", "posts");
    let mut written = 0;
    while written < count {
        let end = count.min(written.saturating_add(1000));
        let writes: Vec<OriginWrite> = (written..end)
            .map(|index| OriginWrite::Insert {
                owner: board.clone(),
                field: posts.clone(),
                ty: post.clone(),
                fields: vec![
                    (text.clone(), Value::Text(format!("post {index:05}"))),
                    (pinned.clone(), Value::Bool(index % 100 == 7)),
                ],
            })
            .collect();
        ada.host
            .runtime()
            .write_origin_for("seed", Some(ada.host.viewer().clone()), None, |change| {
                change.write(writes)
            })
            .unwrap();
        written = end;
    }
    (ada, meta, board)
}

#[test]
fn a_page_of_ten_thousand_reads_the_page_it_asks_for() {
    let (ada, _meta, board) = seeded(10_000);
    let board = published(&board);
    // The collection's order, and which of its items are pinned.
    let all = every_item(&ada.host, "ada", &board, "posts");
    assert_eq!(all.len(), 10_000);
    let ordered: Vec<String> = all
        .iter()
        .map(|row| row["item"].as_str().unwrap().to_owned())
        .collect();
    let pinned: Vec<String> = (0..10_000)
        .filter(|index| index % 100 == 7)
        .map(|index| ordered[index].clone())
        .collect();
    assert_eq!(pinned.len(), 100);
    assert_ne!(pinned[..30], ordered[..30], "the page is not the first 30");

    let started = Instant::now();
    let first = read(
        &ada.host,
        "ada",
        &board,
        json!({"field": "posts", "where": {"pinned": true}, "limit": 30}),
    )
    .unwrap();
    let page = &first["fields"]["posts"];
    let found = items(page);
    assert_eq!(found, pinned[..30]);
    let next = page["next"].as_str().expect("more match than a page");
    assert_eq!(next, pinned[29]);
    let second = read(
        &ada.host,
        "ada",
        &board,
        json!({"field": "posts", "where": {"pinned": true}, "after": next, "limit": 30}),
    )
    .unwrap();
    let rest = items(&second["fields"]["posts"]);
    let elapsed = started.elapsed();
    assert_eq!(rest, pinned[30..60]);
    // A page without a match reads in the collection's order from where it starts.
    let plain = read(
        &ada.host,
        "ada",
        &board,
        json!({"field": "posts", "after": ordered[9998]}),
    )
    .unwrap();
    assert_eq!(
        items(&plain["fields"]["posts"]),
        vec![ordered[9999].clone()]
    );
    assert!(plain["fields"]["posts"].get("next").is_none());
    eprintln!("two pages of a 10k collection, matched: {elapsed:?}");
}

/// Ada's board with a post of hers, an ask Grace made from it, and the agent Scout's reply to
/// the ask; and a secret post with its own ask and reply.
struct Chain {
    ada: Replica,
    /// The access the host reads when it decides who reads what: empty until [`deny_cy`] sets it.
    access: Rc<RefCell<Option<MemberAccess>>>,
    meta: Meta,
    board: ResourceRef,
    post: ResourceRef,
    ask: ResourceRef,
    reply: ResourceRef,
    secret: ResourceRef,
    secret_ask: ResourceRef,
    secret_reply: ResourceRef,
}

fn chain() -> Chain {
    // Ada's host decides by the person's access in the workspace, which a test may set once the
    // resources whose grants it names exist.
    let access: Rc<RefCell<Option<MemberAccess>>> = Rc::new(RefCell::new(None));
    let held = Rc::clone(&access);
    let (ada, packages) = Replica::following("ada", Workspace::new(), &[(SOURCE, "")], move || {
        held.borrow().clone()
    });
    let meta = packages[0].meta.clone();
    let board = ada.host.root_of(APP).unwrap();
    ada.commit();
    let on_board = |action: &str, args: Vec<Value>| {
        let mut all = vec![Value::resource(&board)];
        all.extend(args);
        ActionRef::new(action_id(&meta, action), all)
    };
    let text = |text: &str| Value::Text(text.to_owned());
    let post = made(&call(
        &ada,
        "ada",
        on_board("post", vec![text("Lunch at noon?")]),
    ));
    let ask = made(&call(
        &ada,
        "grace",
        on_board("ask", vec![text("summarise")]).made_from(Some(&post)),
    ));
    let scout = Actor::from(MemberId::agent("scout", "cy"));
    let reply = match ada
        .host
        .runtime()
        .invoke_action(
            &scout,
            on_board("reply", vec![Value::resource(&ask), text("Lunch, noon.")]),
        )
        .unwrap()
    {
        InvokeOutcome::Done(value) => made(&value),
        other => panic!("{other:?}"),
    };
    let secret = made(&call(
        &ada,
        "ada",
        on_board("post", vec![text("The offer is 40k")]),
    ));
    let secret_ask = made(&call(
        &ada,
        "ada",
        on_board("ask", vec![text("draft a reply")]).made_from(Some(&secret)),
    ));
    let secret_reply = made(&call(
        &ada,
        "ada",
        on_board(
            "reply",
            vec![Value::resource(&secret_ask), text("Counter at 45k")],
        ),
    ));
    Chain {
        ada,
        access,
        meta,
        board,
        post,
        ask,
        reply,
        secret,
        secret_ask,
        secret_reply,
    }
}

#[test]
fn every_item_says_who_made_it_when_and_from_what() {
    let chain = chain();
    let board = published(&chain.board);

    // A message: who wrote it, and when.
    let post = read(&chain.ada.host, "ada", &published(&chain.post), json!({})).unwrap();
    assert_eq!(post["fields"]["text"], "Lunch at noon?");
    assert_eq!(
        post["created"]["who"]["actor"]["member"]["person"], "ada",
        "{post}"
    );
    assert!(
        post["created"]["at"]
            .as_str()
            .is_some_and(|at| at.ends_with('Z')),
        "{post}"
    );
    assert!(post["created"].get("from").is_none(), "{post}");

    // The reply names its ask; the ask says what it was made from, and who asked.
    let reply = read(&chain.ada.host, "ada", &published(&chain.reply), json!({})).unwrap();
    assert_eq!(
        reply["created"]["who"]["actor"]["member"]["agent"]["id"], "scout",
        "{reply}"
    );
    assert_eq!(
        reply["created"]["who"]["actor"]["member"]["agent"]["person"], "cy",
        "the agent is named as its id and the person it acts for: {reply}"
    );
    let ask_id = reply["fields"]["ask"]["item"].as_str().unwrap().to_owned();
    assert_eq!(ask_id, published(&chain.ask));
    let ask = read(&chain.ada.host, "ada", &ask_id, json!({})).unwrap();
    assert_eq!(ask["created"]["who"]["actor"]["member"]["person"], "grace");
    assert_eq!(ask["created"]["from"], json!(published(&chain.post)));

    // The same chain the other way: the asks made from the message, the replies to the ask.
    let asks = read(
        &chain.ada.host,
        "ada",
        &board,
        json!({"field": "asks", "where": {"from": published(&chain.post)}}),
    )
    .unwrap();
    assert_eq!(items(&asks["fields"]["asks"]), vec![ask_id.clone()]);
    assert_eq!(
        asks["fields"]["asks"]["items"][0]["created"]["from"],
        json!(published(&chain.post))
    );
    let replies = read(
        &chain.ada.host,
        "ada",
        &board,
        json!({"field": "replies", "where": {"ask": ask_id}}),
    )
    .unwrap();
    assert_eq!(
        items(&replies["fields"]["replies"]),
        vec![published(&chain.reply)]
    );
    // A transcript orders by when each was made: the whole board's items say it.
    let whole = read(&chain.ada.host, "ada", &board, json!({})).unwrap();
    let posts = whole["fields"]["posts"]["items"].as_array().unwrap();
    assert_eq!(posts.len(), 2);
    assert!(posts.iter().all(|post| post["created"]["at"].is_string()));
}

/// Ada's workspace, where Cy views and may read neither the secret post nor the ask made from
/// it, handed to the host as the session hands it the workspace its board is kept in.
fn deny_cy(chain: &Chain) {
    let node = |ty: &str, at: &ResourceRef| {
        TreePath::workspace(WORKSPACE)
            .app(APP)
            .kind(chain.meta.kind_of(ty))
            .resource(at.id_string())
    };
    let mut policy = WorkspacePolicy::new(WORKSPACE, "ada");
    policy.members.insert("cy".to_owned(), Role::Viewer.into());
    for (id, at) in [
        ("hide-secret", node("Post", &chain.secret)),
        ("hide-secret-ask", node("Ask", &chain.secret_ask)),
    ] {
        policy.grants.push(Grant::new(
            id,
            Grantee::person("cy"),
            at,
            KindSet::ALL,
            Answer::Deny,
            Grantee::person("ada"),
        ));
    }
    crate::fixtures::stage_people(&chain.ada.host, &policy);
    *chain.access.borrow_mut() = Some(MemberAccess::person(policy, "ada"));
}

#[test]
fn a_reader_gets_nothing_their_grants_keep_from_them() {
    let chain = chain();
    deny_cy(&chain);
    let board = published(&chain.board);
    let (secret, secret_ask) = (published(&chain.secret), published(&chain.secret_ask));

    // Ada reads all of it; Cy reads, through the host's own read, what is not kept from them.
    let ada = read(&chain.ada.host, "ada", &board, json!({})).unwrap();
    assert_eq!(items(&ada["fields"]["posts"]).len(), 2);
    let cy = read(&chain.ada.host, "cy", &board, json!({})).unwrap();
    assert_eq!(items(&cy["fields"]["posts"]), vec![published(&chain.post)]);
    assert_eq!(items(&cy["fields"]["asks"]), vec![published(&chain.ask)]);

    // Read straight, the secret is not there.
    let refused = read(&chain.ada.host, "cy", &secret, json!({}));
    assert!(refused.is_err(), "{refused:?}");

    // Paged one at a time, no page holds it, and none says it is there.
    let mut seen = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let mut args = json!({"field": "posts", "limit": 1});
        if let Some(after) = &after {
            args["after"] = json!(after);
        }
        let page = read(&chain.ada.host, "cy", &board, args).unwrap();
        let page = &page["fields"]["posts"];
        seen.extend(items(page));
        match page.get("next") {
            Some(next) => after = Some(next.as_str().unwrap().to_owned()),
            None => break,
        }
    }
    assert_eq!(seen, vec![published(&chain.post)]);
    // Nor does a page start after it.
    let after_secret = read(
        &chain.ada.host,
        "cy",
        &board,
        json!({"field": "posts", "after": secret}),
    );
    assert!(after_secret.is_err(), "{after_secret:?}");

    // Matched by what was made from it, or by the ask it holds, it answers as one not there.
    let from = read(
        &chain.ada.host,
        "cy",
        &board,
        json!({"field": "asks", "where": {"from": secret}}),
    );
    assert!(from.is_err(), "{from:?}");
    let by_ask = read(
        &chain.ada.host,
        "cy",
        &board,
        json!({"field": "replies", "where": {"ask": secret_ask}}),
    );
    assert!(by_ask.is_err(), "{by_ask:?}");
    // Asked as Ada, the same matches answer.
    let by_ask = read(
        &chain.ada.host,
        "ada",
        &board,
        json!({"field": "replies", "where": {"ask": secret_ask}}),
    )
    .unwrap();
    assert_eq!(
        items(&by_ask["fields"]["replies"]),
        vec![published(&chain.secret_reply)]
    );

    // A reply Cy reads names the ask it answers, and holds nothing of it.
    let reply = read(
        &chain.ada.host,
        "cy",
        &published(&chain.secret_reply),
        json!({}),
    )
    .unwrap();
    let ask = &reply["fields"]["ask"];
    assert_eq!(ask["item"], json!(secret_ask));
    assert!(ask.get("fields").is_none(), "{reply}");
    assert!(!reply.to_string().contains("draft a reply"), "{reply}");
    // Nor does what an item was made from name what the reader may not read.
    let asks = read(
        &chain.ada.host,
        "ada",
        &board,
        json!({"field": "asks", "where": {"from": secret}}),
    )
    .unwrap();
    assert_eq!(
        asks["fields"]["asks"]["items"][0]["created"]["from"],
        json!(secret)
    );
}

/// An app of one long collection: each item is named, holds a body of its own, and has steps.
const PAGED: (&str, &str) = (
    r#"app test.paged "Paged"

type Part {
    said: Text
}

type Item {
    title: Text
    body: Text
    parts: Collection<Part>
}

type Paged {
    items: Collection<Item>
}

root Paged

default view paged for Paged

view paged(p: Paged) {
    page {
        for i in p.items {
            text(i.title)
        }
    }
}

action add(p: Paged, title: Text, body: Text) -> Item {
    p.items.insert(Item(title: title, body: body))
}
"#,
    "",
);

/// The app [`PAGED`] declares.
const PAGED_APP: &str = "test.paged";

/// A page of ten thousand items is the page's rows and no more, each row with a body cut to a
/// row's short text and a nested collection as its count alone: the page stays under 200 KiB
/// however long the items' texts are, and a row's cut body reads in full through the item's own
/// address. A read that walked the collection would answer hundreds of megabytes, in seconds.
#[allow(
    clippy::too_many_lines,
    reason = "one page read, staged and checked top to bottom"
)]
#[test]
fn a_page_of_ten_thousand_long_items_carries_the_page_alone() {
    /// How many items the collection holds.
    const ITEMS: usize = 10_000;
    /// The rows a page reads unless it asks for others.
    const ROWS: usize = 25;
    /// A body over a row's short text and under a read of one item's text: the page cuts it, and
    /// the item's own read gives it whole.
    const LONG: usize = 5_000;
    /// One item's body is a mebibyte: the page cuts it to a row's text, and the item's own read
    /// to the text a read of an item keeps.
    const HUGE: usize = 1_000_000;
    /// The text a read of one item keeps, before it says the text was cut.
    const ITEM_TEXT_CHARS: usize = 100_000;
    /// What a page of these rows may cost: the rows' cut texts, their facts, and room to spare.
    const BOUND: usize = 200 * 1024;

    let (ada, packages) = Replica::new("ada", Workspace::new(), &[PAGED]);
    let meta = packages[0].meta.clone();
    let root = ada.host.root_of(PAGED_APP).unwrap();
    ada.commit();
    let item_ty = type_id(&meta, "Item");
    let title = field_id(&meta, "Item", "title");
    let body = field_id(&meta, "Item", "body");
    let items_field = field_id(&meta, "Paged", "items");
    let part_ty = type_id(&meta, "Part");
    let said_field = field_id(&meta, "Part", "said");
    let parts_field = field_id(&meta, "Item", "parts");
    let mut written = 0;
    while written < ITEMS {
        let end = ITEMS.min(written.saturating_add(1000));
        let writes: Vec<OriginWrite> = (written..end)
            .map(|index| OriginWrite::Insert {
                owner: root.clone(),
                field: items_field.clone(),
                ty: item_ty.clone(),
                fields: vec![
                    (title.clone(), Value::Text(format!("item {index:05}"))),
                    (
                        body.clone(),
                        Value::Text(if index == 0 {
                            "h".repeat(HUGE)
                        } else if index < ROWS {
                            "b".repeat(LONG)
                        } else {
                            format!("body {index:05}")
                        }),
                    ),
                ],
            })
            .collect();
        ada.host
            .runtime()
            .write_origin_for("seed", Some(ada.host.viewer().clone()), None, |change| {
                change.write(writes)
            })
            .unwrap();
        written = end;
    }
    // The first item has steps of its own, which a page names by their count, never by their text.
    let held = match ada.host.runtime().read(&root, "items").unwrap() {
        Value::List(held) => held,
        other => panic!("the collection reads as a list: {other:?}"),
    };
    let first = match held.first() {
        Some(Value::Ref(held)) => ResourceRef::clone(&held.target),
        other => panic!("an item: {other:?}"),
    };
    let writes: Vec<OriginWrite> = (0..3)
        .map(|index| OriginWrite::Insert {
            owner: first.clone(),
            field: parts_field.clone(),
            ty: part_ty.clone(),
            fields: vec![(said_field.clone(), Value::Text(format!("step {index}")))],
        })
        .collect();
    ada.host
        .runtime()
        .write_origin_for("seed", Some(ada.host.viewer().clone()), None, |change| {
            change.write(writes)
        })
        .unwrap();

    let board = resource_id(PAGED_APP, &root.id_string());
    let started = Instant::now();
    let page = read(
        &ada.host,
        "ada",
        &board,
        json!({"field": "items", "limit": ROWS}),
    )
    .unwrap();
    let elapsed = started.elapsed();
    let rows = page["fields"]["items"]["items"]
        .as_array()
        .unwrap_or_else(|| panic!("a page lists rows: {page:#}"));
    assert_eq!(rows.len(), ROWS, "a page is the rows it was asked for");
    assert!(
        page["fields"]["items"].get("next").is_some(),
        "ten thousand items leave a page to come"
    );
    assert!(
        elapsed < Duration::from_secs(1),
        "a page of {ROWS} reads in {elapsed:?}"
    );
    // A row's text is short: what it holds is said, not shown, and the item's own address shows
    // the body in full.
    let of_first = rows[0]["item"].as_str().unwrap().to_owned();
    let own = read(&ada.host, "ada", &of_first, json!({})).unwrap();
    let own_body = &own["fields"]["body"];
    assert_eq!(
        own_body["truncated"],
        json!(true),
        "an item's read keeps {ITEM_TEXT_CHARS} characters of a mebibyte: {own_body:#}"
    );
    assert_eq!(own_body["chars"], json!(HUGE));
    assert_eq!(
        own_body["text"].as_str().unwrap().chars().count(),
        ITEM_TEXT_CHARS,
        "an item's read keeps the text an item's read keeps"
    );
    let of_second = rows[1]["item"].as_str().unwrap().to_owned();
    let second = read(&ada.host, "ada", &of_second, json!({})).unwrap();
    assert_eq!(
        second["fields"]["body"]
            .as_str()
            .map(|text| text.chars().count()),
        Some(LONG),
        "a row's cut body reads in full through the item: {}",
        second["fields"]["body"]
    );
    for (index, row) in rows.iter().enumerate() {
        let body = &row["fields"]["body"];
        assert_eq!(
            body["truncated"],
            json!(true),
            "row {index} is a long body, cut: {body:#}"
        );
        assert_eq!(
            body["text"].as_str().unwrap().chars().count(),
            tilo_resource::read::PAGE_ROW_TEXT_CHARS,
            "row {index} shows a row's text: {body:#}"
        );
        let holds = if index == 0 { HUGE } else { LONG };
        assert_eq!(
            body["chars"],
            json!(holds),
            "row {index} says how much text it holds: {body:#}"
        );
        let parts = &row["fields"]["parts"];
        assert!(
            parts.get("count").and_then(Json::as_u64).is_some(),
            "row {index}'s steps are their count: {parts:#}"
        );
        assert!(
            parts.get("items").is_none(),
            "row {index}'s steps are no page of their own: {parts:#}"
        );
    }
    assert_eq!(
        rows[0]["fields"]["parts"]["count"],
        json!(3),
        "the first item's three steps are counted, not listed"
    );
    let bytes = serde_json::to_vec(&page).unwrap().len();
    assert!(
        bytes < BOUND,
        "a page of {ROWS} long items answers {bytes} bytes, under {BOUND}"
    );
}

/// Replay the one owner's saved documents in a fresh store. The ordinary fixture
/// handles the index and app setup. Only content goes through the workspace's
/// source-backed reader, with every saved document initially evicted.
fn cold_reader(workspace: &Workspace) -> (Host, impl Fn(bool)) {
    use collab_types::store::wire::{Command, Reply};
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tilo_resource_store::{LocalPort, Port, Store, wire};
    use tilolang_tilo::resources::ResourceStore;

    struct Saved {
        local: Rc<LocalPort>,
        store: RefCell<Store>,
    }
    impl Port for Saved {
        fn command(&self, command: Command) -> Result<Reply, String> {
            match command {
                Command::Content { .. }
                | Command::Contents { .. }
                | Command::ObserveRich { .. } => wire::read_sourced(
                    &mut self.store.borrow_mut(),
                    &command,
                    &wire::reads_as("ada"),
                )?
                .ok_or_else(|| "missing content reply".to_owned()),
                other => self.local.command(other),
            }
        }
    }

    let local = workspace.port();
    let saved: BTreeMap<_, _> = local
        .documents()
        .into_iter()
        .map(|doc| (doc.clone(), local.save(&doc).unwrap()))
        .collect();
    let available = Arc::new(AtomicBool::new(true));
    let online = available.clone();
    let saved = Arc::new(saved);
    let source = saved.clone();
    let mut store = Store::with_source(
        LocalPort::WORKSPACE,
        Box::new(move |doc| {
            if online.load(Ordering::Relaxed) {
                source.get(doc).cloned()
            } else {
                None
            }
        }),
    );
    for (doc, bytes) in saved.iter() {
        store.load(doc, bytes).unwrap();
        store.drop_cached(doc);
    }
    let port = Rc::new(Saved {
        local,
        store: RefCell::new(store),
    });
    let host = Host::open(
        ResourceStore::new(port.clone()),
        Actor::from(MemberId::person("ada")),
        None,
        || None,
    )
    .unwrap();
    crate::fixtures::load_packages(&host, crate::fixtures::TASKS_SET);
    (host, move |online| {
        assert_eq!(port.store.borrow().in_memory(), 0);
        available.store(online, Ordering::Relaxed);
    })
}

fn collection_page(
    host: &Host,
    name: &str,
    field: &str,
    limit: usize,
    after: Option<&Json>,
) -> Json {
    let mut args = json!({"field":field, "where":{}, "limit":limit});
    if let Some(after) = after {
        args["after"] = after.clone();
    }
    read(host, "ada", name, args).unwrap()["fields"][field].clone()
}

#[test]
fn cold_collection_pages_keep_note_bodies_and_task_attachments() {
    use tilolang_runtime::blob::FileValue;
    let (ada, _) = Replica::new("ada", Workspace::new(), crate::fixtures::TASKS_SET);
    let notes = "so.tilo.notes";
    let tasks = "so.tilo.tasks";
    let notebook = ada.root(notes);
    let inbox = ada.root(tasks);
    ada.commit();
    for title in ["Ferry", "Train", "Bikes", "Walk"] {
        let body = if title == "Walk" {
            ""
        } else {
            "Meet at the pier"
        };
        ada.call(
            notes,
            "new_note",
            vec![
                Value::resource(&notebook),
                Value::text(title),
                Value::text(body),
            ],
        );
        let mut args = vec![Value::resource(&inbox)];
        args.resize(6, Value::none());
        args.push(Value::text(title));
        let task = ada.call(tasks, "new_task", args);
        if title != "Walk" {
            let file = FileValue::new("Plan.md", "text/markdown", 12, "ab".repeat(32));
            ada.call(tasks, "attach", vec![task, Value::file(file)]);
        }
    }
    ada.commit();
    let (host, set_available) = cold_reader(&ada.doc);
    for (app, root, field) in [(tasks, inbox, "items"), (notes, notebook, "notes")] {
        assert_eq!(host.root_of(app).unwrap(), root);
        let name = resource_id(app, &root.id_string());
        let expected = collection_page(&ada.host, &name, field, 100, None);
        let full = collection_page(&host, &name, field, 100, None);
        assert_eq!(items(&full), items(&expected));
        assert_eq!(items(&full).len(), 4);
        let rows = full["items"].as_array().unwrap();
        let populated = rows
            .iter()
            .filter(|row| {
                if app == notes {
                    row["fields"]["body"] == "Meet at the pier"
                } else {
                    row["fields"]["attachments"]["count"] == 1
                }
            })
            .count();
        assert_eq!(populated, 3);
        let key = if app == notes { "body" } else { "attachments" };
        for (row, warm) in rows.iter().zip(expected["items"].as_array().unwrap()) {
            assert_eq!(row["fields"][key], warm["fields"][key], "{key}");
        }
        let empty = rows
            .iter()
            .find(|row| row["fields"]["title"] == "Walk")
            .unwrap();
        if app == notes {
            assert_eq!(empty["fields"]["body"], "");
        } else {
            assert_eq!(
                empty["fields"]["attachments"],
                json!({"count":0,"items":[]})
            );
        }
        host.store().moved();
        let first = collection_page(&host, &name, field, 2, None);
        host.store().moved();
        let second = collection_page(&host, &name, field, 2, Some(&first["next"]));
        assert_eq!(first["items"], json!(&rows[..2]));
        assert_eq!(second["items"], json!(&rows[2..]));
        let row = rows
            .iter()
            .find(|row| row["fields"]["title"] == "Ferry")
            .unwrap();
        let item = row["item"].as_str().unwrap();
        host.store().moved();
        let direct = read(&host, "ada", item, json!({})).unwrap();
        assert_eq!(direct["fields"][key], row["fields"][key]);
        host.store().moved();
        set_available(false);
        let request = json!({"field":field, "where":{}, "limit":100});
        for (target, args) in [(name.as_str(), request), (item, json!({}))] {
            host.store().moved();
            assert_eq!(
                read(&host, "ada", target, args).unwrap_err(),
                "The saved record content is unavailable."
            );
        }
        set_available(true);
        host.store().moved();
        assert_eq!(collection_page(&host, &name, field, 100, None), full);
    }
    set_available(true);
}

#[test]
fn a_set_filter_is_distinct_from_a_page_with_no_matches() {
    let (ada, _) = Replica::new("ada", Workspace::new(), crate::fixtures::TASKS_SET);
    let tasks = "so.tilo.tasks";
    let notes = "so.tilo.notes";
    let inbox = ada.root(tasks);
    let notebook = ada.root(notes);
    ada.commit();
    let mut args = vec![Value::resource(&inbox)];
    args.resize(6, Value::none());
    args.push(Value::text("Print handout"));
    let task = ada.call(tasks, "new_task", args);
    ada.call(tasks, "label", vec![task, Value::text("Access")]);
    ada.commit();

    for (app, root, field, set) in [
        (tasks, inbox, "items", "labels"),
        (notes, notebook, "notes", "tags"),
    ] {
        let name = resource_id(app, &root.id_string());
        let page = |filter: Json| {
            read(
                &ada.host,
                "ada",
                &name,
                json!({"field":field, "where":filter, "limit":1}),
            )
        };
        for value in [
            json!("Access"),
            json!(["Access"]),
            json!({"contains":"Access"}),
        ] {
            let error = page(json!({(set):value})).unwrap_err();
            assert!(error.contains(&format!("cannot filter the set field `{set}`")));
        }
        let empty = page(json!({"title":"Missing"})).unwrap();
        assert!(items(&empty["fields"][field]).is_empty());
        if app == tasks {
            let found = page(json!({"title":"Print handout"})).unwrap();
            let row = &found["fields"][field]["items"][0];
            let id = row["item"].as_str().unwrap();
            let direct = read(&ada.host, "ada", id, json!({})).unwrap();
            assert_eq!(direct["fields"]["labels"]["items"], json!(["Access"]));
        }
    }
}
