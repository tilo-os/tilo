//! The packages tests compile from source (`apps/tl`), each with the scenario files staged
//! beside it: a package's scenarios are its own, so a fixture that lists only `app.tl` stops
//! staging what a test asks for as soon as an app splits them out. Every test crate that runs a
//! package takes its source from here.

/// The counter package (`apps/tl/counter`): the first package of the host.
pub const COUNTER: &str = include_str!("../../../../apps/tl/counter/app.tl");

/// The Tasks package (`apps/tl/tasks`): its app and the scenarios staged beside it.
pub const TASKS_SOURCE: &str = concat!(
    include_str!("../../../../apps/tl/tasks/app.tl"),
    "\n",
    include_str!("../../../../apps/tl/tasks/0001-a-busy-week.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tasks/0002-what-got-done-this-week.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tasks/0003-today.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tasks/0004-a-task-s-subtasks.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tasks/0005-a-shared-week.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tasks/0006-a-task-being-named.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tasks/0007-all-done.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tasks/0008-a-task-that-is-late.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tasks/0009-a-task-naming-another.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tasks/0010-a-task-made-from-another.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tasks/0011-an-agent-s-suggestion.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tasks/0012-a-project-board.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tasks/0013-a-discussion-on-a-task.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tasks/0014-while-you-were-away.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tasks/0015-a-task-two-people-changed.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tasks/0016-a-task-that-changed-since-you-looked.scenario.tl"),
);

/// The Discussion package (`apps/tl/discussion`): the threads under a task and a note, and the
/// scenarios staged beside it.
pub const DISCUSSION: (&str, &str) = (
    concat!(
        include_str!("../../../../apps/tl/discussion/app.tl"),
        "\n",
        include_str!("../../../../apps/tl/discussion/0001-what-people-said-lately.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/discussion/0002-a-reply-to-a-comment.scenario.tl"),
    ),
    include_str!("../../../../apps/tl/discussion/app.ids"),
);

/// The Contacts package (`apps/tl/contacts`): its book and the directory's account panel, and
/// the scenarios staged beside it.
pub const CONTACTS: (&str, &str) = (
    concat!(
        include_str!("../../../../apps/tl/contacts/app.tl"),
        "\n",
        include_str!("../../../../apps/tl/contacts/identities.tl"),
        "\n",
        include_str!("../../../../apps/tl/contacts/0001-a-shared-address-book.scenario.tl"),
        "\n",
        include_str!(
            "../../../../apps/tl/contacts/0002-a-card-that-says-more-about-a-contact.scenario.tl"
        ),
        "\n",
        include_str!("../../../../apps/tl/contacts/0003-two-cards-of-one-person.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/contacts/0004-an-empty-address-book.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/contacts/0005-a-contact.scenario.tl"),
    ),
    include_str!("../../../../apps/tl/contacts/app.ids"),
);

/// The Notes package (`apps/tl/notes`): its app and the scenarios staged beside it.
pub const NOTES: (&str, &str) = (
    concat!(
        include_str!("../../../../apps/tl/notes/app.tl"),
        "\n",
        include_str!("../../../../apps/tl/notes/0001-a-week-of-notes.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/notes/0002-a-page-from-another-service.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/notes/0003-a-first-note.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/notes/0004-a-nested-note.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/notes/0005-a-note-with-an-embed.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/notes/0006-a-note-with-headings.scenario.tl"),
        "\n",
        include_str!(
            "../../../../apps/tl/notes/0007-the-notebook-and-a-note-s-outline.scenario.tl"
        ),
        "\n",
        include_str!("../../../../apps/tl/notes/0008-an-empty-notebook.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/notes/0009-a-checklist.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/notes/0010-a-field-notebook.scenario.tl"),
    ),
    include_str!("../../../../apps/tl/notes/app.ids"),
);

/// The Tasks package, its scenarios included.
pub const TASKS: (&str, &str) = (
    TASKS_SOURCE,
    include_str!("../../../../apps/tl/tasks/app.ids"),
);

/// The packages a host loads to run Tasks: the apps it names with `use`, each before it, as a
/// package compiles against the ones loaded before it.
pub const TASKS_SET: &[(&str, &str)] = &[CONTACTS, DISCUSSION, NOTES, TASKS];

/// Browser and the file and print services its page actions use, in load order.
pub const BROWSER_SET: &[(&str, &str)] = &[
    (
        include_str!("../../tilolang/tests/fixtures/file_explorer.tl"),
        "",
    ),
    (
        include_str!("../../tilolang/tests/fixtures/print_centre.tl"),
        "",
    ),
    (
        include_str!("../../../../apps/tl/browser/app.tl"),
        include_str!("../../../../apps/tl/browser/app.ids"),
    ),
];

/// The Weather package (`apps/tl/weather`), and the places it follows.
pub const WEATHER: (&str, &str) = (
    include_str!("../../../../apps/tl/weather/app.tl"),
    include_str!("../../../../apps/tl/weather/app.ids"),
);

/// The Mail package (`apps/tl/mail`), and the Contacts package it reads an address as.
pub const MAIL: (&str, &str) = (
    concat!(
        include_str!("../../../../apps/tl/mail/app.tl"),
        "\n",
        include_str!("../../../../apps/tl/mail/0001-a-busy-inbox.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/mail/0002-a-reply-being-written.scenario.tl"),
        "\n",
        include_str!(
            "../../../../apps/tl/mail/0003-a-reply-with-no-account-to-send-it.scenario.tl"
        ),
        "\n",
        include_str!("../../../../apps/tl/mail/0004-no-account-yet.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/mail/0005-messages-waiting-to-go.scenario.tl"),
        "\n",
        include_str!(
            "../../../../apps/tl/mail/0006-mail-recovered-from-the-last-account.scenario.tl"
        ),
        "\n",
        include_str!("../../../../apps/tl/mail/0007-an-account-that-cannot-be-reached.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/mail/0008-a-mailbox-on-its-own.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/mail/0009-a-letter-with-its-papers.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/mail/0010-an-opened-letter.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/mail/0011-a-mailbox-with-its-trash.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/mail/0012-a-conversation-in-the-trash.scenario.tl"),
    ),
    include_str!("../../../../apps/tl/mail/app.ids"),
);

/// The packages a host loads to run Mail.
pub const MAIL_SET: &[(&str, &str)] = &[CONTACTS, MAIL];

/// The Calendar package (`apps/tl/calendar`), and the Mail and Contacts packages it reads, with
/// the scenarios staged beside it.
pub const CALENDAR: (&str, &str) = (
    concat!(
        include_str!("../../../../apps/tl/calendar/app.tl"),
        "\n",
        include_str!("../../../../apps/tl/calendar/0001-a-week-of-work.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/calendar/0002-an-event.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/calendar/0003-a-moment.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/calendar/0004-a-task.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/calendar/0005-a-week-of-two-accounts.scenario.tl"),
    ),
    include_str!("../../../../apps/tl/calendar/app.ids"),
);

/// The packages a host loads to run Calendar.
pub const CALENDAR_SET: &[(&str, &str)] = &[CONTACTS, MAIL, CALENDAR];

/// The Feeds package (`apps/tl/feeds`): the subscriptions a person follows.
pub const FEEDS: (&str, &str) = (
    include_str!("../../../../apps/tl/feeds/app.tl"),
    include_str!("../../../../apps/tl/feeds/app.ids"),
);

/// The Chat package (`apps/tl/chat`): its own app, with no service's records in it, and the
/// scenarios staged beside it.
pub const CHAT: (&str, &str) = (
    concat!(
        include_str!("../../../../apps/tl/chat/app.tl"),
        "\n",
        include_str!("../../../../apps/tl/chat/0001-a-team-s-channels.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/chat/0002-a-message-from-discord.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/chat/0003-a-message-made-from-another.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/chat/0004-a-thread.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/chat/0005-no-channels-yet.scenario.tl"),
    ),
    include_str!("../../../../apps/tl/chat/app.ids"),
);

/// A list with text, a collection and a set, for the merge kinds the counter does not use.
pub const TODO: &str = r#"app so.tilo.todo "Todo"

type Item {
  text: Text merge text
  done: Bool
}

type TodoList {
  title: Text merge text
  items: Collection<Item>
  tags: Set<Text>
}

action add(l: TodoList, text: Text) { l.items.insert(Item(text: text, done: false)) }

action move_first(l: TodoList, i: Item) {
  if let first = l.items.first() { l.items.move(i, before: first) }
}

action place(l: TodoList, i: Item, at: Int) { l.items.move(i, to: at) }

action tag(l: TodoList, t: Text) { l.tags.add(t) }

action finish(i: Item) { i.done = true }

root TodoList

default view main for TodoList

view main(l: TodoList) {
  page {
    input(bind: l.title, placeholder: "Title")
    for i in l.items {
      text(i.text)
    }
  }
}
"#;

/// The Clocks package (`apps/tl/clocks`), and the scenarios staged beside it.
pub const CLOCKS: (&str, &str) = (
    concat!(
        include_str!("../../../../apps/tl/clocks/app.tl"),
        "\n",
        include_str!("../../../../apps/tl/clocks/0001-a-morning-of-alarms.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/clocks/0002-timers-at-different-stages.scenario.tl"),
    ),
    include_str!("../../../../apps/tl/clocks/app.ids"),
);
