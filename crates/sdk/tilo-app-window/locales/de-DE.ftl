## Oberfläche des tilolang-Hosts. Was eine App sagt, stammt aus ihrem eigenen Quelltext.

tilolang-title = Apps
tilolang-home-heading = Apps
tilolang-home-empty = Es sind keine Apps installiert.
tilolang-open-failed = Diese App konnte nicht geöffnet werden.
tilolang-open-write-refused = Dieser Arbeitsbereich hat eine Änderung blockiert, die die App zum Starten benötigt.
tilolang-save-write-refused = Dieser Arbeitsbereich hat die Änderung blockiert.
tilolang-disconnected = Diese App reagiert nicht mehr
tilolang-reopen = Schließe dieses Fenster und öffne die App erneut.
tilolang-view-failed = Das konnte nicht angezeigt werden
tilolang-view-unanswered = Das Gerät, das dies speichert, hat nicht geantwortet
tilolang-try-again = Erneut versuchen
tilolang-retry-stale = Diese Änderung kann nicht erneut gespeichert werden. Prüfe deine Änderungen und speichere sie erneut.
tilolang-page-paused = Der Browser hat die Verbindung verloren. Diese Seite ist schreibgeschützt.
tilolang-page-paused-image = Letzte Ansicht dieser Seite
tilolang-page-reopen = Die Verbindung zur Seite ist abgebrochen. Öffne sie in einem neuen Tab, um fortzufahren.
tilolang-seen-failed = Was dieses Fenster gezeigt hat, konnte nicht als gesehen markiert werden.
tilolang-back = Alle Apps
tilolang-detail = Details
# The page a window showed of a resource the workspace no longer holds, wherever the removal came
# from: another surface, an agent or another device.
tilolang-gone = Das wurde entfernt.
tilolang-ask-action = „{ $action }“ erlauben?
tilolang-ask-confirm = Erlauben
tilolang-ask-decline = Ablehnen
tilolang-suggestion-says = { $name } schlägt vor:
tilolang-suggested-by = vorgeschlagen von { $name }
tilolang-ask-always = Immer erlauben
tilolang-ask-denied = Du darfst diese Änderung hier nicht vornehmen. Bitte eine Person, die den Arbeitsbereich verwaltet, um Zugriff.
tilolang-ask-nobody = Das braucht deine Zustimmung. Melde dich an, um es zu erlauben.
# A change the person turned off themselves, in Settings' Permissions, which they can turn back
# on there: the control beside it opens that page.
tilolang-ask-denied-own = Du hast das in den Berechtigungen ausgeschaltet.
# The same refusal, naming the workspace's owners who can allow it ("Ask Ada or Bo for access").
tilolang-ask-denied-members = Du darfst diese Änderung hier nicht vornehmen. Bitte { $owners } um Zugriff.
# The link beside a control the person turned off: it opens Settings' Permissions page.
tilolang-open-permissions = Berechtigungen öffnen
tilolang-ask-needs-approval = Diese Änderung muss zuerst bestätigt werden.
# A direct edit of a field only the record's own actions change, refused in words naming it.
tilolang-field-read-only = `{ $field }` wird nur durch die Aktionen des Datensatzes geändert
tilolang-ask-answer-on-a-computer = Beantworte das an einem Computer.
tilolang-also-writes = Schreibt außerdem in { $app }: { $what }
tilolang-did-changed = hat { $field } geändert
tilolang-did-renamed = hat es umbenannt
tilolang-did-rescheduled = hat es verlegt
tilolang-did-checkpoint = diesen Stand benannt
tilolang-did-created = hat es erstellt
tilolang-did-restored = hat es wiederhergestellt
tilolang-did-created-record = hat { $title } erstellt
tilolang-did-removed = hat es entfernt
tilolang-did-moved = hat es verschoben nach
tilolang-did-taken-out = hat es entfernt aus
tilolang-did-added-to = hat { $what } zu { $field } hinzugefügt
tilolang-did-removed-from = hat { $what } aus { $field } entfernt
tilolang-did-assigned = hat es zugewiesen an
tilolang-did-unassigned = hat die Zuweisung aufgehoben
tilolang-did-set = hat { $field } gesetzt auf
tilolang-did-cleared = hat { $field } geleert
tilolang-did-set-date = hat das Datum { $field } gesetzt auf
tilolang-did-cleared-date = hat das Datum { $field } geleert
tilolang-did-many = hat { $count } { $kind } geändert
tilolang-did-edited = hat es bearbeitet
tilolang-did-set-time = hat die Uhrzeit { $field } gesetzt auf
tilolang-did-cleared-time = hat die Uhrzeit { $field } geleert
tilolang-did-marked = hat { $field } gesetzt
tilolang-did-unmarked = hat { $field } aufgehoben
tilolang-did-and = und
tilolang-did-changed-list = hat { $names } und { $count } weitere geändert
tilolang-did-changed-titled = hat { $title } geändert
tilolang-did-worked-in = – Aktivität in „{ $title }“

# Was sich geändert hat, seit die Person zuletzt hinsah, Stück für Stück, und der eine Schritt,
# der es alles als gesehen markiert.
tilolang-since-you-looked = Seit Sie zuletzt hinsahen
tilolang-mark-all-seen = Alle als gesehen markieren
# The control that opens an item a change removed, whose title cannot be read.
tilolang-open-item = Öffnen
tilolang-open-named-item = { $item } öffnen
tilolang-open-changed-item = { $item } öffnen, { $fields } geändert
tilolang-marked-seen = { $count ->
    [one] 1 Änderung als gesehen markiert
   *[other] { $count } Änderungen als gesehen markiert
}
# Die Personen, die ein Element seit dem letzten Hinsehen geändert haben, wie ein Satz sie nennt
# ("Scout und Bo"); ab drei zählen die Gesichter daneben den Rest.
tilolang-names-two = { $first } und { $second }
tilolang-names-three = { $first }, { $second } und { $third }
tilolang-names-more = { $first }, { $second } und { $count } weitere
# The same, offering one of several people who can allow a change ("Ask Ada or Bo").
tilolang-names-or-two = { $first } oder { $second }
tilolang-names-or-three = { $first }, { $second } oder { $third }
tilolang-names-or-more = { $first }, { $second } oder { $count } weitere

tilolang-invocation-pending = Wartet
tilolang-invocation-done = Erledigt
tilolang-invocation-asked = Wartet auf Bestätigung
tilolang-invocation-declined = Abgelehnt
tilolang-invocation-failed = Fehlgeschlagen
tilolang-invocation-denied = Nicht erlaubt
tilolang-embed-error = Dieser Block konnte nicht ausgeführt werden
tilolang-all = Alle { $kind }
# Wer eine Zeile des Verlaufs geschrieben hat: die Person selbst.
tilolang-you = Du
tilolang-you-lower = dich
# What a view says of a person the workspace's members' record does not name yet.
tilolang-unnamed-member = Unbekanntes Mitglied
tilolang-nothing-open = Nichts offen
tilolang-empty = Noch nichts hier
# What a list says when it lists none of its kind's items: "Noch keine Notizen".
tilolang-empty-kind = Noch keine { $kind }
# Was ein Körper sagt, der noch nichts enthält: "Beginne mit deiner ersten Notiz".
tilolang-empty-start = Beginne mit deiner ersten { $noun }
# Was eine leere Liste unter ihrem Titel sagt, wo der Weg zum ersten Eintrag steht.
tilolang-empty-start-here = Beginne hier
# Was ein Baum sagt, wo er steht, wenn die Suche des Fensters in ihm nichts findet.
tilolang-nothing-found = Nichts passt
# What a list's entry at its end says while it is empty.
tilolang-add = Etwas hinzufügen

# The title over the items of a list that are done with, folded away after the rest.
tilolang-done = Erledigt
# The heading over the items of a list that name no group of their own.
tilolang-no-date = Kein Datum
# Said over the items of a list done with, where every one of them is: the list is not empty, it is finished.
tilolang-all-done = Alles erledigt
# What one of an app's places says on another app's page when nothing stands in it.
tilolang-all-caught-up = Nichts offen
# What a heading with no words is called in a map of a document's headings.
tilolang-untitled = Ohne Titel
rich-text-reference-unreadable = Nicht mit dir geteilt
tilolang-none-selected = Nichts ausgewählt
tilolang-selected = { $count ->
    [one] 1 ausgewählt
   *[other] { $count } ausgewählt
}
tilolang-clear-selection = Auswahl aufheben
tilolang-sort = Sortieren
tilolang-dismiss-notice = Hinweis schließen
tilolang-undo = Rückgängig
tilolang-show = Anzeigen
# A page an outside call opened without moving the window.
tilolang-opened = { $title } geöffnet
tilolang-typing-unplaced = Keine Eingabe hat übernommen, was du getippt hast: „{ $typed }“
tilolang-stop = Anhalten
tilolang-did = { $action }: { $title }
tilolang-replying-to = Antwort an
tilolang-thread-replies = { $count ->
    [one] 1 Antwort
   *[other] { $count } Antworten
}
tilolang-thread-archived = Archiviert
tilolang-make = Erstellen
tilolang-export = Exportieren…
# The system's command on every resource's menu, and what the window says once it ran.
tilolang-copy-link = Link kopieren
tilolang-link-copied = Link kopiert
tilolang-link-not-copied = Die Zwischenablage hat den Link nicht angenommen
tilolang-from = Aus
tilolang-linked = Daraus entstanden
tilolang-call-join = Stumm beitreten
tilolang-call-leave = Verlassen
tilolang-call-mute = Stummschalten
tilolang-call-unmute = Stummschaltung aufheben
tilolang-call-deafen = Nichts hören
tilolang-call-undeafen = Wieder hören
tilolang-call-camera-on = Kamera einschalten
tilolang-call-camera-off = Kamera ausschalten
tilolang-call-screen-on = Bildschirm teilen
tilolang-call-screen-off = Teilen beenden
tilolang-call-empty = Niemand ist hier
tilolang-call-empty-message = Tritt stumm bei und schalte dein Mikrofon ein, wenn du sprechen willst; wer als Nächstes beitritt, hört dich.
tilolang-call-speaking = Spricht
tilolang-call-muted = Stumm
tilolang-call-deafened = Hört nichts
tilolang-person-agent = Agent
tilolang-person-owner = Inhaber
tilolang-person-administrator = Administrator
tilolang-person-moderator = Moderator
tilolang-person-member = Mitglied
tilolang-person-commenter = Darf kommentieren
tilolang-person-viewer = Darf ansehen
tilolang-person-outside = Nicht in diesem Arbeitsbereich
tilolang-call-on-camera = Kamera
tilolang-call-sharing = Teilt Bildschirm
tilolang-call-from-discord = Aus Discord
tilolang-call-from = Aus { $service }

tilolang-reach-pending = Noch bei niemandem angekommen
tilolang-reach-refused = Der Arbeitsbereich hat das abgelehnt

app-activate-window = Dieses Fenster anzeigen
app-activate-window-description = Das Fenster dieser App in den Vordergrund holen.
tilolang-form-cancel = Abbrechen
tilolang-none-value = Keine Angabe
tilolang-empty-value = Leer
tilolang-yes = Ja
tilolang-no = Nein
tilolang-history-of = Verlauf von { $title }
tilolang-history-changes = { $count ->
    [one] 1 Änderung
   *[other] { $count } Änderungen
}
tilolang-history-show = Änderungen zeigen
tilolang-history-hide = Änderungen ausblenden
tilolang-change-to = zu
tilolang-history-actions = Aktionen für diese Änderung
tilolang-history-revert = Diese Änderung zurücknehmen

# Auf eine ältere Version zurückgehen, als Prüfung gelesen, bevor sich etwas ändert.
tilolang-history-restore = Diese Version wiederherstellen…
tilolang-history-review-title = Diese Version wiederherstellen
tilolang-history-review-body = { $name } geht auf die gewählte Version zurück. Hat sich hier seit dem Blick etwas geändert, prüfe die Wiederherstellung zuerst neu.
tilolang-history-review-confirm = Version wiederherstellen
tilolang-history-review-cancel = Abbrechen
# Worauf eine Wiederherstellung zurückgeht, und was sie zurücknimmt: eine Zeile je Feldänderung.
tilolang-history-review-none = So steht der Datensatz jetzt.
tilolang-history-review-more = { $count ->
    [one] und 1 weitere Änderung
   *[other] und { $count } weitere Änderungen
}
tilolang-history-review-refresh = Prüfung aktualisieren

# Die Version benennen, auf der eine Ressource steht, und die Versionen mit einem Namen.
tilolang-history-name-placeholder = Name der Version
tilolang-history-name-save = Namen speichern
tilolang-history-name-why = Gib zuerst einen Namen ein
tilolang-history-named = Benannt „{ $name }“

# Die gewählte Version mit dem jetzigen Stand vergleichen.
tilolang-history-compare = Mit jetzt vergleichen
tilolang-history-compare-hide = Vergleich ausblenden
tilolang-history-before = Vorher
tilolang-history-after = Nachher
tilolang-history-since-none = Seitdem hat sich nichts geändert.
tilolang-history-since = { $count ->
    [one] 1 Änderung seitdem
   *[other] { $count } Änderungen seitdem
}

# Was History von einem Datensatz zeigen kann und was nicht, in Worten statt als nichts.
tilolang-history-unsupported = Diese Art führt keinen Verlauf.
tilolang-history-unavailable = Diese Version ist nicht hier: { $reason }
# Warum die gewählte Version nicht im Datensatz ist: die Ergänzung zum Satz oben.
tilolang-history-missing = sie steht nicht im Verlauf dieses Datensatzes

tilolang-call-microphone = Mikrofon
tilolang-call-camera = Kamera
tilolang-call-people = In diesem Anruf

# Die Zeichen, in die eine Leiste zitiert, was jemand geschrieben hat (`std.quote`).
quotation-open = „
quotation-close = “

tilolang-leave-title = Ohne Speichern verlassen?
tilolang-leave-body = Einige Änderungen sind noch nicht bestätigt. Beim Verlassen gehen deine lokalen Änderungen verloren. Wähle „Abbrechen“, um sie zu prüfen.
tilolang-leave-discard = Lokale Änderungen verwerfen
tilolang-leave-wait = Deine Eingabe steht noch aus. Versuche es erneut, sobald sie angezeigt wird.
