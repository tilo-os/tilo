/// A letter, half written: the template a person starts from, with the first paragraph written.
scenario "a letter" {
    let d = root Document
    d.title = "Letter to the landlord"
    d.started = "letter"
    d.body = RichText.from_markdown(
        "# Letter\n\nAda Lovelace\n\n12 Analytical Way\n\nLondon\n\nada@example.org\n\n23 June 2026\n\nThe Property Office\n\n8 Counting Street\n\nLondon\n\nDear Sir or Madam,\n\nThe radiator in the front room has not worked since the start of the month. I wrote on the second of June and have not had an answer.\n\nSincerely,\n\nAda Lovelace\n",
    )
}
