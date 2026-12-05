# Aktivität auf Deutsch. Keys are the declarations' stable ids (app.ids); the source's words are written from the package's sources.

d-so-tilo-activity = Aktivität

d-so-tilo-activity-keywords = verlauf, aktivität, änderungen, rückgängig, wiedergabe, arbeitssitzungen, wer geändert hat, history, changes

d-dgzobvxw = Fenster
    .doc = Die Aktivität des Arbeitsbereichs, wie dieses Fenster sie zeigt.
    .noun = { $count ->
        [one] Fenster
       *[other] Fenster
    }

d-ukfxyqw3 = Ort
    .doc = Die Ansicht, die das Fenster zuletzt zeigte: was neu ist, die Änderungen oder die Wiedergabe.

d-mcnhiadu = Autorengruppe
    .doc = Änderungen unter einem Autor für die Rückkehransicht „Was sich geändert hat“.
    .noun = { $count ->
        [one] Autorengruppe
       *[other] Autorengruppen
    }

d-rxmcu5ln = Schlüssel

d-fa3xh773 = Name

d-sdfihhlu = Untertitel

d-3smgh3td = Aktionen

d-tegrh6cu = Abschnitt
    .doc = Eine Folge von Änderungen unter einer Überschrift: die Arbeitssitzung, zu der sie gehören, oder der Tag, an dem sie gemacht wurden.
    .noun = { $count ->
        [one] Abschnitt
       *[other] Abschnitte
    }

d-ndg6kobd = Schlüssel

d-rb4x4ubn = Bezeichnung

d-e5ekpgc7 = Arbeitssitzung
    .doc = Ob sie von einer Arbeitssitzung stammen, deren Änderungen zusammen ausgewählt werden.

d-2evxsxd2 = Von

d-67qougjz = Bis

d-qkho4jyl = Einträge

d-tegrh6cu-filter-work_session = Arbeitssitzung

d-or6tk6ks = Anzeigename des Autors
    .w-you = Du
    .w-unknown = Unbekannt

d-kj27bxzl = Untertitel des Autors
    .w-acting-for-you = Handelt für dich
    .w-acting-for = Handelt für { $behalf }

d-24ilmj72 = Vor-Zeile
    .w-nothing-now = Jetzt nichts
    .w-was = War { $before }

d-qlpt7vlt = Ausgeführt von
    .w-started-by-you = Von dir gestartet
    .w-started-by = Gestartet von { $name }

d-k5cpej2o = Aktivität
    .w-nothing-changed-yet = Noch keine Änderungen
    .w-edits-by-people-and-ai-agents = Änderungen von Personen und KI-Agenten erscheinen hier, sobald sie passieren.
    .w-activity = Aktivität
    .w-what-s-new = Was neu ist
    .w-history = Verlauf
    .w-replay = Wiedergabe
    .w-loading-changes = Änderungen werden geladen
    .w-what-changed = Was sich geändert hat
    .w-1-by-ai-agents = 1 von KI-Agenten
    .w-by-ai-agents = { $count } von KI-Agenten
    .w-1-by-members = 1 von Mitgliedern
    .w-by-members = { $count } von Mitgliedern
    .w-mark-as-viewed = Als gesehen markieren
    .w-on-device-summary = Zusammenfassung auf diesem Gerät
    .w-where-you-left-off = Wo du aufgehört hast
    .w-resume = Fortsetzen
    .w-ai-agents-and-sub-agents = KI-Agenten und Unterassistenten
    .w-workspace-members = Mitglieder im Arbeitsbereich
    .w-while-you-were-away = Während du weg warst
    .w-work-sessions = Arbeitssitzungen
    .w-no-changes-in-this-work-session = Keine Änderungen in dieser Arbeitssitzung
    .w-open-in-history = Im Verlauf öffnen
    .w-you-re-caught-up = Du bist auf dem neuesten Stand
    .w-no-new-changes-since-you-last = Keine neuen Änderungen seit deinem letzten Besuch.
    .w-see-history = Verlauf ansehen
    .w-morning-sources = Morgenquellen
    .w-choose-a-resource-to-hear-about = Wähle in den Details einer Änderung eine Ressource, über die du jeden Morgen hören möchtest.
    .w-refresh-source = Quelle aktualisieren
    .w-remove-morning-source = Morgenquelle entfernen
    .w-this-workspace = Dieser Arbeitsbereich
    .w-all-workspaces = Alle Arbeitsbereiche
    .w-time = Zeit
    .w-the-changes-could-not-be-read = Die Änderungen konnten nicht gelesen werden
    .w-people = Personen
    .w-everyone = Alle
    .w-browse-by = Durchsuchen nach
    .w-everything = Alles
    .w-clear-filters = Filter zurücksetzen
    .w-this-device-cannot-change-the-history = Dieses Gerät kann den Verlauf hier nicht ändern.
    .w-not-here-could-not-be-read = Nicht hier: { $unread } konnten nicht gelesen werden
    .w-the-oldest-changes-are-left-out = Die ältesten Änderungen fehlen: { $capped } Datensätze werden nicht gelesen
    .w-of-changes = { $kept } von { $held } Änderungen
    .w-no-changes-here = Keine Änderungen hier
    .w-no-changes-match-these-filters = Keine Änderungen passen zu diesen Filtern
    .w-select = Auswählen
    .w-selected = Ausgewählt
    .w-not-on = Nicht auf { $label }: { $reason }
    .w-select-through-here = Bis hierher auswählen
    .w-show-earlier-changes = Frühere Änderungen anzeigen
    .w-details = Details
    .w-these-changes-are-no-longer-in = Diese Änderungen sind nicht mehr im Verlauf.
    .w-by = Von { $join }
    .w-work-session = Arbeitssitzung: { $session }
    .w-changed = Geändert
    .w-fields = Felder
    .w-preview-unavailable = Vorschau nicht verfügbar
    .w-the-workspace-as-it-was-before = Der Arbeitsbereich vor und nach dieser Änderung konnte nicht gelesen werden.
    .w-no-content-differences-in-this-selection = Keine inhaltlichen Unterschiede in dieser Auswahl
    .w-name = Name
    .w-name-this-work-session = Diese Arbeitssitzung benennen
    .w-save-name = Namen speichern
    .w-agent-task = Agent-Aufgabe
    .w-why-this-work = Warum diese Arbeit
    .w-decision = Entscheidung
    .w-no-reason-was-recorded = Es wurde kein Grund aufgezeichnet.
    .w-changes-still-in-effect = Änderungen, die noch gelten
    .w-this-session-leaves-nothing-in-place = Diese Sitzung lässt nichts zurück: jede ihrer Änderungen wurde rückgängig gemacht.
    .w-show-more = Mehr anzeigen
    .w-select-a-work-session-or-a = Wähle eine Arbeitssitzung oder einen Bereich von Änderungen

d-3zj7hw4k = Autorenkarte
    .w-ai-agent = KI-Agent
    .w-member = Mitglied
    .w-1-change = 1 Änderung
    .w-changes = { $count } Änderungen

d-pougk4wq = Änderungszeile
    .w-undo = Rückgängig

d-o6yuvcjn = Was dieses Gerät getan hat
    .w-what-this-device-did = Was dieses Gerät getan hat

d-peafm5lw = Wiedergabe
    .w-replay-is-waiting-for-current-edits = Die Wiedergabe wartet auf laufende Änderungen
    .w-checkpoint-of = Prüfpunkt { $value } von { $total }
    .w-back = Zurück
    .w-pause = Pause
    .w-play = Abspielen
    .w-forward = Vor
    .w-workspace-replay-is-unavailable-for-these = Die Wiedergabe des Arbeitsbereichs ist für diese Prüfpunkte nicht verfügbar
    .w-no-replayable-workspace-checkpoints-yet = Noch keine wiedergabefähigen Prüfpunkte des Arbeitsbereichs
    .w-the-workspace-did-not-exist-at = Der Arbeitsbereich existierte an diesem Prüfpunkt nicht
    .w-present = Anwesend: { $name }

d-iwboeiq3 = Fensterkarte
    .w-empty-window = Leeres Fenster
    .w-one-tab-of-the-width = Ein Tab, { $share } % der Breite
    .w-of-the-width = { $join }, { $share } % der Breite
