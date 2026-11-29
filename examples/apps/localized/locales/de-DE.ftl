# Localized auf Deutsch. Keys are the declarations' stable ids (app.ids); the source's words are written from the package's sources.

d-so-tilo-example-localized = Lokalisiert

d-2xj2b6pr = Regal
    .doc = Ein Bücherregal und die Person, die seine Bücher liest.
    .noun = { $count ->
        [one] Regal
       *[other] Regale
    }

d-cjne4kic = Leser
    .doc = Der Name des Lesers.

d-74y5rq33 = Bücher
    .doc = Wie viele Bücher im Regal stehen.

d-2xj2b6pr-filter-books = Bücher

d-nja2r52d = Buch ins Regal stellen
    .doc = Stellt ein Buch ins Regal.
    .did = stellte ein Buch ins Regal

d-4xvszjgy = Buch aus dem Regal nehmen
    .doc = Nimmt ein Buch aus dem Regal.
    .did = nahm ein Buch aus dem Regal
    .w-the-shelf-is-empty = das Regal ist leer

# Deutsch wählt die Form selbst: ein Selektor über dasselbe Argument, das Englisch im Code wählt.
d-fbbfkpoh = Anzahl im Regal
    .w-the-shelf-is-empty = Das Regal ist leer.
    .w-one-book-on-the-shelf = Ein Buch im Regal.
    .w-books-on-the-shelf = { $count ->
        [one] Ein Buch im Regal.
       *[other] { $count } Bücher im Regal.
    }

d-f4xkbq2v = Buch herausnehmen

d-wafnhwyk = Regal
    .w-bookshelf = Bücherregal
    .w-reader = Leser
    .w-your-name = Dein Name
    .w-welcome = Willkommen!
    .w-welcome-2 = Willkommen, { $reader }!
    .w-take-one-off = Eins herausnehmen
    .w-add-a-book = Buch hinzufügen
    .w-change-the-system-language-to-see = Stelle die Systemsprache um, um diese App auf Englisch zu sehen.
