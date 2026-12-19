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
    .w-couldn-t-load-workspace-members = Mitglieder des Arbeitsbereichs konnten nicht geladen werden
    .w-connect = { $name } verbinden
    .w-paste-your-api-key-to-continue = Füge deinen API-Schlüssel ein, um fortzufahren.
    .w-finish-signing-in = Anmeldung abschließen
    .w-copy-code = Code kopieren
    .w-waiting-for-sign-in-to-complete = Warten auf Abschluss der Anmeldung…
    .w-assistant = Assistent
    .w-the-workspace-s-agents-could-not = Die Agenten des Arbeitsbereichs konnten nicht gelesen werden
    .w-is-unavailable = { $name } ist nicht verfügbar
    .w-connect-your-assistant = Verbinde deinen Assistenten
    .w-use-an-account-or-an-api = Verwende ein Konto oder einen API-Schlüssel.
    .w-open-sign-in-page = Anmeldeseite öffnen
    .w-enter-this-code-on-the-sign = Gib diesen Code auf der Anmeldeseite ein:
    .w-i-ve-signed-in = Ich bin angemeldet
    .w-cancel = Abbrechen
    .w-your-api-key = Dein API-Schlüssel für { $name }
    .w-enter-an-api-key-first = Gib zuerst einen API-Schlüssel ein
    .w-use-this-key = Diesen Schlüssel verwenden
    .w-choose-another-way = Anders einrichten
    .w-chatgpt = ChatGPT
    .w-sign-in = Anmelden
    .w-github-copilot = GitHub Copilot
    .w-claude = Claude
    .w-api-key = API-Schlüssel
    .w-gemini = Gemini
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
    .w-attach = Anhängen
    .w-chat-actions = Chat-Aktionen
    .w-export-markdown = Als Markdown exportieren
    .w-assigned-work = Zugewiesene Aufgaben
    .w-ask-a-question = Frage stellen
    .w-main-chat = Hauptchat
    .w-sub-agents = Unterassistenten
    .w-start-a-sub-agent = Unterassistenten starten
    .w-skills = Fähigkeiten
    .w-supervision = Übersicht
    .w-assistant = Assistent
    .w-paused = Pausiert
    .w-all-sub-agents = Alle Unterassistenten
    .w-manage = Verwalten
    .w-needs-you = Wartet auf dich ({ $waiting })
    .w-working-2 = In Arbeit ({ $working })
    .w-history = Verlauf
    .w-job-actions = Auftragsaktionen
    .w-close-reply = Antwort schließen
    .w-reply-sent = Antwort gesendet
    .w-show-older-jobs = Ältere Aufträge anzeigen
    .w-no-sub-agents-yet = Noch keine Unterassistenten
    .w-start-a-sub-agent-to-delegate = Starte einen Unterassistenten, um Recherchen, Änderungen oder Hintergrundaufgaben auszulagern, ohne den Hauptchat zu verlassen.
    .w-stop = Anhalten
    .w-say-what-the-job-is-first = Zuerst beschreiben, was erledigt werden soll
    .w-will-report-progress-in-this-conversation = { $name } berichtet in dieser Unterhaltung über den Fortschritt.
    .w-describe-the-task = Aufgabe beschreiben
    .w-start = Starten
    .w-cancel = Abbrechen
    .w-all-skills = Alle Fähigkeiten
    .w-active = { $count } aktiv
    .w-skills-define-repeatable-workflows-output-formats = Fähigkeiten beschreiben wiederkehrende Abläufe, Ausgabeformate und bevorzugte Modelle für deinen Assistenten und seine Unterassistenten.
    .w-active-2 = Aktiv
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
    .w-review-a-setup-request-or-send = Prüfe den Einrichtungsauftrag oder stell deinem Assistenten eine Frage.
    .w-plan-my-tilo-setup = Meine Tilo-Einrichtung planen
    .w-how-do-my-devices-stay-in = Wie bleiben meine Geräte synchron?
    .w-who-can-see-the-files-i = Wer kann die Dateien sehen, die ich übertrage?
    .w-how-do-i-connect-my-email = Wie verbinde ich mein E-Mail-Konto?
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
    .w-ready-to-hand-over-from-to = Bereit für die Übergabe von { $prev_label } an { $next_label }
    .w-pinned = Angepinnt
    .w-edit-message = Nachricht bearbeiten
    .w-usage = Verbrauch
    .w-answered-by = Geantwortet hat { $model }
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
    .w-review = „{ $task }“ prüfen
    .w-catch-me-up-on = Bring mich zu { $title } auf den neuesten Stand
    .w-use-the-skill = Nutze die Fähigkeit { $name }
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
    .w-your-message-is-in-the-chat = Deine Nachricht steht im Chat. Bei einem erneuten Versuch wird sie noch einmal gesendet.
    .w-dismiss = Schließen
    .w-turn-output = Ausgabe des Durchlaufs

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

d-zdupooaz = Einrichten
    .w-models-api-keys = Modelle und API-Schlüssel
    .w-your-assistant-is-almost-ready = Dein Assistent ist fast bereit
    .w-your-workspace-has-a-model-to = Dein Arbeitsbereich hat ein Modell, das antworten kann.
    .w-set-up-the-assistant = Assistenten einrichten
    .w-your-assistant-isn-t-set-up = Dein Assistent ist nicht eingerichtet
    .w-try-again = Erneut versuchen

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
    .w-connect = { $name } verbinden
    .w-paste-your-api-key-to-continue = Füge deinen API-Schlüssel ein, um fortzufahren.
    .w-finish-signing-in = Anmeldung abschließen
    .w-connect-your-assistant = Verbinde deinen Assistenten
    .w-use-an-account-or-an-api = Verwende ein Konto oder einen API-Schlüssel.
    .w-open-sign-in-page = Anmeldeseite öffnen
    .w-enter-this-code-on-the-sign = Gib diesen Code auf der Anmeldeseite ein:
    .w-i-ve-signed-in = Ich bin angemeldet
    .w-cancel = Abbrechen
    .w-your-api-key = Dein API-Schlüssel für { $name }
    .w-use-this-key = Diesen Schlüssel verwenden
    .w-choose-another-way = Anders einrichten
    .w-chatgpt = ChatGPT
    .w-sign-in = Anmelden
    .w-github-copilot = GitHub Copilot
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
