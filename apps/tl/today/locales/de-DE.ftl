# Today in German. Keys are the declarations' stable ids (app.ids); the source's words are written from the package's sources.

d-so-tilo-lang-today = Heute

d-2lehvjd6 = Heute
    .doc = Der Tag auf einen Blick, über die Wurzeln anderer Apps: Jeder Teil ist ein Ort seiner eigenen App und wird von ihr gezeichnet.
    .noun = { $count ->
        [one] Heute
       *[other] Heute
    }

d-4z4vz2pv = Morgenroutine
    .doc = Räumt die erledigten Aufgaben weg, wenn es welche gibt, und legt eine Notiz ab, die sagt, wie viele es waren.
    .w-morning-done = Morgens: { $n } erledigt

d-a5wukhyd = Heute
    .w-new-task = Neue Aufgabe
    .w-new-note = Neue Notiz
    .w-due-today = { $len } heute fällig
    .w-done = { $done_count } erledigt
    .w-pinned = { $len } angeheftet
    .w-show-all = Alle { $n } zeigen

# What each argument is called where a person gives it.

d-4z4vz2pv-list = Liste

d-4z4vz2pv-nb = Nb
