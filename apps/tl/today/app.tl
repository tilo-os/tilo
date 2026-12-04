app so.tilo.lang.today "Today" (icon: .sun, category: .office)

use so.tilo.notes as notes
use so.tilo.tasks as todo
use so.tilo.lang.chat as chat

/// The day at a glance, over other apps' roots: each part is a place of its own app, drawn by
/// that app.
type Today {
}

root Today

default view today for Today

/// Clears the finished tasks, when there are any, and files a note saying how many were done.
/// Both changes are the Tasks and Notes apps' own, asked at their action APIs: what they did comes
/// back as their resources' next readings.
action morning_cleanup(list: todo.Tasks, nb: notes.Notebook) -> Int (
    icon: .sparkles,
    label: "Morning cleanup",
) {
    let n = list.items.count(x -> x.done)
    // The clear is refused while nothing is done, so it is asked only then.
    if n > 0 { todo.clear_done(list) }
    notes.file_note(nb, std.say("Morning: {n} done"), "morning")
    n
}

/// Today's window: live summary facts and one card per app, each that app's own place — the tasks
/// its Today place holds, the notes Pinned holds, the conversations Chat's Unread place finds —
/// named as the app names it, with its rows and its count, and opening the app for the rest.
view today(t: Today) {
    let todos = todo.tasks
    let nb = notes.notebook
    let today_tasks = todos.items.matching(todo.Task.today)
    let done_count = todos.items.count(x -> x.done)
    let pinned_notes = nb.notes.matching(notes.Note.pinned)
    std.page(t, canvas: true) {
        header: {
            ui.Button("New task", icon: .plus, size: .small) {
                on press: todo.new_task(todos)
            }
            ui.Button("New note", icon: .file_text, size: .small) {
                on press: notes.new_note(nb)
            }
            button(morning_cleanup(todos, nb)) as morning
        }
        stack(gap: .section) {
            ui.Facts {
                ui.Fact("{today_tasks.len()} due today", icon: .circle_check)
                if done_count > 0 {
                    ui.Fact("{done_count} done", icon: .check)
                }
                ui.Fact("{pinned_notes.len()} pinned", icon: .pin)
            }
            grid(min: 22rem) {
                std.place(todos, todo.Task.today.label, today_tasks) { item ->
                    show(item, row: true)
                }
                std.place(nb, notes.Note.pinned.label, pinned_notes) { n ->
                    show(n, row: true)
                }
                chat.unread(chat.conversations)
            }
        }
    }
}

/// This morning's list, notebook and channels, as each app's own first scenario fills them.
scenario "this morning" {
}
