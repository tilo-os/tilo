/// Tasks captured without a date stay in the inbox until someone plans them.
scenario "an open inbox" {
    tasks.numbers += 2
    tasks.items.insert(Task(number: 1, title: "Return the library books"))
    tasks.items.insert(Task(number: 2, title: "Pick up the prints"))
}
