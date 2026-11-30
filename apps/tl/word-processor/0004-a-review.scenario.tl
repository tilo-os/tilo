/// A page two people are reviewing, with the page recording what its writers do: one strikes
/// words and the other writes their replacement, so the review panel and every markup it is
/// shown in have a change of each member to read.
scenario "a review" {
    let d = root Document
    d.title = "Launch note"
    d.record_changes = true
    let ada_1 = json.encode(ChangeStamp(author: "Ada Lovelace", date: "2026-06-23T09:00:00Z"))
    let grace_1 = json.encode(ChangeStamp(author: "Grace Hopper", date: "2026-06-23T09:20:00Z"))
    let grace_2 = json.encode(ChangeStamp(author: "Grace Hopper", date: "2026-06-23T09:26:00Z"))
    let ada_2 = json.encode(ChangeStamp(author: "Ada Lovelace", date: "2026-06-23T09:31:00Z"))
    d.body = RichText
        .from_markdown(
            "The lounge opens to everyone in the alpha on the first of next monthDecember.\n\nRead it twiceonce on your phone before the morning it opens.\n",
        )
        .marked(name: "del", value: ada_1, at: "¶1", start: 58, end: 68)
        .marked(name: "ins", value: grace_1, at: "¶1", start: 68, end: 76)
        .marked(name: "del", value: ada_2, at: "¶2", start: 8, end: 13)
        .marked(name: "ins", value: grace_2, at: "¶2", start: 13, end: 17)
}
