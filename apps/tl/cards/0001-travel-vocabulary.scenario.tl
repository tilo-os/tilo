scenario "Travel vocabulary" -> Library {
    let lib = root Library
    let train = add_card(
        lib,
        "el andén",
        "platform",
        "Spanish / Travel",
        "El tren sale del andén tres.",
    )
    star(train)
    add_card(lib, "el billete", "ticket", "Spanish / Travel")
    add_card(lib, "la estación", "station", "Spanish / Travel")
    add_card(lib, "la cuenta", "the bill", "Spanish / Food")
    add_card(lib, "le matin", "morning", "French")
    lib
}
