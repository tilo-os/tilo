# Assistent auf Deutsch. Keys are the declarations' stable ids (app.ids); the source's words are written from the package's sources.

d-so-tilo-assistant = Assistent

d-so-tilo-assistant-keywords = Assistent, KI, KI-Assistent, Agent, mein Agent, Sprachmodell, Copilot, Chatbot, fragen, Hilfe, Helfer, künstliche Intelligenz, kuenstliche Intelligenz, assistant, ai

d-diz5denw = Assistent
    .doc = Das Fenster zum Assistenten des Arbeitsbereichs.
    .noun = { $count ->
        [one] Assistent
       *[other] Assistenten
    }

d-dfa355zv = Den Assistenten fragen
    .doc = Schreibt `body` an den Assistenten des Arbeitsbereichs in der Direktunterhaltung mit ihm.
    .w-type-a-message-first = Schreib zuerst eine Nachricht
    .w-your-assistant-isn-t-set-up = Dein Assistent ist noch nicht eingerichtet
    .w-your-assistant-is-unavailable = Dein Assistent ist nicht verfügbar

d-dfa355zv-body = Text

d-dfa355zv-reply_to = Antwort auf

d-4klzdsem = Unterassistenten fragen
    .doc = Schreibt `body` an den durch `agent_id` benannten Unterassistenten in seiner eigenen Direktunterhaltung.
    .w-choose-a-sub-agent-first = Zuerst einen Unterassistenten wählen
    .w-type-a-message-first = Zuerst eine Nachricht eingeben
    .w-that-sub-agent-could-not-be = Dieser Unterassistent wurde nicht gefunden

d-4klzdsem-agent_id = Unterassistent

d-4klzdsem-body = Nachricht

d-vsn7ukip = Unterassistenten starten
    .doc = Bittet den Assistenten des Arbeitsbereichs, einen Unterassistenten für `job` zu starten.
    .w-say-what-the-job-is-first = Zuerst beschreiben, was erledigt werden soll
    .w-your-assistant-isn-t-set-up = Dein Assistent ist noch nicht eingerichtet
    .w-resume-your-assistant-before-starting-a = Setze deinen Assistenten fort, bevor du einen Unterassistenten startest

d-vsn7ukip-job = Aufgabe

d-gpigwirq = Unterassistenten anhalten
    .doc = Hält einen laufenden Unterassistenten anhand von `agent_id` an.
    .w-choose-a-sub-agent-first = Zuerst einen Unterassistenten wählen
    .w-that-sub-agent-could-not-be = Dieser Unterassistent wurde nicht gefunden

d-gpigwirq-agent_id = Unterassistent

d-53awvjtt = Assistenten pausieren oder fortsetzen
    .doc = Pausiert den Hauptassistenten des Arbeitsbereichs oder setzt ihn fort.
    .w-your-assistant-isn-t-set-up = Dein Assistent ist noch nicht eingerichtet

d-qc4ei6op = Anweisungen aktualisieren
    .doc = Aktualisiert die dauerhaften Anweisungen des Assistenten im Arbeitsbereich.
    .w-your-assistant-isn-t-set-up = Dein Assistent ist noch nicht eingerichtet

d-qc4ei6op-instruction = Anweisung

d-uzdmj7my = Assistenten einrichten
    .doc = Richtet den Assistenten des Arbeitsbereichs über dessen eigene Liste seiner Agenten ein, wie es Chat tut: Was schiefging, steht im Fenster, bis ein Versuch klappt.

d-pgnszmt6 = Modelleinstellungen öffnen
    .doc = Öffnet die Einstellungen, in denen die Modellanbieter und Schlüssel des Arbeitsbereichs liegen.

d-hjrrt35d = Arbeitsbereichs-Berechtigungen öffnen
    .doc = Öffnet die Berechtigungen und Freigaben des Arbeitsbereichs in den Einstellungen.

d-aiozyv63 = Ideen
    .w-what-s-on-my-plate-today = Was steht heute bei mir an?
    .w-write-a-note-with-my-ideas = Schreib eine Notiz mit meinen Ideen für diese Woche
    .w-what-changed-in-the-workspace-lately = Was hat sich im Arbeitsbereich zuletzt geändert?
    .w-summarize-my-unread-mail-and-messages = Fasse meine ungelesenen Mails und Nachrichten zusammen

d-usrn4eqr = Durchlauf-Kopfzeile
    .w-failed = Fehlgeschlagen
    .w-stopped = Angehalten
    .w-1-step = 1 Schritt
    .w-steps = { $steps } Schritte

d-crgbkhdr = Durchlauf-Fortschritt
    .w-finishing-up = Wird abgeschlossen…
    .w-running-step-of = Schritt { $value } von { $total } läuft
    .w-waiting-for-your-approval = Wartet auf deine Freigabe
    .w-stopped-with-an-error = Mit Fehler angehalten
    .w-stopped = Angehalten
    .w-completed-of-steps = { $finished } von { $total } Schritten abgeschlossen

d-6nlhiyyc = Durchlauf-Status
    .w-working = Arbeitet…
    .w-waiting-for-your-answer = Wartet auf deine Antwort
    .w-failed = Fehlgeschlagen
    .w-stopped = Angehalten
    .w-undone = Rückgängig gemacht
    .w-done = Fertig

d-7wpxobct = Dauer
    .w-ms = { $ms } ms
    .w-s = { $secs } s
    .w-s-2 = { $secs },{ $tenths } s
    .w-m = { $mins } Min.
    .w-m-s = { $mins } Min. { $rem_secs } s

d-gua2ghc2 = Token-Zähler
    .w-m = { $whole }M
    .w-m-2 = { $whole },{ $tenths }M
    .w-k = { $whole }k
    .w-k-2 = { $whole },{ $tenths }k

d-iyttr7wy = Fehlermeldung
    .w-this-action-needed-your-confirmation-before = Diese Aktion erforderte vor der Ausführung deine Bestätigung.
    .w-the-workspace-s-permissions-did-not = Die Berechtigungen des Arbeitsbereichs haben diese Aktion nicht erlaubt.
    .w-this-step-was-stopped-before-it = Dieser Schritt wurde vor dem Abschluss angehalten.
    .w-this-step-timed-out-before-answering = Dieser Schritt hat das Zeitlimit vor einer Antwort überschritten.
    .w-the-model-provider-rate-limited-this = Der Modellanbieter hat diese Anfrage begrenzt. Versuche es gleich erneut oder wechsle das Modell.
    .w-the-provider-rejected-your-credentials-check = Der Anbieter hat deine Zugangsdaten abgelehnt. Prüfe deinen API-Schlüssel oder melde dich erneut an.
    .w-the-selected-model-is-currently-unavailable = Das gewählte Modell ist derzeit nicht verfügbar. Wechsle zu einem anderen Modell.
    .w-could-not-reach-the-model-provider = Der Modellanbieter konnte nicht erreicht werden. Prüfe deine Verbindung und versuche es erneut.
    .w-the-assistant-reached-its-daily-spend = Der Assistent hat sein tägliches Ausgabenlimit erreicht.

d-6nibwphv = Fragen

d-6hpex3av = Unterassistenten fragen

d-zgdyptfx = Unterassistenten starten

d-i2z3q6do = Unterassistenten anhalten

d-ph2j2n5e = Assistenten pausieren oder fortsetzen

d-fvxwz3bz = Anweisungen aktualisieren

d-k3y3wvcj = Fenster
    .w-copy-code = Code kopieren
    .w-waiting-for-sign-in-to-complete = Warten auf Abschluss der Anmeldung…
    .w-assistant = Assistent
    .w-the-workspace-s-agents-could-not = Die Agenten des Arbeitsbereichs konnten nicht gelesen werden
    .w-is-unavailable = { $name } ist nicht verfügbar
    .w-choose-the-ai-your-assistant-uses = Wähle die KI für deinen Assistenten
    .w-sign-in-with-an-account-you = Melde dich mit einem Konto an, das du schon hast, oder nutze einen API-Schlüssel.
    .w-open-sign-in-page = Anmeldeseite öffnen
    .w-enter-this-code-on-the-sign = Gib diesen Code auf der Anmeldeseite ein:
    .w-i-ve-signed-in = Ich bin angemeldet
    .w-cancel = Abbrechen
    .w-your-api-key = Dein API-Schlüssel für { $name }
    .w-use-this-key = Diesen Schlüssel verwenden
    .w-choose-another-way = Anders einrichten
    .w-sign-in-with-chatgpt = Mit ChatGPT anmelden
    .w-sign-in-with-github-copilot = Mit GitHub Copilot anmelden
    .w-use-claude = Claude verbinden
    .w-use-gemini = Gemini verbinden
    .w-other-provider-or-api-key = Anderer Anbieter oder API-Schlüssel

d-krslqnkk = Zugewiesene Aufgaben
    .w-assigned-tasks-could-not-be-read = Zugewiesene Aufgaben konnten nicht gelesen werden
    .w-paused = Pausiert
    .w-is-paused = { $name } ist pausiert
    .w-resume = Fortsetzen
    .w-give-a-task = Aufgabe für { $name }
    .w-draft-a-tilo-setup-checklist = Checkliste für die Einrichtung von Tilo entwerfen
    .w-show-me-how-to-back-up = Zeig mir, wie ich meine Identität sichere, prüfe, wer importierte Dateien sehen kann, Konten verbinde und ein weiteres Gerät hinzufüge. Lass Dateien und Einstellungen unverändert.
    .w-assign-checklist-in-this-workspace = Checkliste in diesem Arbeitsbereich zuweisen
    .w-no-open-tasks = Keine offenen Aufgaben
    .w-assign-a-task-below-and-will = Weise unten eine Aufgabe zu, und { $name } übernimmt sie und verfolgt den Fortschritt hier.

d-qwsxr3mv = Zugewiesene Aufgaben

d-t6uhjun5 = Arbeitsbereich
    .w-chat-actions = Chat-Aktionen
    .w-export-markdown = Als Markdown exportieren
    .w-assigned-work = Zugewiesene Aufgaben
    .w-ask-a-question = Frage stellen
    .w-sub-agents = Unterassistenten
    .w-start-a-sub-agent = Unterassistenten starten
    .w-skills = Fähigkeiten
    .w-supervision = Übersicht
    .w-assistant = Assistent
    .w-paused = Pausiert
    .w-all-sub-agents = Alle Unterassistenten
    .w-manage = Verwalten
    .w-active = { $active_count } aktiv
    .w-needs-you = { $waiting_count } warten auf dich
    .w-sub-agents-work-in-parallel-on = Unterassistenten arbeiten parallel an gezielten Aufgaben und übernehmen deine Arbeitsbereichs-Freigaben.
    .w-no-sub-agents-yet = Noch keine Unterassistenten
    .w-start-a-sub-agent-to-delegate = Starte einen Unterassistenten, um Recherchen, Änderungen oder Hintergrundaufgaben auszulagern, ohne den Hauptchat zu verlassen.
    .w-inspect = Ansehen
    .w-stop = Anhalten
    .w-starts-it-in-your-conversation-and = { $name } startet ihn in deiner Unterhaltung und meldet sich dort zurück, sodass du die Arbeit direkt verfolgen kannst.
    .w-describe-the-task = Aufgabe beschreiben
    .w-start = Starten
    .w-cancel = Abbrechen
    .w-all-skills = Alle Fähigkeiten
    .w-active-2 = { $count } aktiv
    .w-skills-define-repeatable-workflows-output-formats = Fähigkeiten beschreiben wiederkehrende Abläufe, Ausgabeformate und bevorzugte Modelle für deinen Assistenten und seine Unterassistenten.
    .w-active-3 = Aktiv
    .w-resume-assistant = Assistenten fortsetzen
    .w-pause-assistant = Assistenten pausieren
    .w-is-paused = { $name } ist pausiert
    .w-is-on = { $name } ist aktiv
    .w-model = Modell
    .w-model-reasoning = Modell und Denktiefe
    .w-spent-today = Heute ausgegeben
    .w-capabilities-and-grants = Fähigkeiten und Freigaben
    .w-the-assistant-acts-within-your-workspace = Der Assistent handelt im Rahmen deiner Arbeitsbereichs-Berechtigungen und fragt vor Aktionen nach, die eine Freigabe erfordern.
    .w-up-to-sub-agents = Bis zu { $at_once } Unterassistenten
    .w-depth = Tiefe { $depth }
    .w-approved-devices = { $approved_devices } freigegebene Geräte
    .w-awaiting-approval = { $pending_devices } warten auf Freigabe
    .w-workspace-permissions = Arbeitsbereichs-Berechtigungen
    .w-instructions = Anweisungen
    .w-enter-workspace-instructions = Anweisungen für den Arbeitsbereich eingeben
    .w-save-instructions = Anweisungen speichern
    .w-using-default-assistant-instructions = Standardanweisungen des Assistenten werden verwendet.
    .w-edit-instructions = Anweisungen bearbeiten
    .w-no-sub-agents-running = Keine Unterassistenten aktiv
    .w-active-of-sub-agents = { $active_subs } aktiv von { $len } Unterassistenten
    .w-sub-agents-2 = { $len } Unterassistenten
    .w-view-sub-agents = Unterassistenten ansehen
    .w-message = Nachricht an { $name }
    .w-send = Senden
    .w-it-cannot-read-the-main-chat = Er kann den Hauptchat nicht lesen. Seine Unterhaltung hier gehört ihm allein.
    .w-no-messages-with-yet = Noch keine Nachrichten mit { $name }
    .w-send-a-message-below-to-steer = Schreibe unten eine Nachricht, um diesen Unterassistenten zu steuern oder nachzufragen.
    .w-is-paused-and-will-not-answer = { $name } ist pausiert und beantwortet keine neuen Nachrichten.
    .w-resume = Fortsetzen
    .w-ask-your-assistant = Frag deinen Assistenten
    .w-what-can-i-do-for-you = Was kann ich für dich tun?
    .w-ask-a-question-draft-a-note = Stell eine Frage, entwirf eine Notiz, ordne Aufgaben oder delegiere Arbeit an einen Unterassistenten.
    .w-models-keys = Modelle und Schlüssel
    .w-chats = Chats
    .w-working = Arbeitet…
    .w-rename-chat = Chat umbenennen
    .w-fork-chat = Chat verzweigen
    .w-delete-chat = Chat löschen
    .w-fork-from-here = Ab hier verzweigen
    .w-copy = Kopieren
    .w-continue = Fortsetzen
    .w-pin = Anheften
    .w-unpin = Lösen
    .w-delete-message = Nachricht löschen
    .w-stop-sub-agent = Unterassistenten anhalten
    .w-agents = Agenten
    .w-archive-chat = Chat archivieren
    .w-hide-archived = Archivierte ausblenden
    .w-archived = Archiviert ({ $count })
    .w-restore-chat = Chat wiederherstellen
    .w-new-chat = Neuer Chat
    .w-chat-title = Titel des Chats
    .w-save = Speichern
    .w-attach-files = Dateien anhängen
    .w-manage-skills = Fähigkeiten verwalten
    .w-switched-to = Gewechselt zu { $cur_label }
    .w-handover-ready = Übergabe bereit: { $prev_label } → { $next_label }
    .w-tokens = { $format_token_count } Token
    .w-pinned = Angepinnt
    .w-edit-message = Nachricht bearbeiten
    .w-reply = Antworten
    .w-regenerate = Neu generieren
    .w-models-api-keys = Modelle und API-Schlüssel
    .w-load-models = Modelle laden
    .w-fetch-live-catalog-from = Aktuelle Modellliste von { $name } laden
    .w-refresh-models = Modelle aktualisieren
    .w-couldn-t-refresh-models-for = Modelle für { $name } konnten nicht aktualisiert werden
    .w-default = { $base_label } (Standard)
    .w-is-still-working = { $model_name } arbeitet noch…
    .w-hide-workspace-panel = Arbeitsbereich-Leiste ausblenden
    .w-show-workspace-panel = Arbeitsbereich-Leiste einblenden
    .w-sub-agent = Unterassistent
    .w-delegate = Delegieren
    .w-no-active-sub-agents-delegate-background = Keine aktiven Unterassistenten. Delegiere jederzeit Hintergrundarbeit.
    .w-tasks = Aufgaben
    .w-all = Alle
    .w-assign-a-task = Aufgabe zuweisen…
    .w-no-open-tasks-in-this-workspace = Keine offenen Aufgaben in diesem Arbeitsbereich.
    .w-up-next = Als Nächstes
    .w-recent-activity = Letzte Aktivitäten
    .w-this-chat-is-archived-restore-it = Dieser Chat ist archiviert. Stelle ihn wieder her, um weiterzuschreiben.
    .w-review = { $job } prüfen
    .w-catch-me-up-on = Bring mich zu { $title } auf den neuesten Stand
    .w-use-the-skill = Nutze die Fähigkeit { $name }
    .w-use-the-skill-2 = Nutze die Fähigkeit { $name }
    .w-chat = /chat
    .w-sub = /sub/{ $started_by }
    .w-is-paused-resume-it-to-start = { $name } ist pausiert. Setze ihn fort, um neue Unterassistenten zu starten.
    .w-resume-your-assistant-before-starting-a = Setze deinen Assistenten fort, bevor du einen Unterassistenten startest
    .w-waiting-for-your-answer = Wartet auf deine Antwort
    .w-thinking = Denkt nach… ({ $model_name })
    .w-thinking-2 = Denkt nach…
    .w-effort = Denktiefe: { $effort_name }
    .w-this-reply-was-stopped-before-finishing = Diese Antwort wurde vor dem Abschluss angehalten.
    .w-the-assistant-couldn-t-finish-this = Der Assistent konnte diese Antwort nicht abschließen.
    .w-retry = Erneut versuchen
    .w-switch-model = Modell wechseln
    .w-no-ai-model-is-connected = Kein KI-Modell verbunden
    .w-connect-or-enable-a-model-provider = Verbinde oder aktiviere einen Modellanbieter, damit der Assistent antworten kann.
    .w-no-response-arrived-yet = Noch keine Antwort eingetroffen
    .w-the-model-may-be-unreachable-or = Das Modell ist möglicherweise nicht erreichbar oder ausgelastet. Du kannst es erneut versuchen oder das Modell wechseln.
    .w-dismiss = Schließen

d-yepoa7rt = Modell-Untertitel
    .w-vision = Bildverständnis
    .w-reasoning = Denktiefe

d-7l6dljrc = Hauptchat

d-t7yt7tok = Unterassistenten

d-x4izyrux = Unterassistenten starten

d-obsutrni = Fähigkeiten

d-yw4e36n3 = Übersicht

d-zdupooaz = Einrichten
    .w-your-assistant-is-almost-ready = Dein Assistent ist fast bereit
    .w-your-workspace-has-a-model-to = Dein Arbeitsbereich hat ein Modell, das antworten kann.
    .w-set-up-the-assistant = Assistenten einrichten
    .w-your-assistant-isn-t-set-up = Dein Assistent ist nicht eingerichtet
    .w-try-again = Erneut versuchen

d-sjvcshki = Durchlauf-Protokoll
    .w-of-steps = { $finished } von { $total } Schritten
    .w-turn-output = Ausgabe des Durchlaufs
    .w-1-workspace-change = 1 Änderung im Arbeitsbereich
    .w-workspace-changes = { $edited_count } Änderungen im Arbeitsbereich
    .w-workspace-updated = Arbeitsbereich aktualisiert
    .w-open-item = Element öffnen
    .w-undo = Rückgängig

d-5bgkdcjd = Schritt-Karte
    .w-open-item = Element öffnen
    .w-undo = Rückgängig
    .w-failed = Fehlgeschlagen
    .w-details = Details

d-ulgil2l5 = Status-Abzeichen

d-udrhls6f = Ergebnisse

d-byxs7gw6 = Neuer Chat
    .doc = Startet einen neuen Chat mit dem Assistenten.
    .w-new-chat = Neuer Chat
    .w-your-assistant-isn-t-set-up = Dein Assistent ist nicht eingerichtet
    .w-your-assistant-is-unavailable = Dein Assistent ist nicht verfügbar

d-byxs7gw6-title = Titel

d-es6ow2lg = Vorschlag

d-hvjkch3s = Neuer Chat

d-b7madbju = Im Chat fragen
    .w-new-chat = Neuer Chat
    .w-type-a-message-first = Schreib zuerst eine Nachricht
    .w-your-assistant-isn-t-set-up = Dein Assistent ist noch nicht eingerichtet
    .w-your-assistant-is-unavailable = Dein Assistent ist nicht verfügbar
    .w-that-chat-doesn-t-belong-to = Dieser Chat gehört nicht zu deiner Unterhaltung mit dem Assistenten

d-wzhv32d6 = Im Chat fragen

d-b7madbju-thread = Chat

d-b7madbju-body = Nachricht

d-b7madbju-reply_to = Antwort auf

d-nf3ae7yt = Chat umbenennen
    .w-your-assistant-isn-t-set-up = Dein Assistent ist noch nicht eingerichtet
    .w-your-assistant-is-unavailable = Dein Assistent ist nicht verfügbar
    .w-that-chat-doesn-t-belong-to = Dieser Chat gehört nicht zu deiner Unterhaltung mit dem Assistenten
    .w-name-the-chat-first = Gib zuerst einen Namen für den Chat ein

d-64j4vrtv = Chat umbenennen

d-nf3ae7yt-thread = Chat

d-nf3ae7yt-name = Name

d-7nrkvmei = Chat archivieren
    .w-your-assistant-isn-t-set-up = Dein Assistent ist noch nicht eingerichtet
    .w-your-assistant-is-unavailable = Dein Assistent ist nicht verfügbar
    .w-that-chat-doesn-t-belong-to = Dieser Chat gehört nicht zu deiner Unterhaltung mit dem Assistenten

d-7m7odx6o = Chat archivieren

d-7nrkvmei-thread = Chat

d-7nrkvmei-archived = Archiviert

d-jfl3emlm = Modelle und Schlüssel

d-y3flyhx3 = Denktiefe
    .w-none = Keine
    .w-minimal = Minimal
    .w-low = Niedrig
    .w-medium = Mittel
    .w-high = Hoch
    .w-extra-high = Sehr hoch
    .w-default = Standard

d-tktwt6oz = Denktiefe-Beschreibung
    .w-fastest-no-extended-reasoning = Am schnellsten, ohne erweitertes Nachdenken
    .w-brief-check-before-answering = Kurze Prüfung vor dem Antworten
    .w-quick-reasoning = Schnelles Nachdenken
    .w-balanced-depth-and-speed = Ausgewogene Tiefe und Geschwindigkeit
    .w-deep-multi-step-reasoning = Tiefes mehrstufiges Nachdenken
    .w-maximum-reasoning-effort = Maximale Denktiefe
    .w-provider-default = Standard des Anbieters

d-6eljjfks = Modelle verwalten
    .w-copy-code = Code kopieren
    .w-waiting-for-sign-in-to-complete = Warten auf Abschluss der Anmeldung…
    .w-providers = Anbieter
    .w-not-connected = Nicht verbunden
    .w-enable = { $name } aktivieren
    .w-manage = { $name } verwalten
    .w-set-api-key = API-Schlüssel eingeben
    .w-refresh-models = Modelle aktualisieren
    .w-remove = Entfernen
    .w-save-key = Schlüssel speichern
    .w-enter-an-api-key-first = Gib zuerst einen API-Schlüssel ein
    .w-set-api-key-for = API-Schlüssel für { $name } eingeben
    .w-connect-a-provider = Anbieter verbinden
    .w-choose-the-ai-your-assistant-uses = Wähle die KI für deinen Assistenten
    .w-sign-in-with-an-account-you = Melde dich mit einem Konto an, das du schon hast, oder nutze einen API-Schlüssel.
    .w-open-sign-in-page = Anmeldeseite öffnen
    .w-enter-this-code-on-the-sign = Gib diesen Code auf der Anmeldeseite ein:
    .w-i-ve-signed-in = Ich bin angemeldet
    .w-cancel = Abbrechen
    .w-your-api-key = Dein API-Schlüssel für { $name }
    .w-use-this-key = Diesen Schlüssel verwenden
    .w-choose-another-way = Anders einrichten
    .w-sign-in-with-chatgpt = Mit ChatGPT anmelden
    .w-sign-in-with-github-copilot = Mit GitHub Copilot anmelden
    .w-use-claude = Claude verbinden
    .w-use-gemini = Gemini verbinden
    .w-other-provider-or-api-key = Anderer Anbieter oder API-Schlüssel

d-3hkxlhd4 = Code kopieren
    .doc = Kopiert einen Einmal-Anmeldecode in die Zwischenablage.

d-3hkxlhd4-code = Code

d-crebz4h4 = Chat löschen
    .doc = Löscht einen Assistenten-Chat dauerhaft.
    .w-your-assistant-isn-t-set-up = Dein Assistent ist noch nicht eingerichtet
    .w-your-assistant-is-unavailable = Dein Assistent ist nicht verfügbar
    .w-that-chat-doesn-t-belong-to = Dieser Chat gehört nicht zu deiner Unterhaltung mit dem Assistenten

d-crebz4h4-thread = Chat

d-m7iyynu4 = Chat löschen

d-d4cmskxa = Chat verzweigen
    .doc = Verzweigt den aktuellen Assistenten-Chat oder ab einer bestimmten Nachricht in einen neuen Chat.
    .w-your-assistant-isn-t-set-up = Dein Assistent ist noch nicht eingerichtet
    .w-your-assistant-is-unavailable = Dein Assistent ist nicht verfügbar
    .w-that-chat-doesn-t-belong-to = Dieser Chat gehört nicht zu deiner Unterhaltung mit dem Assistenten

d-d4cmskxa-thread = Chat

d-d4cmskxa-up_to = Bis Nachricht

d-d4cmskxa-name = Name

d-i5nh7c74 = Chat verzweigen
