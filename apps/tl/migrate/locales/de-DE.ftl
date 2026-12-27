# Umzüge auf Deutsch. Keys are the declarations' stable ids (app.ids); the source's words are written from the package's sources.

d-so-tilo-migrate = Umzüge

d-so-tilo-migrate-keywords = umzug, umzüge, migrieren, importieren, übernehmen, thunderbird, browser, cloud-speicher, konten, ordner

d-fosjwamu = Eintrag
    .doc = Etwas, das die Durchsicht in der Quelle gefunden hat: ein Konto, ein Ordner, ein Adressbuch, ein Kalender.
    .noun = { $count ->
        [one] Eintrag
       *[other] Einträge
    }

d-z7gblqe6 = Schlüssel
    .doc = Was der Eintrag in der Quelle ist, wie die Engine ihn nennt, eindeutig im Umzug.

d-fvmu6lru = Art
    .doc = Was für ein Ding es ist: „Konto“, „Ordner“, „Adressbuch“.

d-ove3mkdj = Titel

d-7b7r6oxc = Anzahl
    .doc = Wie viele Dinge er enthält, gezählt, wie `counts` sagt.

d-kz76r36d = Gezählt
    .doc = Das Nomen im Plural für das, was `count` zählt: „Nachrichten“, „Kontakte“.

d-qubfwmfb = Unter
    .doc = Der Schlüssel des Eintrags, unter dem er steht; leer für einen ganz oben.

d-ghq4i3f7 = Ausgewählt
    .doc = Ob er übernommen werden soll.

d-2ogrf3gp = Hinweis
    .doc = Was die Durchsicht dazu sagt: „Mit dir geteilt, nur lesbar“.

d-fosjwamu-filter-count = Anzahl

d-fosjwamu-filter-chosen = Ausgewählt

d-7fp3ivdj = Anzahl
    .doc = Wie viele Dinge einer Art der letzte Lauf übernommen hat: „Kontakte“ 120.
    .noun = { $count ->
        [one] Anzahl
       *[other] Anzahlen
    }

d-3cttshux = Art

d-imoqqond = Anzahl

d-7fp3ivdj-filter-count = Anzahl

d-p7c5y2uc = Lauf
    .doc = Ein Lauf eines Umzugs und die Schlüssel dessen, was er übernommen hat, sodass sein Rückgängigmachen genau diese vergisst.
    .noun = { $count ->
        [one] Lauf
       *[other] Läufe
    }

d-wphp5gxk = Lauf
    .doc = Die Kennung des Laufs: der Aufruf von `start` der Engine, der ihn begonnen hat.

d-e73pil4f = Titel

d-ifezl4lz = Schlüssel

d-p7c5y2uc-filter-keys = Schlüssel

d-rj2svje3 = Umzug
    .doc = Was eine Quelle enthält, in den Arbeitsbereich holen: die persönlichen Ordner eines Computers, seine Browser, ein Thunderbird-Profil, ein E-Mail-Konto, einen Cloud-Speicher, die Seiten oder Vorgänge eines Dienstes.
    .noun = { $count ->
        [one] Umzug
       *[other] Umzüge
    }

d-jy4y5q35 = Quelle
    .doc = Der Schlüssel der Engine für die Quelle: home, browsers, thunderbird, mail, gdrive, onedrive, dropbox, icloud, nextcloud, webdav, outline, linear, forgejo.

d-d66kqgv4 = Titel
    .doc = Was die Quelle ist, wie ein Mensch es liest.

d-6muhvdtw = Gerät
    .doc = Der Schlüssel des Geräts, das die Daten hat und die Quelle ausführt; leer für eine Quelle, die jedes Gerät ausführen kann.

d-kxg2fplq = Profil
    .doc = Das Profil, Konto oder Benutzerverzeichnis, das die Durchsicht gelesen hat.

d-5nrd34wr = Einträge

d-dwktqelj = Nicht lesbar
    .doc = Was die Durchsicht nicht lesen konnte, jeweils in einem Satz.

d-3xv5xdav = Nur während es läuft
    .doc = Was nur das System, von dem die Quelle stammt, öffnet, während es läuft, jeweils in einem Satz: der dort gestartete Umzug bringt es mit.

d-cbtpcpsr = Stand

d-4tzslsk2 = Lauf
    .doc = Die Kennung des laufenden oder letzten Laufs.

d-c6gmooon = Titel des Laufs

d-v6notall = Fehler

d-6tvxvli7 = Abgelehnt
    .doc = Warum das Gerät den letzten vom Umzug verlangten Schritt abgelehnt hat; leer, sobald ein Schritt durchgeht.

d-wtqlrste = Übernommen
    .doc = Wie viele jeder Art der letzte Lauf übernommen hat.

d-hl5hwgex = Schon vorhanden
    .doc = Wie viele Dinge der letzte Lauf schon im Arbeitsbereich vorgefunden hat.

d-g44f5aep = Angekommen
    .doc = Die Schlüssel der Einträge aus dieser Quelle, die schon im Arbeitsbereich sind.

d-45kagnwx = Läufe
    .doc = Was jeder Lauf übernommen hat.

d-rj2svje3-filter-unreadable = Nicht lesbar

d-rj2svje3-filter-while_it_runs = Nur während es läuft

d-rj2svje3-filter-state = Stand

d-rj2svje3-filter-already_there = Schon vorhanden

d-rj2svje3-filter-landed = Angekommen

d-rj2svje3-filter-connects = Verbindet sich

d-rj2svje3-filter-started_by = Gestartet von

d-uqkltwh2 = Umzüge
    .doc = Die Umzüge des Arbeitsbereichs.
    .noun = { $count ->
        [one] Umzug
       *[other] Umzüge
    }

d-l7nahbny = Umzüge

d-dgwyov6w = Stand des Laufs
    .doc = Wo der Lauf eines Umzugs steht: durchgesehen, und was die Quelle enthält, wartet auf die Auswahl; läuft, während das Gerät mit den Daten das Ausgewählte übernimmt; von jemandem angehalten, wobei das bis dahin Übernommene bleibt; fehlgeschlagen, mit dem Grund; oder fertig.

d-ggrmlksu = Noch nicht angesehen

d-wi42igkx = Durchgesehen

d-yc72xedi = Läuft

d-7lcij7kb = Angehalten

d-3ozfhjvz = Fehlgeschlagen

d-7pmvqxs4 = Fertig

d-znhlkiro = Durchgesehen
    .doc = Das Gerät, das `source` durchgesehen hat, führt sie auf: der Umzug für diese Quelle auf diesem Gerät, beim ersten Mal angelegt, mit seinem Titel und dem Profil, das die Durchsicht gelesen hat.
    .did = hat eine Quelle durchgesehen

d-znhlkiro-source = Quelle

d-znhlkiro-title = Titel

d-znhlkiro-device = Gerät

d-znhlkiro-handle = Profil

d-7mgub726 = Eintrag aus der Durchsicht
    .doc = Die Durchsicht hat den Eintrag `key` gefunden: er wird wie gefunden behalten, ein schon bekannter behält, ob jemand ihn ausgewählt hat; ein neuer ist ausgewählt, wie `chosen` sagt.

d-7mgub726-key = Schlüssel

d-7mgub726-kind = Art

d-7mgub726-title = Titel

d-7mgub726-count = Anzahl

d-7mgub726-counts = Gezählt

d-7mgub726-within = Unter

d-7mgub726-note = Hinweis

d-7mgub726-chosen = Ausgewählt

d-2e2qnaw6 = Einträge vergessen
    .doc = Eine neue Durchsicht hat die Einträge, deren Schlüssel nicht in `keep` stehen, nicht mehr gefunden: sie gehen.

d-2e2qnaw6-keep = Behalten

d-54ygmmcv = Nicht lesbar
    .doc = Die Durchsicht konnte `what` nicht lesen.

d-54ygmmcv-what = Was

d-75bnkfpo = Nur während es läuft
    .doc = Nur das System, von dem die Quelle stammt, öffnet `what`, während es läuft.

d-75bnkfpo-what = Was

d-vnfd46in = Übernehmen
    .doc = Wählt einen Eintrag zur Übernahme aus oder lässt ihn weg.

d-vnfd46in-i = I

d-vnfd46in-chosen = Ausgewählt

d-453xvewh = Schlüssel auswählen
    .doc = Wählt die Einträge mit den Schlüsseln `keys` aus oder lässt sie weg; mit `only` wird jeder andere Eintrag weggelassen.

d-453xvewh-keys = Schlüssel

d-453xvewh-chosen = Ausgewählt

d-453xvewh-only = Nur

d-6owc7q4m = Begonnen
    .doc = Das Gerät hat den Lauf `run` begonnen: er läuft, und was der letzte Lauf übernommen hat, wird geleert.

d-6owc7q4m-run = Lauf

d-6owc7q4m-title = Titel

d-sm5273v2 = Angekommen
    .doc = Der Lauf `run` hat die Einträge `keys` übernommen: `count` Dinge der Art `kind`, und `already` davon schon im Arbeitsbereich vorgefunden.

d-sm5273v2-run = Lauf

d-sm5273v2-keys = Schlüssel

d-sm5273v2-kind = Art

d-sm5273v2-count = Anzahl

d-sm5273v2-already = Schon da

d-mzjsihxi = Beendet
    .doc = Der Lauf endete als `state`: angehalten, fehlgeschlagen mit `failure`, oder fertig.
    .w-a-run-ends-stopped-failed-or = Ein Lauf endet angehalten, fehlgeschlagen oder fertig
    .w-some-items-couldn-t-be-read = Einige Einträge waren nicht lesbar. Öffne den Import, um sie zu prüfen.
    .w-brought-in = { $brought } übernommen
    .w-everything-chosen-is-here = Alles Ausgewählte ist da
    .w-bringing-in-stopped = Das Übernehmen ist stehen geblieben: { $failure }

d-mzjsihxi-state = Stand

d-mzjsihxi-failure = Fehler

d-skk653vz = Lauf vergessen
    .doc = Das Gerät hat aus dem Arbeitsbereich genommen, was der Lauf `run` übernommen hat: seine Schlüssel sind nicht mehr angekommen, und der Lauf ist fort.

d-skk653vz-run = Lauf

d-suc576de = Abgelehnt
    .doc = Das Gerät hat einen Schritt von `g` abgelehnt, mit `why` als Grund: nichts zum Übernehmen ausgewählt, eine Quelle, die es nicht lesen kann, oder ein Lauf, den es nicht zurücknehmen kann.

d-suc576de-why = Warum

d-mc6o2yv4 = Erneut nachsehen
    .doc = Liest die Quelle von `g` erneut: was sie jetzt enthält, steht zur Auswahl.
    .did = hat eine Quelle erneut durchgesehen

d-z7l36mcv = Starten
    .w-choose-what-to-bring-in-first = Wähle zuerst aus, was du übernehmen möchtest.
    .doc = Übernimmt das Ausgewählte aus der Quelle von `g`: das Gerät mit den Daten führt es als einen Lauf aus, und der Umzug folgt ihm dort, mit `begun`, `landed` und `ended`. Die Aktion dauert so lange wie der Lauf, und sie anzuhalten hält den Lauf an.
    .did = hat die Übernahme begonnen

d-b6a4nblx = Anhalten
    .doc = Hält den Lauf von `g` nach dem Eintrag an, an dem er gerade ist: was er übernommen hat, bleibt, und ein erneuter Start setzt ihn fort.
    .did = hat die Übernahme angehalten

d-x6sqvfbn = Rückgängig machen
    .doc = Nimmt aus dem Arbeitsbereich wieder heraus, was der Lauf `r` übernommen hat.
    .did = hat einen Lauf zurückgenommen

d-x6sqvfbn-r = R

d-bmvegltk = Bei Mail anmelden
    .doc = Melde dich beim vorgeschlagenen Anbieter an, um E-Mails in diesem Arbeitsbereich zu nutzen.
    .w-choose-a-mail-account = Wähle ein E-Mail-Konto aus
    .w-enter-your-email-address-first = Gib zuerst deine E-Mail-Adresse ein.

d-bmvegltk-address = E-Mail-Adresse

d-7ejfn2cb = Bei Mail anmelden

d-rzpx6bzh = Beenden

d-e575um2p = Verbinden

d-cb3b5axq = Starten

d-vzbtgrfk = Umzüge
    .w-bring-your-things-over = Deine Daten übernehmen
    .w-find-files-browsers-and-accounts-on = Suche auf diesem Computer oder einem angeschlossenen Laufwerk nach Dateien, Browsern und Konten. Du wählst aus, was kopiert wird.
    .w-find-sources = Quellen suchen
    .w-open-a-drive-in-files = Laufwerk in „Dateien“ öffnen
    .w-open-it-before-looking-for-files = Öffne das Laufwerk vor der Suche nach Dateien
    .w-connect-an-account = Konto verbinden
    .w-keep-using-mail-calendars-or-storage = E-Mail, Kalender oder Speicher weiter nutzen

d-o2glwo5w = Zugriff auf die Übersicht
    .w-people-in-this-workspace-can-see = Alle in diesem Arbeitsbereich können die Übersicht sehen.
    .w-you-re-the-only-member-of = Du bist das einzige Mitglied von „{ $destination }“.
    .w-people-in-can-see-the-review = Alle in „{ $destination }“ können die Übersicht sehen.
    .w-people-and-access = Personen und Zugriff

d-gd45slyw = Umzugszeile
    .w-not-here = Nicht hier
    .w-check-import = Import prüfen

d-m6xdvzmk = Umzugsseite
    .w-choose-what-to-copy = Auswählen, was kopiert wird
    .w-choose-browser-data = Browserdaten auswählen
    .w-copy-to-this-workspace = In diesen Arbeitsbereich kopieren
    .w-copy-to = Nach „{ $destination }“ kopieren
    .w-who-has-access = Wer hat Zugriff?
    .w-this-workspace = Dieser Arbeitsbereich
    .w-workspace = Arbeitsbereich: { $destination }
    .w-people-and-access = Personen und Zugriff
    .w-imap-mailbox = IMAP-Postfach
    .w-connect-mail = Postfach verbinden
    .w-password = Passwort
    .w-saved-in-the-workspace-vault = Im Tresor des Arbeitsbereichs gespeichert.
    .w-mail-password = E-Mail-Passwort
    .w-gmail-and-google-workspace = Gmail und Google Workspace
    .w-outlook-and-microsoft-365 = Outlook und Microsoft 365
    .w-other-mail-account = Anderes E-Mail-Konto
    .w-imap-with-a-password = IMAP mit Passwort
    .w-choose-a-profile = Profil auswählen
    .w-connect-your-drive = Laufwerk anschließen
    .w-open-the-drive-in-files-then = Öffne das Laufwerk in „Dateien“. Kehre dann hierher zurück und suche nach Profilen.
    .w-open-files = Dateien öffnen
    .w-scan-drives = Laufwerke durchsuchen
    .w-cancel = Abbrechen
    .w-couldn-t-open-this-profile = Profil konnte nicht geöffnet werden
    .w-enter-password-or-api-key = Passwort oder API-Schlüssel eingeben
    .w-this-computer-cannot-bring-this-in = Dieser Computer kann das nicht übernehmen
    .w-connect-the-account-first-nothing-is = Verbinde zuerst das Konto. Übernommen wird erst, was du auswählst.
    .w-server = Server
    .w-sign-in-as = Anmelden als
    .w-password-or-key = Passwort oder Schlüssel
    .w-app-password = App-Passwort
    .w-nextcloud-app-password = Nextcloud-App-Passwort
    .w-create-one-in-nextcloud-under-settings = Erstelle in Nextcloud unter Einstellungen → Sicherheit ein App-Passwort. Es wird im Tresor dieses Computers gespeichert.
    .w-kept-in-this-computer-s-vault = Wird im Tresor dieses Computers aufbewahrt.
    .w-connect = Verbinden
    .w-see-what-it-holds-then-choose = Sieh nach, was sie enthält, und wähle dann aus, was übernommen wird.
    .w-look-at-what-it-holds = Nachsehen, was sie enthält
    .w-that-could-not-be-done = Das ging nicht
    .w-copy-from = Aus { $title } kopieren
    .w-people-in-this-workspace-can-see = Personen in diesem Arbeitsbereich sehen die Dateinamen in der Übersicht.
    .w-people-in-can-see-the-file = Personen in „{ $destination }“ sehen die Dateinamen in der Übersicht.
    .w-choose-what-to-copy-after-signing = Nach der Anmeldung wählst du aus, was kopiert wird.
    .w-choose-a-drive-to-review = Laufwerk für die Übersicht auswählen
    .w-continue-in-browser = Im Browser fortfahren
    .w-use-another-account = Anderes Konto verwenden
    .w-manage-accounts = Konten verwalten
    .w-choose-another-drive = Anderes Laufwerk auswählen
    .w-choose-another-profile = Anderes Profil auswählen
    .w-connect-accounts = Konten verbinden
    .w-calendars-and-cloud-storage = Kalender und Cloud-Speicher
    .w-open-apps = Apps öffnen
    .w-spotify-in-music = Spotify in Musik
    .w-discord = Discord
    .w-reconnect-mail = { $title }-Mail erneut verbinden
    .w-add-mail = { $title }-Mail hinzufügen
    .w-email-address = E-Mail-Adresse
    .w-finish-in-your-browser = Im Browser fortfahren
    .w-choose-this-account-to-connect-mail = Wähle dieses Konto aus, um das Postfach mit diesem Arbeitsbereich zu verbinden.
    .w-choose-this-account-to-connect-mail-2 = Wähle dieses Konto aus, um das Postfach mit { $destination } zu verbinden.
    .w-mail-isn-t-connected = Postfach nicht verbunden
    .w-this-sign-in-ended-if-the = Diese Anmeldung ist beendet. Falls das Postfach noch fehlt, melde dich erneut an.
    .w-check-sign-in = Anmeldung prüfen
    .w-still-waiting-for-approval-in-your = Die Bestätigung im Browser steht noch aus.
    .w-this-mailbox-is-already-in-the = Dieses Postfach ist schon im Arbeitsbereich.
    .w-sign-in-with = Mit { $title } anmelden
    .w-enter-your-email-address-first = Gib zuerst deine E-Mail-Adresse ein.
    .w-sign-in-on-s-page = Auf der Seite von { $title } anmelden
    .w-change-address = Adresse ändern
    .w-cancel-sign-in = Anmeldung abbrechen
    .w-done = Fertig

d-tvsjpcex = Zugriff auf das Postfach
    .w-this-workspace-will-be-able-to = Dieser Arbeitsbereich kann dann E-Mails lesen, versenden und löschen.
    .w-members-with-access-in-will-be = Mitglieder mit Zugriff in { $destination } können dann E-Mails lesen, versenden und löschen.
    .w-people-and-access = Personen und Zugriff

d-zezhz2t3 = Umzugsinhalt
    .w-importing = Import läuft
    .w-who-has-access = Wer hat Zugriff?
    .w-stop = Anhalten
    .w-you-can-resume-later-anything-already = Du kannst später fortfahren. Bereits kopierte Daten bleiben hier.
    .w-contacts = Kontakte
    .w-calendar-events = Termine
    .w-accounts = Konten
    .w-import-complete = Import fertig
    .w-items-skipped = Einträge übersprungen
    .w-already-here = { $already_there } bereits vorhanden
    .w-files = Dateien
    .w-bookmarks = Lesezeichen
    .w-website-sign-ins = Anmeldungen
    .w-browsing-history = Browserverlauf
    .w-passwords = Passwörter
    .w-that-could-not-be-done = Das ging nicht
    .w-import-details = Importdetails
    .w-look-again = Erneut nachsehen
    .w-start-it-there = Dort starten
    .w-could-not-be-read = Nicht lesbar
    .w-what-to-bring-in = Was übernommen wird
    .w-the-review-found-nothing-to-bring = Die Durchsicht hat nichts zum Übernehmen gefunden
    .w-runs = Läufe

d-t464475w = Auswahl überprüfen
    .w-of-selected = { $selected } von { $len } ausgewählt
    .w-quick-select = Schnellauswahl
    .w-bookmarks-only = Nur Lesezeichen
    .w-deselect-all-bookmarks = Alle Lesezeichen abwählen
    .w-select-all-bookmarks = Alle Lesezeichen auswählen
    .w-deselect-all-history = Gesamten Verlauf abwählen
    .w-select-all-history = Gesamten Verlauf auswählen
    .w-clear-selection = Auswahl aufheben

d-zwcqzi7i = Stand des Laufs
    .w-passwords-go-into-the-workspace-vault = Passwörter kommen in den Tresor des Arbeitsbereichs.
    .w-website-sign-ins-let-people-with = Wer Zugriff hat, kann mit deinen Website-Anmeldungen Seiten unter deinem Namen öffnen.
    .w-resume = Fortsetzen
    .w-try-again = Erneut versuchen
    .w-bring-in = Übernehmen
    .w-look-again = Erneut nachsehen
    .w-the-run-stopped-on-an-error = Der Lauf ist mit einem Fehler stehen geblieben
    .w-already-here = { $already_there } schon hier

d-toxseay6 = Eintragszeile
    .w-bookmarks = Lesezeichen
    .w-browsing-history = Browserverlauf
    .w-passwords = Passwörter
    .w-website-sign-ins = Website-Anmeldungen

d-htm3bmqz = Laufzeile
    .w-items = { $len } Einträge
    .w-undo = Rückgängig

d-xtrjfeho = Nicht verfügbar
    .doc = Warum das Gerät diese Quelle gar nicht lesen kann (kein Thunderbird-Profil, kein Browser), wie es beim Anbieten sagte; leer, wenn es sie lesen kann.

d-wvipamf3 = Gefragte Adresse
    .doc = Was das Verbinden fragt, bevor die Quelle gelesen werden kann: die Adresse des Servers, wie ihr Beispiel lautet (`https://cloud.example.com`), oder leer, wenn es keine braucht.

d-2vpco7cd = Gefragter Anmeldename
    .doc = Der Anmeldename, den das Verbinden fragt, wie sein Beispiel lautet (`you@example.com`), oder leer.

d-jgqgx3cc = Wird verbunden
    .doc = Ob die Quelle ein Konto ist, das vor dem Lesen verbunden wird.

d-34hahsxq = Gestartet von
    .doc = Wer den letzten Lauf gestartet hat: erfährt, wenn er endet.

d-qzokqqj2 = Angebotene Quelle
    .doc = Eine Quelle, die das Gerät mit den Daten lesen kann, wie es sie anbietet.
    .noun = { $count ->
        [one] angebotene Quelle
       *[other] angebotene Quellen
    }

d-qzokqqj2-filter-connects = Verbindet sich

d-3ltncvkq = Quelle
    .doc = Der Schlüssel der Engine für die Quelle.

d-42gztby5 = Titel

d-vjwhzdbo = Nicht verfügbar
    .doc = Warum das Gerät sie gar nicht lesen kann; leer, wenn es sie lesen kann.

d-7fkckwdj = Wird verbunden
    .doc = Ob sie ein Konto ist, das vor dem Lesen verbunden wird.

d-w7ga2i7u = Gefragte Adresse
    .doc = Die Adresse des Servers, die das Verbinden fragt, wie ihr Beispiel lautet, oder leer.

d-gfk2qksr = Gefragter Anmeldename
    .doc = Der Anmeldename, den das Verbinden fragt, wie sein Beispiel lautet, oder leer.

d-q4yeh525 = Anbieten
    .doc = Das Gerät `device` bietet die Quellen `sources` an: jede ist ein Umzug, den die Liste zum Auswählen zeigt, beim ersten Mal angelegt, und sagt, warum das Gerät sie nicht lesen kann und was ihr Verbinden fragt.
    .did = hat Quellen gefunden

d-q4yeh525-device = Gerät

d-q4yeh525-sources = Quellen

d-s2rmjthx = Quelle abgelehnt
    .doc = Das Gerät hat einen Schritt für `source` abgelehnt, bevor etwas davon gelesen wurde, aus dem Grund `why`: die angebotene Quelle sagt es, bis der nächste Schritt gelingt.

d-s2rmjthx-source = Quelle

d-s2rmjthx-device = Gerät

d-s2rmjthx-why = Grund

d-wzdxruns = Etwas übernehmen
    .doc = Listet jede Quelle, aus der dieses Gerät etwas übernehmen kann, jede als Umzug, den noch niemand angesehen hat: daraus wählt man, um einen zu beginnen.
    .did = hat nach Quellen gesucht

d-jkquvjej = Verbinden
    .doc = Meldet sich bei dem Konto `g` an, mit der Adresse des Servers und dem Anmeldenamen, die es fragt, und dem eingegebenen Passwort oder Schlüssel; das Gerät bewahrt das Geheimnis in seinem Tresor auf und liest das Konto, sobald es verbunden ist.
    .did = hat eine Quelle verbunden
    .w-enter-your-mail-password = Gib dein E-Mail-Passwort ein.
    .w-enter-your-nextcloud-app-password = Gib dein Nextcloud-App-Passwort ein.
    .w-type-the-server-s-address = Gib die Adresse des Servers ein
    .w-type-the-name-you-sign-in = Gib den Namen ein, mit dem du dich anmeldest

d-jkquvjej-url = Adresse

d-jkquvjej-login = Anmeldename

d-jkquvjej-secret = Passwort oder Schlüssel

d-t4fgrtbj = Angebotene Quellen
    .doc = Was die `sources`-Antwort der Engine sagt: das Gerät, das sie gelesen hat, und jede Quelle, wie die Liste sie zeigt.
    .noun = { $count ->
        [one] angebotene Quelle
       *[other] angebotene Quellen
    }

d-7s5jgygk = Gerät
    .doc = Der Schlüssel des Geräts, das die Daten hält.

d-r4262ghz = Quellen
    .doc = Jede Quelle, die das Gerät liest, wie die Liste sie anbietet.

d-xj6dwnwd = Profil auf Laufwerk
    .doc = Ein Profil auf einem angeschlossenen Laufwerk.
    .noun = { $count ->
        [one] Profil
       *[other] Profile
    }

d-aniehfzm = Person

d-edysuile = Speicherort

d-y42u23n4 = Pfad

d-cca7l65i = Laufwerke
    .noun = { $count ->
        [one] Laufwerk
       *[other] Laufwerke
    }

d-3cebffaa = Gerät

d-cep3gvc3 = Profile

d-lzatfbcw = Profile auf Laufwerken

d-bg7u2gnn = Profil prüfen
    .doc = Prüfe ein Profil auf diesem Gerät, ohne den Import zu starten.
    .did = hat ein Profil geprüft

d-bg7u2gnn-path = Pfad

d-2a5wjaco = Postfach
    .w-mail-is-turned-off = E-Mail ist deaktiviert
    .w-mail-sync-paused = E-Mail-Synchronisierung pausiert
    .w-open-mail = Mail öffnen
    .w-sign-in-again-in-settings = In den Einstellungen erneut anmelden
    .w-mail-couldn-t-sync = E-Mails konnten nicht synchronisiert werden
    .w-waiting-for-a-connection = Warten auf Verbindung
    .w-manage-mail = E-Mail verwalten
