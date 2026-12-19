# Assistent auf Deutsch. Keys are the declarations' stable ids (app.ids); the source's words are written from the package's sources.

d-so-tilo-assistant = Assistent

d-so-tilo-assistant-keywords = Assistent, KI, KI-Assistent, Agent, mein Agent, Sprachmodell, Copilot, Chatbot, fragen, Hilfe, Helfer, künstliche Intelligenz, kuenstliche Intelligenz, assistant, ai

d-diz5denw = Assistent
    .doc = Das Fenster zum Assistenten des Arbeitsbereichs.
    .noun = { $count ->
        [one] Assistent
       *[other] Assistenten
    }

d-dhiu4nu3 = Art des Vorschlags

d-h2f4k2ch = Zuletzt

d-czvhxvhy = Fähigkeit

d-ztt2ppok = Aufgaben

d-uridm6z6 = Notiz

d-ytofg5wq = Geräte
d-skxfcc5z = Dateien
d-ggt342gl = E-Mail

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
    .w-catch-me-up-on = Bring mich zu { $title } auf den neuesten Stand
    .w-use-the-skill = Nutze die Fähigkeit { $name }
    .w-what-s-on-my-plate-today = Was steht heute bei mir an?
    .w-write-a-note-with-my-ideas = Schreib eine Notiz mit meinen Ideen für diese Woche
    .w-what-changed-in-the-workspace-lately = Was hat sich im Arbeitsbereich zuletzt geändert?
    .w-summarize-my-unread-mail-and-messages = Fasse meine ungelesenen Mails und Nachrichten zusammen

d-usrn4eqr = Durchlauf-Kopfzeile
    .w-failed = Fehlgeschlagen
    .w-stopped = Angehalten
    .w-1-step = 1 Schritt
    .w-steps = { $steps } Schritte

d-clmnq2wn = Token-Verbrauch
    .w-tokens = { $format_token_count } Token
    .w-input = { $format_token_count } Eingabe
    .w-output = { $format_token_count } Ausgabe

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

d-gua2ghc2 = Token-Zähler
    .w-m = { $whole }M
    .w-m-2 = { $whole },{ $tenths }M
    .w-k = { $whole }k
    .w-k-2 = { $whole },{ $tenths }k

d-6nibwphv = Fragen

d-6hpex3av = Unterassistenten fragen

d-zgdyptfx = Unterassistenten starten

d-i2z3q6do = Unterassistenten anhalten

d-ph2j2n5e = Assistenten pausieren oder fortsetzen

d-fvxwz3bz = Anweisungen aktualisieren

d-k3y3wvcj = Fenster
    .w-couldn-t-load-models = Modelle konnten nicht geladen werden
    .w-models-api-keys = Modelle und API-Schlüssel
    .w-assistant = Assistent
    .w-what-would-you-like-to-do = Was möchtest du tun?
    .w-ask-anything = Stell eine Frage
    .w-models-keys = Modelle und Schlüssel
    .w-start-chat = Chat starten
    .w-you-couldn-t-start-a-chat = Du konntest keinen Chat starten. Prüfe deine Berechtigungen im Arbeitsbereich.
    .w-sign-in-didn-t-finish-try = Die Anmeldung wurde nicht abgeschlossen. Versuche es erneut.
    .w-enter-this-code-on-the-sign = Gib diesen Code auf der Anmeldeseite ein:
    .w-copy-code = Code kopieren
    .w-open-sign-in-page = Anmeldeseite öffnen
    .w-cancel = Abbrechen
    .w-your-api-key = Dein API-Schlüssel für { $name }
    .w-use-this-key = Diesen Schlüssel verwenden
    .w-enter-an-api-key-first = Gib zuerst einen API-Schlüssel ein
    .w-choose-another-way = Anders einrichten
    .w-continue-with-chatgpt = Mit ChatGPT fortfahren
    .w-github-copilot = GitHub Copilot
    .w-sign-in = Anmelden
    .w-claude = Claude
    .w-api-key = API-Schlüssel
    .w-gemini = Gemini
    .w-other-provider-or-api-key = Anderer Anbieter oder API-Schlüssel
    .w-connect-an-account-or-api-key = Verbinde ein Konto oder einen API-Schlüssel, um Nachrichten zu senden.
    .w-choose-a-model = Modell wählen
    .w-the-workspace-s-agents-could-not = Die Agenten des Arbeitsbereichs konnten nicht gelesen werden
    .w-couldn-t-load-workspace-members = Mitglieder des Arbeitsbereichs konnten nicht geladen werden
    .w-is-unavailable = { $name } ist nicht verfügbar
    .w-ask-a-question = Frage stellen
    .w-main-chat = Hauptchat
    .w-assigned-work = Zugewiesene Aufgaben
    .w-sub-agents = Unterassistenten
    .w-start-a-sub-agent = Unterassistenten starten
    .w-skills = Fähigkeiten
    .w-supervision = Übersicht
    .w-new-chat = Neuer Chat
    .w-chat-actions = Chat-Aktionen
    .w-rename-chat = Chat umbenennen
    .w-fork-chat = Chat verzweigen
    .w-export-markdown = Als Markdown exportieren
    .w-archive-chat = Chat archivieren
    .w-delete-chat = Chat löschen
    .w-restore-chat = Chat wiederherstellen
    .w-hide-workspace-panel = Arbeitsbereich-Leiste ausblenden
    .w-show-workspace-panel = Arbeitsbereich-Leiste einblenden
    .w-manage = Verwalten
    .w-paused = Pausiert
    .w-chats = Chats
    .w-chat = /chat
    .w-sub = /sub/{ $started_by }
    .w-stop-sub-agent = Unterassistenten anhalten
    .w-all-sub-agents = Alle Unterassistenten
    .w-working = Arbeitet…
    .w-hide-archived = Archivierte ausblenden
    .w-archived = Archiviert ({ $count })
    .w-needs-you = Wartet auf dich ({ $waiting })
    .w-working-2 = In Arbeit ({ $working })
    .w-is-paused-resume-it-to-start = { $name } ist pausiert. Setze ihn fort, um neue Unterassistenten zu starten.
    .w-resume-assistant = Assistenten fortsetzen
    .w-no-sub-agents-yet = Noch keine Unterassistenten
    .w-start-a-sub-agent-to-delegate = Starte einen Unterassistenten, um Recherchen, Änderungen oder Hintergrundaufgaben auszulagern, ohne den Hauptchat zu verlassen.
    .w-close-reply = Antwort schließen
    .w-job-actions = Auftragsaktionen
    .w-reply = Antworten
    .w-attach = Anhängen
    .w-send = Senden
    .w-reply-sent = Antwort gesendet
    .w-history = Verlauf
    .w-show-older-jobs = Ältere Aufträge anzeigen
    .w-resume-your-assistant-before-starting-a = Setze deinen Assistenten fort, bevor du einen Unterassistenten startest
    .w-say-what-the-job-is-first = Zuerst beschreiben, was erledigt werden soll
    .w-will-report-progress-in-this-conversation = { $name } berichtet in dieser Unterhaltung über den Fortschritt.
    .w-describe-the-task = Aufgabe beschreiben
    .w-start = Starten
    .w-all-skills = Alle Fähigkeiten
    .w-active = { $count } aktiv
    .w-skills-define-repeatable-workflows-output-formats = Fähigkeiten beschreiben wiederkehrende Abläufe, Ausgabeformate und bevorzugte Modelle für deinen Assistenten und seine Unterassistenten.
    .w-active-2 = Aktiv
    .w-pause-assistant = Assistenten pausieren
    .w-is-paused = { $name } ist pausiert
    .w-is-on = { $name } ist aktiv
    .w-model-reasoning = Modell und Denktiefe
    .w-model = Modell
    .w-load-models = Modelle laden
    .w-fetch-live-catalog-from = Aktuelle Modellliste von { $name } laden
    .w-refresh-models = Modelle aktualisieren
    .w-couldn-t-refresh-models-for = Modelle für { $name } konnten nicht aktualisiert werden
    .w-effort = Denktiefe: { $effort_name }
    .w-default = { $base_label } (Standard)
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
    .w-attach-files = Dateien anhängen
    .w-use-the-skill = Nutze die Fähigkeit { $name }
    .w-manage-skills = Fähigkeiten verwalten
    .w-stop = Anhalten
    .w-it-cannot-read-the-main-chat = Er kann den Hauptchat nicht lesen. Seine Unterhaltung hier gehört ihm allein.
    .w-no-messages-with-yet = Noch keine Nachrichten mit { $name }
    .w-send-a-message-below-to-steer = Schreibe unten eine Nachricht, um diesen Unterassistenten zu steuern oder nachzufragen.
    .w-copy = Kopieren
    .w-fork-from-here = Ab hier verzweigen
    .w-edit-message = Nachricht bearbeiten
    .w-regenerate = Neu generieren
    .w-continue = Fortsetzen
    .w-unpin = Lösen
    .w-pin = Anheften
    .w-delete-message = Nachricht löschen
    .w-switched-to = Gewechselt zu { $cur_label }
    .w-pinned = Angepinnt
    .w-save = Speichern
    .w-answered-by = Geantwortet hat { $model }
    .w-usage = Verbrauch
    .w-turn-output = Ausgabe des Durchlaufs
    .w-switch-model = Modell wechseln
    .w-waiting-for-your-answer = Wartet auf deine Antwort
    .w-is-still-working = { $model_name } arbeitet noch…
    .w-thinking = Denkt nach… ({ $model_name })
    .w-thinking-2 = Denkt nach…
    .w-this-reply-was-stopped-before-finishing = Diese Antwort wurde vor dem Abschluss angehalten.
    .w-the-assistant-couldn-t-finish-this = Der Assistent konnte diese Antwort nicht abschließen.
    .w-retry = Erneut versuchen
    .w-no-ai-model-is-connected = Kein KI-Modell verbunden
    .w-connect-or-enable-a-model-provider = Verbinde oder aktiviere einen Modellanbieter, damit der Assistent antworten kann.
    .w-no-response-arrived-yet = Noch keine Antwort eingetroffen
    .w-your-message-is-in-the-chat = Deine Nachricht steht im Chat. Bei einem erneuten Versuch wird sie noch einmal gesendet.
    .w-dismiss = Schließen
    .w-this-chat-is-archived-restore-it = Dieser Chat ist archiviert. Stelle ihn wieder her, um weiterzuschreiben.
    .w-is-paused-and-will-not-answer = { $name } ist pausiert und beantwortet keine neuen Nachrichten.
    .w-resume = Fortsetzen
    .w-ask-your-assistant = Frag deinen Assistenten
    .w-chat-title = Titel des Chats
    .w-what-can-i-do-for-you = Was kann ich für dich tun?
    .w-review-a-setup-request-or-send = Prüfe den Einrichtungsauftrag oder stell deinem Assistenten eine Frage.
    .w-ask-a-question-draft-a-note = Stell eine Frage, entwirf eine Notiz, ordne Aufgaben oder delegiere Arbeit an einen Unterassistenten.
    .w-review = „{ $task }“ prüfen
    .w-plan-my-tilo-setup = Meine Tilo-Einrichtung planen
    .w-how-do-my-devices-stay-in = Wie bleiben meine Geräte synchron?
    .w-who-can-see-the-files-i = Wer kann die Dateien sehen, die ich übertrage?
    .w-how-do-i-connect-my-email = Wie verbinde ich mein E-Mail-Konto?
    .w-ready-to-hand-over-from-to = Bereit für die Übergabe von { $prev_label } an { $next_label }
    .w-up-next = Als Nächstes
    .w-agents = Agenten
    .w-sub-agent = Unterassistent
    .w-delegate = Delegieren
    .w-no-active-sub-agents-delegate-background = Keine aktiven Unterassistenten. Delegiere jederzeit Hintergrundarbeit.
    .w-all = Alle
    .w-assign-a-task = Aufgabe zuweisen…
    .w-no-open-tasks-in-this-workspace = Keine offenen Aufgaben in diesem Arbeitsbereich.
    .w-tasks = Aufgaben
    .w-recent-activity = Letzte Aktivitäten
    .w-catch-me-up-on = Bring mich zu { $title } auf den neuesten Stand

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

d-72nywlxm = Änderungen
    .w-undo = Rückgängig
    .w-workspace-updated = Arbeitsbereich aktualisiert
    .w-workspace-changes = { $edited_count } Änderungen im Arbeitsbereich
    .w-1-workspace-change = 1 Änderung im Arbeitsbereich

d-yepoa7rt = Modell-Untertitel
    .w-vision = Bildverständnis
    .w-reasoning = Denktiefe

d-7l6dljrc = Hauptchat

d-t7yt7tok = Unterassistenten

d-x4izyrux = Unterassistenten starten

d-obsutrni = Fähigkeiten

d-yw4e36n3 = Übersicht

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
    .w-your-assistant-isn-t-set-up = Dein Assistent ist noch nicht eingerichtet
    .w-your-assistant-is-unavailable = Dein Assistent ist nicht verfügbar
    .w-that-chat-doesn-t-belong-to = Dieser Chat gehört nicht zu deiner Unterhaltung mit dem Assistenten

d-wzhv32d6 = Im Chat fragen

d-b7madbju-thread = Chat

d-b7madbju-body = Nachricht

d-b7madbju-reply_to = Antwort auf

d-b7madbju-from_draft = Aus Entwurf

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
    .w-providers = Anbieter
    .w-not-connected = Nicht verbunden
    .w-enable = { $name } aktivieren
    .w-manage = { $name } verwalten
    .w-set-api-key = API-Schlüssel eingeben
    .w-refresh-models = Modelle aktualisieren
    .w-remove = Entfernen
    .w-your-api-key = Dein API-Schlüssel für { $name }
    .w-save-key = Schlüssel speichern
    .w-enter-an-api-key-first = Gib zuerst einen API-Schlüssel ein
    .w-cancel = Abbrechen
    .w-set-api-key-for = API-Schlüssel für { $name } eingeben
    .w-connect-a-provider = Anbieter verbinden
    .w-sign-in-didn-t-finish-try = Die Anmeldung wurde nicht abgeschlossen. Versuche es erneut.
    .w-enter-this-code-on-the-sign = Gib diesen Code auf der Anmeldeseite ein:
    .w-copy-code = Code kopieren
    .w-open-sign-in-page = Anmeldeseite öffnen
    .w-use-this-key = Diesen Schlüssel verwenden
    .w-choose-another-way = Anders einrichten
    .w-continue-with-chatgpt = Mit ChatGPT fortfahren
    .w-github-copilot = GitHub Copilot
    .w-sign-in = Anmelden
    .w-claude = Claude
    .w-api-key = API-Schlüssel
    .w-gemini = Gemini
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

d-bvxibvgk = Nachrichtenaktionen
    .w-reply = Antworten
    .w-fork-from-here = Ab hier verzweigen
    .w-edit-message = Nachricht bearbeiten
    .w-regenerate = Neu generieren
