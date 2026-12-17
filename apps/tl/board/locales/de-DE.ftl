# Board auf Deutsch. Keys are the declarations' stable ids (app.ids); the source's words are written from the package's sources.

d-so-tilo-lang-board = Board

d-s7oqe7sc = Karte
    .doc = Eine Karte: etwas zu erledigen, mit Notizen, in einer Spalte des Boards.
    .noun = { $count ->
        [one] Karte
       *[other] Karten
    }

d-acqkumvl = Titel

d-6hfpfyn7 = Notizen

d-4oqrwuyr = Spalte
    .doc = Die Spalte, in der sie lag, in einem Board, dessen Karten noch nicht in ihren Spalten standen.

d-s7oqe7sc-filter-column = Spalte

d-7jmgbfub = Spalte
    .doc = Eine Spalte des Boards: eine Stufe, die die Karten durchlaufen, etwa „In Arbeit“, mit ihren Karten der Reihe nach.
    .noun = { $count ->
        [one] Spalte
       *[other] Spalten
    }

d-3vw7cjrp = Titel

d-k24oebin = Karten

d-skl3ywy2 = Board
    .doc = Das Board des Arbeitsbereichs: seine Spalten von links nach rechts, jede mit ihren Karten.
    .noun = { $count ->
        [one] Board
       *[other] Boards
    }

d-hpfol33z = Spalten

d-tuoyjxa6 = Karten
    .doc = Jede Karte, in einem Board, dessen Karten noch nicht in ihren Spalten standen.

d-pf6eoju5 = Karten einordnen
    .doc = Stellt jede Karte eines Boards, das älter ist als die Spalten, in die Spalte, in der sie lag, in der Reihenfolge, in der das Board sie zeigte.

d-2lxgfocl = Neue Spalte
    .doc = Fügt rechts am Board eine Spalte hinzu.
    .w-untitled = Ohne Titel

d-dw7khkq2 = Neue Karte
    .doc = Fügt am Fuß einer Spalte eine Karte hinzu, unter dem Titel, der in ihren Eingabezeilen steht: eine Karte wird benannt, wo sie entsteht, und bleibt nicht „Ohne Titel“.

d-dw7khkq2-title = Titel

d-yp6qgach = Verschieben nach
    .doc = Verschiebt eine Karte an den Fuß einer Spalte.

d-yp6qgach-col = Spalte

d-xsmkgxl2 = Davor verschieben
    .doc = Verschiebt eine Karte direkt über eine andere, in deren Spalte.

d-xsmkgxl2-card = Karte

d-xsmkgxl2-next = Danach

d-jx22rl4l = Löschen
    .doc = Löscht eine Karte.

d-jx22rl4l-card = Karte

d-yjwm6mjf = Spalte umbenennen
    .doc = Benennt eine Spalte um.

d-yjwm6mjf-title = Titel

d-yc5mriq2 = Spalte löschen
    .doc = Löscht eine Spalte und ihre Karten vom Board.

d-yc5mriq2-col = Spalte

d-pvsykvea = Startspalten erstellen
    .doc = Richtet ein Board mit drei Startspalten ein: Zu tun, In Arbeit und Erledigt.
    .w-board-already-has-columns = Das Board hat bereits Spalten
    .w-to-do = Zu tun
    .w-doing = In Arbeit
    .w-done = Erledigt

d-eos3jq22 = Startspalten erstellen~present

d-t5kjcxjq = Board
    .w-create-starter-columns = Startspalten erstellen
    .w-untitled = Ohne Titel
    .w-options-for = Optionen für { $col_title }
    .w-new-card = Neue Karte
    .w-column-name = Spaltenname
    .w-done = Fertig
    .w-rename = Umbenennen
    .w-delete-column = Spalte löschen

d-ufycrk6s = Kartenkachel
    .w-untitled = Ohne Titel
    .w-move-to = Nach { $target_title } verschieben
    .w-delete = Löschen

d-aa76g3qb = Kartenzeile
    .w-untitled-card = Unbenannte Karte

d-zzww2gmr = Kartenseite
    .w-title = Titel
    .w-notes = Notizen
