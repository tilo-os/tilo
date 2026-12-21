# Aufgaben auf Deutsch. Keys are the declarations' stable ids (app.ids); the source's words are written from the package's sources.

d-so-tilo-tasks = Aufgaben

d-so-tilo-tasks-tagline = Aufgaben des Arbeitsbereichs, als Liste und als Board

d-so-tilo-tasks-keywords = aufgaben, tickets, problemverfolgung, kanban, board, to-do, aufgabenliste, projekte, agentenaufgaben

d-snj4onfb = Person
    .doc = Jemand, der an einem Projekt beteiligt ist, mit der Rolle dort: wem eine Aufgabe gegeben werden kann, ohne ihn erneut einzutippen.
    .noun = { $count ->
        [one] Person
       *[other] Personen
    }

d-ktw2jimm = Name

d-hgptkohm = Rolle

d-bfqi332m = Projekt
    .doc = Ein Projekt: Aufgaben, die auf ein Ergebnis hinarbeiten.
    .noun = { $count ->
        [one] Projekt
       *[other] Projekte
    }

d-sgnau7vd = Name

d-rsoasw3n = Art

d-c5pgzhqt = Notizen
    .doc = Wofür es da ist, und alles, was sich darüber zu merken lohnt.

d-mboq6kfe = Personen

d-bfqi332m-filter-kind = Art

d-7jh5u6dc = Wartezeit
    .doc = Worauf eine Aufgabe wartet, in wenigen Worten.
    .noun = { $count ->
        [one] Wartezeit
       *[other] Wartezeiten
    }

d-4fz6j3rg = Art

d-4ijm32x7 = Was
    .doc = Worauf gewartet wird: eine Antwort, ein Zeitpunkt, eine Ressource, die Teile.

d-dy6nui5s = Bis
    .doc = Der späteste Zeitpunkt, an dem das Warten endet, ob das Erwartete kam oder nicht.

d-osxm3ega = Ereignis
    .doc = Die Automatisierung, die das Warten vorzeitig beendet, nach ihrer Kennung.

d-7jh5u6dc-filter-kind = Art

d-7jh5u6dc-filter-until = Bis

d-p634b5uh = Angehalten
    .doc = Warum die Arbeit an einer Aufgabe aufhörte.
    .noun = { $count ->
        [one] angehalten
       *[other] angehalten
    }

d-ps5lbw2w = Grund

d-5yqkyqzr = Worte
    .doc = Die schlichte Zeile, die ihre Person liest.

d-kdugvhf2 = Um

d-p634b5uh-filter-why = Grund

d-p634b5uh-filter-at = Um

d-3bdn2bkx = Fortgesetzt
    .doc = Worauf die Arbeit an einer Aufgabe wartete und was sie weitermachen ließ.
    .noun = { $count ->
        [one] fortgesetzt
       *[other] fortgesetzt
    }

d-66a5tqcs = Ursache

d-ys7neba6 = Um

d-3bdn2bkx-filter-at = Um

d-7kbdf33s = Übergabe
    .doc = Die für diese Aufgabe ausdrücklich freigegebenen Inhalte.
    .noun = { $count ->
        [one] Übergabe
       *[other] Übergaben
    }

d-ii265vy5 = Auftrag erteilt von

d-cuexsqf5 = Vorbereitet für
    .doc = Für wen der Assistent den ersten Entwurf erstellt hat.

d-ihv5k52n = Kennung der Anfrage
    .doc = Die Kennung für einen erneuten Versuch gilt nur für diesen Auftraggeber in diesem Arbeitsbereich.

d-ekvm2bym = Zweitmeinung zu
    .doc = Der Bezug zur ursprünglichen Aufgabe bleibt erhalten, auch wenn sich die Gliederung ändert.

d-2pdth5m3 = Ziel
    .doc = Das ursprüngliche Ziel und der Empfänger bleiben erhalten, auch wenn die Aufgabe umbenannt oder neu zugewiesen wird.

d-nfbaycrr = Empfänger

d-ma4sjhf3 = Quelle

d-qrkx35xn = Quellversion

d-m2aa6umo = Stelle in der Quelle

d-bx73bunb = Gespeicherte Auswahl

d-yoyuje6k = Unabhängig
    .doc = Beim Erstellen eines Entwurfs kann der Agent weder Werkzeuge verwenden noch das Original ändern.

d-aiowjcey = Sekunden
    .doc = Wie viel Zeit für den ersten Durchlauf vorgesehen war.

d-7kbdf33s-filter-requester = Auftrag erteilt von

d-7kbdf33s-filter-prepared_for = Vorbereitet für

d-7kbdf33s-filter-recipient = Empfänger

d-7kbdf33s-filter-independent = Unabhängig

d-7kbdf33s-filter-seconds = Sekunden

d-t3be62cr = Abgelehnter Auftrag
    .doc = Zwischen Zuweisung und Annahme wurde ein Limit gesenkt.
    .noun = { $count ->
        [one] Abgelehnter Auftrag
       *[other] Abgelehnte Aufträge
    }

d-sxwqhe7b = Grund der Ablehnung

d-3gcx6e5j = Auftragsgrundlage
    .doc = Was der Agent bei der Übernahme des Auftrags benötigt.
    .noun = { $count ->
        [one] Auftragsgrundlage
       *[other] Auftragsgrundlagen
    }

d-drlioy5v = Titel

d-gjwj3eau = Notizen

d-36pvgd3p = Arbeit

d-kq2uuru2 = Übergabe

d-q3kjdtpf = Beantwortete Rückfragen

d-4utv4zy6 = Persönlich

d-wyffoxzg = Bisheriger Entwurf

d-3gcx6e5j-filter-work = Arbeit

d-3gcx6e5j-filter-handoff = Übergabe

d-3gcx6e5j-filter-personal = Persönlich

d-3gcx6e5j-filter-previous = Bisheriger Entwurf

d-oikimssw = Rückfrage
    .doc = Bei späteren Durchläufen erhält der Agent nur beantwortete Rückfragen aus seinem eigenen Auftrag.
    .noun = { $count ->
        [one] Rückfrage
       *[other] Rückfragen
    }

d-23uqwx23 = Frage

d-kz3n45en = Antwort

d-ldcbucla = Bearbeitungsstand
    .doc = Du kannst die Aufgabe unabhängig von der aktuellen Unterhaltung wieder öffnen, ohne sie zu übernehmen oder die Inhalte erneut zu senden.
    .noun = { $count ->
        [one] Bearbeitungsstand
       *[other] Bearbeitungsstände
    }

d-ujfr4c4l = Aufgabe

d-frhebpch = Quelle

d-suziljve = Quellversion

d-h7amjxrz = Stelle in der Quelle

d-lkrhph3t = Status

d-ja7yokn2 = Kennung der Zuweisung

d-r4qypcqw = Durchlauf

d-bllgbuj7 = Zuständiger Agent

d-yfvlv6z6 = Unabhängig
    .doc = Nur solange der Auftrag unabhängig ist, darf die App anbieten, ihn ohne Werkzeuge fortzusetzen.

d-kophdbyx = Frage

d-kfniimfi = Ergebnis

d-x2ba3ox5 = Angehalten

d-btkdu5tv = Arbeitszeit in ms

d-dujimshl = Zeitlimit in ms

d-spvjza7p = Benötigt mehr Zeit

d-ldcbucla-filter-worker = Zuständiger Agent

d-ldcbucla-filter-independent = Unabhängig

d-ldcbucla-filter-worked_ms = Arbeitszeit in ms

d-ldcbucla-filter-limit_ms = Zeitlimit in ms

d-ldcbucla-filter-needs_time = Benötigt mehr Zeit

d-bxrhyupq = Versuch
    .doc = Hält fest, welcher Agent den Auftrag übernommen hat und wie der Versuch ausgegangen ist.
    .noun = { $count ->
        [one] Versuch
       *[other] Versuche
    }

d-6vs2nddf = Kennung der Zuweisung

d-w2lh4vl4 = Durchlauf

d-2sjgufvo = Zuständiger Agent

d-hvjjdd43 = Angenommen am

d-dawisgau = Frühere Quellversion
    .doc = Die ursprünglichen Angaben bleiben auch bei späteren Änderungen an der Übergabe erhalten.

d-tjkvv22s = Früheres Ziel

d-epd32e3d = Frühere Auswahl

d-7g5fn65m = Beendet am

d-vam62kw6 = Ergebnis

d-hylwf7kb = Frage

d-cwircppm = Antwort

d-5mxw2hik = Beantwortet von

d-tb25lw6x = Angehalten

d-ludqrngu = Ausgegeben in Millionstel

d-vxmadowt = Arbeitszeit in ms

d-blpuqu7r = Gemeldete Token
    .doc = Bleibt leer, wenn der Modellanbieter keinen Verbrauch angegeben hat.

d-bxrhyupq-filter-worker = Zuständiger Agent

d-bxrhyupq-filter-accepted = Angenommen am

d-bxrhyupq-filter-finished = Beendet am

d-bxrhyupq-filter-answered_by = Beantwortet von

d-bxrhyupq-filter-stopped = Angehalten

d-bxrhyupq-filter-spent_micros = Ausgegeben in Millionstel

d-bxrhyupq-filter-worked_ms = Arbeitszeit in ms

d-bxrhyupq-filter-reported_tokens = Gemeldete Token

d-pwfklw2l = Arbeit
    .doc = Was eine Aufgabe behält, während ein Agent über viele Sitzungen an ihr arbeitet: wo ihr Arbeitsmaterial liegt, worauf sie wartet, was sie kosten darf und wie lange gearbeitet wurde.
    .noun = { $count ->
        [one] Arbeit
       *[other] Arbeiten
    }

d-finhtl5k = Ordner
    .doc = Der Ordner des Arbeitsbereichs, in dem ihr Material liegt, nach seiner Adresse.

d-ckijp22f = Notiz
    .doc = Die Notiz, die ihre Sitzungen schreiben, nach ihrer Adresse.

d-3hituttb = Wartephasen
    .doc = Worauf sie wartet: nichts, solange sie auf nichts wartet.

d-fxyk36kk = Bis
    .doc = Der späteste Zeitpunkt, an dem ihr letztes Warten endet.

d-pcmbdaod = Seit
    .doc = Wann das Warten begann.

d-lkkui5te = Budget in Millionstel
    .doc = Was sie ausgeben darf, in einem Millionstel des Geldes des Arbeitsbereichs; nichts für kein Limit.

d-o5tuxt2b = Budget in ms
    .doc = Wie lange sie arbeiten darf, in Millisekunden; nichts für kein Limit.

d-byxiukp2 = Budget für
    .doc = Wessen Budget die Limits belasten.

d-4c4aw4xd = Ausgegeben in Millionstel
    .doc = Was ihre Sitzungen ausgegeben haben, in einem Millionstel des Geldes des Arbeitsbereichs.

d-virxpj23 = Gearbeitet in ms
    .doc = Wie lange ihre Sitzungen gearbeitet haben, in Millisekunden.

d-hztvc5dj = Sitzungen
    .doc = Wie viele Sitzungen an ihr gearbeitet haben.

d-nuikd6fz = Sitzung seit
    .doc = Wann die Sitzung begann, die jetzt an ihr arbeitet.

d-qublsm3d = Verloren
    .doc = Wie viele Sitzungen endeten, ohne fertig zu werden.

d-nax7z7kw = Angehalten
    .doc = Warum ihre Arbeit aufhörte, mit den Worten, die es sagten.

d-55waklcc = Fortgesetzt
    .doc = Was sie nach einem Warten weitermachen ließ.

d-huwemkpv = Teile gleichzeitig
    .doc = Wie viele ihrer Teile gleichzeitig in Arbeit sein dürfen.

d-pwfklw2l-filter-until = Bis

d-pwfklw2l-filter-since = Seit

d-pwfklw2l-filter-budget_micros = Budget in Millionstel

d-pwfklw2l-filter-budget_ms = Budget in ms

d-pwfklw2l-filter-budget_by = Budget für

d-pwfklw2l-filter-spent_micros = Ausgegeben in Millionstel

d-pwfklw2l-filter-worked_ms = Gearbeitet in ms

d-pwfklw2l-filter-sessions = Sitzungen

d-pwfklw2l-filter-session_since = Sitzung seit

d-pwfklw2l-filter-lost = Verloren

d-pwfklw2l-filter-stopped = Angehalten

d-pwfklw2l-filter-resumed = Fortgesetzt

d-pwfklw2l-filter-pieces_at_once = Teile gleichzeitig

d-2nkvzgb3 = Herkunft
    .doc = Wo es zuerst geschrieben wurde, als es aus einem anderen Tracker oder Dienst hierher kam: die Person dort, der Dienst, wo es dort steht und seine Referenz, damit eine Aufgabe oder ein Thread von anderswo sagt, woher er oder sie kam.
    .noun = { $count ->
        [one] Herkunft
       *[other] Herkünfte
    }

d-3saq3nij = Autor
    .doc = Wer es dort schrieb, unter dem Namen von dort.

d-duzjakqx = Kürzel
    .doc = Der Name, unter dem die Person dort bekannt war, wenn er abweicht.

d-g6jrgwt6 = Quelle
    .doc = Der Dienst, aus dem es kam.

d-gncjc3dz = Adresse
    .doc = Wo es dort zu lesen ist.

d-qg5qvqsi = Referenz
    .doc = Seine Referenz dort, etwa seine Nummer.

d-xuslp5pg = Erstellt
    .doc = Wann es dort zuerst geschrieben wurde.

d-no47vg4q = Aktualisiert
    .doc = Wann es sich dort zuletzt änderte.

d-2nkvzgb3-filter-created = Erstellt

d-2nkvzgb3-filter-updated = Aktualisiert

d-75ojxgs3 = Aufgabe
    .doc = Etwas zu tun: was, bis wann, von wem und in welchem Projekt.
    .noun = { $count ->
        [one] Aufgabe
       *[other] Aufgaben
    }

d-2y3yxgz4 = Nummer
    .doc = Ihre Nummer im Arbeitsbereich (`#12`), einmal vergeben, wenn sie entsteht.

d-oidkt4g5 = Titel

d-ftjnco6i = Notizen

d-2xssorsk = Status

d-fgvmlm5n = Erledigt
    .doc = Ob sie erledigt ist, was ihr Status sagt: das Kästchen einer Zeile ändert ein Merkzeichen, also steht das Merkzeichen, das der Status meint, daneben, und jede Aktion, die den Status schreibt, schreibt es mit.

d-g6kykjp2 = Fällig
    .doc = Der Tag, bis zu dem sie fällig ist, falls es einen gibt.

d-qadph346 = Um
    .doc = Der Zeitpunkt an diesem Tag, zu dem sie fällig ist, falls sie einen hat.

d-aeilucpg = Erinnern
    .doc = Wann wer sie erledigt an ihren Zeitpunkt erinnert wird, falls eine Erinnerung gesetzt ist.

d-2eyau2d6 = Zuständig
    .doc = Wer sie erledigt.

d-ptyivutv = Zugewiesen von
    .doc = Wer sie dem Agenten gab, der sie hat.

d-r5bd6ss3 = Zugewiesen am
    .doc = Wann sie diesem Agenten gegeben wurde.

d-cxs2orpp = Kennung der Zuweisung
    .doc = Die Kennung ändert sich nur, wenn ein Agent einen Auftrag erhält oder ihn fortsetzen soll.

d-4z35u4ka = Nach dem Durchlauf fortsetzen
    .doc = Die Wartezeit endete, bevor der Agent den Verbrauch melden konnte.

d-tj32pwsz = Etiketten
    .doc = Die Wörter, nach denen Menschen sie über Projekte hinweg sortieren, etwa "Bug" oder "Besorgung".

d-fbioszhs = Projekt
    .doc = Das Projekt, zu dem sie gehört; keines, solange sie im Eingang wartet.

d-4sriymst = Priorität

d-nc5peol7 = Schätzung
    .doc = Wie viel Arbeit sie ist, in Punkten.

d-3pf74ifm = Übergeordnet
    .doc = Die Aufgabe, deren Teilaufgabe sie ist, beliebig tief; keine für eine eigene Aufgabe.

d-zjuuqsza = Anhänge
    .doc = Daran angehängte Dateien.

d-sqy7cbtd = Herkunft
    .doc = Wo es zuerst geschrieben wurde, als es aus einem anderen Tracker hierher kam.

d-o6ijslz7 = Adresse
    .doc = Die Seite, auf der es anderswo gelesen wird.

d-3uvt7tnr = Arbeit
    .doc = Was sie behält, während ein Agent an ihr arbeitet.

d-f6xwklxu = Übergabe
    .doc = Die vom Auftraggeber ausdrücklich für diese Aufgabe ausgewählten Inhalte.

d-lcblrrgo = Versuche
    .doc = Wer den Auftrag jeweils übernommen hat und mit welchem Ergebnis.

d-uxlestrl = Wartet auf
    .doc = Die Wartezeit mit der frühesten Frist. Gibt es keine Frist, gilt die erste offene Wartezeit.

d-m6raucmj = Wartet höchstens bis
    .doc = Beim Ablauf der ersten Frist wird die Aufgabe erneut geprüft.

d-vtgi2fsa = Warten endet mit
    .doc = Die Automatisierung, die ihr Warten vorzeitig beendet, wenn eine es tut.

d-75ojxgs3-filter-tasks = Aufgaben

d-75ojxgs3-filter-inbox = Eingang

d-75ojxgs3-filter-today = Heute

d-75ojxgs3-filter-upcoming = Anstehend

d-75ojxgs3-filter-todos = Zu erledigen

d-75ojxgs3-filter-done = Erledigt

d-75ojxgs3-filter-assigned_to_me = Mir zugewiesen

d-75ojxgs3-filter-nobody_yet = Noch niemand

d-75ojxgs3-filter-agent_work = Agentenarbeit

d-75ojxgs3-filter-waiting = Wartend

d-75ojxgs3-filter-due = Fällig

d-75ojxgs3-filter-project = Projekt

d-75ojxgs3-filter-priority = Priorität

d-75ojxgs3-filter-parent = Übergeordnet

d-75ojxgs3-filter-labels = Etiketten

d-75ojxgs3-filter-status = Status

d-75ojxgs3-filter-assignee = Zuständig

d-fjqi4yze = Aufgaben
    .doc = Die Aufgaben und Projekte des Arbeitsbereichs.
    .noun = { $count ->
        [one] Aufgabe
       *[other] Aufgaben
    }

d-lg5gedbh = Einträge
    .doc = Jede Aufgabe, in der Reihenfolge, in die Menschen sie gebracht haben.

d-mdhllpbo = Projekte

d-c7peh6l3 = Herkünfte
    .doc = Wo die Aufgaben und Threads hier zuerst geschrieben wurden: eine je Ort, aus dem sie kamen.

d-auinwnh3 = Nummernstand
    .doc = Die höchste bisher vergebene Nummer: die nächste Aufgabe bekommt die nächste.

d-fjqi4yze-filter-numbers = Nummernstand

d-r4rvympa = Letzter Auftrag
    .doc = Du findest deine letzten Aufträge auch über einen Kurzbefehl oder auf einem zweiten Gerät, selbst wenn der ursprüngliche Editor geschlossen ist.
    .noun = { $count ->
        [one] Letzter Auftrag
       *[other] Letzte Aufträge
    }

d-drrr2wuk = Aufgabe

d-djx44icc = Quelle

d-vhi4ag5l = Quellversion

d-eyce24ff = Stelle in der Quelle

d-wch757wm = Status

d-eny4whs4 = Zweitmeinung zu

d-q6rs4dka = Priorität
    .doc = Wie wichtig eine Aufgabe ist, das Dringendste zuletzt.

d-itg256eu = Keine Priorität

d-mq2uqfpl = Niedrig

d-iubwjt4e = Mittel

d-clxahlh2 = Hoch

d-d6avlyc5 = Dringend

d-lst5n5qw = Status
    .doc = Wo eine Aufgabe in ihrer Arbeit steht: die Spalten eines Boards, fest, damit jede Aufgabe des Arbeitsbereichs an derselben Stelle derselben Spalte steht.

d-gifhllm2 = Backlog

d-ecladcck = Zu tun

d-743ubdnw = In Arbeit

d-uoo2c3nt = In Prüfung

d-s2aii2do = Erledigt

d-m3y6yj4c = Abgebrochen

d-bknmpaiw = Art
    .doc = Welche Art Projekt das ist.

d-y4ia6lqx = Projekt

d-erfezq3t = Bereich

d-i4njiseg = Budget für
    .doc = Wessen Budget die Arbeit einer Aufgabe ausgibt.

d-k2qa6dfv = Die eigene Person

d-x5hbaxqb = Der Agent

d-awbl26xb = Art des Wartens
    .doc = Worauf ein Warten wartet: die Arten, die eine Sitzung eines Agenten unterscheidet.

d-gmuoiqeq = Ein Zeitpunkt

d-ce3ohtpj = Eine Antwort

d-wfyj2bwt = Eine Änderung

d-bv56uipx = Eine Antwort der Person

d-37r6d2ov = Antworten

d-xmhsnlsk = Die Teile

d-vcxpkpb6 = Grund des Anhaltens
    .doc = Warum die Arbeit an einer Aufgabe aufhörte.

d-zpiqqdxk = Fehlgeschlagen

d-rvil2upx = Kein Geld mehr

d-3xiu65sl = Keine Zeit mehr

d-jipsu7zw = Unterbrochen

d-odjzaby6 = Von einer Person gestoppt

d-tvyuu4sn = Über Vorschlag entscheiden
    .doc = Du kannst nur über die ursprünglich vorgeschlagene Aufgabe entscheiden, solange noch niemand damit begonnen hat.
    .w-the-proposal-came-from-another-agent = Der Vorschlag stammt von einem anderen Agenten
    .w-only-a-person-can-accept-a = Nur eine Person kann einen Vorschlag annehmen
    .w-the-proposed-task-has-changed = Die vorgeschlagene Aufgabe hat sich geändert
    .w-the-task-has-already-been-assigned = Die Aufgabe wurde bereits zugewiesen
    .w-this-task-is-no-longer-waiting = Für diese Aufgabe steht keine Entscheidung mehr aus

d-tvyuu4sn-proposer = Vorgeschlagen von

d-tvyuu4sn-title = Titel

d-tvyuu4sn-notes = Notizen

d-tvyuu4sn-accept = Annehmen

d-rrftybjk = Auftrag erteilen
    .doc = Übergibt die ausgewählten Inhalte zusammen mit dem Auftrag.
    .w-identify-the-submission = Gib eine Kennung für die Anfrage an
    .w-use-a-time-limit-of-at = Lege ein Zeitlimit von höchstens einem Tag fest
    .w-prepare-a-private-draft-within-ten = Erstelle innerhalb von zehn Minuten einen privaten Entwurf
    .w-this-submission-already-identifies-different-work = Diese Kennung gehört bereits zu einem anderen Auftrag

d-rrftybjk-submission = Kennung der Anfrage

d-rrftybjk-who = Wer

d-rrftybjk-source = Quelle

d-rrftybjk-revision = Quellversion

d-rrftybjk-snapshot = Gespeicherte Auswahl

d-rrftybjk-goal = Ziel

d-rrftybjk-anchor = Stelle in der Quelle

d-rrftybjk-independent = Unabhängig

d-rrftybjk-seconds = Sekunden

d-lxrfjr5q = Aufgabe übergeben
    .doc = Übergibt dem Agenten die bestehende Aufgabe und den ausgewählten Ausschnitt in seiner aktuellen Fassung.
    .w-the-task-already-has-work-or = Die Aufgabe ist bereits in Bearbeitung oder abgeschlossen
    .w-the-pieces-in-work-already-fill = Das Limit für gleichzeitig bearbeitete Teilaufgaben ist erreicht

d-lxrfjr5q-who = Wer

d-lxrfjr5q-source = Quelle

d-lxrfjr5q-revision = Quellversion

d-lxrfjr5q-snapshot = Gespeicherte Auswahl

d-lxrfjr5q-anchor = Stelle in der Quelle

d-lxrfjr5q-independent = Unabhängig

d-np5byol3 = Zweitmeinung einholen
    .doc = Lässt dieselben Inhalte unabhängig beurteilen.
    .w-this-task-is-closed = Diese Aufgabe ist abgeschlossen
    .w-choose-a-reviewer-in-this-workspace = Wähle für die Zweitmeinung einen Agenten aus diesem Arbeitsbereich
    .w-give-the-reviewer-a-question-of = Stelle dem Agenten eine Frage mit höchstens 2.048 Zeichen
    .w-this-task-has-no-frozen-input = Für diese Aufgabe ist keine Auswahl gespeichert
    .w-only-the-requester-or-assigned-worker = Nur der Auftraggeber oder der zuständige Agent kann eine Zweitmeinung einholen
    .w-identify-the-review-submission = Gib eine Kennung für die Zweitmeinung an
    .w-this-submission-already-identifies-a-different = Diese Kennung gehört bereits zu einer anderen Zweitmeinung
    .w-the-pieces-in-work-already-fill = Das Limit für gleichzeitig bearbeitete Teilaufgaben ist erreicht

d-np5byol3-who = Wer

d-np5byol3-question = Frage

d-np5byol3-submission = Kennung der Anfrage

d-4xcxffgk = Auftrag übernehmen
    .doc = Mit der Übernahme des Auftrags erhält der Agent die ausgewählten Inhalte.
    .w-this-assignment-belongs-to-a-different = Dieser Auftrag ist einem anderen Agenten zugewiesen
    .w-this-assignment-has-changed = Dieser Auftrag hat sich geändert
    .w-name-the-invocation = Gib die Kennung des Durchlaufs an
    .w-this-task-is-waiting-or-stopped = Diese Aufgabe wartet oder wurde angehalten
    .w-this-invocation-has-already-taken-the = Der Auftrag wurde in diesem Durchlauf bereits übernommen
    .w-this-assignment-has-already-been-taken = Der Auftrag wurde bereits übernommen
    .w-it-is-done-already = Die Aufgabe ist bereits erledigt

d-4xcxffgk-generation = Kennung der Zuweisung

d-4xcxffgk-run = Durchlauf

d-lnzrsehs = Auftrag neu starten
    .doc = Nach einer Unterbrechung kannst du einen neuen Durchlauf starten, ohne die Aufgabe neu zuzuweisen.
    .w-only-the-requester-can-restart-interrupted = Nur wer den Auftrag erteilt hat, kann die unterbrochene Arbeit neu starten
    .w-this-task-is-closed-or-waiting = Diese Aufgabe ist abgeschlossen oder wartet
    .w-only-extend-a-task-paused-at = Du kannst die Zeit nur verlängern, wenn die Aufgabe wegen Zeitablaufs angehalten wurde
    .w-raise-the-task-limit-before-resuming = Erhöhe das Limit der Aufgabe, um fortzufahren
    .w-this-assignment-has-changed = Dieser Auftrag hat sich geändert
    .w-this-invocation-is-no-longer-active = Dieser Durchlauf ist nicht mehr aktiv
    .w-explain-why-the-work-should-restart = Gib an, warum die Arbeit neu beginnen soll

d-lnzrsehs-generation = Kennung der Zuweisung

d-lnzrsehs-run = Durchlauf

d-lnzrsehs-cause = Grund

d-lnzrsehs-extra_seconds = Zusätzliche Sekunden

d-gziwyibi = Auftrag abschließen
    .doc = Hält das Ergebnis des Agenten für diesen Versuch fest.
    .w-this-assignment-belongs-to-a-different = Dieser Auftrag ist einem anderen Agenten zugewiesen
    .w-this-assignment-has-changed = Dieser Auftrag hat sich geändert
    .w-this-work-has-already-stopped = Die Arbeit wurde bereits angehalten
    .w-this-invocation-is-no-longer-active = Dieser Durchlauf ist nicht mehr aktiv
    .w-this-invocation-has-already-ended = Dieser Durchlauf ist bereits beendet
    .w-usage-must-be-nonnegative = Die Verbrauchswerte dürfen nicht negativ sein
    .w-include-the-result-or-why-the = Gib das Ergebnis an oder erkläre, warum die Arbeit angehalten wurde
    .w-a-question-needs-an-active-independent = Rückfragen sind nur bei einem laufenden unabhängigen Auftrag möglich

d-gziwyibi-generation = Kennung der Zuweisung

d-gziwyibi-run = Durchlauf

d-gziwyibi-finding = Ergebnis

d-gziwyibi-clarification = Rückfrage

d-gziwyibi-stopped = Angehalten

d-gziwyibi-spent_micros = Ausgegeben in Millionstel

d-gziwyibi-worked_ms = Arbeitszeit in ms

d-gziwyibi-reported_tokens = Gemeldete Token

d-gziwyibi-missing_fact = Fehlende Angabe

d-npcauk7c = Letzte Aufträge
    .w-only-a-person-can-ask-for = Nur eine Person kann ihre letzten Aufträge abrufen
    .w-ask-for-one-to-fifty-references = Fordere 1 bis 50 Verweise an

d-npcauk7c-limit = Höchstzahl

d-npcauk7c-results_only = Nur Ergebnisse

d-jakyii46 = Bearbeitungsstand
    .doc = Liefert das Ergebnis in Kurzform mit der genauen Version der Quelle.
    .w-this-task-has-no-handoff = Für diese Aufgabe gibt es keine Übergabe

d-y2ji43ux = Rückfrage beantworten
    .doc = Die Antwort gilt der ausgewählten offenen Frage, unabhängig von der zuletzt geführten Unterhaltung.
    .w-only-the-requester-can-answer-this = Nur wer den Auftrag erteilt hat, kann diese Frage beantworten
    .w-this-question-no-longer-needs-an = Für diese Frage ist keine Antwort mehr nötig
    .w-give-an-answer-of-up-to = Antworte mit höchstens 4.096 Zeichen

d-y2ji43ux-generation = Kennung der Zuweisung

d-y2ji43ux-run = Durchlauf

d-y2ji43ux-answer = Antwort

d-73bpjtht = Auftrag fortsetzen
    .doc = Setzt die Arbeit an dem Entwurf fort, den du gelesen hast.
    .w-only-the-requester-can-continue-this = Nur wer den Auftrag erteilt hat, kann diesen Entwurf fortsetzen
    .w-this-draft-has-changed = Dieser Entwurf hat sich geändert
    .w-say-what-to-change-in-up = Beschreibe in höchstens 4.096 Zeichen, was sich ändern soll
    .w-raise-the-task-limit-before-resuming = Erhöhe das Limit der Aufgabe, um fortzufahren
    .w-the-pieces-in-work-already-fill = Das Limit für gleichzeitig bearbeitete Teilaufgaben ist erreicht

d-73bpjtht-generation = Kennung der Zuweisung

d-73bpjtht-run = Durchlauf

d-73bpjtht-instruction = Anweisung

d-jguge742 = Auftrag zurückziehen
    .doc = Die Quelle meldet, dass die Aufgabe erledigt ist.
    .w-only-the-assistant-that-started-this = Nur der Assistent, der den Entwurf begonnen hat, kann ihn zurückziehen
    .w-the-draft-belongs-to-another-observation = Der Entwurf beruht auf anderen Angaben

d-jguge742-submission = Kennung der Anfrage

d-jguge742-anchor = Stelle in der Quelle

d-jguge742-revision = Quellversion

d-qkzcy2ci = Auftrag zur Prüfung
    .doc = Der Assistent vergleicht neue Informationen mit der Auswahl, die er für seinen Entwurf oder eine noch offene Rückfrage verwendet hat.

d-qkzcy2ci-anchor = Stelle in der Quelle

d-qkzcy2ci-revision = Quellversion

d-qkzcy2ci-generation = Kennung der Zuweisung

d-qkzcy2ci-run = Durchlauf

d-dolcwp3x = Auftrag aktualisieren
    .doc = Der Assistent überarbeitet seinen Entwurf, wenn sich die Quelle ändert.
    .w-only-the-assistant-that-started-this = Nur der Assistent, der den Entwurf begonnen hat, kann ihn aktualisieren
    .w-this-draft-belongs-to-another-source = Dieser Entwurf gehört zu einer anderen Quelle
    .w-choose-a-valid-source-revision-goal = Gib eine gültige Quellversion, ein Ziel und eine Auswahl an
    .w-the-draft-has-moved-to-a = Der Entwurf bezieht sich inzwischen auf eine andere Quellversion
    .w-this-revision-already-identifies-different-material = Diese Quellversion gehört bereits zu anderen Inhalten

d-dolcwp3x-anchor = Stelle in der Quelle

d-dolcwp3x-previous_revision = Vorherige Quellversion

d-dolcwp3x-revision = Quellversion

d-dolcwp3x-snapshot = Gespeicherte Auswahl

d-dolcwp3x-goal = Ziel

d-dolcwp3x-question_generation = Kennung der Zuweisung mit Rückfrage

d-dolcwp3x-question_run = Durchlauf mit Rückfrage

d-rs3ubifz = Neue Aufgabe
    .doc = Legt eine Aufgabe an. Wenn du nur `title` angibst, werden Termine und Namen erkannt. Mit weiteren Argumenten bleibt der Titel unverändert. Bei der Eingabe in einer Liste oder nur mit `title` setzt „Vermieter anrufen am Freitag um 10 Uhr @Bo“ den Termin auf Freitag um zehn Uhr und weist die Aufgabe Bo zu, wenn der Name eindeutig ist. Auch `null` oder ein Standardwert zählt als weiteres Argument. Gib das Projekt mit `p`, den Status mit `status`, den Tag mit `due` (JJJJ-MM-TT) und den genauen Zeitpunkt mit `at` (RFC 3339 mit Zeitzone, sekundengenau) an.
    .w-is-not-in-this-workspace = { $value } ist nicht in diesem Arbeitsbereich

d-rs3ubifz-p = P

d-rs3ubifz-status = Status

d-rs3ubifz-due = Fällig

d-rs3ubifz-at = Wann

d-rs3ubifz-assignee = Zuständig

d-rs3ubifz-title = Titel

d-rs3ubifz-remind = Erinnern

d-2rpw5inw = Neue Aufgaben
    .doc = Fügt alle Aufgaben aus `titles` auf einmal hinzu, und jeden Baum aus `items` mit den Aufgaben unter ihm, als eine Änderung: keine entsteht, wenn eine nicht entstehen kann (ein leerer Titel), also ist die Sammlung eines Aufrufers ganz oder gar nicht. Jeder Teilschritt steht unter seiner Aufgabe, wie `add_subtask` einen hinstellt. Mit `done` sind sie schon erledigte Arbeit, festgehalten zum Aufbewahren: erledigt, wie Abhaken jede hinterlässt.
    .did = Aufgaben hinzugefügt
    .w-a-task-needs-a-title = Eine Aufgabe braucht einen Titel

d-2rpw5inw-titles = Titel

d-2rpw5inw-p = P

d-2rpw5inw-done = Erledigt

d-2rpw5inw-items = Aufgaben

d-7aqtgidv = Neue Aufgabe
    .doc = Eine Aufgabe, die mit den Aufgaben unter ihr in einem Aufruf entsteht: ein Stück Arbeit, aufgeschrieben mit ihren Teilschritten, wie `new_tasks` sie neben den Titeln nimmt, die es einzeln anlegt.
    .noun = { $count ->
        [one] neue Aufgabe
       *[other] neue Aufgaben
    }

d-purbhndj = Titel

d-2uqkhyar = Teilschritte

d-pw26boaw = Neuer Schritt
    .doc = Eine Aufgabe eines Baums, den `new_tasks` anlegt, und der Platz der Aufgabe, unter der sie steht, unter den Aufgaben des Baums: -1 ganz oben.
    .noun = { $count ->
        [one] neuer Schritt
       *[other] neue Schritte
    }

d-w7gbqadf = Titel

d-r7i6mvy6 = Unter

d-pw26boaw-filter-under = Unter

d-zjuy7y7f = Neues Projekt
    .doc = Beginnt ein Projekt.
    .w-new-project = Neues Projekt

d-cando5zh = Art
    .doc = Setzt, ob ein Projekt eines mit Ende oder eine laufende Verantwortung ist.
    .w-it-has-that-kind-already = Sie hat diese Art bereits

d-cando5zh-kind = Art

d-kjbukd2o = Umbenennen
    .doc = Benennt ein Projekt um.
    .w-name-the-project = Projekt benennen

d-kjbukd2o-name = Name

d-5bh4papz = Person hinzufügen
    .doc = Fügt jemanden hinzu, der an einem Projekt beteiligt ist, mit der Rolle dort.
    .w-name-the-person = Nenne die Person

d-5bh4papz-name = Name

d-5bh4papz-role = Rolle

d-yilfqr2i = Person entfernen
    .doc = Nimmt jemanden von einem Projekt.

d-yilfqr2i-person = Person

d-2xixz4sk = Projekt löschen
    .doc = Löscht ein Projekt und seine Abschnitte; seine Aufgaben gehen zurück in den Eingang.

d-pcn3xgni = Neue Aufgabe
    .doc = Fügt einem Projekt eine Aufgabe hinzu, am Ende der Liste `s` seines Boards (keine für die erste).

d-pcn3xgni-title = Titel

d-pcn3xgni-status = Status

d-bz2p62js = Umbenennen
    .doc = Legt fest, wie eine Aufgabe heißt.
    .w-a-task-needs-a-title = Eine Aufgabe braucht einen Titel

d-bz2p62js-title = Titel

d-berwb3de = Verschieben nach
    .doc = Verschiebt eine Aufgabe an eine Stelle in der Gliederung: ans Ende der Teilaufgaben von `parent` (die oberste Ebene für keine), oder dorthin, wo `before` steht.
    .w-a-task-cannot-go-inside-itself = Eine Aufgabe kann nicht in sich selbst wandern

d-berwb3de-parent = Übergeordnet

d-berwb3de-before = Davor

d-he6qkhh4 = Einrücken
    .doc = Verschiebt eine Aufgabe unter die Aufgabe, die die Ansicht direkt über ihr in ihrer Gruppe zeigt, wie es `Ctrl+]` tut.
    .w-nothing-over-it-to-move-under = Nichts darüber, worunter sie passt

d-he6qkhh4-above = Darüber

d-khy6tj7s = Ausrücken
    .doc = Verschiebt eine Aufgabe unter ihrer übergeordneten hervor, direkt hinter sie, wie es `Ctrl+[` in einer Gliederung tut.
    .w-it-is-at-the-top-level = Sie ist schon auf der obersten Ebene

d-o3lvuj36 = Status
    .doc = Stellt eine Aufgabe in eine Spalte des Boards, an die Stelle `at` unter den Aufgaben, die schon dort stehen: was das Ziehen einer Karte benennt. In der eigenen Spalte verschiebt sie das Ablegen nur unter deren Aufgaben.
    .w-a-person-signs-off-on-a = Nur eine Person kann eine übergebene Aufgabe als erledigt markieren

d-o3lvuj36-status = Status

d-o3lvuj36-at = Um

d-nyob2kxy = Karte verschieben
    .doc = Eine Karte wird zwischen sichtbaren Karten abgelegt. Für die Reihenfolge zählen auch Aufgaben anderer Projekte und ausgeblendete Teilschritte mit demselben Status.

d-nyob2kxy-status = Status

d-nyob2kxy-at = Position

d-nyob2kxy-cards = Karten

d-zzrudiur = Verschieben nach
    .doc = Stellt alle gewählten Aufgaben auf einmal in eine Spalte (oder ein Projekt), als eine Änderung.
    .did = Aufgaben verschoben
    .w-choose-the-tasks-to-move = Wähle die zu verschiebenden Aufgaben

d-zzrudiur-chosen = Auswahl

d-zzrudiur-status = Status

d-zzrudiur-at = Um

d-vwgro4iv = Abschließen
    .doc = Hakt eine Aufgabe mit jeder Aufgabe unter ihr ab, oder öffnet sie wieder mit den Aufgaben, unter denen sie steht.
    .w-complete = Abschließen
    .w-reopen = Wieder öffnen

d-vwgro4iv-done = Erledigt

d-fykojijd = Teilaufgabe hinzufügen
    .doc = Legt eine Teilaufgabe unter einer Aufgabe an, in ihrem Projekt und Abschnitt, und öffnet eine erledigte: jetzt steht Arbeit darunter.
    .did = fügte eine Teilaufgabe hinzu

d-fykojijd-title = Titel

d-7kxquewr = Schritt einfügen
    .doc = Erstellt eine nummerierte Teilaufgabe in der Liste der übergeordneten Aufgabe.
    .did = fügte eine Teilaufgabe hinzu
    .w-the-parent-task-is-no-longer = Die übergeordnete Aufgabe ist nicht mehr in dieser Liste

d-7kxquewr-parent = Übergeordnete Aufgabe

d-7kxquewr-title = Titel

d-w2qapnpp = Leeren Schritt entfernen
    .doc = Nimmt den Teilschritt weg, den das Feld leer ließ: ein Feld, das einen begann und leer blieb, ist kein Schritt der Arbeit, also steht nichts Leeres unter der Aufgabe.
    .did = einen leeren Schritt entfernt

d-tmwdrpev = Heute
    .doc = Setzt den Tag, bis zu dem eine Aufgabe fällig ist, aus den Vorgaben oder einem Tag, den die Person wählt.
    .w-it-is-done-already = Sie ist schon erledigt

d-wclcgiyt = Morgen
    .doc = Macht eine Aufgabe morgen fällig.
    .w-it-is-done-already = Sie ist schon erledigt

d-tg5yjcju = Nächste Woche
    .doc = Macht eine Aufgabe zum Beginn der nächsten Woche fällig.
    .w-it-is-done-already = Sie ist schon erledigt

d-jqhwyztw = Tag wählen
    .doc = Macht eine Aufgabe an einem Tag fällig, den die Person wählt.

d-jqhwyztw-due = Fällig

d-dewj7mzg = Uhrzeit setzen
    .doc = Setzt die Uhrzeit, zu der eine Aufgabe fällig ist: der Tag, an dem sie steht, bleibt, und eine Aufgabe ohne Tag ist an dem Tag fällig, den der Zeitpunkt nennt.

d-dewj7mzg-at = Um

d-x5xnqddo = Kein Datum
    .doc = Entfernt Fälligkeitsdatum und Uhrzeit, behält aber die Erinnerung bei.
    .w-it-has-no-date = Sie hat kein Datum

d-3qq23ybf = Erinnern
    .doc = Setzt den Zeitpunkt, an den wer eine Aufgabe erledigt, an sie erinnert wird.

d-3qq23ybf-when = Wann

d-vjsjvx7u = Keine Erinnerung
    .doc = Nimmt die Erinnerung einer Aufgabe weg: an sie wird nicht mehr erinnert.
    .w-it-has-no-reminder = Sie hat keine Erinnerung

d-7vjyuy7c = Erinnern
    .doc = Sagt wer eine Aufgabe erledigt, oder wer sie angelegt hat, was sie ist und wann sie fällig ist: einmal, und nicht an eine schon erledigte Aufgabe.
    .w-due = Fällig { $d }

d-w43ij7uu = Keine Priorität
    .doc = Setzt, wie wichtig eine Aufgabe ist.
    .w-it-has-no-priority = Sie hat keine Priorität

d-pdc7ukxu = Niedrig
    .doc = Markiert eine Aufgabe als niedrig priorisiert.
    .w-it-is-low-already = Sie ist schon niedrig

d-cpcxkauo = Mittel
    .doc = Markiert eine Aufgabe als mittel priorisiert.
    .w-it-is-medium-already = Sie ist schon mittel

d-kglmmfa7 = Hoch
    .doc = Markiert eine Aufgabe als hoch priorisiert.
    .w-it-is-high-already = Sie ist schon hoch

d-lrdm4l3c = Dringend
    .doc = Markiert eine Aufgabe als dringend.
    .w-it-is-urgent-already = Sie ist schon dringend

d-xgmuq3oy = Schätzung
    .doc = Setzt die Punkte, die eine Aufgabe wert ist, oder keine.

d-xgmuq3oy-points = Punkte

d-laxsa3x6 = Projekt
    .doc = Legt eine Aufgabe in einem Projekt ab, das die Person wählt.

d-laxsa3x6-p = P

d-dshqxolf = Aus Projekt entfernen
    .doc = Entfernt die Aufgabe aus ihrem Projekt und behält den Zeitplan bei.
    .w-this-task-has-no-project = Diese Aufgabe gehört zu keinem Projekt

d-c6y4cxdd = Zuweisen
    .doc = Gibt eine Aufgabe jemandem, oder niemandem.
    .w-the-pieces-in-work-already-fill = Die Teile in Arbeit füllen schon, was diese Aufgabe gleichzeitig arbeiten lässt
    .w-it-is-theirs-already = Sie gehört bereits dieser Person
    .w-a-task-is-a-member-s = Eine Aufgabe gehört einem Mitglied oder einem Kontakt, nicht beiden
    .w-is-not-in-this-workspace = { $value } ist nicht in diesem Arbeitsbereich

d-c6y4cxdd-who = Wer

d-jwva2bcv = Zuweisen
    .doc = Gibt alle gewählten Aufgaben einer Person (oder niemandem), als eine Änderung.
    .did = Aufgaben zugewiesen
    .w-choose-the-tasks-to-assign = Wähle die zuzuweisenden Aufgaben
    .w-is-not-in-this-workspace = { $value } ist nicht in diesem Arbeitsbereich

d-jwva2bcv-chosen = Auswahl

d-jwva2bcv-who = Wer

d-fs7nzreh = Etikett…
    .doc = Gibt einer Aufgabe ein Etikett.
    .w-name-the-label = Nenne das Etikett

d-fs7nzreh-name = Name

d-eocwppga = Etikett entfernen
    .doc = Nimmt einer Aufgabe ein Etikett ab.
    .w-it-has-no-such-label = Sie hat dieses Etikett nicht

d-eocwppga-name = Name

d-pk6rzcqw = Etikett…
    .doc = Gibt allen gewählten Aufgaben ein Etikett, als eine Änderung.
    .did = Aufgaben mit einem Etikett versehen
    .w-name-the-label = Nenne das Etikett

d-pk6rzcqw-chosen = Auswahl

d-pk6rzcqw-name = Name

d-3h5dpt4p = Datei anhängen
    .doc = Hängt eine Datei an eine Aufgabe.
    .did = eine Datei angehängt

d-3h5dpt4p-file = Datei

d-uqpc3g6w = Anhang entfernen
    .doc = Nimmt einer Aufgabe einen Anhang ab.

d-uqpc3g6w-attachment = Anhang

d-xrr33hkc = Dateien importieren
    .doc = Importiert Dateien als Aufgaben: eine Aufgabe je Datei, im Projekt `p`, wenn eines genannt ist, mit der Datei daran.
    .did = Dateien importiert
    .w-choose-the-files-to-import = Wähle die zu importierenden Dateien

d-xrr33hkc-files = Dateien

d-xrr33hkc-p = P

d-6tlw3ran = Herkunft hinzufügen
    .doc = Beginnt die Arbeit an einem Vorgang eines anderen Trackers: seine Herkunft, seine Seite dort und seine Nummer; eine Aufgabe derselben Herkunft ist schon hier, also entsteht beim erneuten Import keine.
    .did = genannt, woher sie kam

d-6tlw3ran-author = Autor

d-6tlw3ran-source = Quelle

d-6tlw3ran-handle = Kürzel

d-6tlw3ran-url = Adresse

d-6tlw3ran-reference = Referenz

d-6tlw3ran-created = Erstellt

d-6tlw3ran-updated = Aktualisiert

d-jfoiwgwq = Vorgang importieren
    .did = einen Vorgang importiert
    .w-an-imported-issue-needs-a-key = Ein importierter Vorgang braucht einen Schlüssel

d-jfoiwgwq-title = Titel

d-jfoiwgwq-key = Schlüssel

d-jfoiwgwq-status = Status

d-p4wi6ohi = Notiz schreiben
    .doc = Schreibt die Notiz einer Aufgabe in Notizen: eine Notiz wie die Aufgabe benannt, mit dem, was sie merkt, aus der Aufgabe gemacht, damit sie unter ihr steht.
    .did = eine Notiz geschrieben

d-3ncicl2v = Warten auf…
    .doc = Legt eine Aufgabe auf Warten, bis das Erwartete kommt oder spätestens bis `until`: wer sie macht, eine Person wie ein Agent, macht dann weiter.
    .did = auf Warten gesetzt
    .w-it-is-done-already = Sie ist schon erledigt
    .w-say-what-it-waits-for = Sage, worauf sie wartet
    .w-the-wait-ends-in-the-past = Das Ende der Wartezeit liegt in der Vergangenheit

d-3ncicl2v-what = Was

d-3ncicl2v-until = Bis

d-3ncicl2v-kind = Art

d-3ncicl2v-on = An

d-kez6blfe = Wartezeiten prüfen
    .doc = Der Timer beendet nur Wartezeiten, deren Frist abgelaufen ist.

d-kez6blfe-pieces = Teilaufgaben

d-ab4v7pl5 = Nicht mehr warten
    .doc = Beendet jedes Warten einer Aufgabe: das Erwartete kam, was `cause` in wenigen Worten sagt, und wer sie macht, macht weiter.
    .did = weitergearbeitet
    .w-it-is-done-already = Die Aufgabe ist bereits erledigt
    .w-it-waits-for-nothing-and-none = Sie wartet auf nichts, und keine ihrer Sitzungen ging verloren
    .w-answer-this-handoff-s-question-to = Beantworte die Rückfrage zu diesem Auftrag, um fortzufahren
    .w-only-the-requester-can-restart-this = Nur wer den Auftrag erteilt hat, kann die Arbeit neu starten

d-ab4v7pl5-cause = Ursache

d-tji6xijt = Arbeitsplatz
    .doc = Setzt, wo das Arbeitsmaterial einer Aufgabe liegt: der Ordner ihrer Arbeit und die Notiz, die ihre Sitzungen schreiben.
    .did = den Arbeitsplatz gesetzt

d-tji6xijt-folder = Ordner

d-tji6xijt-note = Notiz

d-l7p7vczl = Budget
    .doc = Setzt, was die Arbeit einer Aufgabe ausgeben darf und wie lange sie arbeiten darf, und wessen Budget sie belastet.
    .did = ein Budget gesetzt
    .w-only-the-requester-can-change-this = Nur wer den Auftrag erteilt hat, kann dieses Budget ändern

d-l7p7vczl-micros = Millionstel

d-l7p7vczl-millis = Millisekunden

d-l7p7vczl-by = Für

d-bx72tblu = Teile gleichzeitig
    .doc = Wie viele Teile einer Aufgabe gleichzeitig in Arbeit sein dürfen.
    .did = die Teile gleichzeitig gesetzt
    .w-only-the-requester-can-change-this = Nur wer den Auftrag erteilt hat, kann dieses Limit ändern

d-bx72tblu-pieces = Teile

d-6k5mm32z = Sitzung begonnen
    .doc = Sagt, dass eine Sitzung an einer Aufgabe begann: gezählt, und ihr Beginn festgehalten für die Dauer der Arbeit.
    .did = Arbeit begonnen
    .w-take-the-current-assignment-first = Übernimm zuerst den aktuellen Auftrag
    .w-it-is-done-already = Die Aufgabe ist bereits erledigt
    .w-the-pieces-in-work-already-fill = Das Limit für gleichzeitig bearbeitete Teilaufgaben ist erreicht
    .w-i-stopped-the-working-time-this = Ich habe angehalten: die Arbeitszeit, die diese Aufgabe bekam, ist aufgebraucht. Gib ihr mehr Zeit, damit ich weitermachen kann.
    .w-i-stopped-this-task-s-budget = Ich habe angehalten: das Budget dieser Aufgabe ist aufgebraucht. Erhöhe es, damit ich weitermachen kann.
    .w-i-stopped-my-work-on-this = Ich habe angehalten: meine Arbeit daran wurde zu oft hintereinander unterbrochen. Sag, dass ich weitermachen soll, und ich beginne wieder bei seinen Notizen.

d-lvgvolrt = Sitzung beendet
    .doc = Sagt, dass eine Sitzung an einer Aufgabe endete: was sie ausgab und wie lange sie arbeitete, wird der Aufgabe zugerechnet.
    .did = Arbeit beendet
    .w-finish-the-current-assignment-instead = Schließe den aktuellen Auftrag ab
    .w-usage-must-be-nonnegative = Die Verbrauchswerte dürfen nicht negativ sein

d-lvgvolrt-spent_micros = Ausgegeben in Millionstel

d-lvgvolrt-worked_ms = Gearbeitet in ms

d-y5jf4p7n = Anhalten
    .doc = Sagt, dass die Arbeit an einer Aufgabe aufhörte, und warum, in den Worten, die ihre Person liest.
    .did = Arbeit angehalten
    .w-it-is-finished-already = Sie ist schon erledigt
    .w-say-why-it-stopped = Sag, warum sie angehalten hat

d-y5jf4p7n-why = Grund

d-y5jf4p7n-words = Worte

d-23y3zdgu = Duplizieren
    .doc = Kopiert eine Aufgabe, mit jeder Aufgabe unter ihr, direkt hinter die kopierte.

d-ojzyzzxu = Löschen
    .doc = Löscht eine Aufgabe und ihre Teilaufgaben.

d-rjpcv6es = Erledigte Aufgaben löschen
    .doc = Löscht jede erledigte Aufgabe und antwortet, wie viele gingen: ein erledigter Zweig geht ganz, und eine erledigte Aufgabe, unter der noch ein Schritt offen ist, bleibt.
    .w-nothing-is-finished-yet = Noch ist nichts erledigt

d-5ohbulhj = Teilen mit
    .doc = Gibt der Kopie `to`, was `from` in seinem Satz und seiner Sammlung hält: was nur eine Aktion ändern darf.
    .did = eine Aufgabe kopiert

d-5ohbulhj-from = Von

d-4vwssso2 = Ungültige Auftragsdaten
    .w-choose-an-agent-in-this-workspace = Wähle einen Agenten aus diesem Arbeitsbereich
    .w-include-a-goal-of-up-to = Beschreibe das Ziel in höchstens 2.048 Zeichen
    .w-name-the-source = Gib die Quelle an
    .w-identify-the-source-version = Gib die Version der Quelle an
    .w-the-selection-reference-is-too-long = Der Verweis auf die Auswahl ist zu lang
    .w-include-a-selection-of-up-to = Wähle höchstens 32.768 Zeichen aus

d-cfituto7 = fügt Aufgaben hinzu

d-vzdj67kf = fügt eine Aufgabe hinzu

d-r3lxwimd = setzt die Art

d-da66j22u = fügt jemanden hinzu

d-ym2iynlv = benennt um

d-mg3c777a = Verschieben nach~present

d-yh6k4jjp = ändert den Status

d-2vvqvs5e = setzt den Status mehrerer

d-qwizihx4 = Abhaken~present

d-xtf56gtf = Schritt einfügen~present

d-mdzqe3gc = Heute fällig~present

d-rnagsir2 = Morgen fällig~present

d-fym3mxqc = Nächste Woche fällig~present

d-ohw2ks6t = Datum entfernen~present

d-g7kx77ng = Erinnerung entfernen~present

d-dpworviv = Priorität keine~present

d-vh3rraia = Priorität niedrig~present

d-ir7grgoz = Priorität mittel~present

d-g4wmwcnr = Priorität hoch~present

d-lvbdxuzj = Priorität dringend~present

d-day53wfn = Aus Projekt nehmen~present

d-r7b5neqa = weist zu

d-x3jqfzjh = weist mehreren zu

d-vtz6f5ah = gibt ein Etikett

d-szsksrsg = nimmt ein Etikett ab

d-m667p5oi = gibt Etiketten

d-2b46hb6u = importiert Dateien

d-tk5t43h6 = importiert einen Vorgang

d-fnc6zwh7 = wartet

d-3vkwmfoz = setzt die Arbeit fort

d-6y44ewlp = legt das Budget fest

d-qod4rcoa = legt die Anzahl gleichzeitiger Teilaufgaben fest

d-pgzbwzsm = beginnt eine Sitzung

d-tdlza7ai = beendet eine Sitzung

d-tpvjqy5m = Erledigte löschen~present

d-r4h2vkz7 = Anhalten~present

d-plfyddic = entscheidet über einen Vorschlag

d-k37u66va = erteilt einen Auftrag

d-jveg7gzp = übergibt eine Aufgabe

d-cd4kzstc = holt eine Zweitmeinung ein

d-5wk3wamn = übernimmt einen Auftrag

d-zwaptxs3 = startet einen Auftrag neu

d-zg3sluuh = schließt einen Auftrag ab

d-l7xu7pmt = ruft die letzten Aufträge ab

d-qpylvfbx = ruft den Bearbeitungsstand ab

d-wlrbkywz = beantwortet eine Rückfrage

d-slwlt5tw = setzt einen Auftrag fort

d-zljshki6 = zieht einen Auftrag zurück

d-mohbywgd = aktualisiert einen Auftrag

d-i2mhsb3h = Startseite
    .w-open-as-page = Als Seite öffnen
    .w-close-details = Details schließen
    .w-no-projects-or-areas-yet = Noch keine Projekte oder Bereiche.
    .w-new-task-labelled = Neue Aufgabe mit Etikett { $label }
    .w-new-task-in = Neue Aufgabe in { $name }
    .w-new-task-for-today = Neue Aufgabe für heute
    .w-new-task = Neue Aufgabe
    .w-tasks = Aufgaben
    .w-projects = Projekte
    .w-labels = Etiketten
    .w-upcoming-shows-open-tasks-due-after = Anstehend zeigt offene Aufgaben ab morgen. Offene Aufgaben ohne Datum und ohne Projekt stehen im Eingang.
    .w-no-tasks-yet = Noch keine Aufgaben
    .w-no-matches-in = Keine Treffer in „{ $title }“
    .w-try-a-different-search-or-choose = Versuche eine andere Suche oder wähle eine andere Liste.
    .w-type-your-first-task-below = Gib unten deine erste Aufgabe ein.
    .w-nothing-planned-for-today = Heute ist nichts geplant
    .w-inbox = Eingang
    .w-add-to-today = Für heute einplanen
    .w-make-this-task-due-today = Diese Aufgabe für heute einplanen
    .w-open-inbox = Eingang öffnen
    .w-no-tasks-in = Keine Aufgaben in „{ $title }“
    .w-no-tasks-with-this-label = Keine Aufgaben mit diesem Etikett
    .w-your-inbox-is-empty = Dein Eingang ist leer
    .w-no-completed-tasks-yet = Noch keine erledigten Aufgaben
    .w-no-upcoming-tasks = Keine anstehenden Aufgaben
    .w-no-tasks-in-this-list = Keine Aufgaben in dieser Liste
    .w-view-all-tasks = Alle Aufgaben anzeigen

d-wglq4nhr = Aufgabenseite neben der Liste
    .w-enter-task-title = Aufgabentitel eingeben
    .w-from = Aus { $source } { $r }
    .w-from-2 = Aus { $source }
    .w-waiting-for-until = Wartet auf { $waiting_for }, bis { $u }
    .w-waiting-for = Wartet auf { $waiting_for }
    .w-stop-waiting = Nicht mehr warten
    .w-nobody = Niemand
    .w-add-notes = Notizen hinzufügen
    .w-project = Projekt
    .w-no-project = Kein Projekt
    .w-points = { $e } Punkte
    .w-estimate = Schätzung
    .w-no-estimate = Keine Schätzung
    .w-remind = Erinnern
    .w-reminder-set = Erinnerung gesetzt
    .w-remind-me = Erinnere mich …
    .w-no-reminder = Keine Erinnerung
    .w-related = Verbunden
    .w-work = Arbeit
    .w-sessions-min = { $sessions } Sitzungen, { $minutes } Min.
    .w-of-budget = von { $budget } Budget
    .w-waiting-for-until-2 = Wartet auf { $what }, bis { $u }
    .w-waiting-for-2 = Wartet auf { $what }
    .w-subtasks = Teilschritte
    .w-no-subtasks-yet = Noch keine Teilschritte
    .w-add-a-subtask = Teilschritt hinzufügen

d-mikudv5u = Board
    .w-no-matching-tasks = Keine passenden Aufgaben
    .w-no-projects-or-areas-yet = Noch keine Projekte oder Bereiche.
    .w-tasks = Aufgaben
    .w-projects = Projekte
    .w-labels = Etiketten
    .w-upcoming-shows-open-tasks-due-after = Anstehend zeigt offene Aufgaben ab morgen. Offene Aufgaben ohne Datum und ohne Projekt stehen im Eingang.
    .w-new-task-in = Neue Aufgabe in „{ $name }“

d-oepagzoi = Gespräche
    .w-no-projects-or-areas-yet = Noch keine Projekte oder Bereiche.
    .w-tasks = Aufgaben
    .w-projects = Projekte
    .w-labels = Etiketten
    .w-nothing-said-yet = Noch nichts gesagt
    .w-comment-on-a-task-and-its = Kommentiere eine Aufgabe, und ihr Gespräch steht hier.

d-cfs4ddso = Gesprächszeile

d-q4eq7oqv = Zu erledigen
    .w-new-task = Neue Aufgabe
    .w-nothing-to-do = Nichts zu tun

d-doqleehr = Aufgabenzeile
    .w-open-as-page = Als Seite öffnen

d-7froalwb = Projektliste
    .w-no-matching-tasks = Keine passenden Aufgaben
    .w-new-task-in = Neue Aufgabe in { $name }
    .w-no-tasks-yet = Noch keine Aufgaben

d-gu3twlv2 = Projektboard
    .w-no-matching-tasks = Keine passenden Aufgaben
    .w-new-task-in = Neue Aufgabe in „{ $name }“

d-hc5ndp4x = Aufgabenkarte
    .w-move-to = Verschieben nach „{ $label }“

d-w63ba6ad = Aufgabenzeile
d-baznzvvc = Inhalt der Aufgabenzeile

d-rj4l44km = Aufgabenzusammenfassung

d-ypbiaiq3 = Zeile der Aufgabengliederung

d-mtmufg3w = Aufgabenseite
    .w-enter-task-title = Aufgabentitel eingeben
    .w-from = Aus { $source } { $r }
    .w-from-2 = Aus { $source }
    .w-waiting-for-until = Wartet auf { $waiting_for }, bis { $u }
    .w-waiting-for = Wartet auf { $waiting_for }
    .w-stop-waiting = Nicht mehr warten
    .w-add-notes = Notizen hinzufügen
    .w-project = Projekt
    .w-no-project = Kein Projekt
    .w-points = { $e } Punkte
    .w-estimate = Schätzung
    .w-no-estimate = Keine Schätzung
    .w-remind = Erinnern
    .w-reminder-set = Erinnerung gesetzt
    .w-remind-me = Erinnere mich …
    .w-no-reminder = Keine Erinnerung
    .w-work = Arbeit
    .w-sessions-min = { $sessions } Sitzungen, { $minutes } Min.
    .w-of-budget = von { $budget } Budget
    .w-subtasks = Teilschritte
    .w-no-subtasks-yet = Noch keine Teilschritte
    .w-add-a-subtask = Teilschritt hinzufügen
    .w-nobody = Niemand
    .w-related = Verbunden
    .w-waiting-for-until-2 = Wartet auf { $what }, bis { $u }
    .w-waiting-for-2 = Wartet auf { $what }

d-fxb6wc2q = Projektseite
    .w-tasks-documents-and-people-for-as = Aufgaben, Dokumente und Personen, solange es weitergeht.
    .w-tasks-documents-and-people-until-it = Aufgaben, Dokumente und Personen, bis es erledigt ist.
    .w-add-description = Beschreibung hinzufügen
    .w-people = Personen
    .w-remove = Entfernen
    .w-nobody-yet = Noch niemand.
    .w-add-someone = Jemanden hinzufügen
    .w-enter-role = Rolle eingeben
    .w-add = Hinzufügen
    .w-tasks = Aufgaben
    .w-nothing-works-towards-this-yet = Noch keine Aufgaben.
    .w-show-more-tasks = Weitere Aufgaben anzeigen
    .w-show-fewer-tasks = Weniger Aufgaben anzeigen
    .w-documents = Dokumente
    .w-no-documents-yet = Noch keine Dokumente.

d-j3fym73f = Kontakt
    .doc = Wer es tut, wenn die Person kein Mitglied ist: jemand, mit dem der Arbeitsbereich in Kontakt steht, aus seinem Adressbuch.

d-5ltuj6t2 = Verbunden
    .doc = Die Aufgaben, mit denen diese zusammenhängt, und wie: wo die Verbindungen zwischen Aufgaben des Arbeitsbereichs liegen.

d-ry4nfmba = Verbunden
    .doc = Eine Aufgabe, mit der eine andere zusammenhängt, und wie: `blocks`, `blocked by`, `duplicate of` und so weiter.
    .noun = { $count ->
        [one] Verbindung
       *[other] Verbindungen
    }

d-h62xalud = Aufgabe
    .doc = Die Aufgabe, mit der sie zusammenhängt.

d-27gmtaed = Wie
    .doc = Wie sie zusammenhängen, in den Worten des Dienstes, wenn es aus einem kam.

d-ry4nfmba-filter-task = Aufgabe

d-rs3ubifz-notes = Notizen

d-zjuy7y7f-notes = Notizen

d-c6y4cxdd-contact = Kontakt

d-al6y4s2g = Verbinden mit…
    .doc = Verbindet eine Aufgabe mit einer anderen und sagt, wie: die eigene Verbindung des Arbeitsbereichs zwischen zwei Aufgaben, die auch die Seite der verbundenen Aufgabe zeichnet.
    .did = hat eine Aufgabe verbunden
    .w-a-task-does-not-relate-to = Eine Aufgabe hängt nicht mit sich selbst zusammen
    .w-they-are-related-already = Sie hängen schon zusammen

d-al6y4s2g-other = Andere

d-al6y4s2g-how = Wie

d-bczoku6o = Verbindung lösen
    .doc = Löst eine Verbindung von einer Aufgabe.
    .w-it-has-no-such-relation = Sie hat keine solche Verbindung

d-bczoku6o-relation = Verbindung

d-7kv3m2xq = Anhang öffnen
    .doc = Öffnet den Anhang `attachment` in der App, die seine Art öffnet: die Datei einer Aufgabe erreicht diese App als derselbe Inhalt, den beide lesen, nie als ein Pfad, den keine hat.

d-7kv3m2xq-attachment = Anhang

d-s72maqeh = Verbinden~present

d-5kogwdim = Entbinden~present

d-jewq4egc = Projekt umbenennen
