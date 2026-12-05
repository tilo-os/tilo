import AssistantCore
import Foundation
import TiloLive

/// How the Tasks panel reads the tasks of the person's assistant from the rows the tracker's
/// read answered. A task is one issue. Where it is listed is decided by the first of Tasks'
/// own rules that fits (`tasks_model::task_state`), and the line under its name is the
/// issue's own: nothing here adds to what the issue keeps.
enum TiloTasks {
    /// The tasks, in the order the tracker answered them.
    static func listed(_ rows: [JSON]) -> [AssistantTask] {
        let named = Set(rows.compactMap(id))
        let children = Dictionary(grouping: rows.filter { id($0) != nil }) {
            $0["parent"]?.string?.split(separator: "/").last.map(String.init)
        }
        return rows.compactMap { row in
            guard let id = id(row) else { return nil }
            // A piece of a task that is listed stands under it in Tasks: the panel lists the task.
            if let parent = row["parent"]?.string?.split(separator: "/").last, named.contains(String(parent)) { return nil }
            let number = row["number"]?.number.map(Int.init)
            let (state, note, workingSince) = place(row)
            return AssistantTask(id: .init(id), title: resolvedTitle(of: row, number: number), state: state,
                                 isImportant: isImportant(row), note: note, number: number, workingSince: workingSince,
                                 steps: (children[id] ?? []).map(step))
        }
    }

    private static func step(_ row: JSON) -> AssistantTask.Step {
        let (state, note, _) = place(row)
        let progress: AssistantTask.Step.State = switch state {
        case .resolved: .done
        case .upNext: .pending
        case .inProgress: .working
        case .readyForReview, .needsInput: .waiting
        }
        return .init(resolvedTitle(of: row, number: row["number"]?.number.map(Int.init)), progress, note: note)
    }

    static func detail(id: AssistantTask.ID, from record: JSON, fallbackTask: AssistantTask? = nil) -> TaskDetail {
        let number = record["number"]?.number.map(Int.init) ?? fallbackTask?.number
        let (state, note, workingSince) = place(record)
        let rawTitle = (record["title"]?.string ?? record["name"]?.string ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let title = !rawTitle.isEmpty ? rawTitle : (fallbackTask?.title.isEmpty == false ? fallbackTask!.title : resolvedTitle(of: record, number: number))
        let body = (record["description"]?.string ?? record["body"]?.string ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let comments: [TaskComment] = (record["comments"]?.array ?? []).enumerated().compactMap { index, entry in
            let row = entry["value"]?.object != nil ? entry["value"]! : entry
            let text = (row["body"]?.string ?? row["text"]?.string ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            guard !text.isEmpty else { return nil }
            let at = (row["created_at_ms"]?.number ?? row["created_at"]?.number ?? row["at_ms"]?.number)
                .map { Date(timeIntervalSince1970: $0 > 10_000_000_000 ? $0 / 1000 : $0) }
            return TaskComment(id: row["id"]?.string ?? entry["id"]?.string ?? "comment-\(index)",
                               author: row["author_name"]?.string ?? row["author"]?.string ?? "", body: text, at: at)
        }
        return TaskDetail(id: id, title: title, number: number, status: word(record["status"]), state: fallbackTask?.state ?? state,
                          body: body, note: note ?? fallbackTask?.note, workingSince: workingSince ?? fallbackTask?.workingSince, comments: comments)
    }

    private static func resolvedTitle(of row: JSON, number: Int?) -> String {
        let raw = (row["title"]?.string ?? row["name"]?.string ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        return !raw.isEmpty ? raw : (number.map { "Task #\($0)" } ?? "Untitled task")
    }

    private static func isImportant(_ row: JSON) -> Bool {
        if row["important"]?.bool == true || row["isImportant"]?.bool == true || row["is_important"]?.bool == true || row["work"]?["important"]?.bool == true {
            return true
        }
        if let p = row["priority"], p.number == 1 || p.number == 2 || ["urgent", "high", "important"].contains(word(p)) { return true }
        return (row["labels"]?.array ?? []).contains {
            let t = ($0.string ?? $0["name"]?.string ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            return t == "important" || t == "urgent"
        }
    }

    private static func id(_ row: JSON) -> String? {
        row["item"]?.string?.split(separator: "/").last.map(String.init)
    }

    /// Where the panel lists an issue, the line under its name, and when an active session started.
    private static func place(_ row: JSON) -> (AssistantTask.State, String?, Date?) {
        let status = word(row["status"])
        if status == "cancelled" { return (.resolved, nil, nil) }
        let work = row["work"]
        // Work that stopped before it was finished needs its person, whatever its status says.
        if let stopped = work?["stopped"], !stopped.isNull { return (.needsInput, line(stopped["words"]?.string), nil) }
        if status == "done" { return (.resolved, nil, nil) }
        if status == "in-review" { return (.readyForReview, nil, nil) }
        let sessionSince = work?["session_since_ms"]?.number.map { Date(timeIntervalSince1970: $0 / 1000) }
        if let work, work["until_ms"]?.number != nil {
            let waits = work["waits"]?.array ?? []
            // It waits for an answer of its person: the question, in words.
            if let asked = waits.first(where: { word($0["kind"]) == "answer" }) { return (.needsInput, line(asked["what"]?.string), nil) }
            // It waits for something else: each thing in words.
            return (.inProgress, line(waits.compactMap { $0["what"]?.string }.joined(separator: ", ")), sessionSince)
        }
        if let sessionSince {
            return (.inProgress, nil, sessionSince)
        }
        return (status == "in-progress" ? .inProgress : .upNext, nil, nil)
    }

    /// One of a small set of words, as the server says it: bare, or as a named case.
    private static func word(_ value: JSON?) -> String {
        (value?.string ?? value?["$variant"]?.string ?? "").lowercased().replacingOccurrences(of: "_", with: "-")
    }

    private static func line(_ words: String?) -> String? {
        let said = words?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return said.isEmpty ? nil : said
    }
}
