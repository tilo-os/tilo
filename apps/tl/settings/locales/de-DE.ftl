d-so-tilo-settings = Einstellungen

d-so-tilo-settings-keywords = Einstellungen, Präferenzen, Konfiguration, einstellungen, system, optionen, design, designs, farben, aussehen, hintergrund, hintergrundbild, anpassen, personalisieren, schriftarten, farbschema

d-rlzhpme2 = Installierte App
    .doc = Eine App, die der Arbeitsbereich ausführt, wie die Seite „Apps“ sie auflistet.
    .noun = { $count ->
        [one] installierte App
       *[other] installierte Apps
    }

d-l4yzm2ka = Paket
    .doc = Die Paketkennung der App.

d-kyve5unb = Name
    .doc = Wie die App sich selbst nennt.

d-jvvl6c4h = Version
    .doc = Die Version, die der Arbeitsbereich ausführt.

d-ug7unv4n = Schlüssel
    .doc = Der kurze Fingerabdruck des Schlüssels, der sie signiert hat; leer bei einer App, die kein Schlüssel signiert.

d-hnr4cfbr = Verifiziert
    .doc = Ob jemand, dem der Arbeitsbereich vertraut, für ihren Herausgeber bürgt.

d-xjsj4faq = Entwicklung
    .doc = Ob es der eigene Build einer Entwicklerin oder eines Entwicklers ist, gestartet mit `tilolang run`.

d-rlzhpme2-filter-verified = Verifiziert

d-rlzhpme2-filter-dev = Entwicklung

d-irj57pnc = Installierte Apps
    .doc = Die Apps, die der Arbeitsbereich vorne ausführt, wie er sie zuletzt für die Seite „Apps“ aufgelistet hat, und warum er es nicht konnte.

d-xqv4umz5 = Problem bei installierten Apps

d-znj32s2e = Die Apps deines Arbeitsbereichs lesen
    .doc = Fragt den Arbeitsbereich vorne, welche Apps er ausführt, und behält die Antwort für die Seite „Apps“.

d-7eg6gmz4 = Settings
    .doc = Die Wurzel des Fensters.
    .noun = { $count ->
        [one] Einstellung
       *[other] Einstellungen
    }

d-b2lfahgj = Bildschirm
    .doc = Ein Bildschirm im Layout: wem er gehört, wo er im Layout der Person steht, und wie dieses Gerät ihn kennt.
    .noun = { $count ->
        [one] Bildschirm
       *[other] Bildschirme
    }

d-jv7udxtv = Gerät

d-yffzojmk = Gerätename

d-ygrxnhgi = Ausgang

d-pyvmb3xc = Anschluss

d-qkogq64e = Name

d-wl63r7vc = X

d-ifqfxckm = Y

d-ckht7p7n = Eigenes X

d-mw6cqvcw = Eigenes Y

d-yfbxh7yj = Breite

d-dhxa4orb = Höhe

d-pokqvk7i = Dieses Gerät

d-jqmgcbem = Online

d-b2lfahgj-filter-x = X

d-b2lfahgj-filter-y = Y

d-b2lfahgj-filter-own_x = Eigenes X

d-b2lfahgj-filter-own_y = Eigenes Y

d-b2lfahgj-filter-width = Breite

d-b2lfahgj-filter-height = Höhe

d-b2lfahgj-filter-local = Dieses Gerät

d-b2lfahgj-filter-online = Online

d-3nzrpaqb = Bildschirmname
    .w-on = { $name } auf { $device_label }

d-rqcsnkd2 = Bildschirmstatus
    .w-offline = Nicht erreichbar
    .w-online-away-from-your-other-screens = Online, abseits Ihrer anderen Bildschirme
    .w-online = Online

d-hj73vmp4 = Layout-Beschriftung der Bildschirme
    .w-your-screens-left-to-right-and = Ihre Bildschirme, von links nach rechts und von oben nach unten: { $join }

d-nuaczrvr = Akkuwörter
    .w-charging = Lädt
    .w-on-the-battery = Im Akkubetrieb
    .w-empty = Leer
    .w-full = Voll
    .w-about-to-charge = Lädt gleich
    .w-about-to-drain = Entlädt sich bald
    .w-plugged-in = Am Strom

d-jirghgf5 = Verlaufsbezeichnung
    .w-week = Woche
    .w-day = Tag
    .w-the-battery-s-charge-over-the = Der Akkustand der letzten { $over }: { $capacity } % beim letzten Lesen
    .w-the-battery-s-charge-over-the-2 = Der Akkustand der letzten { $over }

d-e4sjras5 = Bildschirm verschieben
    .doc = Den gewählten Bildschirm dorthin bewegen, wo der Zeiger ihn losgelassen hat.

d-e4sjras5-screens = Bildschirme

d-e4sjras5-picked = Gewählt

d-e4sjras5-start = Start

d-e4sjras5-let_go = Losgelassen

d-vfi4twig = Pane
    .doc = Der Bereich im Vordergrund, bei seinem eigenen Namen: Eine Suchzeile, ein Agent oder die eigene Seitenleiste setzt ihn, und das Fenster zeigt diesen Bereich.

d-fdnsjnz3 = Einstellungsseite auswählen
    .doc = Die Seitenleiste wählt eine Seite im aktuellen Einstellungsfenster aus.

d-fdnsjnz3-page = Seite

d-tkjqifhj = Einstellungsseite anzeigen
    .doc = Den Bereich zeigen, den eine Suchseite nennt, wie die eigene Zeile der Suche ihn von außerhalb des Fensters ausführt.

d-tkjqifhj-page = Seite

d-odtjqdx5 = Show a setting
    .doc = Den Bereich zeigen, auf dem eine Einstellung liegt, wie die eigene Suchzeile einer Einstellung ihn ausführt.

d-odtjqdx5-setting = Einstellung

d-qpnnpj3z = Einen Agenten zeigen
    .doc = Einen der Agenten des Arbeitsbereichs unter Personen und Zugriff zeigen, wie ein Link auf ihn es tut (`settings://workspace/agent/<id>`). Von einem Agenten, den der Arbeitsbereich nicht mehr hat, weil er entfernt wurde, während der Link unterwegs war, oder nie einer seiner Agenten war, heißt es, dass er fort ist, und das Fenster bleibt, wie es war.
    .w-this-agent-is-no-longer-in = Dieser Agent ist nicht mehr im Arbeitsbereich

d-qpnnpj3z-a = Agent
d-ooddk4fg = Einen Agenten zeigen

d-lws47jli = Keep processors free
    .doc = Die Prozessoren, die dieses Gerät für die Personen daran freihält: der Anteil des Schiebereglers, als ganzes Prozent gehalten.

d-lws47jli-share = Anteil

d-qp5i5mvo = Keep memory free
    .doc = Der Arbeitsspeicher, den dieses Gerät für die Personen daran freihält: der Anteil des Schiebereglers, als ganzes Prozent gehalten.

d-qp5i5mvo-share = Anteil

d-wcj2cd57 = Export a theme
    .doc = Das Thema als Datei: was das Exportieren speichert und das Importieren in einem anderen Arbeitsbereich liest.

d-7q2etwl5 = Ein Theme importieren…
    .doc = Nimmt ein mit Export gespeichertes Theme an, aus diesem Arbeitsbereich oder einem anderen: jede Rolle, jeder abgestimmte Wert und jeder Glaseffekt, sobald es angenommen ist und jeden Kontrastwert einhält.
    .did = hat ein Theme importiert

d-7q2etwl5-file = Datei

d-wcj2cd57-t = Um

d-pr7z2p5l = Name eines Shell-Teils
    .w-the-window-manager = Der Fenstermanager
    .w-window-edges = Fensterränder
    .w-the-bar = Die Leiste
    .w-quick-settings = Schnelleinstellungen
    .w-the-app-launcher = Der App-Starter
    .w-the-window-switcher = Der Fensterwechsler
    .w-the-overview = Die Übersicht
    .w-the-strips = Die Streifen
    .w-the-widgets-on-your-shell = Die Widgets auf deiner Shell
    .w-notifications = Mitteilungen
    .w-who-is-here = Wer hier ist
    .w-the-emoji-picker = Die Emoji-Auswahl
    .w-on-screen-displays = Einblendungen
    .w-the-window-menu = Das Fenstermenü
    .w-the-workspace-menu = Das Arbeitsbereichsmenü
    .w-a-part-of-the-shell = Ein Teil der Shell

d-fi5nhrbz = Worte der Shell-Bindung
    .w-the-view-the-shell-ships = Die Ansicht, die die Shell mitbringt

d-esb334ky = Name einer Geräteart
    .w-a-computer = Ein Computer
    .w-the-browser = Der Browser

d-d6d7ls2f = Shell-Seite
    .w-back = Zurück
    .w-drawn-by = Gezeichnet von
    .w-an-app-of-yours-draws-the = Eine deiner Apps zeichnet den Teil mit der Ansicht, die sie veröffentlicht. Ist die App nicht installiert, bleibt der Teil bei der eigenen Ansicht der Shell, statt leer zu werden.
    .w-a-view-of-your-own = Eine eigene Ansicht
    .w-the-app = Die App
    .w-the-app-whose-view-draws-this = Die App, deren Ansicht diesen Teil zeichnet
    .w-so-tilo-example-menu = so.tilo.example.menu
    .w-the-view = Die Ansicht
    .w-the-view-the-app-publishes-for = Die Ansicht, die die App für diesen Teil veröffentlicht
    .w-menu = menu
    .w-on-which-devices = Auf welchen Geräten
    .w-all-of-yours-or-one-kind = Alle deine, oder eine Geräteart stattdessen
    .w-every-device = Jedes Gerät
    .w-a-computer = Ein Computer
    .w-the-browser = Der Browser
    .w-bind = Binden
    .w-show-the-shell-s-own-view = Wieder die eigene Ansicht der Shell zeigen
    .w-parts-of-the-shell = Teile der Shell
    .w-each-part-of-the-shell-is = Jeder Teil der Shell wird von einer Ansicht gezeichnet: der, die die Shell mitbringt, oder einer, die eine deiner Apps veröffentlicht. Eine Ansicht, die du bindest, folgt dir auf deine anderen Geräte und behält auf jedem, was sie zeichnet, egal welche Sprache sie spricht.
    .w-change = Ändern

d-6hknmq22 = Accessibility pane
    .w-seeing = Sehen
    .w-speaking-pace = Sprechtempo
    .w-words-a-minute-before-the-voice = Wörter pro Minute, vor der Vorgabe der Stimme
    .w-words-a-minute = Wörter pro Minute
    .w-voice = Stimme
    .w-which-voice-reads-the-screen = Welche Stimme den Bildschirm vorliest
    .w-screen-reader-voice = Stimme des Bildschirmlesers
    .w-magnifier = Lupe
    .w-the-zoom-a-magnifier-opens-at = Die Vergrößerung, mit der das Vergrößerungsglas öffnet
    .w-magnification = Vergrößerung
    .w-how-it-shows = Wie es angezeigt wird
    .w-a-lens-that-follows-the-pointer = Eine Linse, die dem Zeiger folgt, oder der ganze Bildschirm
    .w-magnifier-view = Lupenansicht
    .w-magnify-more = Stärker vergrößern
    .w-magnify-less = Weniger vergrößern
    .w-turn-it-on-or-off = Ein- oder ausschalten
    .w-colour-filter = Farbfilter
    .w-shift-the-colours-everything-is-drawn = Die Farben verschieben, in denen alles gezeichnet wird
    .w-thicker-text-caret = Dickerer Textcursor
    .w-a-wider-mark-where-typing-goes = Eine breitere Markierung, wo getippt wird
    .w-crosshair-pointer = Fadenkreuzzeiger
    .w-a-pointer-that-marks-its-row = Ein Zeiger, der seine Zeile und Spalte auf dem Bildschirm markiert
    .w-the-pointer = Der Zeiger
    .w-larger-pointer = Größerer Zeiger
    .w-a-pointer-easy-to-see-against = Ein Zeiger, der vor jedem Hintergrund gut sichtbar ist
    .w-pointer-size = Zeigergröße
    .w-how-large-the-pointer-is-drawn = Wie groß der Zeiger gezeichnet wird
    .w-pointer-theme = Zeigerthema
    .w-the-pointer-artwork-s-name-empty = Der Name der Zeigergrafik; leer folgt dem Thema
    .w-follow-the-theme = Dem Design folgen
    .w-typing = Tippen
    .w-sticky-keys = Einrastfunktion
    .w-a-modifier-stays-down-for-the = Eine Modifikatortaste bleibt für die nächste Taste gedrückt
    .w-slow-keys = Verzögertasten
    .w-a-key-has-to-be-held = Eine Taste muss gehalten werden, bevor sie zählt
    .w-mouse-keys = Mauszeiger per Tastatur
    .w-move-the-pointer-and-click-with = Den Zeiger mit dem Ziffernblock bewegen und klicken
    .w-on-screen-keyboard = Bildschirmtastatur
    .w-when-the-keyboard-s-own-keys = Wann die Tasten der Bildschirmtastatur unten am Bildschirm erscheinen
    .w-dictation = Diktat
    .w-written-words-are-taken-as-they = Geschriebene Wörter werden so genommen, wie sie gesagt sind, ohne die Absicht zu erraten
    .w-dictation-s-language = Sprache der Diktierfunktion
    .w-a-language-tag-such-as-de = Ein Sprachkürzel wie de-DE; leer folgt der Sprache des Arbeitsbereichs
    .w-the-workspace-s-language = Die Sprache des Arbeitsbereichs
    .w-key-feedback = Tastenrückmeldung
    .w-bounce-keys = Tastenprellung
    .w-a-key-pressed-again-too-soon = Eine zu schnell erneut gedrückte Taste wird ignoriert
    .w-how-soon-it-counts-again = Wie bald sie wieder zählt
    .w-milliseconds-before-the-same-key-counts = Millisekunden, bevor dieselbe Taste wieder zählt
    .w-milliseconds = Millisekunden
    .w-say-when-a-key-is-held = Melden, wenn eine Taste zurückgehalten wird
    .w-a-sound-or-a-flash-when = Ein Ton oder ein Blitz, wenn ein Tastendruck ignoriert wird
    .w-visible-alerts = Sichtbare Hinweise
    .w-flash-the-screen-instead-of-playing = Den Bildschirm aufblitzen lassen, statt einen Ton zu spielen
    .w-switch-control = Schaltersteuerung
    .w-move-through-what-is-on-the = Mit einem oder zwei Schaltern durch den Bildschirm gehen
    .w-the-switches = Die Schalter
    .w-the-key-pair-the-switches-stand = Das Tastenpaar, das die Schalter abbilden
    .w-switch-keys = Schaltertasten
    .w-how-long-each-stops = Wie lange jede Station verweilt
    .w-milliseconds-the-highlight-rests-on-each = Millisekunden, die die Markierung auf jeder Wahl verweilt

d-6m57rwop = Sprache für das Diktat
    .w-its-language-by-name = Die Sprache, mit Namen
    .w-the-language-the-person-speaks-as = Die Sprache, die die Person spricht, wie dieser Desktop sie nennt
    .w-automatic-detection = Automatische Erkennung

d-d3rjewgp = Hinweise
    .w-learning-the-desktop = Den Desktop kennenlernen
    .w-show-hints = Hinweise zeigen
    .w-teach-each-control-once-the-first = Jedes Bedienelement einmal erklären, wenn du es zum ersten Mal triffst
    .w-teach-me-again = Noch einmal erklären

d-a4i6kxvx = Barrierefreiheit bei der Anmeldung
    .w-at-the-sign-in-screen = Anmeldebildschirm
    .w-use-these-settings-there = Diese Einstellungen dort verwenden
    .w-the-screen-reader-its-voice-and = Die Vorlesehilfe, ihre Stimme und ihr Tempo, die Textgröße, der Kontrast, die Sprache und die Tastaturbelegung erscheinen, bevor sich jemand anmeldet

d-5a4yqblh = Bildschirmleser
    .w-speech = Sprachausgabe
    .w-could-not-be-read = { $what } konnte nicht gelesen werden
    .w-screen-reader = Bildschirmleser
    .w-speak-what-is-on-the-screen = Vorlesen, was auf dem Bildschirm steht und sich ändert
    .w-on = Ein
    .w-off = Aus
    .w-no-speech-engine-is-installed-on = Auf diesem Rechner ist keine Sprachausgabe installiert
    .w-install-speech-dispatcher-or-espeak-ng = Installiere speech-dispatcher oder espeak-ng, damit der Bildschirm vorgelesen wird; die Einstellung erscheint, sobald eine Sprachausgabe da ist.

d-c2mll72t = Zwischenablage
    .w-on = Ein
    .w-off = Aus
    .w-copied-things = Kopiertes
    .w-keep-what-i-copy = Behalten, was ich kopiere
    .w-keep-what-you-copy-here-to = Was du hier kopierst, aufbewahren, um es später auf diesem Gerät wieder einzufügen
    .w-forget-what-i-copied = Vergessen, was ich kopiert habe
    .w-turning-this-off-leaves-what-is = Wenn du das ausschaltest, bleibt, was schon aufbewahrt ist.

d-epn7dy5e = Agent models pane
    .w-agents-answer-with = Agenten antworten mit
    .w-using-the-workspace-default = Die Standardeinstellung des Arbeitsbereichs wird verwendet.
    .w-undo-the-choice = Die Wahl zurücknehmen
    .w-redo-the-choice = Die Wahl wiederherstellen
    .w-sign-in-to-your-ai-account = Bei deinem KI-Konto anmelden
    .w-connect-a-plan-to-this-workspace = Verbinde einen Tarif mit diesem Arbeitsbereich, damit berechtigte Mitglieder seine Modelle nutzen können.
    .w-sign-in-didn-t-finish-try = Die Anmeldung wurde nicht abgeschlossen. Versuche es erneut.
    .w-open-the-page-to-finish-signing = Öffne die Seite, um die Anmeldung abzuschließen
    .w-enter-the-code-there = Gib den Code dort ein:
    .w-copy-code = Code kopieren
    .w-cancel-the-sign-in = Anmeldung abbrechen
    .w-continue-with-chatgpt = Mit ChatGPT fortfahren
    .w-sign-in-with-api-usage-instead = Stattdessen mit API-Nutzung anmelden
    .w-use-your-chatgpt-plan-or-pay = Nutze dein ChatGPT-Abo oder bezahle pro Token über deine OpenAI-Organisation.
    .w-sign-in-to-another-provider = Bei einem anderen Anbieter anmelden
    .w-github-copilot = GitHub Copilot
    .w-google-vertex-ai-or-gemini = Google Vertex AI oder Gemini
    .w-openrouter = OpenRouter
    .w-hugging-face-for-this-computer-s = Hugging Face, für die Modell-Downloads dieses Rechners
    .w-vertex-ai-and-the-gemini-api = Vertex AI und die Gemini-API melden sich mit deinem Google-Konto an, abgerechnet über ein Cloud-Projekt.
    .w-your-google-cloud-project-id = Die Kennung deines Google-Cloud-Projekts
    .w-model-id = Modell-ID
    .w-sign-in-to-vertex-ai = Bei Vertex AI anmelden
    .w-sign-in-to-gemini = Bei Gemini anmelden
    .w-more-for-2 = Mehr zu { $label }
    .w-limits-and-capabilities = Grenzen und Fähigkeiten
    .w-the-most-one-answer-may-take = Das Maximum einer Antwort, in Tokens
    .w-the-runtime-context-in-tokens = Der Laufzeitkontext, in Tokens
    .w-the-plan-s-deadline-in-milliseconds = Die Frist des Plans, in Millisekunden
    .w-sees-images = Sieht Bilder
    .w-calls-tools = Ruft Werkzeuge auf
    .w-no-tools = Keine Werkzeuge
    .w-a-runtime-context-fits-the-model = Ein Laufzeitkontext passt zum Modell und lässt Raum über seiner Antwort. Ein Agent plant nur mit einem Modell, das Werkzeuge aufruft.
    .w-restore-its-own-limits = Eigene Grenzen wiederherstellen
    .w-find-a-model-on-hugging-face = Ein Modell auf Hugging Face finden
    .w-models-downloaded-here-run-on-this = Hier heruntergeladene Modelle laufen auf diesem Rechner. Die Bedingungen eines geschützten Modells werden auf seiner eigenen Seite akzeptiert, und mit einer hinterlegten Hugging-Face-Anmeldung.
    .w-qwen-llama-a-model-s-name = qwen, llama, der Name eines Modells
    .w-gguf-for-llama-cpp = GGUF, für llama.cpp
    .w-safetensors-for-vllm = safetensors, für vLLM
    .w-search = Suchen
    .w-choose = Auswählen
    .w-commit = Commit { $revision }
    .w-its-terms-are-accepted-on-its = Seine Bedingungen werden auf seiner Hugging-Face-Seite akzeptiert.
    .w-this-model-needs-a-hugging-face = Dieses Modell braucht eine Hugging-Face-Anmeldung: melde dich oben zuerst an.
    .w-download = Herunterladen
    .w-no-runtime-here = Keine Laufzeit hier
    .w-the-model-each-kind-of-work = Das Modell für jede Art von Arbeit
    .w-every-kind-of-work-follows-the = Jede Art von Arbeit folgt dem Standard oben, bis sie ein eigenes Modell bekommt.
    .w-a-short-answer = Eine kurze Antwort
    .w-a-whole-task = Eine ganze Aufgabe
    .w-part-of-a-task = Ein Teil einer Aufgabe
    .w-a-message-to-the-agent = Eine Nachricht an den Agenten
    .w-choosing-a-label = Eine Bezeichnung wählen
    .w-tidying-dictation = Diktat glätten
    .w-follows-the-default = Folgt dem Standard
    .w-choose-the-model-for = Das Modell wählen für { $kind_name }
    .w-follow-the-default = Dem Standard folgen
    .w-providers = Anbieter
    .w-no-model-provider-is-set-up = In diesem Arbeitsbereich ist noch kein Modellanbieter eingerichtet.
    .w-more-for = Mehr zu { $name }
    .w-make-it-the-default = Als Standard festlegen
    .w-stop-offering-it-to-agents = Nicht mehr für Agenten anbieten
    .w-offer-it-to-agents = Für Agenten anbieten
    .w-ask-it-for-its-models-again = Erneut nach seinen Modellen fragen
    .w-add-a-model-by-hand = Ein Modell von Hand hinzufügen
    .w-edit-this-provider = Diesen Anbieter bearbeiten
    .w-remove-its-key = Seinen Schlüssel entfernen
    .w-keep-its-key = Seinen Schlüssel speichern
    .w-sign-out = Abmelden
    .w-remove-this-provider = Diesen Anbieter entfernen
    .w-the-key-gave-you = Der Schlüssel, den { $name } dir gegeben hat
    .w-keep-the-key = Schlüssel speichern
    .w-cancel = Abbrechen
    .w-the-model-s-id-as-names = Die Kennung des Modells, wie { $name } sie nennt
    .w-add-the-model = Das Modell hinzufügen
    .w-the-provider-s-name = Der Name des Anbieters
    .w-the-base-url-every-request-goes = Die Basis-URL, an die jede Anfrage geht
    .w-openai-compatible-api = OpenAI-kompatible API
    .w-anthropic-s-api = Anthropics API
    .w-save = Speichern
    .w-a-key-is-kept-for-the = Ein Schlüssel gehört zu der Adresse, für die er eingegeben wurde; eine neue Adresse verhindert, dass er gesendet wird, bis sein Schlüssel erneut gespeichert ist.
    .w-models-this-computer-runs = Modelle auf diesem Rechner
    .w-installed-here-and-served-by-this = Hier installiert und vom eigenen Modelldienst dieses Rechners bereitgestellt, sodass ihre Antworten von dieser Maschine kommen. In einen Arbeitsbereich verknüpft, nutzen alle seine Geräte sie, wo der Arbeitsbereich auch gehalten wird.
    .w-this-computer-s-model-service-did = Der Modelldienst dieses Rechners hat nicht geantwortet.
    .w-set-up-the-accelerator-this-computer = Den Beschleuniger einrichten, den dieser Rechner braucht
    .w-preparing-the-accelerator-this-computer-needs = Der Beschleuniger, den dieser Rechner braucht, wird vorbereitet.
    .w-the-accelerator-is-ready-after-this = Der Beschleuniger ist nach einem Neustart dieses Rechners bereit.
    .w-to-download = { $size } zum Herunterladen
    .w-install = Installieren
    .w-at-its-licence-page = { $license }, auf seiner Lizenzseite
    .w-the-model-s-licence = Die Lizenz des Modells
    .w-no-model-is-installed-on-this = Auf diesem Rechner ist noch kein Modell installiert.
    .w-stop = Stoppen
    .w-in-use = In Gebrauch
    .w-use-it = Verwenden
    .w-start = Starten
    .w-remove = Entfernen
    .w-looking-for-the-models-this-computer = Die Modelle dieses Rechners werden gesucht …
    .w-add-a-provider = Anbieter hinzufügen
    .w-a-provider-where-models-answer-directly = Ein Anbieter, bei dem Modelle direkt antworten: eine gehostete API mit Schlüssel oder ein Server auf diesem Gerät oder in deinem Netz. Der Schlüssel wird im Tresor dieses Arbeitsbereichs gehalten, nie in diesem Fenster.

d-yydkle3t = Modellworte
    .w-agents-use-this-one = Agenten verwenden diesen

d-hetc367a = Worte zum Hub
    .w-downloads = { $downloads } Downloads

d-oorslcxx = Worte zum Protokoll
    .w-anthropic-s-api = Anthropics API
    .w-openai-compatible-api = OpenAI-kompatible API

d-jzowamau = Worte zur lokalen Eignung
    .w-runs-well-here = Läuft hier gut
    .w-fits-here = Passt hierher
    .w-fits-but-close = Passt, aber knapp
    .w-too-large-for-this-computer = Zu groß für diesen Rechner

d-ytalmtyb = Worte zum lokalen Fortschritt
    .w-downloading = { $size_of } werden heruntergeladen
    .w-installing = Wird installiert
    .w-running = Läuft
    .w-running-at = Läuft unter { $endpoint }
    .w-installed-not-running = Installiert, läuft nicht
    .w-failed = Fehlgeschlagen: { $message }
    .w-failed-2 = Fehlgeschlagen
    .w-not-set-up = Nicht eingerichtet

d-i67tvpqg = Settings window
    .w-device = Gerät
    .w-all-settings = Alle Einstellungen
    .w-this-device = Dieses Gerät
    .w-hardware-server = Hardware & Server
    .w-device-server = Geräteserver
    .w-your-devices = Deine Geräte
    .w-configuring = { $label } wird konfiguriert
    .w-diagnostics = Diagnose
    .w-settings = Einstellungen
    .w-connectivity = Verbindungen
    .w-network = Netzwerk
    .w-bluetooth = Bluetooth
    .w-data-usage = Datennutzung
    .w-devices = Geräte
    .w-displays = Bildschirme
    .w-sound = Ton
    .w-speakers = Lautsprecher
    .w-power = Energieversorgung
    .w-printers = Drucker
    .w-drives = Laufwerke
    .w-this-device-s-server = Der Server dieses Geräts
    .w-keyboard-and-pointing = Tastatur und Zeigen
    .w-personal = Persönlich
    .w-appearance = Erscheinungsbild
    .w-themes = Themen
    .w-shell = Shell
    .w-accessibility = Bedienungshilfen
    .w-notifications = Benachrichtigungen
    .w-keyboard-shortcuts = Tastenkürzel
    .w-region-and-formats = Region und Formate
    .w-spelling-and-text = Rechtschreibung und Text
    .w-default-apps = Standard-Apps
    .w-date-and-time = Datum und Uhrzeit
    .w-workspace = Arbeitsbereich
    .w-people-and-access = Personen und Zugriff
    .w-content-limits = Inhaltsgrenzen
    .w-accounts-and-access = Konten und Zugriff
    .w-accounts = Konten
    .w-billing = Abrechnung
    .w-users = Benutzer
    .w-permissions = Berechtigungen
    .w-apps = Apps
    .w-agent-models = Agentenmodelle
    .w-devices-and-access = Geräte und Zugriff
    .w-continuity = Kontinuität
    .w-system = System
    .w-firmware = Firmware
    .w-compatibility = Kompatibilität
    .w-disk-unlock = Entsperren der Festplatte
    .w-storage = Speicher
    .w-updates = Aktualisierungen
    .w-about = Über
    .w-could-not-be-read = { $what } konnte nicht gelesen werden
    .w-connected-accounts = Verbundene Konten
    .w-you-have-no-accounts-yet-add = Du hast noch keine Konten. Füge unten eines hinzu, damit dieser Arbeitsbereich Mail, Kalender und Dateien bekommt.
    .w-mail-and-calendar = Mail und Kalender
    .w-mail = Mail
    .w-calendar = Kalender
    .w-cloud-storage = Cloud-Speicher
    .w-account = Konto
    .w-up-to-date = Auf dem neuesten Stand
    .w-needs-signing-in-again = Anmeldung erforderlich
    .w-needs-signing-in-again-2 = Anmeldung erforderlich: { $words }
    .w-could-not-sync = Synchronisierung fehlgeschlagen
    .w-could-not-sync-2 = Synchronisierung fehlgeschlagen: { $words }
    .w-waiting-for-a-connection = Wartet auf eine Verbindung
    .w-syncing = Synchronisiert
    .w-not-synced-yet = Noch nicht synchronisiert
    .w-paused = Pausiert
    .w-more-for = Mehr für { $name }
    .w-edit = Bearbeiten
    .w-sign-in-again-on-google-s = Auf Googles Seite erneut anmelden
    .w-sign-in-again-on-microsoft-s = Auf Microsofts Seite erneut anmelden
    .w-sign-in-again = Erneut anmelden
    .w-check-the-server = Server prüfen
    .w-use-it-for-calendar = Für Kalender verwenden
    .w-mount-its-files-in-files = Dateien in Dateien einbinden
    .w-keep-its-files-in-sync = Seine Dateien synchron halten
    .w-import-its-files-once = Seine Dateien einmal importieren
    .w-sync-now = Jetzt synchronisieren
    .w-resume-sync = Synchronisierung fortsetzen
    .w-pause-sync = Synchronisierung pausieren
    .w-open-its-files-in-files = Seine Dateien in Dateien öffnen
    .w-choose-calendars = Kalender auswählen
    .w-remove = { $name } entfernen
    .w-account-connected-in = { $label }-Konto, verbunden in { $app_name }
    .w-forget = { $name } vergessen
    .w-nobody-holds-this-connection = Niemand hält diese Verbindung
    .w-reconnect = Erneut verbinden
    .w-calendars-of = Kalender von { $name }
    .w-the-calendars-that-show-in-calendar = Die Kalender, die im Kalender erscheinen. Die übrigen halten ihre Termine daraus heraus.
    .w-its-server-holds-no-calendars-this = Sein Server hält keine Kalender, die dieser Arbeitsbereich zeigen kann.
    .w-shown-in-calendar = Im Kalender sichtbar
    .w-hidden-from-calendar = Im Kalender ausgeblendet
    .w-hide = Ausblenden
    .w-show = Anzeigen
    .w-done = Fertig
    .w-add-an-account = Ein Konto hinzufügen
    .w-an-account-s-password-is-sealed = Das Passwort eines Kontos wird im Tresor dieses Arbeitsbereichs versiegelt. Jedes Mitglied liest das Konto, und niemand liest sein Passwort zurück.
    .w-leave-the-password-empty-to-keep = Lass das Passwort leer, um das im Tresor des Arbeitsbereichs gespeicherte zu behalten. Ein geänderter Posteingangsserver braucht das Passwort für diesen Server.
    .w-the-name-shown-for-it-such = Der angezeigte Name, etwa Arbeit
    .w-the-address-such-as-you-example = Die Adresse, etwa du@example.com
    .w-the-sign-in-name-when-it = Der Anmeldename, wenn er nicht die Adresse ist
    .w-its-password-or-app-password = Das Passwort oder App-Passwort
    .w-the-incoming-server-such-as-imap = Der Posteingangsserver, etwa imap.example.org:993
    .w-the-outgoing-server-such-as-smtp = Der Postausgangsserver, etwa smtp.example.org:465
    .w-other-names-it-sends-as-separated = Weitere Namen, unter denen es sendet, durch Kommas getrennt
    .w-servers-left-empty-are-worked-out = Leere Server werden aus der Adresse ermittelt. Der Port eines Servers nach einem Doppelpunkt wird so verwendet, wie er geschrieben steht.
    .w-use-a-password-from-passwords = Ein Passwort aus Passwörter verwenden
    .w-or-approve-this-workspace-on-your = Oder bestätige diesen Arbeitsbereich auf der eigenen Seite deines Mail-Anbieters, ohne hier ein Passwort einzutippen.
    .w-google-asks-on-its-own-page = Google fragt auf seiner eigenen Seite. Wer Mail verbindet, erlaubt Tilo, Gmail-Nachrichten zu lesen, zu senden und zu löschen; verweigert Google den Zugriff oder lässt sich das Postfach nicht prüfen, wird nichts gespeichert.
    .w-sign-in-with-google = Mit Google anmelden
    .w-sign-in-with-microsoft = Mit Microsoft anmelden
    .w-open-the-sign-in-page = Anmeldeseite öffnen
    .w-waiting-for-you-to-approve-it = Warte auf deine Bestätigung im Browser. Das Konto verbindet sich, sobald du es tust.
    .w-cancel-the-sign-in = Anmeldung abbrechen
    .w-chosen = Gewählt
    .w-use-it = Verwenden
    .w-add-from-passwords = Aus Passwörter hinzufügen
    .w-add-the-account = Konto hinzufügen
    .w-save-the-account = Konto speichern
    .w-cancel = Abbrechen
    .w-mail-calendars-and-cloud-storage-are = Mail, Kalender und Cloud-Speicher werden hier einmal für den gesamten Arbeitsbereich verbunden.
    .w-email = E-Mail
    .w-calendar-server-caldav = Kalenderserver (CalDAV)
    .w-nextcloud = Nextcloud
    .w-google-drive = Google Drive
    .w-onedrive = OneDrive
    .w-dropbox = Dropbox
    .w-icloud-drive = iCloud Drive
    .w-webdav = WebDAV
    .w-connect-a-nextcloud-server = Nextcloud-Server verbinden
    .w-connect-google-drive = Google Drive verbinden
    .w-connect-onedrive = OneDrive verbinden
    .w-connect-dropbox = Dropbox verbinden
    .w-connect-icloud-drive = iCloud Drive verbinden
    .w-connect-an-account = Konto verbinden
    .w-icloud = iCloud
    .w-add-account = Konto hinzufügen
    .w-apple-id-email-address = Apple-ID-E-Mail-Adresse
    .w-app-specific-password = App-spezifisches Passwort
    .w-icloud-mail-and-calendar-take-an = iCloud Mail und Kalender brauchen ein app-spezifisches Passwort. Erstelle eines auf Apples Kontoseite unter „Anmeldung und Sicherheit“ und füge es hier ein.
    .w-connect-a-calendar-server = Kalenderserver verbinden
    .w-connect-icloud-mail-and-calendar = iCloud Mail und Kalender verbinden
    .w-connect-an-email-account = E-Mail-Konto verbinden
    .w-edit-the-account = Konto bearbeiten
    .w-edit-2 = { $name } bearbeiten
    .w-sign-in-to-again = Erneut bei { $signing_again } anmelden
    .w-connect-a-webdav-server = WebDAV-Server verbinden
    .w-the-server-s-address-its-user = Die Adresse des Servers, sein Benutzername und sein Passwort. Seine Dateien werden in Dateien eingebunden.
    .w-the-server-s-address-its-user-2 = Die Adresse des Servers, sein Benutzername und sein Passwort. Seine Dateien werden in Dateien eingebunden.
    .w-your-apple-id-and-its-password = Deine Apple-ID und ihr Passwort. Apple sendet einen Bestätigungscode an deine Geräte; die Dateien von iCloud Drive werden in Dateien eingebunden.
    .w-the-server-s-address-approve-this = Die Adresse des Servers. Bestätige diesen Arbeitsbereich auf der Seite, die Nextcloud öffnet; seine Dateien und Kalender werden übernommen.
    .w-approve-this-workspace-in-the-page = Bestätige diesen Arbeitsbereich auf der Seite, die der Anbieter öffnet. Seine Dateien werden in Dateien eingebunden.
    .w-server-address = Serveradresse
    .w-such-as-https-cloud-example-org = Etwa https://cloud.example.org
    .w-such-as-dav-example-org = Etwa dav.example.org
    .w-your-apple-id = Deine Apple-ID
    .w-the-server-s-user-name = Der Benutzername des Servers
    .w-the-name-shown-for-it = Der angezeigte Name
    .w-read-only-nothing-is-ever-written = Nur lesen: auf diesen Server wird nie geschrieben
    .w-connect = Verbinden
    .w-continue = Weiter
    .w-waiting-for-you-to-approve-it-2 = Wartet auf deine Freigabe im Browser. Bis dahin wird nichts weiter aufbewahrt.
    .w-the-code-you-were-sent = Der Code, den du erhalten hast
    .w-finish-signing-in = Anmeldung abschließen
    .w-sftp-server = SFTP-Server
    .w-windows-share-smb = Windows-Freigabe (SMB)
    .w-ftps-server = FTPS-Server
    .w-connect-an-sftp-server = SFTP-Server verbinden
    .w-connect-a-windows-share = Windows-Freigabe verbinden
    .w-connect-an-ftps-server = FTPS-Server verbinden
    .w-the-server-s-address-your-user = Die Adresse des Servers, dein Benutzername und dein Passwort oder privater Schlüssel. Seine Dateien werden in Dateien eingebunden.
    .w-the-server-s-address-the-share = Die Adresse des Servers, der Name der Freigabe und ihr Benutzername mit Passwort, oder eine Gastfreigabe. Ihre Dateien werden in Dateien eingebunden.
    .w-the-server-s-address-its-user-3 = Die Adresse des Servers, sein Benutzername und sein Passwort. FTPS überträgt das Passwort nur über TLS; eine einfache ftp://-Adresse wird abgelehnt.
    .w-the-share-s-name = Der Name der Freigabe
    .w-your-private-key-pasted = Dein privater Schlüssel, eingefügt
    .w-its-password-or-private-key = Dein Passwort oder privater Schlüssel
    .w-a-guest-share-no-password-is = Eine Gastfreigabe: kein Passwort wird verwendet
    .w-sign-in-with-a-private-key = Mit einem privaten Schlüssel statt eines Passworts anmelden
    .w-such-as-ssh-files-example-org = Etwa ssh://files.example.org:22
    .w-such-as-smb-files-example-org = Etwa smb://files.example.org und Freigabe docs
    .w-such-as-ftps-files-example-org = Etwa ftps://files.example.org:21
    .w-trust = Vertrauen
    .w-check-the-server-s-key = Den Schlüssel des Servers prüfen
    .w-this-is-not-s-key = Dies ist nicht der Schlüssel von { $host_key_host }
    .w-the-key-presents-has-changed-nothing = Der Schlüssel, den { $host_key_host } jetzt zeigt, hat sich geändert. An den Server wurde nichts gesendet.
    .w-the-key-this-account-trusts = Der Schlüssel, dem dieses Konto vertraut
    .w-the-key-the-server-presents-now = Der Schlüssel, den der Server jetzt zeigt
    .w-close = Schließen
    .w-check-that-this-is-s-key = Prüfe, ob dies der Schlüssel von { $host_key_host } ist
    .w-compare-it-with-the-key-your = Vergleiche ihn mit dem Schlüssel, den dir die Administration des Servers gegeben hat. Bis du ihm vertraust, wird nichts gesendet.
    .w-the-key-presents-is-the-one = Der Schlüssel, den { $host_key_host } zeigt, ist der, dem dieses Konto vertraut
    .w-you-have-no-calendar-accounts-yet = Du hast noch keine Kalenderkonten. Füge unten eines hinzu, damit dieser Arbeitsbereich seine Kalender bekommt.
    .w-calendar-accounts-are-connected-here-once = Kalenderkonten werden hier einmal für den ganzen Arbeitsbereich verbunden.
    .w-add-a-calendar-account = Ein Kalenderkonto hinzufügen
    .w-the-account-was-not-added = Das Konto wurde nicht hinzugefügt

d-xl4iwqcj = Billing pane
    .w-billing = Abrechnung
    .w-reading-your-account = Dein Konto wird gelesen…
    .w-your-host-could-not-be-reached = Dein Host war nicht erreichbar.
    .w-your-plan-and-invoices-are-still = Dein Tarif und deine Rechnungen stehen weiterhin auf der Seite deines Hosts; dieses Gerät fragt von selbst erneut.
    .w-your-workspaces-run-here-itself-so = Deine Arbeitsbereiche laufen hier selbst, es ist also nichts zu bezahlen.
    .w-you-are-not-signed-in-to = Du bist bei diesem Host noch nicht angemeldet.

d-kadmahz3 = Account section
    .w-plan = Tarif
    .w-no-plan-yet = Noch kein Tarif
    .w-card = Karte
    .w-none-yet = Noch keine
    .w-card-2 = Karte ·· { $card_last4 }
    .w-on-file = Hinterlegt
    .w-linux-machines-this-month = Linux-Rechner diesen Monat
    .w-of = { $machine_time } von { $machine_time2 }
    .w-credit = Guthaben
    .w-you-are-asked-for-a-card = Du wirst erst nach einer Karte gefragt, wenn etwas einen Linux-Rechner braucht.

d-7fnspoti = Invoices section
    .w-invoices = Rechnungen
    .w-no-invoices-yet = Noch keine Rechnungen.
    .w-issued = { $invoice_status }, ausgestellt am { $day }
    .w-open = Öffnen

d-ayjjjula = Manage button
    .w-manage-billing = Abrechnung verwalten
    .w-add-a-card = Karte hinterlegen

d-it7ghy7h = Open an invoice
    .doc = Öffnet eine der Rechnungen des Kontos auf der Seite des Anbieters.

d-it7ghy7h-account = Konto

d-it7ghy7h-invoice = Rechnung

d-rcoi5ao3 = Open the billing page
    .doc = Öffnet die Seite des Anbieters, auf der sich Karte, Tarif und Rechnungen ändern, in der App, die Webadressen öffnet: die eigene Seite des Anbieters, nie ein Formular von Tilo.

d-rcoi5ao3-account = Konto

d-3kdmehdt = Machine time
    .w-hr-min = { $hours } Std. { $minutes } Min.
    .w-hr = { $hours } Std.
    .w-min = { $minutes } Min.
    .w-s = { $seconds } Sek.

d-j6hm37ag = Invoice status
    .w-paid = Bezahlt
    .w-past-due = Überfällig
    .w-void = Storniert
    .w-due = Fällig

d-azovfqdu = Appearance pane
    .w-look = Erscheinungsbild
    .w-mode = Modus
    .w-the-look-the-whole-desktop-takes = Der Look des ganzen Schreibtischs; automatisch folgt der Sonne
    .w-automatic = Automatisch
    .w-light = Hell
    .w-dark = Dunkel
    .w-high-contrast = Hoher Kontrast
    .w-stronger-ink-and-surfaces-for-everything = Kräftigere Tinte und Flächen für alles Gezeichnete
    .w-reduce-motion = Bewegung reduzieren
    .w-turn-animations-down-for-a-screen = Animationen dämpfen, für einen Bildschirm, dem leichter zu folgen ist
    .w-reduce-transparency = Transparenz verringern
    .w-draw-panels-solid-instead-of-seeing = Panels deckend zeichnen, statt durch sie zu sehen
    .w-text-size = Textgröße
    .w-the-size-of-text-everywhere-before = Die Textgröße überall, vor der einer App
    .w-control-size = Größe der Bedienelemente
    .w-how-large-buttons-switches-and-rows = Wie groß Schaltflächen, Schalter und Zeilen sind
    .w-accent = Akzent
    .w-red = Rot
    .w-orange = Orange
    .w-amber = Bernstein
    .w-olive = Olivgrün
    .w-green = Grün
    .w-teal = Türkis
    .w-cyan = Cyan
    .w-sky-blue = Himmelblau
    .w-blue = Blau
    .w-violet = Violett
    .w-magenta = Magenta
    .w-pink = Rosa
    .w-the-colour-presses-and-selections-take = Die Farbe von Drücken und Auswahlen
    .w-follow-the-theme = Dem Design folgen
    .w-interface-face = Schrift der Oberfläche
    .w-the-typeface-the-desktop-is-drawn = Die Schrift, in der der Schreibtisch gezeichnet wird
    .w-preview = Vorschau
    .w-a-desktop-drawn-in-the-themes = Ein Schreibtisch in den Themes deiner Modi und in dem Theme, das dieses Gerät jetzt verwendet; er folgt jeder Änderung, während du sie machst.
    .w-light-mode = Heller Modus
    .w-tilo-light = tilo-light
    .w-dark-mode = Dunkler Modus
    .w-tilo-dark = tilo-dark
    .w-in-use-now = Derzeit in Gebrauch
    .w-reading = Lesen
    .w-wallpaper = Hintergrundbild
    .w-could-not-be-read = { $what } konnte nicht gelesen werden
    .w-the-pictures-tilo-ships-are-not = Die von Tilo mitgelieferten Bilder sind auf diesem Computer nicht installiert.
    .w-where-it-shows = Wo es erscheint
    .w-behind-the-windows-at-the-lock = Hinter den Fenstern, auf dem Sperrbildschirm oder beides
    .w-desktop = Schreibtisch
    .w-lock-screen = Sperrbildschirm
    .w-both = Beides
    .w-whose-wallpaper = Wessen Hintergrundbild
    .w-the-one-this-workspace-shows-or = Das dieses Arbeitsbereichs oder das jedes Arbeitsbereichs
    .w-this-workspace = Dieser Arbeitsbereich
    .w-every-workspace = Jeder Arbeitsbereich
    .w-distinguish-similar-letters = Ähnliche Buchstaben unterscheiden
    .w-set-i-l-1-0-and = I, l, 1, 0 und O in jedem Text unterscheiden
    .w-windows-and-panels = Fenster und Panels
    .w-let-the-theme-s-translucency-show = Die Durchsichtigkeit des Themas zeigen; 0 zeichnet sie deckend
    .w-translucency = Transluzenz
    .w-force-high-contrast-colours = Kontrastreiche Farben erzwingen
    .w-the-accessibility-palette-over-whatever-theme = Die Bedienhilfe-Palette über jedem angezeigten Theme
    .w-day-and-night = Tag und Nacht
    .w-where-the-day-ends = Wo der Tag endet
    .w-what-automatic-light-and-dark-and = Wonach sich automatisch hell und dunkel und das Nachtlicht richten
    .w-follow-the-sun = Der Sonne folgen
    .w-fixed-times = Feste Zeiten
    .w-sunrise = Sonnenaufgang
    .w-when-the-day-starts-as-a = Wann der Tag beginnt, wie eine Uhr es zeigt; es gilt, wenn der Sonne nicht gefolgt werden kann
    .w-sunset = Sonnenuntergang
    .w-when-the-night-starts-as-a = Wann die Nacht beginnt, wie eine Uhr es zeigt; es gilt, wenn der Sonne nicht gefolgt werden kann
    .w-following-the-sun-today-s-times = Der Sonne folgend stammen die heutigen Zeiten vom Ort, den Ihre Zeitzone nennt. Ohne einen gelten die festen Zeiten oben.
    .w-vim-keys = Vim-Tasten
    .w-move-between-what-shows-with-h = Mit h, j, k und l zwischen dem Gezeigten wechseln
    .w-hide-the-top-bar = Obere Leiste ausblenden
    .w-give-the-screen-to-what-it = Den Bildschirm dem geben, was er auf diesem Gerät zeigt
    .w-show-control-hints = Bedienhinweise zeigen
    .w-a-short-tip-beside-a-control = Ein kurzer Tipp neben einem Bedienelement, wenn er zum ersten Mal hilft
    .w-tips-you-have-seen = Gesehene Tipps
    .w-show-every-control-hint-again-as = Alle Bedienhinweise wieder zeigen, wie beim ersten Mal
    .w-show-them-again = Wieder zeigen
    .w-widgets = Widgets
    .w-music = Musik
    .w-what-is-playing-on-this-device = Was auf diesem oder einem anderen deiner Geräte läuft, mit eigener Steuerung
    .w-people-here = Personen hier
    .w-who-else-is-in-this-workspace = Wer sonst in diesem Arbeitsbereich ist
    .w-calendar = Kalender
    .w-today-and-the-month-around-it = Heute und der Monat darum
    .w-system-load = Systemlast
    .w-this-machine-s-processors-memory-and = Prozessoren, Speicher und Wärme dieses Rechners
    .w-use-your-own-picture = Eigenes Bild verwenden…
    .w-your-picture = Dein Bild
    .w-default = Standard
    .w-hyperlegible = Besonders lesbar

d-fv3yim6v = Notifications pane
    .w-do-not-disturb = Nicht stören
    .w-hold-every-banner-until-it-is = Jeden Hinweis halten, bis er ausgeschaltet wird
    .w-banners = Banner
    .w-show-banners = Banner zeigen
    .w-say-what-happened-as-it-happens = Sagen, was geschieht, sobald es geschieht
    .w-show-what-it-says = Zeigen, was er sagt
    .w-let-a-banner-carry-the-message = Einen Hinweis die Nachricht tragen lassen, um die es geht
    .w-show-on-the-lock-screen = Auf dem Sperrbildschirm zeigen
    .w-let-a-banner-arrive-while-the = Einen Hinweis ankommen lassen, während der Bildschirm gesperrt ist
    .w-show-counts = Zahlen zeigen
    .w-a-count-on-an-app-s = Eine Zahl am Symbol einer App für Ungelesenes
    .w-sounds = Töne
    .w-play-sounds = Töne abspielen
    .w-a-sound-with-what-happens-in = Ein Ton zu dem, was geschieht, aus dem eigenen Satz des Systems
    .w-apps = Apps
    .w-an-app-follows-the-rules-above = Eine App folgt den Regeln oben, bis ihr eine eigene gegeben wird.
    .w-mute-for-8-hours = 8 Stunden stumm
    .w-unmute = Ton an
    .w-its-rules = Seine Regeln
    .w-on = An
    .w-off = Aus
    .w-a-sound-with-what-happens = Ein Ton, wenn etwas geschieht
    .w-a-count-on-its-icon-for = Eine Zahl am Symbol für das, was ungelesen ist
    .w-your-other-devices = Deine anderen Geräte
    .w-let-it-reach-this-person-s = Die anderen Geräte dieser Person erreichen lassen
    .w-during-quiet-hours = Während der Ruhezeiten
    .w-let-it-reach-you-while-the = Dich erreichen lassen, solange die Ruhezeiten gelten
    .w-a-priority-contact-s-message = Die Nachricht eines wichtigen Kontakts
    .w-let-a-message-from-a-priority = Eine Nachricht eines wichtigen Kontakts durchlassen
    .w-follow-the-rules-above-again = Wieder den Regeln oben folgen
    .w-an-app-s-id-such-as = Die Kennung einer App, etwa so.tilo.notes
    .w-not-muted = Nicht stumm
    .w-for-1-hour = Für 1 Stunde
    .w-for-8-hours = Für 8 Stunden
    .w-for-24-hours = Für 24 Stunden
    .w-for-how-long = Gültigkeit
    .w-mute-it = Stumm schalten
    .w-add-this-app = Diese App hinzufügen
    .w-quiet-hours = Ruhezeiten
    .w-hold-banners-and-sounds-between-the = Hinweise und Töne zwischen den folgenden Stunden zurückhalten
    .w-from = Ab
    .w-minutes-after-midnight-the-quiet-starts = Minuten nach Mitternacht, an denen die Ruhe beginnt
    .w-minutes-after-midnight = Minuten nach Mitternacht
    .w-until = Bis
    .w-minutes-after-midnight-the-quiet-ends = Minuten nach Mitternacht, an denen die Ruhe endet
    .w-quiet-between-and = Ruhe zwischen { $quiet_clock } und { $quiet_clock2 }, { $quiet_days }.
    .w-on-these-days = An diesen Tagen
    .w-every-day-weekdays-or-the-weekend = Jeden Tag, an Werktagen oder am Wochenende
    .w-days = Tage
    .w-every-day = Jeden Tag
    .w-weekdays = Werktags
    .w-weekend = Am Wochenende
    .w-priority-apps-still-come-through = Prioritäts-Apps kommen weiterhin durch
    .w-an-app-or-a-person-marked = Eine als Priorität markierte App oder Person erreicht dich trotzdem

d-utmybuy7 = Displays pane
    .w-layout = Layout
    .w-your-screens-across-your-devices-drag = Ihre Bildschirme über Ihre Geräte hinweg. Ziehen Sie einen dorthin, wo er stehen soll: Dieses Gerät behält das Layout seiner eigenen Bildschirme, und die Bildschirme eines anderen Geräts wandern gemeinsam.
    .w-extend-across-them = Über sie erweitern
    .w-mirror-them = Sie spiegeln
    .w-only-the-built-in-screen = Nur der eingebaute Bildschirm
    .w-only-the-external-screens = Nur die externen Bildschirme
    .w-a-device-has-not-said-what = Ein Gerät hat noch nicht gesagt, welche Bildschirme es hat.
    .w-number-the-screens = Die Bildschirme nummerieren
    .w-the-display-sheet = Das Bildschirmblatt
    .w-each-screen-s-place-in-your = Der Platz jedes Bildschirms in deiner Anordnung
    .w-a-screen-left-out-keeps-its = Ein ausgelassener Bildschirm behält seine eigene Anordnung auf seinem Gerät; die hier platzierten stehen zusammen, in dieser Reihenfolge, über deine Geräte hinweg.
    .w-no-screen-has-been-placed-in = Noch kein Bildschirm ist in deiner gemeinsamen Anordnung platziert.
    .w-in-the-layout-number = In der Anordnung, Nummer { $order }
    .w-left-out = Ausgelassen
    .w-leave-it-out = Auslassen
    .w-put-it-in = Einfügen
    .w-earlier = Früher
    .w-later = Später
    .w-a-change-being-tried = Eine Änderung wird ausprobiert
    .w-the-desktop-is-trying-new-display = Der Desktop probiert neue Bildschirmeinstellungen aus. Behalten Sie sie, oder lassen Sie die vorherigen zurückkommen, auf der erschienenen Bestätigung.
    .w-keep-these-settings = Diese Einstellungen behalten
    .w-put-them-back = Sie zurücksetzen
    .w-the-screen-picked = Der gewählte Bildschirm
    .w-resolution = Auflösung
    .w-how-many-pixels-it-shows = Wie viele Pixel er zeigt
    .w-refresh-rate = Bildwiederholrate
    .w-how-often-it-draws-a-new = Wie oft er ein neues Bild zeichnet
    .w-scale = Skalierung
    .w-how-large-it-draws-what-it = Wie groß er zeigt, was auf ihm ist
    .w-rotation = Drehung
    .w-which-way-its-picture-is-turned = Wie sein Bild gedreht ist
    .w-upright = Aufrecht
    .w-hdr = HDR
    .w-brighter-highlights-and-richer-colour-for = Lebendigere Spitzlichter und reichere Farben für HDR-Spiele, Videos und Fotos
    .w-sdr-content-brightness = Helligkeit von SDR-Inhalten
    .w-how-bright-everything-that-is-not = Wie hell alles aussieht, was nicht HDR ist, während HDR an ist
    .w-variable-refresh-rate = Variable Bildwiederholrate
    .w-turns-on-by-itself-for-fullscreen = Schaltet sich für Vollbildspiele und -videos von selbst ein
    .w-colour-profile = Farbprofil
    .w-system-default = Systemstandard
    .w-the-colours-it-shows-as-the = Die Farben, die er zeigt, wie der Bildschirm vermessen wurde
    .w-make-it-the-primary-screen = Zum Hauptbildschirm machen
    .w-another-device-s-screen = Ein Bildschirm eines anderen Geräts
    .w-this-device = Dieses Gerät
    .w-automatic-brightness = Automatische Helligkeit
    .w-follow-the-light-in-the-room = Dem Licht im Raum folgen
    .w-no-ambient-light-sensor-detected-on = Kein Umgebungslichtsensor auf diesem Gerät gefunden
    .w-this-device-has-no-ambient-light = Dieses Gerät hat keinen Umgebungslichtsensor, daher kann seine Helligkeit nicht dem Raum folgen.
    .w-rotation-lock = Drehsperre
    .w-keep-the-picture-as-it-is = Das Bild beim Drehen des Geräts so lassen, wie es ist
    .w-display-tools = Anzeigeprogramme
    .w-these-programs-can-make-risky-display = Diese Programme können riskante Bildschirmänderungen vornehmen, ohne dass Sie sie behalten müssen.
    .w-ask-again = Wieder fragen
    .w-night-light = Nachtlicht
    .w-warm-the-screen-s-colours-in = Die Farben des Bildschirms abends wärmen
    .w-warmth = Wärme
    .w-how-far-toward-amber-the-screen = Wie weit der Bildschirm ins Bernsteinfarbene geht
    .w-subtle = Dezent
    .w-warm = Warm
    .w-very-warm = Sehr warm
    .w-follow-the-evening = Dem Abend folgen
    .w-turn-on-at-sunset-and-off = Bei Sonnenuntergang ein- und bei Sonnenaufgang von selbst ausschalten

d-o7rqadc5 = Sound pane
    .w-output = Ausgabe
    .w-unmute = Ton an
    .w-mute = Stumm
    .w-volume = Lautstärke
    .w-playing-here = Spielt hier
    .w-play-a-test-sound-on = Einen Testton auf { $label } abspielen
    .w-speaker-test = Lautsprechertest
    .w-a-short-quiet-tone-in-one = Ein kurzer, leiser Ton in einem Ohr, damit du hörst, welche Seite es ist
    .w-left = Links
    .w-right = Rechts
    .w-sound-cards = Soundkarten
    .w-the-profile-the-card-runs-its = Das Profil der Karte: ihre Lautsprecher, Kopfhörer oder Raumklang
    .w-the-profile = Das Profil
    .w-input = Eingabe
    .w-unmute-the-microphone = Mikrofon einschalten
    .w-mute-the-microphone = Mikrofon stummschalten
    .w-microphone = Mikrofon
    .w-recording-here = Nimmt hier auf
    .w-meters = Pegelanzeigen
    .w-microphone-level = Mikrofonpegel
    .w-stop-listening = Nicht mehr hören
    .w-listen-to-the-microphone = Auf das Mikrofon hören
    .w-no-microphone-is-chosen-above = Oben ist kein Mikrofon gewählt.
    .w-output-level = Ausgangspegel
    .w-balance-and-shape = Balance und Form
    .w-balance = Balance
    .w-which-side-the-sound-favours-the = Welche Seite der Ton bevorzugt; die Mitte ist gleichmäßig
    .w-one-channel = Ein Kanal
    .w-play-the-same-sound-from-every = Denselben Ton aus jedem Lautsprecher spielen
    .w-echo-cancellation = Echounterdrückung
    .w-take-the-speakers-out-of-what = Die Lautsprecher aus dem herausnehmen, was das Mikrofon hört
    .w-system-sounds = Systemklänge
    .w-play-them = Sie spielen
    .w-a-sound-for-a-message-a = Ein Ton für eine Nachricht, einen Bildschirmabzug, eine Verbindung
    .w-their-volume = Ihre Lautstärke
    .w-how-loud-the-system-s-own = Wie laut die eigenen Töne des Systems sind
    .w-system-sound-volume = Lautstärke der Systemtöne
    .w-theme = Thema
    .w-which-set-of-sounds-they-come = Aus welchem Satz von Tönen sie kommen
    .w-sound-theme = Klangthema
    .w-notifications = Mitteilungen
    .w-a-sound-when-a-notification-arrives = Ein Ton, wenn eine Mitteilung ankommt
    .w-new-messages = Neue Nachrichten
    .w-a-sound-when-a-message-arrives = Ein Ton, wenn eine Nachricht ankommt
    .w-volume-change-feedback = Rückmeldung bei Lautstärkeänderung
    .w-a-tick-as-the-volume-changes = Ein Ticken, wenn sich die Lautstärke ändert
    .w-screenshot-shutter = Auslöser für Bildschirmabzüge
    .w-a-shutter-sound-when-a-screenshot = Ein Auslösegeräusch bei einem Bildschirmabzug
    .w-device-connected = Gerät verbunden
    .w-a-sound-when-a-device-is = Ein Ton, wenn ein Gerät eingesteckt wird
    .w-device-disconnected = Gerät getrennt
    .w-a-sound-when-a-device-is-2 = Ein Ton, wenn ein Gerät abgezogen wird
    .w-low-battery = Niedriger Akkustand
    .w-a-warning-sound-when-the-battery = Ein Warnton, wenn der Akku zur Neige geht
    .w-errors = Fehler
    .w-a-sound-when-something-fails = Ein Ton, wenn etwas fehlschlägt

d-dbt5oqo6 = Power pane
    .w-battery = Akku
    .w-minutes-left = Noch { $left } Minuten
    .w-battery-health = Batteriezustand
    .w-charge-cycles = Ladezyklen
    .w-each-is-a-full-charge-and = { $cycles }; jeder ist eine volle Ladung und Entladung
    .w-capacity = Kapazität
    .w-wh-when-new = { $capacity } Wh im Neuzustand
    .w-its-charge-over-time = Seine Ladung über die Zeit
    .w-over = Über
    .w-today = Heute
    .w-this-week = Diese Woche
    .w-a-mark-along-the-bottom-is = Eine Markierung am unteren Rand ist ein Abschnitt am Ladegerät. Messwerte kommen alle Viertelstunde.
    .w-charging = Laden
    .w-charge-to = Laden bis
    .w-stop-charging-at-this-per-cent = Hört bei diesem Prozentwert auf zu laden, was die Lebensdauer des Akkus schont; für eine Reise den obersten Wert wählen
    .w-charge-to-2 = Laden bis { $current } %
    .w-power-mode = Energiemodus
    .w-power-saver = Energiesparen
    .w-balanced = Ausgewogen
    .w-performance = Leistung
    .w-this-computer-s-power-profile-service = Der Energiemodus-Dienst dieses Rechners ist nicht verfügbar, daher lässt sich der Energiemodus hier weder lesen noch ändern.
    .w-sleep = Ruhezustand
    .w-sleep-by-itself = Von selbst schlafen
    .w-go-to-sleep-after-a-while = Nach einer Weile Abwesenheit schlafen gehen
    .w-go-to-sleep-after = Schlafen nach
    .w-minutes-away-before-the-screen-goes = Minuten Abwesenheit, bevor der Bildschirm dunkel wird und das Gerät schläft
    .w-minutes = Farbe
    .w-on-the-battery = Im Akkubetrieb
    .w-minutes-away-before-it-sleeps-while = Minuten der Abwesenheit, bevor es ohne Ladegerät schläft; leer nutzt die Minuten oben
    .w-minutes-on-the-battery = Minuten im Akkubetrieb
    .w-turn-the-screen-off-after = Bildschirm ausschalten nach
    .w-minutes-away-before-the-screen-goes-2 = Minuten Abwesenheit, bevor der Bildschirm dunkel wird
    .w-lock-after = Sperren nach
    .w-minutes-away-before-the-screen-locks = Minuten Abwesenheit, bevor der Bildschirm sperrt
    .w-sleep-locks-the-screen = Schlafen sperrt den Bildschirm
    .w-ask-for-the-person-s-key = Beim Aufwachen nach dem Schlüssel der Person fragen
    .w-sleep-in-each-mode = Ruhezustand je Modus
    .w-minutes-away-before-the-device-sleeps = Minuten der Abwesenheit, bevor das Gerät in einem eigenen Modus schläft; leer nutzt die Minuten oben.
    .w-minutes-away-in-power-saver = Minuten der Abwesenheit im Energiesparmodus
    .w-minutes-in-power-saver = Minuten im Energiesparmodus
    .w-minutes-away-in-balanced = Minuten der Abwesenheit im ausgewogenen Modus
    .w-minutes-in-balanced = Minuten im ausgewogenen Modus
    .w-minutes-away-in-performance = Minuten der Abwesenheit im Leistungsmodus
    .w-minutes-in-performance = Minuten im Leistungsmodus
    .w-what-the-device-s-buttons-do = Was die Tasten des Geräts tun
    .w-closing-the-lid = Deckel schließen
    .w-what-happens-when-a-laptop-s = Was geschieht, wenn der Deckel eines Laptops geschlossen wird
    .w-the-power-button = Die Einschalttaste
    .w-what-pressing-it-does = Was ihr Druck tut
    .w-when-the-battery-is-critical = Wenn der Akku kritisch ist
    .w-what-the-device-does-as-it = Was das Gerät tut, wenn er zur Neige geht
    .w-critical-battery-action = Aktion bei kritischem Akku
    .w-when-the-battery-is-low = Wenn der Akku schwach ist
    .w-say-so-at = Melden bei
    .w-per-cent-left-before-the-device = Verbleibende Prozent, bevor das Gerät den Akku als schwach meldet
    .w-low-battery-percent = Prozent für schwachen Akku
    .w-act-at = Handeln bei
    .w-per-cent-left-before-the-critical = Verbleibende Prozent, bevor die kritische Aktion greift
    .w-critical-battery-percent = Prozent für kritischen Akku

d-cdwg4dvh = Bluetooth pane
    .w-bluetooth = Bluetooth
    .w-this-device-has-no-bluetooth = Dieses Gerät hat kein Bluetooth
    .w-on = Ein
    .w-off = Aus
    .w-bluetooth-is-off = Bluetooth ist aus
    .w-stop-looking = Suche beenden
    .w-look-for-devices = Geräte suchen
    .w-looking-for-devices = Geräte werden gesucht
    .w-no-accessory-is-paired = Kein Zubehör ist gekoppelt
    .w-connected = Verbunden
    .w-paired = Gekoppelt
    .w-disconnect = Trennen
    .w-connect = Verbinden
    .w-connects-by-itself = Verbindet sich selbst
    .w-asks-first = Fragt zuerst
    .w-rename-this-device = Dieses Gerät umbenennen
    .w-forget-this-device = Dieses Gerät vergessen
    .w-name-this-device = Dieses Gerät benennen
    .w-cancel = Abbrechen
    .w-rename = Umbenennen
    .w-enter-device-name = Gerätenamen eingeben
    .w-forget = { $name } vergessen?
    .w-forget-2 = Vergessen
    .w-it-must-pair-again-to-connect = Es muss erneut gekoppelt werden, um sich zu verbinden; seine Bindung und Schlüssel werden entfernt.
    .w-in-reach = Erreichbar
    .w-dbm = { $signal } dBm
    .w-pair = Koppeln
    .w-no-devices-found = Keine Geräte gefunden

d-xhj25ovi = Worte des Windows-Zustands
    .w-installed = Installiert
    .w-not-installed = Nicht installiert
    .w-downloading = Wird geladen…
    .w-waiting-for-an-internet-connection-it = Wartet auf eine Internetverbindung; es installiert sich von selbst, sobald dieses Gerät online ist
    .w-could-not-install = Konnte nicht installiert werden
    .w-not-available-for-this-device = Für dieses Gerät nicht verfügbar

d-4znjctbp = Worte des Windows-Schritts
    .w-step-of = { $label } { $size_of } (Schritt { $number } von { $count })…
    .w-step-of-2 = { $label } (Schritt { $number } von { $count })…

d-flzdipkn = Grenztext
    .w-no-limit = Keine Grenze

d-kk3kw6kk = Versiegelungswörter
    .w-sealed-to-this-machine-s-chip = An den Chip dieser Maschine versiegelt
    .w-kept-in-the-clear-on-this = Offen auf dieser Festplatte aufbewahrt

d-f46wajln = Geräte zum Entsperren
    .w-none-yet = Noch keine

d-i6pzdoy4 = Laufwerkswörter
    .w-external = extern
    .w-inside-this-computer = in diesem Computer
    .w-open-at-read-only = { $size }, { $where_ } - geöffnet unter { $path }, schreibgeschützt
    .w-open-at = { $size }, { $where_ } - geöffnet unter { $path }
    .w-asked-about-before-it-opens = { $size }, { $where_ } - wird vor dem Öffnen gefragt
    .w-not-open = { $size }, { $where_ } - nicht geöffnet

d-uu3j7bjy = Firmwarewörter
    .w-to = { $from } auf { $to }
    .w-a-new-version-is-offered = Eine neue Version wird angeboten
    .w-version = Version { $to }
    .w-a-firmware-update-is-offered = Ein Firmware-Update wird angeboten

d-azsvbu2k = Verlaufswörter
    .w-to = { $state }: { $from } auf { $to }

d-kn2zpupd = Tastenwörter
    .w-the-lower = Die untere
    .w-the-upper = Die obere
    .w-the-third = Die dritte

d-2mhlqimg = Medien-Codecs-Abschnitt
    .w-media-codecs = Medien-Codecs
    .w-this-system-does-not-offer-the = Dieses System bietet die Medien-Codecs nicht an.
    .w-h-264-and-hevc = H.264 und HEVC
    .w-install = Installieren
    .w-check-again = Erneut prüfen
    .w-remove = Entfernen

d-wdpfyf25 = Windows-Unterstützung
    .w-windows-support = Windows-Unterstützung
    .w-run-windows-programs-on-this-computer = Windows-Programme auf diesem Computer ausführen. Von Tilo auf dieses Gerät geladen; du kannst es hier jederzeit entfernen, und Windows-App-Daten bleiben auf diesem Gerät.
    .w-this-system-does-not-offer-windows = Dieses System bietet keine Windows-Unterstützung an.
    .w-starting = Wird gestartet…
    .w-windows-programs = Windows-Programme
    .w-try-again = Erneut versuchen
    .w-install = Installieren
    .w-cancel = Abbrechen
    .w-remove = Entfernen
    .w-installing-it-downloads = Die Installation lädt { $size } herunter.
    .w-installing-windows-support = Windows-Unterstützung wird installiert

d-5sy7gs76 = Kompatibilität

d-e2bkffks = Inhaltsgrenzen
    .w-what-the-host-keeps = Was der Host behält
    .w-the-limits-every-host-of-this = Die Grenzen, an die sich jeder Host dieses Arbeitsbereichs hält. Eine größere Datei bleibt bei der Person, die sie gepostet hat, und öffnet sich weiterhin von ihrem Gerät.
    .w-largest-file = Größte Datei
    .w-a-bigger-file-is-not-kept = Eine größere Datei behält der Host nicht
    .w-change = Ändern
    .w-one-member-s-files = Dateien einer Person
    .w-what-one-member-s-files-may = Was die Dateien einer Person zusammen einnehmen dürfen
    .w-one-member-an-hour = Eine Person je Stunde
    .w-what-one-member-may-post-in = Was eine Person in einer Stunde posten darf
    .w-only-the-workspace-s-owners-can = Nur die Eigentümer des Arbeitsbereichs können diese ändern.
    .w-new-limits = Neue Grenzen
    .w-mib = MiB
    .w-save-limits = Grenzen speichern
    .w-cancel = Abbrechen

d-xa522ebd = Disk unlock pane
    .w-encrypted-volumes = Verschlüsselte Volumes
    .w-looking-for-encrypted-volumes-asks-this = Die Suche nach verschlüsselten Volumes fragt diesen Rechner nach seiner Entsperrung, die er für die Administration bereithält.
    .w-look-for-encrypted-volumes = Nach verschlüsselten Datenträgern suchen
    .w-try-again = Erneut versuchen
    .w-no-encrypted-volume-is-enrolled = Kein verschlüsseltes Volume ist eingetragen
    .w-volume = Lautstärke { $volume }
    .w-secrets = Geheimnisse
    .w-key-slot = Schlüsselstelle
    .w-devices-that-may-unlock-it = Geräte, die es entsperren dürfen
    .w-anyone-holding-this-disk-can-read = Wer diese Platte hat, kann die darauf gehaltene Hälfte lesen.
    .w-networks-early-boot-may-join = Netzwerke für den Systemstart

d-nqnjbsa3 = Unlock network rows
    .w-no-wi-fi-connection-is-saved = Auf diesem Rechner ist noch keine WLAN-Verbindung gespeichert.
    .w-early-boot-may-join-it-to = Der frühe Start kann ihm beitreten, um deine Geräte zu erreichen
    .w-not-used-to-unlock-this-volume = Wird nicht zum Entsperren dieses Volumes verwendet
    .w-stop-using-it = Nicht mehr verwenden
    .w-use-it = Verwenden

d-qwkaifdl = Drives pane
    .w-attached-drives = Angeschlossene Laufwerke
    .w-no-drive-is-attached = Kein Laufwerk angeschlossen
    .w-close = Schließen
    .w-open = Öffnen
    .w-open-safely = Sicher öffnen
    .w-remembered-drives = Gemerkte Laufwerke
    .w-a-drive-this-computer-does-not = Bei einem Laufwerk, das dieser Rechner nicht kennt, wird bei jedem Anschließen gefragt.
    .w-opens-safely-when-attached-still-asked = Öffnet beim Anschließen sicher; wird weiterhin gefragt
    .w-opens-with-the-faster-driver-when = Öffnet beim Anschließen mit dem schnelleren Treiber
    .w-open-fast = Schnell öffnen
    .w-forget-this-drive = Dieses Laufwerk vergessen
    .w-this-computer-s-drive-service-is = Der Laufwerksdienst dieses Rechners läuft nicht; Laufwerke lassen sich hier nicht öffnen.

d-7utmmcvs = Firmware pane
    .w-updates = Aktualisierungen
    .w-this-computer-has-no-firmware-service = Dieser Rechner hat keinen Firmwaredienst und bietet hier daher keine Aktualisierungen an.
    .w-no-firmware-update-is-offered = Keine Firmware-Aktualisierung wird angeboten
    .w-installing-firmware = Firmware wird installiert…
    .w-install-the-updates = Die Aktualisierungen installieren
    .w-firmware-is-installing = Firmware wird installiert.
    .w-the-devices-may-need-a-restart = Die Geräte brauchen nach der Installation möglicherweise einen Neustart.
    .w-read-fwupd-s-list-again = fwupds Liste erneut lesen
    .w-before = Davor
    .w-no-firmware-was-installed-on-this = Auf diesem Rechner wurde noch keine Firmware installiert.

d-ulj3mfbg = Zeigergeschwindigkeit für das Gerät einstellen
d-ulj3mfbg-i = Eingabeeinstellungen
d-ulj3mfbg-touchpad = Touchpad
d-ulj3mfbg-value = Geschwindigkeit

d-snwtoale = Input pane
    .w-pointing = Zeigen
    .w-pointer-speed = Zeigergeschwindigkeit
    .w-how-far-the-pointer-travels-for = Wie weit der Zeiger für eine Bewegung des Geräts wandert
    .w-scroll-speed = Scrollgeschwindigkeit
    .w-how-far-a-scroll-travels-for = Wie weit ein Scrollen für eine Raste wandert
    .w-natural-scrolling = Natürliches Scrollen
    .w-a-swipe-up-moves-the-page = Ein Wischen nach oben bewegt die Seite nach oben, wie auf einem Touchscreen
    .w-natural-scrolling-with-a-mouse = Natürliches Scrollen mit der Maus
    .w-a-turn-of-the-wheel-moves = Eine Raste des Rads bewegt die Seite nach oben
    .w-left-handed-buttons = Tasten für Linkshänder
    .w-the-outer-button-is-the-main = Die äußere Taste ist die Haupttaste
    .w-acceleration = Beschleunigung
    .w-how-the-pointer-s-speed-grows = Wie die Zeigergeschwindigkeit wächst, wenn er schneller bewegt wird
    .w-adaptive = anpassungsfähig
    .w-touchpad = Touchpad
    .w-the-touchpad = Das Touchpad
    .w-take-presses-and-movements-from-it = Tastendrücke und Bewegungen davon annehmen
    .w-tap-to-click = Tippen zum Klicken
    .w-a-tap-presses-as-a-click = Ein Tippen drückt wie ein Klick
    .w-tap-and-drag = Tippen und ziehen
    .w-a-finger-put-down-again-drags = Ein erneut aufgelegter Finger zieht, was darunter liegt
    .w-hold-to-drag = Halten zum Ziehen
    .w-a-finger-kept-down-drags-without = Ein gehalten niederliegender Finger zieht, ohne zu drücken
    .w-ignore-the-touchpad-while-typing = Das Touchpad beim Tippen ignorieren
    .w-a-palm-resting-on-it-does = Eine aufliegende Handfläche bewegt den Zeiger nicht
    .w-middle-click-from-both-buttons = Mittlere Taste aus beiden Tasten
    .w-pressing-both-buttons-is-a-middle = Beide Tasten zu drücken ist ein mittlerer Klick
    .w-gestures = Gesten
    .w-three-and-four-fingers-swipe-between = Drei und vier Finger wischen zwischen dem, was gezeigt wird
    .w-how-a-press-counts = Wie ein Druck zählt
    .w-buttons-under-the-pad-or-a = Tasten unter dem Pad oder ein Druck auf das ganze Pad
    .w-touchpad-click = Touchpad-Klick
    .w-how-it-scrolls = Wie es scrollt
    .w-two-fingers-or-an-edge-of = Zwei Finger oder ein Rand des Pads
    .w-touchpad-scroll = Touchpad-Scrollen
    .w-not-with-a-mouse-plugged-in = Nicht, wenn eine Maus angeschlossen ist
    .w-leave-the-touchpad-alone-while-a = Das Touchpad in Ruhe lassen, solange eine Maus angeschlossen ist
    .w-touchpad-speed = Touchpad-Geschwindigkeit
    .w-follows-pointer-speed = Übernimmt die Zeigergeschwindigkeit
    .w-uses-a-separate-speed = Verwendet eine eigene Geschwindigkeit
    .w-use-pointer-speed-for-the-touchpad = Zeigergeschwindigkeit für das Touchpad übernehmen
    .w-use-pointer-speed-for-the-mouse = Zeigergeschwindigkeit für die Maus übernehmen
    .w-mouse = Maus
    .w-mouse-speed = Mausgeschwindigkeit
    .w-keyboard = Tastatur
    .w-key-repeat = Tastenwiederholung
    .w-key-repeat-is-off-move-the = Die Tastenwiederholung ist aus. Bewege den Regler, um sie einzuschalten.
    .w-after-ms-repeats-per-second = Nach { $delay } ms folgen { $rate } Wiederholungen pro Sekunde
    .w-how-fast-a-held-key-repeats = Wie schnell eine gedrückte Taste wiederholt wird
    .w-its-model = Ihr Modell
    .w-what-kind-of-keyboard-this-device = Welche Art Tastatur dieses Gerät hat
    .w-ansi = ANSI
    .w-iso = ISO
    .w-jis = JIS
    .w-korean = Koreanisch
    .w-caps-lock = Feststelltaste
    .w-what-the-key-does-caps-lock = Was die Taste tut: Feststelltaste selbst oder die Taste, die sie ersetzt
    .w-control = Strg
    .w-escape = Escape
    .w-backspace = Rücktaste
    .w-compose-key = Compose-Taste
    .w-the-key-that-begins-a-sequence = Die Taste, die eine Folge für einen Akzent oder ein Zeichen beginnt, für das die Tastatur keine eigene Taste hat
    .w-none = Keine
    .w-right-alt = Rechte Alt-Taste
    .w-menu = Menü
    .w-right-super = Rechte Super-Taste
    .w-left-super = Linke Super-Taste
    .w-try-it = Ausprobieren
    .w-type-here-to-try-the-layout = Hier tippen, um die Belegung, die Feststelltaste und die Compose-Taste auszuprobieren
    .w-type-here = Hier tippen
    .w-keyboard-layouts = Tastaturbelegungen
    .w-each-keyboard-types-its-own-list = Jede Tastatur tippt ihre eigene Liste von Belegungen oder die gemeinsamen. Zwischen ihnen wechselt das Kürzel des Desktops.
    .w-the-layouts-this-machine-installs-could = Die auf diesem Rechner installierten Belegungen ließen sich nicht lesen; stattdessen wird eine kurze Liste angeboten.
    .w-the-shared-layouts = Die gemeinsamen Belegungen
    .w-typed-with = Wird getippt
    .w-type-with-it = Damit tippen
    .w-type-with = Mit { $layout_label } tippen
    .w-earlier = Nach vorn
    .w-move-earlier-in-the-shared-layouts = { $layout_label } in den gemeinsamen Belegungen nach vorn schieben
    .w-it-is-the-first-of-the = Sie ist die erste der gemeinsamen Belegungen.
    .w-later = Nach hinten
    .w-move-later-in-the-shared-layouts = { $layout_label } in den gemeinsamen Belegungen nach hinten schieben
    .w-it-is-the-last-of-the = Sie ist die letzte der gemeinsamen Belegungen.
    .w-remove = Entfernen
    .w-remove-from-the-shared-layouts = { $layout_label } aus den gemeinsamen Belegungen entfernen
    .w-the-shared-layouts-keep-at-least = Die gemeinsamen Belegungen behalten mindestens eine.
    .w-add-a-shared-layout = Gemeinsame Belegung hinzufügen
    .w-another-layout = Eine andere Belegung
    .w-add-it = Hinzufügen
    .w-choose-a-layout-to-add-first = Wähle zuerst eine Belegung.
    .w-add-the-chosen-layout-to-the = Die gewählte Belegung zu den gemeinsamen hinzufügen
    .w-no-keyboard-of-its-own-is = Keine eigene Tastatur angeschlossen; es wird mit den gemeinsamen Belegungen getippt.
    .w-move-earlier-in = { $layout_label } in { $name } nach vorn schieben
    .w-it-is-the-first-layout-types = Sie ist die erste Belegung, die { $name } tippt.
    .w-move-later-in = { $layout_label } in { $name } nach hinten schieben
    .w-it-is-the-last-layout-types = Sie ist die letzte Belegung, die { $name } tippt.
    .w-remove-from = { $layout_label } aus { $name } entfernen
    .w-give-it-a-layout = Belegung zuweisen
    .w-types = { $name } tippt
    .w-give-the-chosen-layout = { $name } die gewählte Belegung geben
    .w-type-the-shared-layouts-again = Wieder die gemeinsamen Belegungen tippen
    .w-type-the-shared-layouts-again-for = { $name } wieder die gemeinsamen Belegungen tippen lassen
    .w-the-keyboard-s-keys = Die Tasten der Tastatur
    .w-what-each-key-types-in-on = Was jede Taste in { $layout_label } auf der Ebene { $layer_words } tippt. Drücke eine Taste, um sie zu prüfen.
    .w-the-keys-of-and-what-they = Die Tasten von { $layout_label } und was sie tippen
    .w-the-level-shown = Die gezeigte Ebene
    .w-show-the-usual-levels = Die üblichen Ebenen zeigen
    .w-show-every-level = Alle Ebenen zeigen
    .w-nothing = Nichts
    .w-press-a-key-of-the-drawing = Drücke eine Taste der Zeichnung, um zu sehen, was sie tippt.
    .w-the-keyboard-is-being-drawn = Die Tastatur wird gezeichnet.
    .w-preview-a-layout = Belegung ansehen
    .w-draw-another-layout = Eine andere Belegung zeichnen
    .w-draw-it = Zeichnen
    .w-choose-a-layout-to-draw-first = Wähle zuerst eine Belegung.
    .w-show-what-the-keyboard-types = Zeigen, was die Tastatur tippt
    .w-paste-shortcuts = Einfügekürzel
    .w-when-the-desktop-pastes-for-an = Wenn der Desktop für eine App einfügt, ist dies die Tastenkombination, die er dort drückt. Ein Terminal fügt mit Strg+Umschalt+V ein, sofern ihm nichts anderes gegeben ist.
    .w-no-app-has-a-chord-of = Keine App hat eine eigene Kombination.
    .w-pastes-with = { $app_name } fügt ein mit
    .w-ctrl-v = Strg+V
    .w-ctrl-shift-v = Strg+Umschalt+V
    .w-use-its-own = Eigene verwenden
    .w-use-s-own-shortcut = Die eigene Kombination von { $app_name } verwenden
    .w-an-app = Eine App
    .w-the-app = Die App
    .w-it-pastes-with = Sie fügt ein mit
    .w-set-it = Festlegen
    .w-drawing-tablets = Zeichentabletts
    .w-drawing-tablets-could-not-be-read = Zeichentabletts konnten nicht gelesen werden
    .w-no-drawing-tablet-is-attached = Kein Zeichentablett angeschlossen.
    .w-its-buttons-rings-and-strips = Seine Tasten, Ringe und Streifen
    .w-its-pen = Sein Stift
    .w-maps-onto = Abbilden auf
    .w-the-screen-the-pen-reaches-across = Der Bildschirm, über den der Stift reicht
    .w-every-display = Alle Bildschirme
    .w-keep-the-tablet-s-shape = Form des Tabletts beibehalten
    .w-do-not-stretch-strokes-to-fit = Striche nicht auf den Bildschirm strecken
    .w-kept = Beibehalten
    .w-stretched = Gestreckt
    .w-left-handed = Linkshändig
    .w-turn-it-half-a-turn-for = Um eine halbe Umdrehung drehen, damit seine Tasten rechts sind
    .w-turned = Gedreht
    .w-as-it-is = Wie es ist
    .w-tip-feel = Stiftdruck
    .w-how-firmly-the-pen-must-press = Wie fest der Stift drücken muss
    .w-softest = Am weichsten
    .w-soft = Weich
    .w-softer = Weicher
    .w-even = Ausgeglichen
    .w-firmer = Fester
    .w-firm = Fest
    .w-firmest = Am festesten
    .w-pen-button = { $button_words } Stifttaste
    .w-what-the-button-on-the-pen = Was die Taste am Stiftschaft tut: ein Klick oder ein beliebiges Kürzel des Desktops
    .w-as-itself = Standard
    .w-left-click = Linksklick
    .w-middle-click = Mittelklick
    .w-right-click = Rechtsklick
    .w-back = Zurück
    .w-forward = Vorwärts
    .w-the-eraser-end = Das Radiererende
    .w-what-turning-the-pen-over-does = Was das Umdrehen des Stifts bewirkt: radieren oder ein beliebiges Kürzel des Desktops
    .w-erases = Radiert
    .w-its-pad-s-buttons = Die Tasten seines Pads
    .w-button = Taste { $value }
    .w-switches-the-pad-between-its-modes = Schaltet das Pad zwischen seinen Modi um
    .w-what-pressing-it-does-shows-the = Was der Druck tut: die Karte des Pads zeigen oder ein Kürzel des Desktops
    .w-does-nothing = Nichts
    .w-shows-the-pad-s-map = Karte des Pads zeigen
    .w-mode = { $name }, Modus { $value }
    .w-ring = Ring { $value }
    .w-strip = Streifen { $value }
    .w-what-turning-or-sliding-it-does = Was das Drehen oder Schieben in diesem Modus bewirkt
    .w-scroll = Scrollen
    .w-zoom = Zoomen
    .w-brush-size = Pinselgröße
    .w-volume = Lautstärke
    .w-brightness = Helligkeit

d-pj4i6u2u = Mobile page
    .w-mobile-data = Mobile Daten
    .w-this-device-has-no-mobile-modem = Dieses Gerät hat kein Mobilfunkmodem
    .w-on = Ein
    .w-off = Aus
    .w-signal = Signal
    .w-network = Netzwerk
    .w-stands-on = Steht auf
    .w-refresh = Aktualisieren
    .w-read-the-modems-again = Die Modems erneut lesen
    .w-the-sim = Die SIM
    .w-pin = PIN
    .w-unlock = Entsperren
    .w-the-sim-is-blocked-its-puk = Die SIM ist gesperrt: Ihr PUK und eine neue PIN heben die Sperre auf.
    .w-puk = PUK
    .w-new-pin = Neue PIN
    .w-unblock = Entsperren
    .w-the-operator-locked-this-sim-nothing = Der Anbieter hat diese SIM gesperrt; hier lässt sich das nicht aufheben.
    .w-number = Zahl
    .w-use-it = Verwenden
    .w-ask-for-the-pin-at-startup = Beim Start nach der PIN fragen
    .w-change = Änderung
    .w-the-sim-s-pin = Die PIN der SIM
    .w-current-pin = Aktuelle PIN
    .w-change-the-pin = PIN ändern
    .w-codes = Codes
    .w-the-answer-it-asks-for = Die Antwort, die verlangt wird
    .w-send-the-answer = Antwort senden
    .w-end-the-session = Sitzung beenden
    .w-a-code-such-as-100 = Ein Code, etwa *100#
    .w-send-the-code = Code senden
    .w-the-operator-s-own-codes-give = Die eigenen Codes des Betreibers geben sein Guthaben, sein Paket oder ein Menü, das er beantwortet.
    .w-the-connection = Die Verbindung
    .w-use-other-operators = Andere Anbieter verwenden
    .w-only-this-operator = Nur dieser Anbieter
    .w-counts-as-metered = Zählt als getaktet
    .w-let-the-network-say = Das Netz entscheiden lassen
    .w-metered = Getaktet
    .w-unmetered = Ungetaktet
    .w-access-point = Zugangspunkt
    .w-from-the-operator = Vom Anbieter
    .w-the-access-point-name-such-as = Der Name des Zugangspunkts, etwa internet.telekom
    .w-save = Speichern
    .w-make-the-mobile-profile = Das Mobilprofil anlegen
    .w-network-types = Netzwerktypen
    .w-choose = Auswählen
    .w-use-these = Diese verwenden

d-yw775gs7 = Sim properties
    .w-sim = SIM
    .w-kind = Art
    .w-slot = Steckplatz

d-c4tbp74f = Network pane
    .w-wireguard = WireGuard
    .w-all-networks = Alle Netzwerke
    .w-back = Zurück
    .w-known = Bekannt
    .w-secured = Gesichert
    .w-open = Öffnen
    .w-this-network = Dieses Netzwerk
    .w-password = Passwort
    .w-join = Beitreten
    .w-cancel = Abbrechen
    .w-look-again = Erneut suchen
    .w-known-networks = Bekannte Netzwerke
    .w-no-network-is-kept = Kein Netz ist gespeichert
    .w-asks-first = Fragt zuerst
    .w-joins-by-itself = Tritt von selbst bei
    .w-stored-on-this-device = Auf diesem Gerät gespeichert
    .w-proxy = Vorschaufilm
    .w-stop-joining-by-itself = Nicht mehr von selbst beitreten
    .w-join-by-itself = Von selbst beitreten
    .w-forget-this-network = Dieses Netzwerk vergessen
    .w-a-hidden-network = Ein verborgenes Netzwerk
    .w-the-network-s-name = Der Name des Netzwerks
    .w-password-where-it-has-one = Passwort, falls es eines hat
    .w-join-it = Beitreten
    .w-a-network-whose-name-is-not = Ein Netzwerk, dessen Name nicht gesendet wird, wird durch Eintippen beigetreten. Hat es kein Passwort, lassen Sie das Feld leer.
    .w-wired = Kabelgebunden
    .w-state = Zustand
    .w-connected = Verbunden
    .w-cable-unplugged = Kabel nicht angeschlossen
    .w-interface = Schnittstelle
    .w-speed = Geschwindigkeit
    .w-ipv4 = IPv4
    .w-disconnect = Trennen
    .w-connect = Verbinden
    .w-this-device-has-no-wired-network = Dieses Gerät hat kein kabelgebundenes Netz
    .w-hotspot = Hotspot
    .w-could-not-be-read = { $what } konnte nicht gelesen werden
    .w-mobile-data = Mobile Daten
    .w-vpn = VPN
    .w-profiles = Profile
    .w-activity = Aktivität
    .w-no-vpn-profile = Kein VPN-Profil
    .w-received = Empfangen
    .w-received-speed = Empfangsgeschwindigkeit
    .w-sent = Gesendet
    .w-sent-speed = Sendegeschwindigkeit
    .w-last-handshake = Letzter Handschlag
    .w-tor = Tor
    .w-routed-over-tor = Über Tor geleitet
    .w-on = Ein
    .w-off = Aus
    .w-this-vpn = Dieses VPN
    .w-could-not-connect = Verbindung fehlgeschlagen
    .w-dismiss = Verwerfen
    .w-add-a-vpn = VPN hinzufügen
    .w-your-devices = Deine Geräte
    .w-route-through-them-or-let-them = Durch sie leiten oder sie durch dieses leiten lassen
    .w-every-connection-through-tor = Jede Verbindung über Tor
    .w-on-every-connection-on-this-device = Ein; jede Verbindung dieses Geräts geht über Tor
    .w-over-tor = Über Tor
    .w-paste-a-configuration = Konfiguration einfügen
    .w-a-wireguard-or-openvpn-configuration-as = Eine WireGuard- oder OpenVPN-Konfiguration als Text
    .w-import-a-configuration-from-a-file = Eine Konfiguration aus einer Datei importieren
    .w-a-configuration-file-on-this-device = Eine Konfigurationsdatei auf diesem Gerät, etwa .conf oder .ovpn
    .w-installed-kinds = Installierte Arten
    .w-paste-a-configuration-of-this-kind = Eine Konfiguration dieser Art einfügen
    .w-route-their-traffic-through-this-device = Ihren Verkehr durch dieses Gerät leiten
    .w-the-person-s-other-devices-come = Die anderen Geräte der Person kommen an diesem heraus
    .w-route-everything-through-tor = Alles über Tor leiten
    .w-every-connection-on-this-device-goes = Jede Verbindung dieses Geräts geht über seinen Tor-Dienst
    .w-this-device-has-no-tor-service = Dieses Gerät hat keinen Tor-Dienst, also kann hier keine Verbindung über Tor geleitet werden.
    .w-route-through-another-of-your-devices = Durch ein anderes deiner Geräte leiten
    .w-the-device-s-id-as-devices = Die Kennung des Geräts, wie Geräte sie listet
    .w-through-it = Durch es
    .w-straight-out = Direkt hinaus
    .w-hold-traffic-while-it-is-down = Verkehr zurückhalten, solange es aus ist
    .w-let-it-out-directly = Direkt hinauslassen
    .w-while-a-profile-is-down = Solange ein Profil aus ist
    .w-a-profile-set-to-connect-holds = Ein Profil, das verbinden soll, hält den Verkehr zurück, den es tragen soll, bis es verbindet.
    .w-the-profile-s-id-as-the = Die Kennung des Profils, wie die Liste sie zeigt
    .w-hold-its-traffic = Seinen Verkehr zurückhalten
    .w-let-it-out = Ihn hinauslassen
    .w-lift-the-block = Die Sperre aufheben
    .w-name = Bis
    .w-openvpn = OpenVPN
    .w-kind = Art
    .w-the-configuration = Die Konfiguration
    .w-set-it-up = Einrichten
    .w-the-configuration-s-secrets-are-kept = Die Geheimnisse der Konfiguration hält der VPN-Dienst des Geräts; diese Seite behält keine Kopie.
    .w-this-device-s-address = Die Adresse dieses Geräts
    .w-on-this-device = Auf diesem Gerät
    .w-this-device-s-profile = Profil dieses Geräts
    .w-its-keys-are-kept-by-this = Seine Schlüssel werden vom Netzwerkdienst dieses Geräts gehalten, der das Profil hält, das diese Seite ändert; die Seite hält keine Kopie davon.
    .w-settings = Einstellungen
    .w-rename = Umbenennen
    .w-every-connection-through-it = Jede Verbindung durch es
    .w-only-its-own-networks = Nur seine eigenen Netze
    .w-route-it-over-tor = Über Tor leiten
    .w-on-its-traffic-goes-through-this = Ein; sein Verkehr geht über den Tor-Dienst dieses Geräts
    .w-no-tor-service-on-this-device = Kein Tor-Dienst auf diesem Gerät
    .w-server = Server
    .w-the-server-as-host-port = Der Server als host:port
    .w-change-the-server = Den Server ändern
    .w-server-s-public-key = Öffentlicher Schlüssel des Servers
    .w-largest-packet = Größtes Paket
    .w-bytes = { $m } Byte
    .w-keepalive = Keepalive
    .w-seconds = { $k } Sekunden
    .w-routes = Routen
    .w-everything = Alles
    .w-seconds-between-keepalives-0-for-none = Sekunden zwischen Keepalives; 0 für keine
    .w-change-the-keepalive = Das Keepalive ändern
    .w-an-address-to-route-through-it = Eine Adresse, die durch es geleitet wird, etwa 10.20.0.0/16
    .w-route-it = Leiten
    .w-stop-routing-it = Nicht mehr leiten
    .w-largest-packet-in-bytes-empty-to = Größtes Paket in Byte; leer für automatisch
    .w-change-the-packet-size = Die Paketgröße ändern
    .w-name-servers = Namensserver
    .w-it-asks-the-server-s-own = Es fragt die eigenen des Servers
    .w-ask-it-no-more = Nicht mehr fragen
    .w-a-name-server-s-address = Die Adresse eines Namensservers
    .w-ask-it-too = Auch fragen
    .w-save-it-as-a-file = Als Datei speichern
    .w-delete-this-vpn = Dieses VPN löschen
    .w-the-file-holds-the-vpn-s = Die Datei enthält die Schlüssel des VPN: bewahre sie nur so lange auf, wie das Einrichten anderswo dauert.
    .w-delete = { $name } löschen?
    .w-delete-2 = Löschen
    .w-its-keys-go-with-it = Seine Schlüssel gehen mit.
    .w-this-vpn-is-gone = Dieses VPN ist fort
    .w-in-reach = Erreichbar
    .w-security = Sicherheit
    .w-signal = Signal
    .w-of-4 = { $signal } von 4
    .w-leave-this-network = Dieses Netz verlassen
    .w-what-this-device-keeps = Was dieses Gerät hält
    .w-never-this-device-asks-before-joining = Nie: Dieses Gerät fragt, bevor es einem offenen Netz beitritt
    .w-change = Änderung
    .w-a-proxy-as-host-port = Ein Proxy als host:port
    .w-use-it = Verwenden
    .w-no-proxy = Kein Proxy
    .w-its-priority = Seine Priorität
    .w-the-higher-one-wins-when-several = { $priority }; die höhere gewinnt, wenn mehrere in Reichweite sind
    .w-a-number = Eine Zahl
    .w-save = Speichern
    .w-counts-as-metered = Gilt als getaktet
    .w-let-it-say = Das Netzwerk entscheiden lassen
    .w-metered = Getaktet
    .w-unmetered = Ungetaktet
    .w-the-address-it-shows = Die angezeigte Adresse
    .w-a-random-address-keeps-networks-from = Eine zufällige Adresse verhindert, dass Netzwerke diesem Gerät folgen.
    .w-wake-over-this-network = Über dieses Netzwerk wecken
    .w-this-network-cannot-wake-this-computer = Dieses Netzwerk kann diesen Rechner nicht wecken.
    .w-says-its-name = Sendet seinen Namen
    .w-hidden-joined-by-its-name = Verborgen: wird über seinen Namen beigetreten
    .w-broadcast = Gesendet
    .w-a-new-password-where-it-has = Ein neues Passwort, falls es eines hat
    .w-change-the-password = Passwort ändern
    .w-share-with-my-devices = Mit meinen Geräten teilen
    .w-shared-with-your-other-devices = Mit deinen anderen Geräten geteilt
    .w-share-a-saved-wi-fi-network = Ein gemerktes WLAN sicher mit deinen anderen Geräten teilen
    .w-share = Teilen
    .w-addresses = Adressen
    .w-the-network-hands-one-out = Das Netz vergibt eine
    .w-addresses-with-their-prefixes-comma-separated = Adressen mit Präfixen, durch Kommas getrennt
    .w-router = Router
    .w-name-servers-comma-separated = Namensserver, durch Kommas getrennt
    .w-take-one-from-the-network = Eine vom Netz nehmen
    .w-use-these-addresses = Diese Adressen verwenden
    .w-ipv6 = IPv6
    .w-automatic = Automatisch
    .w-manual = Manuell
    .w-link-local = Link-Local
    .w-ipv6-addresses-with-their-prefixes-comma = IPv6-Adressen mit ihren Präfixen, durch Kommas getrennt
    .w-ipv6-router = IPv6-Router
    .w-ipv6-name-servers-comma-separated = IPv6-Namensserver, durch Kommas getrennt
    .w-apply-ipv6-settings = IPv6-Einstellungen übernehmen
    .w-wi-fi = WLAN
    .w-this-device-has-no-wi-fi = Dieses Gerät hat kein WLAN
    .w-a-switch-on-the-device-holds = Ein Schalter am Gerät hält es aus
    .w-a-switch-on-the-device-holds-2 = Ein Schalter am Gerät hält WLAN aus.
    .w-connected-to = Verbunden mit { $name }
    .w-airplane-mode-holds-the-radios-off = Der Flugmodus hält die Funkverbindungen aus
    .w-wi-fi-is-off = WLAN ist aus
    .w-sign-in-to-this-network = Bei diesem Netzwerk anmelden
    .w-the-network-asks-for-a-sign = Das Netzwerk verlangt eine Anmeldeseite, bevor es Datenverkehr zulässt
    .w-open-sign-in-page = Anmeldeseite öffnen
    .w-no-networks-in-reach = Keine Netze in Reichweite
    .w-show-all-networks = Alle Netzwerke anzeigen
    .w-in-reach-2 = { $len } in Reichweite
    .w-open-networks = Offene Netze
    .w-asks-before-joining-one-this-device = Fragt, bevor es einem beitritt, das dieses Gerät kennt
    .w-joins-the-ones-it-keeps-by = Tritt den gemerkten von selbst bei
    .w-ask-first = Zuerst fragen
    .w-this-device-has-no-mobile-modem = Dieses Gerät hat kein Mobilfunkmodem
    .w-wired-network = Kabelnetzwerk
    .w-connections = Verbindungen
    .w-airplane-mode = Flugmodus
    .w-kept = { $len } behalten
    .w-join-a-hidden-network = Einem verborgenen Netzwerk beitreten
    .w-one-that-does-not-say-its = Eines, das seinen Namen nicht sendet
    .w-advanced = Erweitert
    .w-enterprise-networks-and-checks = Unternehmensnetze und Prüfungen

d-g2tvylph = Arbeitsidentität
    .w-work-or-school-identity = Identität bei der Arbeit oder Schule
    .w-the-identity-the-network-knows = Die Identität, unter der das Netzwerk das Gerät kennt
    .w-the-certificate-that-verifies-it = Das Zertifikat, das es überprüft
    .w-apply-identity = Identität anwenden
    .w-the-certificate-is-the-full-path = Das Zertifikat ist der vollständige Pfad der Datei der Organisation; bei einem Netzwerk, das nicht überprüft wird, leer lassen.

d-un4ag5eg = Hotspot page
    .w-hotspot = Hotspot
    .w-state = Zustand
    .w-on = Ein
    .w-off = Aus
    .w-name = Bis
    .w-share-this-connection = Diese Verbindung teilen
    .w-set-it-up = Einrichten
    .w-network-name = Netzwerkname
    .w-password-eight-characters-or-more = Passwort, acht Zeichen oder mehr
    .w-automatic = Automatisch
    .w-2-4-ghz = 2,4 GHz
    .w-5-ghz = 5 GHz
    .w-band = Player
    .w-start-the-hotspot = Hotspot starten
    .w-hide-the-code = Den Code verbergen
    .w-share-the-code = Den Code teilen
    .w-scan-to-join = Scannen, um { $name } beizutreten
    .w-devices-here = Geräte hier
    .w-nothing-is-sharing-it-yet = Noch teilt es niemand
    .w-dbm = { $signal } dBm
    .w-signal-unknown = Signal unbekannt

d-guqzaqfv = Advanced page
    .w-enterprise-network = Unternehmensnetz
    .w-a-network-that-names-this-device = Ein Netz, das dieses Gerät mit einer Identität und dem Zertifikat einer Organisation benennt.
    .w-network-name = Netzwerkname
    .w-identity = Identität
    .w-anonymous-identity = Anonyme Identität
    .w-ca-certificate-path = Pfad des CA-Zertifikats
    .w-peap = PEAP
    .w-ttls = TTLS
    .w-tls = TLS
    .w-method = Verfahren
    .w-mschapv2 = MSCHAPv2
    .w-pap = PAP
    .w-chap = CHAP
    .w-inner-authentication = Innere Authentifizierung
    .w-profile-name = Profilname
    .w-password = Passwort
    .w-save-and-connect = Speichern und verbinden
    .w-connection-check = Verbindungsprüfung
    .w-read-what-this-device-s-connection = Lies, worauf die Verbindung dieses Geräts läuft: der Netzwerkdienst, das Internet, die Adresse, das Gateway und die Namensserver der Verbindung.
    .w-run-diagnostics = Diagnose ausführen
    .w-network-service = Netzwerkdienst
    .w-internet = Internet
    .w-device = Gerät
    .w-address = Adresse
    .w-gateway = Gateway
    .w-dns = DNS
    .w-not-provided = Nicht angegeben

d-qeo46jbt = Spelling pane
    .w-spelling = Rechtschreibung
    .w-check-spelling = Rechtschreibung prüfen
    .w-mark-words-no-dictionary-knows-as = Wörter beim Tippen markieren, die kein Wörterbuch kennt
    .w-correct-as-i-type = Beim Tippen korrigieren
    .w-replace-a-misspelling-with-the-word = Ein falsch geschriebenes Wort durch das wahrscheinlichste ersetzen
    .w-the-dictionary-s-language = Die Sprache des Wörterbuchs
    .w-a-language-tag-such-as-de = Ein Sprach-Tag wie de-DE oder der Name eines Wörterbuchs
    .w-the-workspace-s-language = Die Sprache des Arbeitsbereichs
    .w-your-words = Deine Wörter
    .w-words-you-keep-are-spelled-as = Wörter, die du behältst, werden so geschrieben, wie du sie schreibst, in jeder Sprache oder in der einen, die du angibst, und werden angeboten, wenn eine Korrektur gewählt wird.
    .w-you-keep-no-words-of-your = Du hast noch keine eigenen Wörter.
    .w-in = In { $language }
    .w-every-language = Jede Sprache
    .w-remove = Entfernen
    .w-a-word-spelled-as-you-write = Ein Wort, so geschrieben, wie du es schreibst
    .w-its-language-tag-or-empty-for = Sein Sprach-Tag, oder leer für jede Sprache
    .w-add-the-word = Wort hinzufügen
    .w-writing = Wird geschrieben
    .w-corrected-words-are-underlined-until-the = Korrigierte Wörter sind unterstrichen, bis der Text gesendet wird; ein Rechtsklick bietet die Wörter an, die das Wörterbuch kennt.
    .w-remove-every-word = Alle Wörter entfernen

d-m5646lnk = Default apps pane
    .w-handlers = Zuständige Apps
    .w-every-kind-opens-with-the-app = Jede Art öffnet mit der App, die sie nennt, sofern hier keine andere gewählt ist.
    .w-choose-one = Eine wählen
    .w-a-kind-text-plain-image-png = Eine Art: text/plain, image/png, mailto
    .w-the-app-s-id-such-as = Die Kennung der App, etwa so.tilo.notes
    .w-open-this-kind-with-it = Diese Art damit öffnen
    .w-the-apps-this-device-has = Die Apps dieses Geräts:

d-tlszlpei = Date time pane
    .w-now = Jetzt
    .w-this-device-s-clock = Die Uhr dieses Geräts
    .w-the-zone-it-shows = Die Zone, die sie zeigt
    .w-time-zone = Zeitzone
    .w-follow-where-the-device-is = Dem Standort des Geräts folgen
    .w-take-the-zone-from-the-device = Die Zone beim Bewegen aus dem Standort des Geräts nehmen
    .w-on = Ein
    .w-off = Aus
    .w-a-zone-such-as-europe-amsterdam = Eine Zone, etwa Europe/Amsterdam
    .w-use-this-zone = Diese Zone verwenden
    .w-search-the-time-zones = Die Zeitzonen durchsuchen
    .w-no-zone-s-name-holds-those = Keine Zone trägt diese Worte im Namen.
    .w-the-mark-on-the-map-is = Die Markierung auf der Karte zeigt, wo die Uhr dieser Zone geführt wird.
    .w-the-time-zone-s-place-on = Der Ort der Zeitzone auf der Karte
    .w-keep-the-clock-right-from-the = Die Uhr über das Netz richtig halten
    .w-take-the-time-from-the-network = Die Zeit von den Zeitservern des Netzes nehmen
    .w-this-device-does-not-keep-the = Dieses Gerät hält die Zeit nicht über das Netz.
    .w-the-clock-is-not-in-step = Die Uhr ist noch nicht mit dem Netz im Takt.
    .w-formats = Formate
    .w-dates = Daten
    .w-the-order-of-a-date-s = Die Reihenfolge der Datumsteile
    .w-date-format = Datumsformat
    .w-times = Uhrzeiten
    .w-a-twenty-four-hour-clock-or = Eine 24-Stunden-Uhr oder eine mit Morgen und Abend
    .w-time-format = Zeitformat
    .w-the-clock-in-the-bar = Die Uhr in der Leiste
    .w-hour-and-minute-the-device-s = Stunde und Minute: die eigene Zone des Geräts und was sie befolgt

d-m2s6mtkz = Region pane
    .w-language = Sprache
    .w-follow-the-device-s-language = Sprache des Geräts folgen
    .w-the-language-this-computer-is-set = Die Sprache, in der dieser Computer eingerichtet ist
    .w-in-use = In Gebrauch
    .w-use-it = Verwenden
    .w-formats = Formate
    .w-money = Geld
    .w-the-currency-prices-are-read-in = Die Währung, in der Preise gelesen werden
    .w-currency = Währung
    .w-dates = Daten
    .w-the-order-of-a-date-s = Die Reihenfolge der Datumsteile; die der Sprache, wenn nicht gewählt
    .w-date-format = Datumsformat
    .w-times = Uhrzeiten
    .w-a-twenty-four-hour-clock-or = Eine 24-Stunden-Uhr oder eine mit Morgen und Abend
    .w-time-format = Zeitformat
    .w-numbers = Zahlen
    .w-a-point-or-a-comma-between = Ein Punkt oder ein Komma zwischen Ganzzahl und Bruch
    .w-number-style = Zahlenstil
    .w-measurements = Maße
    .w-metres-and-litres-or-feet-and = Meter und Liter oder Fuß und Gallonen
    .w-the-week = Die Woche
    .w-its-first-day = Ihr erster Tag
    .w-the-day-calendars-and-planners-start = Der Tag, an dem Kalender und Planer die Woche beginnen
    .w-first-day-of-the-week = Erster Tag der Woche
    .w-your-workspace-s-registries-offer-these = Die Registrierungen deines Arbeitsbereichs bieten diese Sprachen an. Eine installierte Sprache erscheint hier und in jeder App, auf jedem Gerät, das diesem Arbeitsbereich folgt.
    .w-language-pack-version = Sprachpaket, Version { $version }
    .w-installing = Wird installiert…
    .w-install = Installieren

d-bjlqmfvd = Device server pane
    .w-this-device-as-a-server = Dieses Gerät als Server
    .w-what-this-device-takes-and-offers = Was dieses Gerät übernimmt und deinen anderen Geräten anbietet. Ein Gerät ohne Serverkonfiguration schreibt eine, sobald du hier etwas änderst.
    .w-whose-work-this-device-takes = Wessen Arbeit dieses Gerät annimmt
    .w-nobody = Niemand
    .w-my-devices = Meine Geräte
    .w-anyone-whose-workspace-it-holds = Alle, deren Arbeitsbereich es hält
    .w-anyone-s-work-includes-the-shortcuts = Zur Arbeit aller gehören die Kurzbefehle, die andere Mitglieder in den Arbeitsbereichen gespeichert haben, die es hält.
    .w-waiting-for-an-admin-of-to = Wartet darauf, dass ein Admin von { $workspace } das erlaubt.
    .w-taking-work-only-while-charging = Arbeit nur beim Laden annehmen
    .w-taking-work-while-on-the-battery = Arbeit auch im Akkubetrieb annehmen
    .w-kept-free-for-the-people-at = Für die Personen an diesem Gerät freigehalten
    .w-processors = Prozessoren
    .w-processors-kept-free = Freie Prozessoren
    .w-memory = Arbeitsspeicher
    .w-memory-kept-free = Freier Arbeitsspeicher
    .w-keep-a-process-ready-to-open = Einen Prozess bereithalten, damit Apps schneller öffnen
    .w-an-app-starts-without-waiting-for = Eine App startet, ohne auf ihren Prozess und dessen Sandbox zu warten
    .w-on = An
    .w-off = Aus
    .w-this-device-then-keeps-one-spare = Dieses Gerät hält dann einen bereitgehaltenen Prozess je Arbeitsbereich und den Arbeitsspeicher, den er bis zum Öffnen einer App belegt.
    .w-services-this-device-offers = Dienste, die dieses Gerät anbietet
    .w-serve-apps = Apps bereitstellen
    .w-run-the-workspace-s-apps-for = Die Apps des Arbeitsbereichs für Geräte ausführen, die es nicht können
    .w-app-serving = app_serving
    .w-the-web-page-it-serves = Die Webseite, die es ausliefert
    .w-domain-name = Domainname
    .w-browsers-outside-your-workspace-will-warn = Browser außerhalb deines Arbeitsbereichs warnen, dass sie dem Zertifikat dieses Servers nicht vertrauen.

d-5cuyhixq = Service row
    .w-offered = Angeboten
    .w-not-offered = Nicht angeboten

d-girl4yf4 = Shortcuts pane
    .w-the-desktop-s-shortcuts = Die Kürzel des Schreibtischs
    .w-no-keys = Keine Tasten
    .w-chords-that-run-an-action = Tastenkombinationen, die eine Aktion ausführen
    .w-no-action-is-on-a-chord = Noch liegt keine Aktion auf einer eigenen Tastenkombination.
    .w-change-one = Eine ändern
    .w-the-shortcut = Das Kürzel
    .w-the-keys-it-stands-on = Die Tasten, auf denen es liegt
    .w-put-it-on-these-keys = Auf diese Tasten legen
    .w-its-usual-keys = Seine üblichen Tasten
    .w-a-chord-written-as-ctrl-shift = Eine Tastenkombination wie Ctrl+Shift+K. Eine Kombination, die ein anderes Kürzel oder eine Aktion bereits ausführt, wird abgelehnt und genannt.
    .w-app-commands = App-Befehle
    .w-move = Verlegen
    .w-move-an-app-command = Einen App-Befehl verlegen
    .w-choose-a-command-above-with-move = Wähle oben einen Befehl mit „Verlegen“.
    .w-on-no-keys = Auf keine Tasten
    .w-every-window-of-the-app-answers = Jedes Fenster der App führt den Befehl auf den neuen Tasten aus und nicht mehr auf denen, die die App ihm gab.
    .w-every-shortcut = Alle Kürzel
    .w-put-every-shortcut-back = Alle Kürzel zurücksetzen

d-psdd5qyk = Speakers page
    .w-speakers-across-your-devices = Lautsprecher auf Ihren Geräten
    .w-turn-on-media-in-sync-between = Schalte Medien unter „Abgleich zwischen Geräten“ ein, um über Lautsprecher mehrerer deiner Geräte abzuspielen.
    .w-use-speakers-on-several-of-your = Nutze Lautsprecher mehrerer deiner Geräte zusammen: als Stereopaar, Surround oder im ganzen Raum verteilt.
    .w-set-up-on = { $member_summary }, eingerichtet auf { $leader_label }
    .w-use-as-this-device-s-output = { $name } als Ausgabe dieses Geräts verwenden
    .w-calibrate = { $name } kalibrieren
    .w-more-for = Mehr für { $name }
    .w-delete = Löschen
    .w-set-up-speakers = Lautsprecher einrichten
    .w-remove = { $name } entfernen?
    .w-the-speakers-stay-paired-with-this = Die Lautsprecher bleiben mit diesem Gerät gekoppelt; nur die Gruppe, die sie bilden, wird entfernt.
    .w-remove-2 = Entfernen
    .w-choose = Auswählen
    .w-identify = Erkennen
    .w-place = Platzieren
    .w-name = Benennen
    .w-placement = Anordnung
    .w-no-output-of-your-devices-can = Noch kann keine Ausgabe deiner Geräte einer Gruppe beitreten: Schalte Medien in Sync für die Geräte ein, deren Lautsprecher du möchtest, und prüfe, ob sie online sind.
    .w-this-device = { $device_label } (dieses Gerät)
    .w-asks-for-approval-on-that-device = Fragt beim Speichern auf diesem Gerät um Erlaubnis
    .w-use = { $device_label } ({ $label }) verwenden
    .w-speaker-of-play-a-sound-and = Lautsprecher { $value } von { $len }. Spiele einen Ton und höre, von welchem Lautsprecher er kommt.
    .w-play-sound = Ton abspielen
    .w-you-will-place-it-on-the = Als Nächstes platzierst du ihn im Raumplan; jeder Lautsprecher beginnt auf einem Bogen vor dir.
    .w-which-one-just-played = Welcher hat gerade gespielt?
    .w-play-the-sound-first = Spiele zuerst den Ton ab.
    .w-drag-each-speaker-to-where-it = Zieh jeden Lautsprecher dorthin, wo er steht. Du sitzt an der Markierung.
    .w-position = Position
    .w-play-a-sound-on = Einen Ton auf { $speaker_name } spielen
    .w-living-room = Wohnzimmer
    .w-shown-wherever-you-can-play-to = Wird überall angezeigt, wo du auf diese Lautsprecher wiedergeben kannst.
    .w-the-saved-name-identifies-this-speaker = Der gespeicherte Name kennzeichnet diesen Lautsprecher oder Raum beim Verbinden.
    .w-back = Zurück
    .w-continue = Weitermachen
    .w-next-speaker = Nächster Lautsprecher
    .w-save = Speichern
    .w-calibrate-2 = Kalibrieren
    .w-where-you-sit = Wo du sitzt
    .w-each-speaker-plays-a-sweep-in = Jeder Lautsprecher spielt nacheinander einen Sweep; dieses Mikrofon hört, wann er dort ankommt, wo du sitzt.
    .w-this-device-2 = Dieses Gerät
    .w-also-listen-with = Auch mit { $device_label } hören
    .w-this-device-cannot-listen-for-this = Dieses Gerät kann für diese Gruppe nicht hören.
    .w-aligned-for = Ausgerichtet für { $listening_label }
    .w-where-you-sit-2 = { $label } (wo du sitzt)
    .w-approve-on-each-device-that-asks = Erlaube es auf jedem Gerät, das fragt, oder brich ab und schalte das Mikrofon aus.
    .w-done = Fertig
    .w-discard = Verwerfen
    .w-apply = Übernehmen
    .w-revert = Zurücksetzen
    .w-cancel = Abbrechen
    .w-try-again = Erneut versuchen
    .w-speakers-saved = Lautsprecher gespeichert
    .w-saving-your-speakers = Deine Lautsprecher werden gespeichert…

d-v6duuqqr = Storage pane
    .w-this-device = Dieses Gerät
    .w-used = { $size_of } belegt
    .w-automatic = Automatisch
    .w-used-2 = Belegt
    .w-free = Frei
    .w-total = Gesamt
    .w-the-disk-could-not-be-measured = Die Platte konnte auf diesem Rechner nicht gemessen werden.
    .w-read-it-again = Erneut lesen
    .w-where-workspace-files-are-kept = Wo die Dateien der Arbeitsbereiche liegen
    .w-what-this-device-holds-of-each = Was dieses Gerät von jedem Arbeitsbereich hält, den es einbindet: Dateien, die nur hier liegen, sind beim Löschen dieses Geräts verloren; die anderen liegen auf einem anderen Gerät oder werden erneut geladen.
    .w-this-device-holds-no-workspace-s = Dieses Gerät hält keine Dateien eines Arbeitsbereichs.
    .w-only-here = { $size } nur hier
    .w-kept-here = Hier behalten
    .w-more-for = Mehr für { $workspace }
    .w-free-2 = { $size } freigeben
    .w-stop-keeping-here = Nicht mehr hier behalten
    .w-keep-here = Hier behalten
    .w-fetched-workspace-files = Geholte Arbeitsbereichsdateien
    .w-files-fetched-from-another-device-kept = Von einem anderen Gerät geholte Dateien, hier behalten, damit sie sofort öffnen.
    .w-prefetch-files = Dateien vorausladen
    .w-download-the-files-you-are-likely = Die Dateien herunterladen, die du wahrscheinlich als Nächstes öffnest, bevor du sie öffnest
    .w-space-for-fetched-files = Platz für geholte Dateien
    .w-how-much-of-this-disk-fetched = Wie viel dieser Platte geholte Dateien belegen dürfen
    .w-prefetching-pauses-on-metered-networks-low = Das Vorausladen pausiert in getakteten Netzen, bei niedrigem Akkustand und auf einer vollen Platte. Offline behaltene Dateien und Dateien, die nur auf diesem Gerät liegen, zählen nicht gegen diesen Platz.
    .w-free-fetched-files = Geholte Dateien freigeben
    .w-in-files-can-be-freed-they = { $size } in { $len } Dateien lassen sich freigeben; sie werden beim Öffnen erneut geladen
    .w-your-other-devices = Deine anderen Geräte
    .w-none-of-your-other-devices-is = Noch ist keines deiner anderen Geräte hier.
    .w-kinds = Arten
    .w-no-scan-has-answered-yet = Noch hat kein Scan geantwortet.
    .w-in-files = { $size } in { $files } Dateien
    .w-cache = Zwischenspeicher
    .w-apps-cache = Zwischenspeicher der Apps
    .w-can-be-freed-apps-download-it = { $size } lassen sich freigeben; Apps laden sie bei Bedarf erneut herunter
    .w-nothing-to-free = Nichts freizugeben
    .w-clear-the-cache = Den Cache leeren
    .w-clearing-gives-back-from-apps = Das Leeren gibt { $size } von { $len } Apps zurück.
    .w-largest-items = Größte Einträge
    .w-nothing-large-was-found = Es wurde nichts Großes gefunden.
    .w-storage-tools = Speicherwerkzeuge
    .w-disks = Datenträger
    .w-partitions-formatting-drive-health-and-removable = Partitionen, Formatierung, Laufwerkszustand und Wechselmedien
    .w-open-disks = Datenträger öffnen
    .w-backups = Sicherungen
    .w-backup-history-schedules-retention-and-restore = Sicherungsverlauf, Zeitpläne, Aufbewahrung und Wiederherstellung
    .w-open-backups = Sicherungen öffnen
    .w-use-backups-to-protect-files-before = Sichere Dateien mit Sicherungen, bevor du Änderungen am Speicher vornimmst.

d-jgu2wdwn = Updates pane
    .w-this-machine = Dieses Gerät
    .w-version = Version
    .w-built = Gebaut
    .w-this-machine-s-system-details-are = Die Systemdetails dieser Maschine hält, wer sie administriert.
    .w-next-start = Nächster Start
    .w-restart-to-finish-the-update = Neu starten, um die Aktualisierung abzuschließen
    .w-it-already-runs = Es läuft bereits.
    .w-the-desktop = Der Schreibtisch
    .w-part-of-the-update-waits-for = Ein Teil der Aktualisierung wartet auf den Neustart des Schreibtischs.
    .w-restart-the-desktop = Den Desktop neu starten
    .w-updating = Aktualisieren
    .w-fetching-and-applying-the-newest-system = Das neueste System holen und anwenden
    .w-update-now = Jetzt aktualisieren
    .w-update-by-itself = Von selbst aktualisieren
    .w-fetch-and-apply-a-new-system = Ein neues System holen und anwenden, während die Maschine ruht
    .w-on = Ein
    .w-off = Aus
    .w-update-schedule = Aktualisierungszeitplan
    .w-how-often-this-machine-looks-for = Wie oft dieser Rechner selbst nach einem neuen System sucht
    .w-the-image-s-own = Die eigene des Images
    .w-daily = Täglich
    .w-weekly = Wöchentlich
    .w-metered-connections = Getaktete Verbindungen
    .w-whether-an-automatic-update-may-download = Ob eine automatische Aktualisierung über eine getaktete Verbindung laden darf
    .w-wait-for-one-that-is-not = Auf eine nicht getaktete warten
    .w-download-anyway = Trotzdem laden
    .w-last-checked = Zuletzt geprüft: { $last_checked }
    .w-taken-back = Zurückgenommen
    .w-firmware = Firmware
    .w-firmware-updates-are-offered-for-this = Für die Geräte dieser Maschine werden { $firmware } Firmware-Aktualisierungen angeboten.
    .w-older-systems = Ältere Systeme
    .w-did-not-start-this-machine-started = Startete nicht; diese Maschine startete das davor
    .w-going-back = Zurückgehen
    .w-the-system-before = Das System davor
    .w-what-this-machine-can-go-back = Wohin diese Maschine zurückkann
    .w-go-back-restart-later = Zurückkehren, später neu starten
    .w-go-back-and-restart = Zurückgehen und neu starten
    .w-there-is-nothing-to-go-back = Es gibt nichts, wohin man zurückkönnte.

d-turaaosk = Bereich Geräte
    .w-waiting-for-to-share-the-keys = Warte darauf, dass { $label } die Schlüssel zu deinen eigenen Einträgen teilt. Was du hier schreibst, wird aufbewahrt, bis sie ankommen.
    .w-still-arriving-from-of-your-records = Noch unterwegs von { $label }: { $records } deiner Einträge, die dieses Gerät hat, aber noch nicht öffnen kann.
    .w-sign-in-to-tilo = Bei Tilo anmelden
    .w-on-a-device-where-you-re = Öffne auf einem Gerät, auf dem du angemeldet bist, die Einstellungen. Wähle unter „Geräte und Zugriff“ die Option „Ein Gerät hinzufügen“. Füge den Einmalcode hier ein. Halte ihn geheim.
    .w-one-time-code = Einmalcode
    .w-sign-in = Anmelden
    .w-enter-a-one-time-code-first = Gib zuerst einen Einmalcode ein
    .w-add-a-device = Ein Gerät hinzufügen
    .w-your-devices = Deine Geräte
    .w-backed-up-add-a-device-or = Gesichert. Füge ein Gerät hinzu oder speichere eine weitere Kopie deiner Identität.
    .w-add-a-device-now-or-save = Füge jetzt ein Gerät hinzu oder sichere deine Identität verschlüsselt für später.
    .w-remove-anything-you-don-t-recognize = Entferne alles, das du nicht kennst.
    .w-connect-an-agent = Einen Agenten verbinden
    .w-the-device-code = Der Gerätecode
    .w-could-not-be-read = { $what } konnte nicht gelesen werden
    .w-paste-this-code-on-your-new = Füge diesen Code innerhalb von 10 Minuten auf deinem neuen Gerät ein. Lass dieses Gerät online. Wer den Code kennt, kann sich als du anmelden.
    .w-hide-code = Code ausblenden
    .w-show-code = Code anzeigen
    .w-code = Code
    .w-copy-code = Code kopieren
    .w-agents = Agenten
    .w-no-agent-acts-as-you-yet = Noch kein Agent handelt als du.
    .w-removed-every-device-of-yours-refuses = Entfernt; jedes deiner Geräte lehnt es ab
    .w-let-it-go-on = Lass es weiterlaufen
    .w-stop = Stopp { $name }
    .w-manage = Verwalten: { $label }
    .w-name = Benennen: { $label }…
    .w-remove-because-it-is-no-longer = { $label } entfernen, weil es nicht mehr gebraucht wird
    .w-remove-because-it-was-lost = { $label } entfernen, weil es verloren ging
    .w-remove-because-it-was-stolen = { $label } entfernen, weil es gestohlen wurde
    .w-remove-because-someone-knows-its-key = { $label } entfernen, weil jemand seinen Schlüssel kennt
    .w-the-name-should-read-by = Der Name, unter dem { $label } erscheinen soll
    .w-save-name = Namen speichern
    .w-cancel = Abbrechen
    .w-browsers-and-computers = Browser und Rechner
    .w-no-browser-or-computer-acts-as = Außer diesem handelt noch kein Browser und kein Rechner als du.
    .w-this-computer = Dieser Rechner
    .w-runs-a-workspace-s-computer-for = Führt einen Computer eines Arbeitsbereichs für dich aus
    .w-row = Zeile
    .w-this-device = Dieses Gerät
    .w-name-2 = Name
    .w-here-now = Jetzt hier
    .w-on-your-network = In deinem Netzwerk
    .w-over-the-internet = Über das Internet
    .w-away = Nicht erreichbar
    .w-screens = Bildschirme
    .w-this-device-isn-t-one-of = Dieses Gerät gehört nicht dir
    .w-add-it-from-settings-under-devices = Füge es in den Einstellungen unter Geräte hinzu, oder sein Zugang wurde dort entfernt. Die Rollen eines Arbeitsbereichs erreichen ein Gerät nie.
    .w-how-your-devices-reach-each-other = Wie deine Geräte einander erreichen
    .w-no-other-device-of-yours-is = Kein anderes deiner Geräte ist jetzt erreichbar.
    .w-a-device-is-reached-directly-when = Ein Gerät wird direkt erreicht, wenn es in deinem Netz ist, sonst über den Arbeitsbereich, mit dem dieses Gerät abgleicht.
    .w-you = Du
    .w-your-colour = Deine Farbe
    .w-the-colour-your-pointer-your-presence = Die Farbe, in der dein Zeiger, deine Anwesenheit und deine Änderungen erscheinen; leer folgt deinem Namen
    .w-from-your-name = Aus deinem Namen
    .w-back-up = Sichern
    .w-remind-me-to-back-up = Ans Sichern erinnern
    .w-a-notice-every-few-days-until = Alle paar Tage ein Hinweis, bis deine Identität gesichert ist
    .w-workspaces-it-keeps = Behaltene Arbeitsbereiche
    .w-none-here = Keine hier
    .w-your-shortcuts = Deine Kurzbefehle
    .w-runs-them = Führt sie aus
    .w-does-not-run-them = Führt sie nicht aus
    .w-your-agents-turns = Läufe deiner Agenten
    .w-takes-them = Übernimmt sie
    .w-does-not-take-them = Übernimmt sie nicht
    .w-offloaded-work = Ausgelagerte Arbeit
    .w-takes-it = Übernimmt sie
    .w-does-not-take-it = Übernimmt sie nicht
    .w-stop-my-work-here = Meine Arbeit hier stoppen
    .w-run-my-work-here = Meine Arbeit hier ausführen
    .w-your-work-here = Deine Arbeit hier
    .w-runs = Läuft
    .w-stopped = Gestoppt

d-ofmlxj3n = Continuity pane
    .w-continuity = Kontinuität
    .w-let-your-devices-work-together = Deine Geräte zusammenarbeiten lassen
    .w-the-things-below-pass-between-the = Das Folgende wandert zwischen den Geräten, an denen du angemeldet bist
    .w-on = Ein
    .w-off = Aus
    .w-the-clipboard = Die Zwischenablage
    .w-what-you-copy-here-can-be = Was du hier kopierst, lässt sich dort einfügen
    .w-what-you-were-told = Was dir gesagt wurde
    .w-a-message-or-a-reminder-reaches = Eine Nachricht oder Erinnerung erreicht das Gerät, an dem du bist
    .w-what-plays = Was spielt
    .w-sound-follows-you-from-one-device = Der Ton folgt dir von einem Gerät zum nächsten
    .w-wi-fi-settings = WLAN-Einstellungen
    .w-a-network-one-device-joined-the = Ein Netz, dem ein Gerät beigetreten ist, kennen die anderen
    .w-the-screen-and-input = Bildschirm und Eingabe
    .w-one-device-s-screen-and-keyboard = Bildschirm und Tastatur eines Geräts lassen sich von einem anderen nutzen
    .w-files = Dateien
    .w-send-a-file-straight-to-a = Eine Datei direkt an ein Gerät neben dir senden
    .w-live-sessions = Live-Sitzungen
    .w-speak-watch-or-share-a-screen = Mit jemandem sprechen, schauen oder einen Bildschirm teilen
    .w-gamepads = Gamepads
    .w-a-gamepad-plugged-in-here-works = Ein hier angeschlossenes Gamepad wirkt in einem Spiel dort
    .w-windows-that-go-on = Fenster, die weiterlaufen
    .w-a-window-picked-up-on-one = Ein auf einem Gerät aufgenommenes Fenster läuft dort weiter, wo es auf einem anderen gelassen wurde
    .w-a-screen-nearby-becomes-this-one = Ein Bildschirm in der Nähe wird zur Eingabe dieses Geräts
    .w-this-device-uses-the-screen-and = Dieses Gerät nutzt Bildschirm und Tastatur eines daneben eingetragenen Geräts, ohne jedes Mal zu fragen
    .w-what-changed = Was sich geändert hat
    .w-allowed = Erlaubt
    .w-stopped = Gestoppt

d-fsl77gs3 = Problembericht
    .doc = Ein Problembericht, wie Chat ihn ablegt: die Worte, die er trägt.
    .noun = { $count ->
        [one] Problembericht
       *[other] Problemberichte
    }

d-kb2c7b7e = Text

d-jv7cixf2 = Einen Bericht senden
    .doc = Legt den Bericht dieses Computers über ein Problem als Problembericht im Feedback-Kanal des Arbeitsbereichs ab, in dem die Leute, die Tilo machen, lesen, was schiefging, mit den Worten des Berichts.

d-jv7cixf2-body = Text

d-vrdt3277 = Worte der Hardwareart
    .w-graphics = Grafik
    .w-displays = Bildschirme
    .w-wi-fi = WLAN
    .w-ethernet = Ethernet
    .w-bluetooth = Bluetooth
    .w-sound-output = Tonausgabe
    .w-microphone = Mikrofon
    .w-camera = Kamera
    .w-fingerprint-reader = Fingerabdrucksensor
    .w-power = Energieversorgung
    .w-acpi = ACPI
    .w-startup-and-firmware = Start und Firmware
    .w-storage = Datenspeicher
    .w-keyboard-and-pointing-devices = Tastatur und Zeigegeräte
    .w-other-hardware = Andere Hardware

d-hmpowcqm = Worte des Hardwarezustands
    .w-supported = Unterstützt
    .w-limited = Eingeschränkt
    .w-unsupported = Nicht unterstützt
    .w-not-verified = Nicht überprüft

d-v4nrmplh = Worte der Fehlerart
    .w-the-desktop-stopped-responding = Der Desktop reagierte nicht mehr
    .w-the-desktop-stopped-unexpectedly = Der Desktop wurde unerwartet beendet
    .w-part-of-the-desktop-restarted = Ein Teil des Desktops wurde neu gestartet
    .w-the-computer-stopped = Der Computer wurde angehalten
    .w-the-system-ran-into-a-fault = Das System stieß auf einen Fehler und lief weiter

d-fkn7ssf4 = Worte des Grundes
    .w-the-system-met-an-error-it = Das System stieß auf einen Fehler, von dem es sich nicht erholen konnte
    .w-a-fault-in-the-system-s = Ein Fehler im Kern des Systems
    .w-the-system-restarted-itself-at-once = Das System startete sich sofort neu

d-fmfvypns = Fähigkeitswörter
    .w-the-clipboard = Die Zwischenablage
    .w-what-you-were-told = Was dir gesagt wurde
    .w-wi-fi-settings = WLAN-Einstellungen
    .w-what-plays = Was spielt
    .w-the-screen-and-input = Bildschirm und Eingabe
    .w-files = Dateien
    .w-live-sessions = Live-Sitzungen
    .w-gamepads = Gamepads
    .w-windows-that-go-on = Fenster, die weiterlaufen
    .w-a-capability = Eine Fähigkeit

d-d2shqn4f = Statusrolle
    .w-status-danger = status.danger
    .w-status-warning = status.warning
    .w-status-success = status.success
    .w-status-info = status.info

d-6kew6xt7 = Anzeige
    .w-shown-in-dark-mode = Im dunklen Modus gezeigt
    .w-shown-in-light-mode = Im hellen Modus gezeigt
    .w-dark = Dunkel
    .w-light = Hell

d-sahm4dsa = Verbindungsname
    .w-every-connection = Jede Verbindung

d-zrm56aft = Kontowörter
    .w-administrator = Administrator
    .w-standard = Standard
    .w-signs-in-by-itself = meldet sich selbst an
    .w-asks-for-a-password = fragt nach einem Passwort
    .w-this-session = { $username } - { $role }, diese Sitzung

d-m6ittnmf = VPN-Statuswörter
    .w-connecting = Verbinden…
    .w-disconnecting = Trennen…
    .w-connected = Verbunden
    .w-down = Aus

d-h7s2w2w6 = VPN-Wörter
    .w-none-set-up = Nichts eingerichtet
    .w-through = Über { $name }
    .w-off = Aus

d-juhocpyw = About pane
    .w-what-happened = Was geschah
    .w-back = Zurück
    .w-problem = Problem
    .w-when = Wann
    .w-why = Warum
    .w-version = Version
    .w-build = Build
    .w-record = Bericht
    .w-the-record-goes-on-beyond-what = Der Bericht geht über das Gezeigte hinaus.
    .w-this-record-is-no-longer-on = Dieser Bericht ist nicht mehr auf diesem Computer.
    .w-what-you-can-do = Was du tun kannst
    .w-a-record-stays-on-this-computer = Ein Bericht bleibt auf diesem Computer, bis du ihn sendest oder entfernst.
    .w-send-a-report = Einen Bericht senden
    .w-it-is-filed-in-the-feedback = Er landet im Feedback-Kanal des Arbeitsbereichs, in dem dieses Fenster ist, wo die Leute, die Tilo machen, lesen, was schiefging.
    .w-remove-it-from-this-computer = Ihn von diesem Computer entfernen
    .w-tilo = Tilo
    .w-tilo-is-your-workspace-one-set = Tilo ist dein Arbeitsbereich: eine Menge Dinge, geteilt von den Personen und Agenten, mit denen du arbeitest, auf den Geräten, an denen du angemeldet bist.
    .w-every-change-is-kept-and-can = Jede Änderung wird behalten und lässt sich zurücknehmen. Alle im Arbeitsbereich sehen jede Änderung, sobald sie geschieht.
    .w-this-system = Dieses System
    .w-digest = Kurzfassung
    .w-built = Gebaut
    .w-the-system-s-details-are-kept = Die Details des Systems hält, wer diese Maschine administriert.
    .w-apps = Apps
    .w-this-device = Dieses Gerät
    .w-name = Bis
    .w-system = System
    .w-kernel = Kernel
    .w-architecture = Architektur
    .w-up-for = Läuft seit
    .w-read-these-facts-again = Diese Angaben erneut lesen
    .w-hardware = Hardware
    .w-model = Modell
    .w-processor = Prozessor
    .w-memory = Speicher
    .w-firmware = Firmware
    .w-a-part-the-desktop-needs-is = Ein Teil, den die Arbeitsfläche braucht, wird auf diesem Computer nicht unterstützt.
    .w-some-of-this-device-s-facts = Einige Angaben dieses Geräts konnten nicht gelesen werden.
    .w-problems = Probleme
    .w-no-problems-recorded = Keine Probleme aufgezeichnet
    .w-these-reports-stay-on-this-computer = Diese Berichte bleiben auf diesem Computer.

d-ozpkxud5 = Themes pane
    .w-theme-name = Theme-Name
    .w-tilo-sans = Tilo Sans
    .w-theme-packages-could-not-be-read = Theme-Pakete konnten nicht gelesen werden
    .w-the-theme-package-is-not-installed = Das Theme-Paket ist auf diesem Gerät nicht installiert
    .w-every-app-shows-tilo-s-theme = Jede App zeigt Tilos Theme, bis das Paket hier installiert ist; deine anderen Geräte, die es haben, zeigen es.
    .w-shown = Gezeigt
    .w-in-dark-mode = Im dunklen Modus
    .w-a-look-s-dark-side-or = Die dunkle Seite eines Looks oder eines deiner Themen
    .w-in-light-mode = Im hellen Modus
    .w-a-look-s-light-side-or = Die helle Seite eines Looks oder eines deiner Themen
    .w-looks = Looks
    .w-designed-for-light-and-for-dark = Für Hell und Dunkel entworfen
    .w-installed-theme-packages = Installierte Theme-Pakete
    .w-no-theme-package-is-installed-yet = Es ist noch kein Theme-Paket installiert. Der Store hat mehr.
    .w-use = Verwenden
    .w-your-themes = Deine Themen
    .w-start-one-from-a-look-or = Starte eines aus einem Look oder einem Thema und ändere jede seiner Rollen.
    .w-delete = Löschen
    .w-a-name-for-it-such-as = Ein Name dafür, etwa harbour
    .w-start-from = Ausgangspunkt: { $preset_label }
    .w-new-theme = Neues Design
    .w-import = Importieren
    .w-contrast = Kontrast
    .w-every-ink-and-surface-pairing-keeps = Jede Paarung aus Tinte und Fläche hält ihren Mindestkontrast.
    .w-the-last-value-tried-would-put = Der zuletzt probierte Wert brächte diese Paarungen unter ihren Mindestkontrast:
    .w-name-and-polarity = Name und Helligkeit
    .w-name = Bis
    .w-what-the-theme-is-called = Wie das Thema heißt
    .w-dark = Dunkel
    .w-light-ink-on-dark-surfaces-turning = Helle Schrift auf dunklen Flächen; beim Umschalten bleibt der Farbton
    .w-high-contrast = Hoher Kontrast
    .w-the-theme-s-own-high-contrast = Die eigene kontrastreiche Palette des Themas
    .w-colour = Farbe
    .w-hue = Farbton
    .w-the-temperature-every-surface-leans-to = Die Temperatur, zu der jede Fläche neigt; leer ist grau
    .w-chroma = Sättigung
    .w-how-much-of-the-hue-the = Wie viel vom Farbton die Flächen tragen
    .w-accent-hue = Akzentfarbton
    .w-presses-and-selections-take-this-hue = Drücke und Auswahlen nehmen diesen Farbton; leer nimmt die Farbe jeder Person
    .w-inverted-accent = Umgekehrter Akzent
    .w-presses-and-selections-in-ink-with = Drücke und Auswahlen in Tinte, ohne Farbton
    .w-presence-lightness = Helligkeit der Anwesenheit
    .w-how-light-people-s-colours-are = Wie hell die Farben der Personen gezeichnet werden
    .w-presence-chroma = Sättigung der Anwesenheit
    .w-how-vivid-people-s-colours-are = Wie kräftig die Farben der Personen gezeichnet werden
    .w-surfaces = Flächen
    .w-desktop = Schreibtisch
    .w-lightness-from-black-to-white = Helligkeit, von Schwarz bis Weiß
    .w-window = Fenster
    .w-sidebar = Seitenleiste
    .w-inspector = Inspektor
    .w-raised = Erhöht
    .w-floating-chrome = Schwebende Bedienelemente
    .w-ink = Schrift
    .w-primary-ink = Primäre Tinte
    .w-secondary-ink = Sekundäre Tinte
    .w-tertiary-ink = Tertiäre Tinte
    .w-shape-and-type = Form und Schrift
    .w-window-corners = Fensterecken
    .w-how-round-windows-and-panels-are = Wie rund Fenster und Panels sind
    .w-density = Dichte
    .w-how-much-room-there-is-around = Wie viel Raum um alles herum ist
    .w-interface-face = Schrift der Oberfläche
    .w-the-typeface-the-desktop-is-drawn = Die Schrift, in der der Schreibtisch gezeichnet wird
    .w-text-size = Textgröße
    .w-the-body-text-s-size-in = Die Größe des Fließtexts in Punkten
    .w-motion = Bewegung
    .w-how-lively-the-movement-is-none = Wie lebendig die Bewegung ist; keine setzt jede Änderung sofort
    .w-distinguish-similar-letters = Ähnliche Buchstaben unterscheiden
    .w-set-i-l-1-0-and = I, l, 1, 0 und O im Text dieses Themes auseinanderhalten; leer folgt seiner Schriftart
    .w-status-colours = Statusfarben
    .w-what-a-thing-that-failed-warns = Worin gezeichnet wird, was fehlschlug, warnt, gelang oder informiert. Jede ist der Farbton des Status, die Helligkeit dieses Themes und wie viel Farbe er trägt.
    .w-something-failed = Etwas ist fehlgeschlagen
    .w-its-lightness-and-how-much-colour = Seine Helligkeit und wie viel Farbe es trägt
    .w-lightness = { $label }: Helligkeit
    .w-colour-2 = { $label }: Farbe
    .w-a-warning = Eine Warnung
    .w-went-well = Gelungen
    .w-information = Information
    .w-material = Ausführung
    .w-blur = Unschärfe
    .w-how-much-what-lies-behind-floating = Wie stark das hinter schwebenden Bedienelementen Liegende verwischt wird
    .w-refraction = Brechung
    .w-how-far-glass-bends-what-lies = Wie weit Glas an seinem Rand verzerrt, was dahinter liegt
    .w-tint = Tönung
    .w-how-much-of-the-panel-s = Wie viel der eigenen Farbe des Panels das Durchscheinende überdeckt
    .w-frosted-tab-strip = Mattierte Tab-Leiste
    .w-the-tab-strip-takes-the-floating = Die Tab-Leiste nimmt das schwebende Material
    .w-rim-light = Randlicht
    .w-how-far-round-a-selected-tab = Wie weit das Randlicht um einen gewählten Tab reicht
    .w-rim-brightness = Randlicht-Helligkeit
    .w-how-strongly-the-rim-light-shows = Wie stark das Randlicht erscheint
    .w-hover-wash = Zeiger-Aufhellung
    .w-how-much-a-surface-lightens-under = Wie stark eine Fläche unter dem Zeiger aufhellt
    .w-duplicate = Duplizieren
    .w-export = Exportieren
    .w-start-over-from-where-it-came = Von vorn beginnen, woher es kam

d-hhckohxm = Data usage pane
    .w-this-device = Dieses Gerät
    .w-mobile-plan-s-allowance = Das Volumen des Mobilfunktarifs
    .w-gigabytes-in-the-period-where-the = Gigabyte im Zeitraum, sofern der Tarif eines hat
    .w-gigabytes = Gigabyte
    .w-the-counts-are-this-device-s = Die Zählungen gehören diesem Gerät: Ein anderes Gerät zählt seinen eigenen Verkehr.
    .w-connections = Verbindungen
    .w-nothing-has-been-counted-yet = Noch wurde nichts gezählt
    .w-received-sent = { $size } empfangen, { $size2 } gesendet
    .w-start-again = Neu beginnen
    .w-forget-its-history = Den Verlauf vergessen

d-zlta5t4w = Users pane
    .w-login-accounts = Anmeldekonten
    .w-no-login-account = Kein Anmeldekonto
    .w-administrator = Administrator
    .w-standard = Standard
    .w-signs-in-by-itself = Meldet sich von selbst an
    .w-asks-for-a-password = Fragt nach einem Passwort
    .w-remove-this-account = Dieses Konto entfernen
    .w-remove = { $full_name } entfernen?
    .w-cancel = Abbrechen
    .w-remove-keeping-the-files = Entfernen, Dateien behalten
    .w-the-home-folder-stays-sign-this = Der Heimatordner bleibt. Melde dieses Konto ab, bevor du es entfernst.
    .w-remove-the-account-and-its-files = Das Konto und seine Dateien entfernen
    .w-add-an-account = Konto hinzufügen
    .w-the-person-s-full-name = Der vollständige Name der Person
    .w-the-login-name-lowercase = Der Anmeldename, klein geschrieben
    .w-the-password = Das Passwort
    .w-create-the-account = Das Konto anlegen
    .w-your-tilo-identities = Deine Tilo-Identitäten
    .w-no-signing-identity-yet-you-set = Noch keine Signaturidentität. Du richtest eine in deiner eigenen Sitzung ein.
    .w-active = Aktiv
    .w-use = Verwenden
    .w-protect-now = Jetzt schützen
    .w-remove-identity = Identität entfernen
    .w-recovery-words = Wiederherstellungswörter
    .w-show-your-24-recovery-words-on = Zeige deine 24 Wiederherstellungswörter in diesem Browser an, um sie offline aufzubewahren.
    .w-show-recovery-words = Wiederherstellungswörter anzeigen
    .w-you = Du
    .w-change-your-picture = Dein Bild ändern
    .w-choose-a-picture = Ein Bild wählen
    .w-remove-the-picture = Das Bild entfernen
    .w-your-picture-is-kept-with-your = Dein Bild wird mit deiner Identität aufbewahrt, damit jedes Gerät und jede App, die dich zeigt, es zeichnet.
    .w-this-computer-s-account-service-is = Der Kontodienst dieses Rechners läuft nicht; Konten lassen sich hier nicht ändern.

d-pqgii63g = Shell-Widget
    .doc = Die Widgets, die die Shell behalten kann, wie die Einstellungen sie auflisten.

d-jr53aft7 = Musik

d-mlpav45d = Personen hier

d-ilaotm4m = Kalender

d-kb2naxav = Systemlast

d-hqy5br35 = Widget-Einstellung
    .w-keep-it-on-the-shell = Auf der Shell behalten
    .w-keep-on-the-shell = { $name } auf der Shell behalten
    .w-when-it-shows = Wann es erscheint
    .w-back-after-a-pause-always-or = Nach einer Pause zurück, immer oder nur wenn du fragst
    .w-when-shows = Wann { $name } erscheint
    .w-after-a-pause = Nach einer Pause
    .w-always = Immer
    .w-only-when-i-ask = Nur wenn ich frage
    .w-where-it-rests = Wo es liegt
    .w-the-corner-or-edge-you-left = Die Ecke oder Kante, an der du es gelassen hast; Ziehen an seiner Kopfzeile verschiebt es
    .w-back-to-its-corner = Zurück in seine Ecke

d-rmuoshhm = Helligkeit von SDR-Inhalten setzen
    .doc = Wie hell gewöhnliche Inhalte in HDR aussehen, in cd/m²; 203 ist der Referenzweißwert, den HDR-Video erwartet.

d-rmuoshhm-displays = Bildschirme

d-rmuoshhm-display = Bildschirm

d-rmuoshhm-nits = Helligkeit in cd/m²

d-py66nxzx = Kontrast prüfen
    .doc = Listet jeden Mindestkontrast, den das Thema mit `role` beim Wert des Bedienelements verfehlen würde, damit sein Editor jede Paarung unter ihrem Mindestkontrast zeigt, während das Thema abgestimmt wird. Das Thema behält die Rollen, die es zulässt; ein Wert, der einen Mindestkontrast bräche, wird abgelehnt, und diese Prüfung sagt, welche Paarungen er bräche.

d-py66nxzx-theme = Thema

d-py66nxzx-role = Rolle

d-py66nxzx-value = Wert

d-yqci6inl = Kontrast nach dem Umschalten prüfen
    .doc = Dasselbe, nachdem ein Schalter probiert wurde: sein An ist `1` und sein Aus `0`.

d-yqci6inl-theme = Thema

d-yqci6inl-role = Rolle

d-yqci6inl-on = An

d-w6qsucia = Kontrast jetzt prüfen
    .doc = Hält fest, was dem Thema jetzt fehlt, wenn sein Editor aufgeht oder sich seine Polarität ändert, bevor ein Bedienelement einen Wert mitgebracht hat.

d-w6qsucia-theme = Thema

d-laci57k4 = Permissions pane
    .w-given-by = Erteilt von { $granted_by }
    .w-this-device = Dieses Gerät
    .w-these-permissions-belong-to-this-device = Diese Berechtigungen gehören zu diesem Gerät. Sie ändern nicht, was ein anderer Arbeitsbereich erlaubt.
    .w-this-device-s-privacy-can-t = Die Privatsphäre dieses Geräts ist hier nicht lesbar; diese Angaben sind unbekannt und nicht etwa ungenutzt.
    .w-blocked = Blockiert
    .w-in-use-by = In Benutzung durch { $name }
    .w-not-in-use = Nicht in Benutzung
    .w-your-answers = Deine Antworten
    .w-what-you-answered-when-an-application = Was du geantwortet hast, als eine Anwendung um Kamera, Mikrofon, Bildschirm oder Tastatur und Zeiger gebeten hat, ein eigenes natives Programm ausführen oder deine eigene Shell öffnen wollte oder ein Programm als du handeln wollte. Eine Antwort gilt nur auf dem Gerät, das sie nennt.
    .w-no-application-has-a-lasting-answer = Keine Anwendung hat eine dauerhafte Antwort auf einem deiner Geräte.
    .w-allowed = Erlaubt
    .w-refused = Abgelehnt
    .w-take-back = Zurücknehmen
    .w-saved-passwords-and-keys = Gespeicherte Passwörter und Schlüssel
    .w-applications-that-stored-or-read-saved = Anwendungen, die auf diesem Gerät gespeicherte Passwörter und Schlüssel abgelegt oder gelesen haben. Wer eine davon stoppt, verwehrt ihr alle gespeicherten Geheimnisse; ihre eigenen Einträge bleiben, bis du sie vergisst.
    .w-the-saved-secrets-service-can-t = Der Dienst für gespeicherte Geheimnisse ist nicht erreichbar; seine Anwendungen lassen sich nicht auflisten.
    .w-no-application-has-used-saved-passwords = Noch keine Anwendung hat gespeicherte Passwörter oder Schlüssel verwendet.
    .w-stop = Stoppen
    .w-allow = Erlauben
    .w-forget = Vergessen
    .w-the-applications-that-use-saved-passwords = Die Anwendungen, die gespeicherte Passwörter und Schlüssel nutzen, sind hier nicht lesbar.
    .w-device-protection = Geräteschutz
    .w-what-protects-this-device-itself-these = Was dieses Gerät selbst schützt. Das gehört zum Rechner und nicht zu einem Arbeitsbereich.
    .w-disk-encryption = Datenträgerverschlüsselung
    .w-secure-boot = Secure Boot
    .w-firewall = Firewall
    .w-what-protects-this-device-itself-can = Was dieses Gerät selbst schützt, ist hier nicht lesbar.
    .w-workspace-access = Zugriff im Arbeitsbereich
    .w-what-the-workspaces-here-give-their = Was die Arbeitsbereiche hier ihren Anwendungen, Personen und Agenten über ihre eigenen Dokumente hinaus geben. Geändert wird das im Arbeitsbereich selbst, unter seinen Berechtigungen.
    .w-workspace-access-can-t-be-checked = Der Zugriff im Arbeitsbereich ist nicht prüfbar; es ist unbekannt, was die Arbeitsbereiche vergeben haben. Versuche es erneut, wenn der Desktop fertig gestartet ist.
    .w-no-workspace-here-gives-anything-beyond = Kein Arbeitsbereich hier gibt etwas über seine eigenen Dokumente hinaus.
    .w-this-workspace = Dieser Arbeitsbereich
    .w-take-back-this-permission = Diese Berechtigung zurücknehmen?
    .w-it-stops-applying-at-once-review = Sie gilt sofort nicht mehr. Sieh dir zuerst ihre Aktivität an, wenn du unsicher bist.
    .w-keep-permission = Berechtigung behalten
    .w-review-activity-first = Zuerst die Aktivität ansehen
    .w-take-back-permission = Berechtigung zurücknehmen

d-3mj4u2bp = Einfügekürzel-Wörter
    .w-pastes-with-ctrl-shift-v = Fügt mit Strg+Umschalt+V ein
    .w-pastes-with-ctrl-v = Fügt mit Strg+V ein

d-6bhrlv3x = Gemeinsame Wörter
    .w-none-yet = Noch keine
    .w-typed-with = { $layout_label } (wird getippt)

d-7y2kmf4f = Tastatur-Wörter
    .w-its-own-layouts-typing-with = Eigene Belegungen, tippt mit { $layout_label }
    .w-the-shared-layouts-typing-with = Die gemeinsamen Belegungen, tippt mit { $layout_label }

d-oouuwdrk = Ebenen-Wörter
    .w-base = Grundebene
    .w-shift = Umschalt
    .w-altgr = AltGr
    .w-shift-altgr = Umschalt+AltGr
    .w-level = Ebene { $value }

d-fdzty3nc = Mobiler Zustand
    .w-off = Aus
    .w-connected = Verbunden
    .w-registered = Registriert
    .w-the-sim-is-locked = Die SIM ist gesperrt
    .w-on = An

d-hor2bl2f = PIN-Versuche
    .w-the-sim-asks-for-its-pin = Die SIM fragt nach ihrer PIN: noch { $left } Versuche
    .w-the-sim-asks-for-its-pin-2 = Die SIM fragt nach ihrer PIN

d-yyvy46z2 = SIM-Arten
    .w-esim = eSIM
    .w-esim-with-no-profile = eSIM ohne Profil
    .w-sim-card = SIM-Karte
    .w-sim = SIM

d-xsjggxny = Registrierungswörter
    .w-this-operator-s-network = Das Netz dieses Anbieters
    .w-another-operator-s-network = Das Netz eines anderen Anbieters
    .w-looking-for-a-network = Netz wird gesucht
    .w-refused-by-the-network = Vom Netz abgelehnt
    .w-emergency-calls-only = Nur Notrufe
    .w-not-looking = Es wird nicht gesucht
    .w-unknown = Unbekannt

d-o67xwvpu = Cache-Größe
    .w-automatic = Automatisch

d-6mazknnq = Reichweite des Agenten
    .w-only-in = Nur in { $name }
    .w-only-in-one-workspace = Nur in einem Arbeitsbereich
    .w-in-all-your-workspaces = In allen deinen Arbeitsbereichen
    .w-acts-as-you = Handelt als du

d-nivgbtue = Agent arbeitet
    .w-stopped-it-can-t-act-until = Gestoppt; es kann nicht handeln, bis du es weiterlaufen lässt
    .w-working-now = Arbeitet jetzt
    .w-sessions-working-now = { $working } Sitzungen arbeiten jetzt
    .w-last-active = Zuletzt aktiv { $day }
    .w-let-in = Hereingelassen { $day }

d-ofukk4dg = Zustand eines Schlüssels
    .w-removed-every-device-of-yours-refuses = Entfernt; jedes deiner Geräte lehnt es ab
    .w-this-computer = Dieser Rechner
    .w-online-on-your-network = Online, in deinem Netz
    .w-online-through-your-workspace = Online, über deinen Arbeitsbereich
    .w-offline-last-seen = Offline, zuletzt gesehen { $day }
    .w-offline = Offline

d-xnc7axix = Weg zu einem Gerät
    .w-directly-on-your-network = Direkt, in deinem Netz
    .w-through-your-workspace = Über deinen Arbeitsbereich
    .w-out-of-reach-now = Jetzt nicht erreichbar

d-ytu2kilt = Angaben zum Agenten
    .w-added = Hinzugefügt { $day }
    .w-ends = Endet { $day }
    .w-operates-web-pages-in-browser = Bedient Webseiten im Browser
    .w-asks-before-operating-web-pages-in = Fragt, bevor es Webseiten im Browser bedient

d-w36u33n4 = Angaben zum Rechner
    .w-added = Hinzugefügt { $day }
    .w-ends = Endet { $day }
    .w-to-remove-it-use-another-of = Um ihn zu entfernen, nutze ein anderes deiner Geräte.

d-qn2xanlz = Betreiberbereich
    .w-the-operator = Der Betreiber
    .w-no-operator-yet = Noch kein Betreiber
    .w-look-for-the-ones-in-reach = Die erreichbaren suchen
    .w-the-network-this-device-stands-on = Das Netz, in dem dieses Gerät steht
    .w-look-for-the-operators-in-reach = Die erreichbaren Betreiber suchen und dann den wählen, den diese SIM nutzt.
    .w-look-for-operators = Betreiber suchen
    .w-choose-automatically = Automatisch wählen

d-7ncwu27w = Worte zur Firewall
    .w-active-firewalld = Aktiv, firewalld
    .w-active-nftables = Aktiv, nftables
    .w-not-active = Nicht aktiv
    .w-can-t-read-the-firewall-state = Der Firewall-Zustand ist nicht lesbar: { $why }
    .w-can-t-read-the-firewall-state-2 = Der Firewall-Zustand ist nicht lesbar

d-mnunge2j = Schutzworte
    .w-encrypted = Verschlüsselt
    .w-enabled = Aktiviert
    .w-not-encrypted = Nicht verschlüsselt
    .w-disabled = Deaktiviert
    .w-this-device-can-t-say = Dieses Gerät kann es nicht sagen

d-l6xrxon7 = Worte zu gespeicherten Geheimnissen
    .w-saved-used-times = { $items } gespeichert, { $uses } Mal verwendet

d-oebqu32z = Tastenkürzel
    .w-no-keys = Keine Tasten
    .w-usually = { $now } (sonst { $usual })

d-h5yhtc5j = Kürzelname
    .w-search = Suchen
    .w-every-window-at-once = Alle Fenster auf einmal
    .w-lock-the-screen = Bildschirm sperren
    .w-quick-settings = Schnelleinstellungen
    .w-this-guide = Diese Anleitung
    .w-the-window-before = Das Fenster davor
    .w-the-window-after = Das Fenster danach
    .w-the-tab-before = Der Tab davor
    .w-the-tab-after = Der Tab danach
    .w-the-tabs-menu = Das Menü der Tabs
    .w-the-strip-above = Der Streifen darüber
    .w-the-strip-below = Der Streifen darunter
    .w-the-workspace-before = Der Arbeitsbereich davor
    .w-the-workspace-after = Der Arbeitsbereich danach
    .w-fill-the-screen-or-not = Den Bildschirm füllen oder nicht
    .w-fill-the-screen = Den Bildschirm füllen
    .w-take-the-screen-no-more = Den Bildschirm nicht mehr belegen
    .w-take-the-tab-out = Den Tab herausnehmen
    .w-attach-the-tab-to-the-left = Den Tab links anfügen
    .w-attach-the-tab-to-the-right = Den Tab rechts anfügen
    .w-move-the-window-to-the-left = Das Fenster nach links bewegen
    .w-move-the-window-to-the-right = Das Fenster nach rechts bewegen
    .w-move-the-window-above = Das Fenster nach oben bewegen
    .w-move-the-window-below = Das Fenster nach unten bewegen
    .w-move-the-window-to-the-screen = Das Fenster auf den Bildschirm davor bewegen
    .w-move-the-window-to-the-screen-2 = Das Fenster auf den Bildschirm danach bewegen
    .w-narrower = Schmaler
    .w-wider = Breiter
    .w-bring-back-a-closed-tab = Einen geschlossenen Tab zurückholen
    .w-files = Dateien
    .w-a-terminal = Ein Terminal
    .w-what-was-copied-before = Was zuvor kopiert wurde
    .w-notifications = Benachrichtigungen
    .w-full-screen-or-not = Vollbild oder nicht
    .w-the-magnifier = Die Lupe
    .w-magnify-more = Stärker vergrößern
    .w-magnify-less = Weniger vergrößern
    .w-the-power-menu = Das Energiemenü
    .w-the-next-keyboard-layout = Die nächste Tastaturbelegung
    .w-emoji = Emoji
    .w-ask-an-agent = Einen Agenten fragen
    .w-say-something = Etwas sagen
    .w-report-a-problem = Ein Problem melden
    .w-start-or-stop-dictation = Diktat starten oder stoppen
    .w-finish-the-dictation = Das Diktat beenden
    .w-leave-the-dictation = Das Diktat verlassen
    .w-float-the-window-or-not = Das Fenster schweben lassen oder nicht
    .w-window = Fenster { $slice }
    .w-strip = Streifen { $slice }

d-otpzs7kz = Aufstellungsproblem
    .w-takes-at-least-speakers = { $placement_title } braucht mindestens { $least } Lautsprecher.
    .w-takes-at-most-speakers = { $placement_title } braucht höchstens { $most } Lautsprecher.

d-d6zdjqjo = Zu eng
    .w-two-speakers-cannot-stand-in-exactly = Zwei Lautsprecher können nicht am selben Ort stehen.

d-p3xfdbnn = Namensproblem
    .w-give-the-speakers-a-name = Gib den Lautsprechern einen Namen.
    .w-keep-the-name-to-64-characters = Halte den Namen bei höchstens 64 Zeichen.
    .w-say-which-speaker-each-one-is = Sag zuerst, welcher Lautsprecher welcher ist.

d-qzq3ehnp = Kalibrierungsproblem
    .w-calibrate-on-where-it-was-set = Kalibriere { $name } auf { $leader_label }, wo es eingerichtet wurde.
    .w-no-microphone-of-your-devices-can = Kein Mikrofon deiner Geräte kann für diesen Satz zuhören.
    .w-a-measurement-is-already-going = Es läuft bereits eine Messung.

d-reuswzez = Zuhör-Bezeichnung
    .w-no-microphone-can-listen = Kein Mikrofon kann zuhören

d-ostglwyu = Mikrofonrollentext
    .w-this-device = Dieses Gerät
    .w-declined-on-that-device = Auf jenem Gerät abgelehnt
    .w-offline = Offline
    .w-media-sharing-is-off-there = Dort ist das Teilen von Medien aus
    .w-allowed-on-that-device = Auf jenem Gerät erlaubt
    .w-waiting-for-approval-on-that-device = Wartet auf Freigabe auf jenem Gerät
    .w-asks-for-approval-on-that-device = Fragt auf jenem Gerät um Freigabe, wenn du beginnst

d-wbwnffes = Bereit-Text
    .w-of-ready = { $ready_here } von { $len } bereit

d-4sibuixj = Aufstellungstitel
    .w-stereo-pair = Stereopaar
    .w-surround = Surround
    .w-around-the-room = Im ganzen Raum

d-bgxjxwm2 = Aufstellungsbeschreibung
    .w-two-speakers-left-and-right-of = Zwei Lautsprecher, links und rechts von deinem Platz.
    .w-three-to-six-speakers-around-where = Drei bis sechs Lautsprecher um deinen Platz, jeder auf seinem eigenen Kanal.
    .w-speakers-anywhere-in-the-room-each = Lautsprecher irgendwo im Raum, jeder dort aufgestellt, wo er steht.

d-273pqyvv = Rollentext
    .w-left = Links
    .w-right = Rechts
    .w-centre = Mitte
    .w-subwoofer = Subwoofer
    .w-left-surround = Links hinten
    .w-right-surround = Rechts hinten
    .w-in-the-room = Im Raum

d-u5ayelbh = Rollenantwort
    .w-on-my-left = Auf meiner Linken
    .w-on-my-right = Auf meiner Rechten
    .w-in-front-of-me = Vor mir
    .w-it-is-the-subwoofer = Es ist der Subwoofer
    .w-behind-me-to-the-left = Hinter mir, links
    .w-behind-me-to-the-right = Hinter mir, rechts

d-mpa7c52h = Korrekturtext
    .w-ms-delay-db-gain = { $one_decimal } ms Verzögerung, { $signed } dB Verstärkung

d-z252h4db = Mitgliedsstatustext
    .w-ready = Bereit
    .w-waiting-for-approval-on-that-device = Wartet auf Freigabe auf jenem Gerät
    .w-offline = Offline
    .w-output-unplugged = Ausgang abgesteckt
    .w-media-sharing-is-off-there = Dort ist das Teilen von Medien aus
    .w-not-one-of-your-devices = Keines deiner Geräte

d-q6phyozb = Wiedergabetext
    .w-playing = Gibt wieder
    .w-connecting = Verbindet…
    .w-syncing-clocks = Uhren werden abgeglichen…
    .w-can-t-play-in-time = Kann nicht im Takt wiedergeben

d-x4hdofry = Kalibrierungs-Mitgliedstext
    .w-before-after = Vorher { $trim_text }, nachher { $trim_text2 }
    .w-waiting = Wartet
    .w-listening = Hört zu…

d-qh4jfsbs = Kalibrierungs-Mikrofontext
    .w-waiting-for-approval-on-that-device = Wartet auf Freigabe auf jenem Gerät
    .w-declined-on-that-device = Auf jenem Gerät abgelehnt
    .w-listening = Hört zu…
    .w-heard-speakers-readings-set-aside-as = { $heard } Lautsprecher gehört, { $rejected } Messungen als unstimmig beiseitegelegt
    .w-heard-speakers = { $heard } Lautsprecher gehört
    .w-heard-nothing-too-far-away = Nichts gehört: zu weit weg
    .w-could-not-listen = Konnte nicht zuhören: { $reason }

d-kuflfrrc = Raumbezeichnung
    .w-speakers-in-the-room = Lautsprecher im Raum: { $join }

d-flh7p4p5 = Positionstext
    .w-to-your-left = { $metres } zu deiner Linken
    .w-to-your-right = { $metres } zu deiner Rechten
    .w-centred = mittig
    .w-in-front-of-you = { $metres } vor dir
    .w-behind-you = { $metres } hinter dir
    .w-level-with-you = auf gleicher Höhe mit dir

d-kdxlunml = Meter
    .w-m = { $one_decimal } m

d-hmc6d5uw = Was ein Gerät hält
    .w-kept-here-also-on-another-device = Hier behalten, auch auf einem anderen Gerät: { $size }
    .w-also-on-another-device = Auch auf einem anderen Gerät: { $size }
    .w-on-no-other-device-in-files = Auf keinem anderen Gerät: { $size } in { $only_here_files } Dateien
    .w-fetched-files-safe-to-free = Geladene Dateien, unbedenklich freizugeben: { $size }
    .w-kept-on-nothing-of-it-is = Liegt auf { $keepers } - nichts davon liegt hier.
    .w-kept-on = Liegt auf { $keepers } - { $join }

d-g0olzdfg = Wer es hält
    .w-this-device = diesem Gerät
    .w-no-device-this-one-knows-of = keinem Gerät, das dieses kennt

d-ybsxvql4 = Was andere Geräte halten
    .w-it-says-it-holds-nothing-of = Es sagt, es hält nichts von deinen Arbeitsbereichen
    .w-it-holds = Es hält { $join }

d-kap65mlg = Wann ein Gerät zuletzt da war
    .w-never-heard-from = noch nie gehört
    .w-last-seen = zuletzt gesehen { $day }, { $clock }

d-hlpmp5i4 = Betreiberwörter
    .w-in-use = In Gebrauch
    .w-not-for-this-sim = Nicht für diese SIM
    .w-in-reach = In Reichweite
    .w-unknown = Unbekannt

d-kiz3mlr2 = Taktungswörter
    .w-metered = Getaktet
    .w-unmetered = Ungetaktet
    .w-the-network-says = Das Netz sagt es

d-fav4ccpf = Verbindungswörter
    .w-connected-to-the-internet = Mit dem Internet verbunden
    .w-sign-in-required = Anmeldung erforderlich
    .w-limited-connectivity = Eingeschränkte Verbindung
    .w-offline = Offline
    .w-connectivity-not-checked = Internetverbindung nicht geprüft

d-wuyttjt6 = Mobilfunkwörter
    .w-no-modem = Kein Modem
    .w-off = Aus
    .w-on = An

d-boaaqfsm = Technikwörter
    .w-5g = 5G
    .w-lte = LTE
    .w-hspa = HSPA+
    .w-hspa-2 = HSPA
    .w-3g = 3G
    .w-ev-do = EV-DO
    .w-cdma = CDMA
    .w-edge = EDGE
    .w-gprs = GPRS
    .w-2g = 2G
    .w-on = An

d-4e6jb3fg = Hotspot-Wörter
    .w-sharing-this-connection = Diese Verbindung wird geteilt
    .w-off = Aus

d-3peadj4s = Fähigkeitstitel
    .w-camera = Kamera
    .w-microphone = Mikrofon
    .w-screen = Bildschirm
    .w-location = Standort
    .w-keyboard-and-pointer = Tastatur und Zeiger
    .w-acting-as-you = Als du handeln
    .w-its-own-native-program-with-the = Ein eigenes natives Programm, mit der Grafikkarte
    .w-your-own-shell = Deine eigene Shell
    .w-sound-the-machine-plays = Ton, den die Maschine spielt

d-btcjbs5z = Zustandswörter
    .w-this-machine-can-t-tell-where = Diese Maschine kann nicht sagen, wo sie ist
    .w-not-on-this-device = Nicht auf diesem Gerät
    .w-blocked-by-a-switch-on-the = Durch einen Schalter am Gerät selbst blockiert
    .w-blocked-in-software = In der Software blockiert
    .w-muted = Stumm
    .w-not-muted = Nicht stumm
    .w-the-system-asks-you-each-time = Das System fragt jedes Mal, wenn eine Anwendung es will, sodass diese Liste nicht sagen kann, wer es nutzt
    .w-this-desktop-cannot-say-which-application = Dieser Desktop kann nicht sagen, welche Anwendung es nutzt
    .w-no-application-is-using-it-now = Momentan nutzt es keine Anwendung
    .w-one-application-is-using-it-now = Momentan nutzt es eine Anwendung
    .w-applications-are-using-it-now = Momentan nutzen es { $uses } Anwendungen

d-6z3numlh = Antwortwörter
    .w-may-not-use-the-microphone = Darf das Mikrofon nicht nutzen
    .w-may-not-use-the-camera = Darf die Kamera nicht nutzen
    .w-may-not-use-the-screen = Darf den Bildschirm nicht nutzen
    .w-may-not-use-the-keyboard-and = Darf Tastatur und Zeiger nicht nutzen
    .w-may-not-use-the-location = Darf den Standort nicht nutzen
    .w-may-not-act-as-you = Darf nicht als du handeln
    .w-may-not-run-its-own-native = Darf kein eigenes natives Programm ausführen
    .w-may-not-open-your-own-shell = Darf deine eigene Shell nicht öffnen
    .w-may-not-use-the-sound-the = Darf den Ton, den die Maschine spielt, nicht nutzen
    .w-on-this-device = auf diesem Gerät
    .w-on-another-of-your-devices = auf einem anderen deiner Geräte
    .w-on = auf { $device }

d-m7zme2k3 = Geltungswörter
    .w-until-you-take-it-back = bis du es zurücknimmst
    .w-until-this-session-ends = bis diese Sitzung endet
    .w-for-one-use = für eine Nutzung
    .w-until = bis { $moment_text }
    .w-until-it-lapses = bis es abläuft

d-vjrdgx4p = Bereichstitel
    .w-diagnostics = Diagnose
    .w-network = Netzwerk
    .w-bluetooth = Bluetooth
    .w-data-usage = Datennutzung
    .w-displays = Bildschirme
    .w-sound = Ton
    .w-speakers = Lautsprecher
    .w-power = Energieversorgung
    .w-drives = Laufwerke
    .w-this-device-s-server = Der Server dieses Geräts
    .w-keyboard-and-pointing = Tastatur und Zeigen
    .w-themes = Themen
    .w-shell = Shell
    .w-accessibility = Bedienungshilfen
    .w-notifications = Benachrichtigungen
    .w-keyboard-shortcuts = Tastenkürzel
    .w-region-and-formats = Region und Formate
    .w-spelling-and-text = Rechtschreibung und Text
    .w-default-apps = Standard-Apps
    .w-date-and-time = Datum und Uhrzeit
    .w-content-limits = Inhaltsgrenzen
    .w-people-and-access = Personen und Zugriff
    .w-accounts = Konten
    .w-billing = Abrechnung
    .w-agent-models = Agentenmodelle
    .w-devices-and-access = Geräte und Zugriff
    .w-continuity = Kontinuität
    .w-firmware = Firmware
    .w-compatibility = Kompatibilität
    .w-disk-unlock = Entsperren der Festplatte
    .w-storage = Speicher
    .w-updates = Aktualisierungen
    .w-users = Benutzer
    .w-permissions = Berechtigungen
    .w-apps = Apps
    .w-about = Über
    .w-appearance = Erscheinungsbild

d-oxzjl6j3 = Ruhetage
    .w-every-day = jeden Tag
    .w-on-weekdays = an Wochentagen
    .w-at-the-weekend = am Wochenende
    .w-on-some-days = an manchen Tagen

d-jsv6zthu = Modusrate
    .w-hz = { $short_number } Hz

d-mc6lzxr7 = HDR nicht verfügbar
    .w-not-supported-by-this-display = Von diesem Bildschirm nicht unterstützt
    .w-the-graphics-driver-cannot-send-an = Der Grafiktreiber kann kein HDR-Signal an diesen Bildschirm senden
    .w-the-graphics-card-could-not-show = Die Grafikkarte konnte auf diesem Bildschirm kein 10-Bit-Bild zeigen
    .w-the-graphics-driver-refused-to-turn = Der Grafiktreiber hat HDR nicht eingeschaltet, deshalb bleibt dieser Bildschirm bei SDR

d-ylng4djz = VRR nicht verfügbar
    .w-not-supported-by-this-display = Von diesem Bildschirm nicht unterstützt
    .w-the-graphics-driver-refused-to-turn = Der Grafiktreiber hat es nicht eingeschaltet
    .w-the-graphics-driver-does-not-offer = Der Grafiktreiber bietet es für diesen Bildschirm nicht an

d-ohb75mq6 = Bildschirmwörter
    .w-the-primary-screen = , der Hauptbildschirm

d-3ufe44kf = App-Zugriff
    .w-installed = Installiert
    .w-reading-the-apps-this-workspace-runs = Die Apps dieses Arbeitsbereichs werden gelesen …
    .w-this-workspace-runs-no-apps-yet = In diesem Arbeitsbereich läuft noch keine App.
    .w-version = Version { $version }
    .w-key = Schlüssel { $key }
    .w-development-build = Entwicklungs-Build
    .w-unverified-publisher = Nicht verifizierter Herausgeber
    .w-beyond-the-workspace = Außerhalb des Arbeitsbereichs
    .w-each-app-s-code-can-queue = Der Code jeder App kann dies als Ausgang aus dem Arbeitsbereich einreihen, etwa um eine Nachricht zu senden oder einen Dienst aufzurufen. Wird eine Fähigkeit ausgeschaltet, werden ihre eingereihten Wirkungen als abgelehnt abgeschlossen, und nichts verlässt den Arbeitsbereich; wieder eingeschaltet geht sie wieder.
    .w-what-the-apps-here-can-reach = Was die Apps hier über den Arbeitsbereich hinaus erreichen können, ist nicht prüfbar; es ist unbekannt und nicht etwa nichts.
    .w-no-app-here-reaches-beyond-the = Keine App hier reicht über den Arbeitsbereich hinaus.
    .w-this-workspace = Dieser Arbeitsbereich
    .w-allowed = Erlaubt
    .w-blocked = Blockiert
    .w-files-and-folders = Dateien und Ordner
    .w-no-app-or-person-was-given = Keine App und keine Person hat eine Datei bekommen.
    .w-access = Zugriff
    .w-you-gave-this = Du hast das vergeben
    .w-gave-this = { $granted_by_name } hat das vergeben
    .w-take-back = Zurücknehmen

d-z7b3n8ra = Wie eine Ausgangsfähigkeit steht
    .w-sends-beyond-the-workspace = Sendet über den Arbeitsbereich hinaus
    .w-stopped-what-it-queues-for-this = Gestoppt: Was sie dafür einreiht, wird als abgelehnt abgeschlossen

d-z2q9m4vk = Was eine Ausgangsfähigkeit tut
    .w-send-email = E-Mail senden
    .w-check-the-mail-account = Das E-Mail-Konto prüfen
    .w-search-the-mail-server = Den E-Mail-Server durchsuchen
    .w-fetch-older-mail = Ältere E-Mails laden
    .w-save-a-draft-on-the-mail = Einen Entwurf auf dem E-Mail-Server speichern
    .w-delete-mail-on-the-mail-server = E-Mails auf dem E-Mail-Server löschen
    .w-check-the-calendar-account = Das Kalenderkonto prüfen
    .w-answer-a-calendar-invitation = Auf eine Kalendereinladung antworten
    .w-import-a-calendar = Einen Kalender importieren
    .w-use-the-spotify-account = Das Spotify-Konto verwenden
    .w-stream-a-song = Einen Titel streamen
    .w-search-music = Musik durchsuchen
    .w-load-music-s-home = Die Musik-Startseite laden
    .w-load-an-artist = Einen Künstler laden
    .w-load-an-album = Ein Album laden
    .w-load-a-playlist = Eine Wiedergabeliste laden
    .w-fetch-a-song-s-lyrics = Den Liedtext eines Titels laden
    .w-keep-a-song-on-this-device = Einen Titel auf diesem Gerät behalten
    .w-search-youtube = YouTube durchsuchen
    .w-load-subscriptions = Abonnements laden
    .w-load-trending-videos = Angesagte Videos laden
    .w-load-a-channel = Einen Kanal laden
    .w-load-a-video-playlist = Eine Video-Wiedergabeliste laden
    .w-stream-a-video = Ein Video streamen
    .w-load-comments = Kommentare laden

d-ktwvzpqx = Regeln einer App
    .w-muted-for-now-with-its-own = Vorerst stumm, mit eigenen Regeln
    .w-its-own-rules-reaching-through-the = Eigene Regeln, die durch die Ruhezeiten reichen
    .w-its-own-rules = Ihre eigenen Regeln

d-fxs76vw2 = Ein Bild wählen…
    .doc = Gibt dieser Person das Bild, das `file` enthält. Die Sitzung bewahrt es in ihrem Identitätseintrag auf, wo es jedes Gerät und jede App liest, die sie zeigt.
    .did = hat das Bild geändert

d-fxs76vw2-file = Datei

d-3s74ndu4 = Anbieterwörter
    .w-signed-in = angemeldet
    .w-signed-in-as = angemeldet als { $account }
    .w-signed-out = abgemeldet
    .w-key-kept = Schlüssel hinterlegt
    .w-no-key = kein Schlüssel
    .w-not-offered = nicht angeboten

d-pq53jrjn = Gerät hinzufügen
    .doc = Gibt den einmaligen Code aus, mit dem ein neuer Computer dieser Person ihr Gerät wird. Das Gerät der Person stellt ihn aus, und der Code steht auf der Seite, bis die Person ihn auf den anderen Rechner kopiert.

d-uxxownqu = Code kopieren
    .doc = Legt den Code in die Zwischenablage, um ihn an den Computer weiterzugeben, der hinzugefügt wird.

d-uxxownqu-ticket = Der Code

d-zrvpchu5 = Identitäten
    .doc = Die Identitäten, die dieses Gerät hält, wie der Daemon sie zuletzt auflistete, und warum er es nicht sagen konnte.

d-6kbk2fbh = Problem mit Identitäten

d-4w2ebwm4 = Tilo-Identität
    .doc = Eine Signaturidentität, die dieses Gerät hält, wie der Daemon sie auflistet: niemals ihr Schlüssel.
    .noun = { $count ->
        [one] Tilo-Identität
       *[other] Tilo-Identitäten
    }

d-mq4jpox4 = ID

d-gbhwy6f7 = Anzeigename

d-6ko5ue3p = Schwelle

d-no2ywv2u = Anteile gesamt

d-ojxbhbkr = Aktiv

d-am2sgyzm = Schutz

d-4w2ebwm4-filter-threshold = Schwelle

d-4w2ebwm4-filter-total_shares = Anteile gesamt

d-4w2ebwm4-filter-active = Aktiv

d-cfyt6z5d = Deine Identitäten lesen
    .doc = Fragt den Identitätsspeicher des Geräts, welche Identitäten es hält, und behält die Antwort für die Seite.

d-dgubjihr = Eine Identität ändern
    .doc = Bittet den Identitätsspeicher des Geräts, `step` für Identität `id` auszuführen: sie für neue Apps verwenden, ihren Schlüssel schützen oder sie entfernen.

d-dgubjihr-step = Schritt

d-dgubjihr-id = ID

d-rnzblewg = Ein VPN aus einer Datei importieren
    .doc = Fügt das VPN hinzu, das eine Datei auf diesem Gerät enthält; ihre Art wird aus dem gelesen, was die Datei sagt.

d-rnzblewg-file = Datei

d-jailefgw = Das VPN als Datei speichern
    .doc = Speichert das VPN als Konfigurationsdatei an einem Ort, den die Person wählt: was das Einrichten anderswo liest.

d-jailefgw-p = P

d-zra63q7t = Worte zum Akkuzustand
    .w-of-a-new-pack = { $health } % eines neuen Akkus
    .w-of-a-new-pack-wearing-as = { $health } % eines neuen Akkus; verschleißt wie erwartet
    .w-of-a-new-pack-consider-a = { $health } % eines neuen Akkus; ein neuer Akku wird bald fällig
    .w-of-a-new-pack-a-new = { $health } % eines neuen Akkus; ein neuer Akku hält viel länger

d-u2fl5h3h = MAC-Worte
    .w-permanent-hardware-address = Feste Hardwareadresse
    .w-random-each-connection = Zufällig bei jeder Verbindung
    .w-stable-per-network = Stabil je Netzwerk
    .w-the-device-s-own-address = Die eigene Adresse des Geräts

d-pk24uwoq = Weckworte
    .w-this-network-cannot-wake-this-computer = Dieses Netzwerk kann diesen Rechner nicht wecken
    .w-another-device-on-this-network-can = Ein anderes Gerät in diesem Netzwerk kann diesen Rechner aus dem Ruhezustand wecken
    .w-saved-and-applied-when-the-network = Gespeichert und beim Verbinden angewandt
    .w-another-device-on-this-network-cannot = Ein anderes Gerät in diesem Netzwerk kann diesen Rechner nicht wecken

d-qobddf6c = IPv6-Methodenworte
    .w-manual = Manuell
    .w-link-local-only = Nur Link-Local
    .w-off = Aus
    .w-automatic = Automatisch

d-i2lc3vbu = Worte der Identität
    .w-of-shares = { $threshold } von { $total_shares } Anteilen
    .w-of-shares-sign = { $threshold } von { $total_shares } Anteilen signieren

d-wvl2zv4i = Worte zum Identitätsschutz
    .w-protected-by-your-keyring = durch deinen Schlüsselbund geschützt
    .w-stored-in-a-private-file = in einer privaten Datei gespeichert
    .w-protected-by-hardware = durch Hardware geschützt
    .w-some-keys-sit-in-a-private = einige Schlüssel liegen in einer unverschlüsselten privaten Datei; entsperre deinen Schlüsselbund, um sie zu schützen
    .w-signs-with-this-device-s-certificate = signiert mit dem Zertifikat dieses Geräts
    .w-protection-not-available = Schutz nicht verfügbar

d-ze32dmpz = Kontostatus
    .w-no-device-can-check-it-right = Gerade kann kein Gerät es abrufen
    .w-checking-it-now = Wird gerade abgerufen…
    .w-checked-by = Geprüft von { $label }, { $when }

d-zsgf3wtd = Personenname
    .w-you = Du

d-mmzcwnbx = Agentenwörter
    .w-this-workspace-s-model = Das Modell dieses Arbeitsbereichs

d-nxduld2m = Agentenzustand
    .w-active = Aktiv
    .w-paused = Pausiert
    .w-retired = Ausgemustert

d-6cpnqhk5 = Arbeitsbereichsseite
    .w-administrator = Administrator
    .w-here = Hier: { $workspace }
    .w-this-workspace = Dieser Arbeitsbereich
    .w-a-new-name-for-it = Ein neuer Name dafür
    .w-rename-it = Umbenennen
    .w-no-access = kein Zugriff
    .w-inherit = wie seine App
    .w-emoji = Emoji
    .w-rename = Umbenennen
    .w-name = Name
    .w-its-own = Eigen
    .w-only-you-are-in-it = Nur du bist darin
    .w-shared-with-the-people-below = Geteilt mit den Personen unten
    .w-its-agents = Seine Agenten
    .w-answered = { $len } beantwortet
    .w-leave-this-workspace = Diesen Arbeitsbereich verlassen
    .w-delete-it-with-everything-in-it = Ihn löschen, mit allem darin
    .w-delete = { $name } löschen?
    .w-keep-it = Behalten
    .w-delete-it-everywhere = Überall löschen
    .w-it-is-yours-alone-and-on = Er gehört dir allein und liegt nur auf diesem Gerät, also löscht Löschen hier ihn überall. Was er hält, geht mit.
    .w-given-by = Erteilt von { $granted_by }
    .w-people = Personen
    .w-their-role-says-what-they-may = Ihre Rolle sagt, was sie hier tun dürfen. Der Arbeitsbereich gehört dem Eigentümer; seine Rolle ist eine Tatsache, keine Wahl.
    .w-their-role-says-what-they-may-2 = Ihre Rolle sagt, was sie hier tun dürfen. Sie zu ändern gehört dem, der diesen Arbeitsbereich verwaltet.
    .w-owner = Eigentümer
    .w-change-s-role = Rolle von { $person_name } ändern
    .w-roles-of-the-workspace-s-own = Eigene Rollen des Arbeitsbereichs für { $person_name }
    .w-take-back = { $name } zurücknehmen
    .w-give = { $name } geben
    .w-remove = { $person_name } entfernen
    .w-remove-3 = :{ $name }: entfernen
    .w-roles-of-the-workspace-s-own-2 = Eigene Rollen des Arbeitsbereichs
    .w-roles-this-workspace-defines-for-itself = Rollen, die dieser Arbeitsbereich für sich festlegt, jede mit ihren eigenen Regeln: gib eine von der Zeile einer Person aus.
    .w-no-role-of-your-own-yet = Noch keine eigene Rolle.
    .w-remove-2 = Entfernen
    .w-enter-role-name = Rollennamen eingeben
    .w-create-the-role = Die Rolle anlegen
    .w-no-workspace-is-open = Kein Arbeitsbereich ist geöffnet
    .w-the-people-and-their-roles-belong = Die Personen und ihre Rollen gehören zum Arbeitsbereich im Vordergrund; öffne einen, und sie erscheinen hier.
    .w-agents = Agenten
    .w-the-workspace-s-agents-could-not = Die Agenten des Arbeitsbereichs konnten nicht gelesen werden
    .w-no-agent-works-in-this-workspace = Noch arbeitet kein Agent in diesem Arbeitsbereich.
    .w-manage = { $name } verwalten
    .w-let-it-work-again = Ihn wieder arbeiten lassen
    .w-pause-it = Ihn pausieren
    .w-take-it-out-of-the-workspace = Ihn aus dem Arbeitsbereich nehmen
    .w-enter-new-agent-name = Namen des neuen Agenten eingeben
    .w-add-an-agent = Einen Agenten hinzufügen
    .w-enter-agent-name = Agentennamen eingeben
    .w-daily-limit-in-usd-optional = Tageslimit in USD (optional)
    .w-set-its-limit = Sein Limit setzen
    .w-planning-model-optional = Planungsmodell (optional)
    .w-set-its-model = Sein Modell setzen
    .w-an-agent-acts-as-the-person = Ein Agent handelt als die Person, für die er arbeitet. Was er hier tun darf, sind die Berechtigungen des Arbeitsbereichs auf ihn, unter „Berechtigungen“ aufgeführt.
    .w-what-agents-may-do = Was Agenten tun dürfen
    .w-what-one-of-the-workspace-s = Was eine der Personen des Arbeitsbereichs für einen Agenten geantwortet hat, App für App. Eine Antwort folgt der Zulassung des Agenten, bis hier eine gegeben wird; sie zurückzunehmen folgt ihr wieder.
    .w-in = { $agent_name } in { $app }
    .w-read = Lesen
    .w-read-2 = Lesen
    .w-change = Ändern
    .w-change-2 = Ändern
    .w-outside = Nach außen
    .w-outside-2 = Nach außen
    .w-follow-its-admission = Seiner Zulassung folgen
    .w-agents-on-devices = Agenten auf Geräten
    .w-on = { $agent_name } auf { $device_name }
    .w-may-use-it = Darf es nutzen
    .w-asks-before-changing = Fragt vor Änderungen
    .w-kept-off = Ferngehalten
    .w-let-it-use-the-device = Das Gerät nutzen lassen
    .w-keep-it-off = Davon fernhalten
    .w-permissions = Berechtigungen
    .w-what-the-workspace-grants-beyond-a = Was der Arbeitsbereich über eine Rolle hinaus gewährt: jeweils mit dem, was es erlaubt und wem, und dem Weg, es zurückzunehmen. Nur ein Eigentümer oder Administrator darf.
    .w-the-workspace-grants-nothing-beyond-its = Der Arbeitsbereich gewährt nichts über seine Rollen und seine eigenen Dokumente hinaus.
    .w-take-it-back = Zurücknehmen
    .w-who-may-read-documents = Wer Dokumente lesen darf
    .w-each-published-document-its-app-s = Jedes veröffentlichte Dokument, die Dokumente seiner App und die des Arbeitsbereichs, mit dem, wer es lesen oder ändern darf. Es zu ändern gehört dem, der den Arbeitsbereich verwaltet.
    .w-no-document-is-published-here-to = Hier ist kein Dokument veröffentlicht, für das eine Regel gesetzt werden könnte.
    .w-its-app-s-rule-decides = Die Regel seiner App entscheidet
    .w-rules-of-its-own = { $len } eigene Regeln
    .w-who-may-read-it = Wer es lesen darf
    .w-everyone = jeder
    .w-view = view
    .w-role = role:
    .w-member = member:
    .w-who-may-change-it = Wer es ändern darf
    .w-edit = edit
    .w-default-apps = Standard-Apps
    .w-which-app-opens-each-kind-of = Welche App jede Art von Datei oder Link hier öffnet. Die Wahl des Arbeitsbereichs gilt für alle; deine ist deine allein.
    .w-yours = Deins
    .w-everyone-2 = Alle
    .w-mine = Meine
    .w-the-workspace-s-access-can-t = Der Zugriff des Arbeitsbereichs kann hier noch nicht gelesen werden; öffne den Arbeitsbereich, und er erscheint.
    .w-invite-someone = Jemanden einladen
    .w-an-invitation-is-a-link-into = Eine Einladung ist ein Link in diesen Arbeitsbereich, in dem Teil, den du wählst. Gib ihn weiter, wie du willst; ihr Gerät tritt damit bei.
    .w-enter-recipient-name = Namen der eingeladenen Person eingeben
    .w-viewer = Betrachter
    .w-commenter = Kommentator
    .w-editor = Bearbeiter
    .w-moderator = Moderator
    .w-the-part-it-brings-them-in = Der Teil, in den sie sie bringt
    .w-make-an-invitation = Eine Einladung machen
    .w-the-invitation = Die Einladung
    .w-copy-the-link = Den Link kopieren
    .w-pictures-of-the-workspace-s-own = Eigene Bilder des Arbeitsbereichs, gezeichnet, wo :name: in einer App des Arbeitsbereichs gesagt wird. Ein Bild bleibt klein; der Dienst des Arbeitsbereichs macht es passend.
    .w-add-a-picture = Ein Bild hinzufügen
    .w-the-workspace-has-no-emoji-of = Der Arbeitsbereich hat noch kein eigenes Emoji.
    .w-added-by-someone-here = Von jemandem hier hinzugefügt
    .w-data-image-png-base64 = data:image/png;base64,{ $picture }
    .w-yours-2 = Deine: { $yours }
    .w-could-not-be-read = { $what } konnte nicht gelesen werden
    .w-where-it-is-kept = Wo er aufbewahrt wird
    .w-always-allowed = Immer erlaubt
    .w-actions-its-person-always-allowed-it = Aktionen, die seine Person ihm immer erlaubt hat, ohne vorher zu fragen.
    .w-in-2 = { $agent_name }: { $action } in { $app }
    .w-ask-again = Wieder fragen
    .w-hand-over = Übergeben
    .w-hand-the-workspace-over = Den Arbeitsbereich übergeben?
    .w-it-becomes-theirs-they-decide-who = Er wird der ihre: sie entscheiden, wer in ihm ist, was jeder von ihnen tun darf und was du behältst. Das lässt sich nicht rückgängig machen.
    .w-review-activity-first = Zuerst die Aktivität ansehen
    .w-hand-it-over = Übergeben
    .w-to = An { $transfer_name }
    .w-take-back-this-permission = Diese Berechtigung zurücknehmen?
    .w-it-stops-applying-at-once-review = Sie gilt sofort nicht mehr. Sieh dir zuerst ihre Aktivität an, wenn du unsicher bist.
    .w-keep-permission = Berechtigung behalten
    .w-take-back-permission = Berechtigung zurücknehmen
    .w-review-activity = Aktivität ansehen
    .w-grant-a-permission = Eine Berechtigung geben
    .w-nobody-to-grant-to-yet-invite = Noch niemand, dem etwas gegeben werden kann. Lade jemanden ein oder öffne hier eine App.
    .w-who = Wer
    .w-what-it-allows = Was es erlaubt
    .w-for-how-long = Wie lange
    .w-ends-on = Endet am
    .w-at = Um
    .w-grant = Geben
    .w-no-device-to-drive-yet = Noch kein Gerät, das gesteuert werden kann.
    .w-the-device = Das Gerät
    .w-what-it-may-do-there = Was es dort tun darf
    .w-everything = Alles

d-2tais4qi = Eine Berechtigung geben
    .doc = Gibt `subject` die Berechtigung `permission`, so lange wie `lasts` sagt: eine bis `until` endet an `day` zur Uhrzeit `at` und wird gegeben, sobald beides gewählt ist und noch bevorsteht.
    .w-choose-who-it-is-for-and = Wähle, für wen sie ist und was sie erlaubt
    .w-pick-a-day-and-a-time = Wähle einen Tag und eine Uhrzeit in der Zukunft, an denen sie endet
d-2tais4qi-subject = Für wen
d-2tais4qi-permission = Berechtigung
d-2tais4qi-lasts = Dauer
d-2tais4qi-day = Tag
d-2tais4qi-at = Uhrzeit
d-sjdkuule = Eine Berechtigung geben

d-vgmus4wu = Einer App erlauben, ein Gerät zu steuern
    .doc = Lässt `app` das Gerät `device` hier für `kinds` Arten von Aktionen steuern: eine Berechtigung am Knoten des Geräts, als diese Person, zurückgenommen über die Berechtigung, als die sie aufgeführt ist.
    .w-choose-the-app-and-the-device = Wähle die App und das Gerät, das sie steuern darf
d-vgmus4wu-scope = Arbeitsbereich
d-vgmus4wu-package = App
d-vgmus4wu-device = Gerät
d-vgmus4wu-kinds = Arten
d-5ka2trfc = Einer App erlauben, ein Gerät zu steuern

d-fcqtve2r = Antwort hier gesetzt
    .w-set-here = Hier gesetzt

d-pwlvyix5 = Was eine Antwort reicht
    .w-creating-branching-entering-and-deleting-your = Erstellt, verzweigt, betritt und löscht deine Arbeitsbereiche.
    .w-inviting-and-removing-people-their-roles = Lädt Personen ein und entfernt sie, ändert ihre Rollen und Sperren sowie die Einstellungen des Arbeitsbereichs.

d-23mrsf4j = Eingeengte Antwort
    .w-not-allowed-here-its-person-answered = Hier nicht erlaubt: seine Person hat für andere Apps geantwortet und für keine hier.

d-35gk5ezb = Worte eines Aufbewahrers
    .w-keeps-an-encrypted-copy-and-reads = Hält eine verschlüsselte Kopie und liest nichts davon
    .w-reads-the-workspace-and-so-can = Liest den Arbeitsbereich, und der Cloud-Anbieter kann es auch
    .w-reads-the-workspace = Liest den Arbeitsbereich



d-x5mccl3q = Personenwörter II
    .w-everyone = Jeder

d-funaatll = Wörter einer Zugriffsregel
    .w-may-change-it = darf es ändern
    .w-may-read-it = darf es lesen
    .w-may-not-read-it = darf es nicht lesen
    .w-its-app-s-rule-again = wieder die Regel seiner App

d-phq4z6vy = Dokumentname
    .w-the-workspace-s-own-documents = Die eigenen Dokumente des Arbeitsbereichs
    .w-every-document-of = Jedes Dokument von { $app }

d-n7mvpbmz = Antwort gesagt
    .w-allowed = Erlaubt
    .w-ask-first = Erst fragen
    .w-not-allowed = Nicht erlaubt
    .w-its-admission-s = Die seiner Zulassung

d-rbki6xcr = Dokumentauswahl

d-gueg4qbq = Antwortmenü
    .w-allow = Erlauben
    .w-ask-first = Erst fragen
    .w-not-allowed = Nicht erlauben

d-y6o7yd4n = Den Einladungslink kopieren
    .doc = Den Link einer Einladung in die Zwischenablage legen, um ihn der eingeladenen Person zu geben.

d-y6o7yd4n-link = Link

d-ngul26po = Zeitdiagnose
    .w-launch-timing = Startzeitmessung
    .w-how-long-this-device-s-apps = Wie lange die Apps dieses Geräts brauchen, um ihren ersten Frame zu zeichnen. Eine gemessene App erfährt ihre Schalter in ihrer Umgebung, und die Starts unten sagen, was gemessen wurde.
    .w-gpu-stage-timing = GPU-Stufen messen
    .w-records-the-time-each-stage-of = Zeichnet die Zeit jeder Stufe der GPU-Arbeit auf.
    .w-presentation-timing = Darstellung messen
    .w-records-what-input-and-what-drawing = Zeichnet auf, was Eingabe und Zeichnen auf dem Bildschirm kosten.
    .w-apps-measured-on-their-own = Apps mit eigenen Schaltern
    .w-recent-launches = Letzte Starts
    .w-no-app-has-started-here-lately = Hier ist zuletzt keine App gestartet
    .w-every-app-this-device-starts-is = Jede App, die dieses Gerät startet, steht hier, sobald sie läuft.

d-cvjewamw = Ein und aus
    .w-on = An
    .w-off = Aus

d-tvhey3ls = Gemessene Schalter
    .w-gpu-stages-and-presentation = GPU-Stufen und Darstellung
    .w-gpu-stages = GPU-Stufen
    .w-presentation = Darstellung
    .w-not-measured = Nicht gemessen

d-hwf5btmj = Startzeile
    .w-first-frame-in-ms = Erster Frame in { $first } ms
    .w-no-frame-measured = Kein Frame gemessen

d-vmja5qna = Vor wie lange
    .w-just-now = Gerade eben
    .w-min-ago = vor { $minutes } Min.
    .w-h-ago = vor { $hours } Std.
    .w-d-ago = vor { $days } Tagen

d-kuy6xx6d = Language offers
    .doc = The language packs the workspace's registries offer, as the workspace last listed them, and why it could not: what the Region page shows beside the languages installed here.


d-wvp72sya = Problem mit den Sprachpaketen


d-hrbugv3m = Sprachinstallation
    .doc = Die Sprache, deren Paket gerade installiert wird, an ihrem eigenen Tag; die Zeile sagt es.


d-4avtsmra = Diagnose
    .doc = Was die Verbindungsprüfung fand, wie die Seite zuletzt danach fragte.


d-x3q6ls44 = Verbindungsprüfung
    .doc = Was die Verbindungsprüfung fand, wie die Seite es liest.
    .noun = { $count ->
        [one] connection check
       *[other] connection checks
    }


d-ml67ysuc = Dienst


d-4zdt3zsa = Internet


d-cozqib7b = Gerät


d-pbisyimy = Adresse


d-dytwhmrk = Gateway


d-pozafzzv = DNS


d-h2bkvlei = Empfehlungen


d-uvgu5tkw = Offered language
    .doc = Ein Sprachpaket, das eine Registrierung des Arbeitsbereichs anbietet: die App, die es installiert, ihre Version, das signierte Paket und die Oberfläche, die die Version veröffentlicht (leer für ein Sprachpaket, das keine veröffentlicht).
    .noun = { $count ->
        [one] offered language
       *[other] offered languages
    }


d-inwojdbw = Paket


d-3bv4pxra = Version


d-ynkzbvo3 = Bündel


d-eefcgr7h = Herausgeber


d-osyh7e3r = Oberfläche


d-6dcsy7nq = Eigenes Bild verwenden…
    .doc = Gib diesem Arbeitsbereich das Bild, das `file` hält, als Hintergrundbild; es wird dort gehalten, wo die Shell das eigene Bild der Person liest.
    .did = änderte das Hintergrundbild


d-6dcsy7nq-file = Datei


d-obvvn63v = Die Verbindungsprüfung ausführen
    .doc = Prüft die Verbindung, über die dieses Gerät hinausgeht: den Zustand des Netzwerkdienstes, ob er das Internet erreicht, die Adresse, das Gateway und die Namensserver der Verbindung und was zu versuchen ist, wo etwas fehlt.


d-w2hmygyq = Die Sprachen lesen, die dein Arbeitsbereich anbietet
    .doc = Fragt die Registrierungen des Arbeitsbereichs, welche Sprachpakete sie anbieten, und hält die Antwort für die Seite.


d-hmvh4xel = Eine Sprache installieren
    .doc = Installiert das Sprachpaket, das die Registrierungen des Arbeitsbereichs anbieten: der Arbeitsbereich hält die Version fest, und der Dienst dieses Geräts installiert sie, womit die Sprache in jeder App hier erscheint.


d-hmvh4xel-pack = Paket


d-hmvh4xel-version = Version


d-hmvh4xel-bundle = Bündel


d-hmvh4xel-publisher = Herausgeber


d-hmvh4xel-surface = Oberfläche

d-req4ezvp = Ein Bild zu den Emoji des Arbeitsbereichs hinzufügen
    .doc = Das Bild aus `file` zu den Emoji des Arbeitsbereichs hinzufügen: die Sitzung liest es auf diesem Gerät, macht es klein und fügt es unter einem Namen aus seinem Dateinamen hinzu.
d-req4ezvp-file = Datei

d-4sliv7i7 = Modellnotiz
    .w-sees-images = Sieht Bilder
    .w-cannot-call-tools = Kann keine Werkzeuge aufrufen

d-tglbqwzo = Worte zur Hub-Notiz
    .w-no-licence-stated = keine Lizenz angegeben

d-bvgwbxzb = Mail-Konto hinzufügen
    .doc = Fügt das Konto aus dem Formular hinzu; sobald sein Server es annimmt, antwortet die Aktion mit "", sonst mit dem Grund in den Worten des Dienstes: die Seite nennt ihn und lässt das Formular offen, um es erneut zu versuchen, wenn der Server benannt werden kann.

d-bvgwbxzb-address = Adresse

d-bvgwbxzb-displayName = Anzeigename

d-bvgwbxzb-username = Anmeldename

d-bvgwbxzb-incoming = Posteingang

d-bvgwbxzb-outgoing = Postausgang

d-bvgwbxzb-password = Passwort

d-bvgwbxzb-identities = Weitere Namen

d-bvgwbxzb-calendars = Kalender

d-bvgwbxzb-incomingPort = Posteingangsport

d-bvgwbxzb-outgoingPort = Postausgangsport

d-behatesi = Mail-Konto aus Eintrag hinzufügen
    .doc = Fügt das Konto aus dem Formular mit dem Eintrag aus dem Tresor hinzu, den seine Anmeldung nennt; sobald sein Server es annimmt, antwortet die Aktion mit "", sonst mit dem Grund in den Worten des Dienstes.

d-behatesi-address = Adresse

d-behatesi-displayName = Anzeigename

d-behatesi-username = Anmeldename

d-behatesi-incoming = Posteingang

d-behatesi-outgoing = Postausgang

d-behatesi-sign_in = Anmelden

d-cyy2etwp = Einrichtungen
    .doc = Die Lautsprechereinrichtung, die gerade entsteht, damit ihr Beginn, die Auswahl ihrer Lautsprecher, ihre Benennung und ihr Bilden Aktionen sind, die die Seite, die Shell und ein Agent gleichermaßen erreichen, nie eine Kopie in einem Fenster.

d-6huqytvq = Lautsprechereinrichtung
    .doc = Die Lautsprechereinrichtung, die gerade entsteht, und die bisherigen Antworten: wo die Person unter den Schritten steht, welche Ausgänge mitmachen, welche Rolle oder welchen Platz jeder einnimmt und wie sie heißen wird. Sie ist eine eigene Ressource, damit ihr Beginn, die Auswahl ihrer Lautsprecher, ihre Benennung und ihr Bilden Aktionen sind, die die Seite, die Shell, ein Skript und ein Agent gleichermaßen erreichen.
    .noun = { $count ->
        [one] Einrichtung
       *[other] Einrichtungen
    }

d-fudrwjjk = Schritt
    .doc = Der Schritt, bei dem der Ablauf steht: `choose`, `identify`, `layout`, `name` oder `overview`, solange keine Einrichtung entsteht.

d-q3go4ctu = Aufstellung
    .doc = Wie die Lautsprecher stehen: ein `stereo`-Paar, `surround` oder `room`.

d-spp5w44x = Ausgewählt
    .doc = Die gewählten Ausgänge, nach Gerät und Auswahl.

d-mmn42pn2 = Rollen
    .doc = Die Rolle oder der Platz, den jeder gewählte Ausgang einnimmt, in der Reihenfolge der Auswahl.

d-5fa7ngyf = Quer
    .doc = Wo jeder im Raum steht, in Millimetern quer und nach oben.

d-fzln7xrc = Hoch

d-rx4alkwr = Bei
    .doc = Der Lautsprecher, der gerade erkannt oder platziert wird.

d-lxvl2oba = Erklungen
    .doc = Ob sein Klang zu hören war, damit die Person antworten kann, welcher es war.

d-g7omj566 = Name
    .doc = Wie die Einrichtung heißt.

d-pxjmk4pd = Gebildet als
    .doc = Der Name, unter dem die Einrichtung gebildet wurde, damit ihr späterer Name die gebildete ändert.

d-6huqytvq-filter-at = Bei

d-6huqytvq-filter-played = Erklungen

d-eqo7o57u = Lautsprecher einrichten
    .doc = Beginnt eine Einrichtung: die Seite geht zur Auswahl der Lautsprecher, und was vorher hier als Entwurf stand, beginnt von vorn.

d-tg4mlp4x = Lautsprecher wählen
    .doc = Wählt den Ausgang `output` für die Einrichtung: ihre Lautsprecher sind die Ausgänge, die die Person gewählt hat.

d-7ug2pnm5 = Aufstellung wählen
    .doc = Sagt, wie die Lautsprecher der Einrichtung stehen: ein Paar, Surround oder im Raum.

d-7ug2pnm5-placement = Aufstellung

d-2rb6vnvl = Lautsprechergruppe bilden
    .doc = Bildet die Einrichtung über die gewählten Ausgänge und bittet jedes Gerät der Person, beizutreten: die Person dort antwortet, sodass kein Lautsprecher ungefragt zu spielen beginnt. Sie nimmt den bisher getippten Namen oder den der Aufstellung.
    .w-start-a-set-first = Beginne zuerst eine Einrichtung.
    .w-pick-the-speakers-first = Wähle zuerst die Lautsprecher.

d-i6w6nzw4 = Klang abspielen
    .doc = Spielt den Klang des Lautsprechers ab, der gerade erkannt wird, damit die Person sagen kann, welcher es ist.

d-cfj6lreu = Rolle des Lautsprechers sagen
    .doc = Sagt, wo der Lautsprecher steht, der gerade erkannt wird.
    .w-play-a-sound-first = Spiele zuerst einen Klang ab.

d-cfj6lreu-role = Rolle

d-vna7hqi7 = Nächster Lautsprecher
    .doc = Geht zum nächsten Lautsprecher im Raum weiter oder zum Platzieren.

d-vna7hqi7-at = Bei

d-wtnlr3ft = Schritt zurück
    .doc = Geht einen Schritt zurück: zur Auswahl, zum Lautsprecher davor oder zu den Plätzen.

d-6emaeqyt = Lautsprecher platzieren
    .doc = Stellt den Lautsprecher an `index` auf einen Punkt im Raum, wie die Person ihn zieht.

d-6emaeqyt-index = Index

d-6emaeqyt-at = Bei

d-zto62ttn = Platzierung abgeschlossen
    .doc = Geht vom Platzieren der Lautsprecher zum Benennen der Einrichtung.
    .w-place-each-speaker-apart = Stelle die Lautsprecher mit Abstand auf

d-wtxhhaon = Einrichtung speichern
    .doc = Benennt die gebildete Einrichtung und behält die Plätze, die die Person jedem Lautsprecher gegeben hat.

d-jfhvcswx = Einrichtung schließen
    .doc = Legt die entstehende Einrichtung weg und behält, was die Person schon gesagt hat.

d-7l6w43cx = Rolle des Lautsprechers sagen~present

d-habocyj4 = Platzierung abgeschlossen~present

d-tg4mlp4x-output = Ausgang


d-nqgkikbm = Ausgänge
    .doc = Die Ausgänge, die die Geräte der Person jetzt anbieten, jeder eine Ressource, die eine Einrichtung nennt, wenn sie ihn wählt.

d-qybncvwd = Lautsprecherausgang
    .doc = Ein Ausgang, den ein Gerät der Person jetzt anbietet, wie die Lautsprecherlesung ihn führt: eine eigene Ressource, damit eine Einrichtung den Ausgang selbst wählt und die Seite, ein Menü und ein Agent die Ausgänge anbieten, die hier sind.
    .noun = { $count ->
        [one] Ausgang
       *[other] Ausgänge
    }

d-tre3mwue = Gerät
    .doc = Das Gerät, das durch ihn spielt.

d-pkrdjets = Gerätename
    .doc = Wie dieses Gerät heißt.

d-lvbiueog = Auswahl
    .doc = Die Auswahl des Ausgangs auf seinem Gerät.

d-2v3rna7k = Name
    .doc = Wie der Ausgang heißt.

d-4le46ixo = Lokal
    .doc = Ob er auf diesem Gerät ist.

d-qybncvwd-filter-local = Lokal

d-iqolfjji = Ausgangswahl
    .doc = Ein Ausgang, den die Lesung anbietet, wie der Abgleich ihn vergleicht und schreibt.
    .noun = { $count ->
        [one] Ausgangswahl
       *[other] Ausgangswahlen
    }

d-q7g2tpij = Gerät

d-umbkbl67 = Gerätename

d-hdbgvnpz = Auswahl

d-3efbk6f4 = Name

d-o56r2xrn = Lokal

d-iqolfjji-filter-local = Lokal

d-dfqrxp7h = Lautsprecher abgleichen
    .doc = Hält die Ausgänge, die diese App veröffentlicht, im Gleichschritt mit der Lautsprecherlesung: eine Ressource pro Ausgang, den ein Gerät der Person jetzt anbietet, damit eine Einrichtung ihn wählt und ein Agent ihn anbietet.

d-jzh3ri2l = Lautsprecher abwählen
    .doc = Lässt den Ausgang `output` aus der Einrichtung gehen: ihre Lautsprecher sind die Ausgänge, die die Person behalten hat.

d-jzh3ri2l-output = Ausgang

d-vvdgs3qk = Akzentfarbe wählen
    .doc = Wählt eine Akzentfarbe aus der Palette für das Erscheinungsbild.

d-vvdgs3qk-a = Erscheinungsbild

d-vvdgs3qk-index = Farbe

d-ub4o4hnk = Vorlagenname
    .w-tilo-dark = Tilo (Dunkel)
    .w-tilo-light = Tilo (Hell)
    .w-paper-dark = Paper (Dunkel)
    .w-paper-light = Paper (Hell)
    .w-moss-dark = Moss (Dunkel)
    .w-moss-light = Moss (Hell)
    .w-dusk-dark = Dusk (Dunkel)
    .w-dusk-light = Dusk (Hell)
    .w-mono-dark = Mono (Dunkel)
    .w-mono-light = Mono (Hell)
