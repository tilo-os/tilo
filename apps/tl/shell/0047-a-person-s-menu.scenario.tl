/// Who is here, and the menu a person's presence opens.
scenario "a person's menu" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.people.insert(LayoutPerson(key: "mia", name: "Mia Clayton"))
    d.people.insert(LayoutPerson(key: "sam", name: "Sam Okafor"))
    stage(
        device.agents,
        device.Agents(
            sessions: [
                device.Agent(
                    key: "fieldwork",
                    name: "Fieldwork",
                    state: "running",
                    doing: "Sorting the inbox",
                    mark: "3 threads filed",
                    unseen: 3,
                ),
            ],
        ),
    )
}
