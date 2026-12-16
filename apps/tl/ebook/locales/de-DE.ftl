# Books auf Deutsch. Keys are the declarations' stable ids (app.ids); the source's words are written from the package's sources.

d-so-tilo-ebook = Bücher

d-defhqkyd = Buch
    .doc = Ein Buch im Regal: was sein Paket über es sagt, wo die Person darin ist, seine Kapitel in Lesereihenfolge und was sie darin markiert hat.
    .noun = { $count ->
        [one] Buch
       *[other] Bücher
    }
    .untitled = Unbenanntes Buch

d-zzi6jbdk = Titel

d-hzsemqyf = Autor

d-ywdncocc = Thema

d-nczhbvr6 = Sprache
    .doc = Die Sprache, in der das Buch geschrieben ist, für die Silbentrennung.

d-uufjkgr3 = Quelle
    .doc = Die Adresse des Inhalts der Datei: dieselbe Datei noch einmal zu öffnen öffnet dieses Buch.

d-clpkuup2 = Katalogadressen

d-t7fdn6od = Umschlag
    .doc = Die Adresse des Bildes seines Umschlags, wenn das Paket eines mitbringt.

d-sthxrdo4 = Hinzugefügt

d-s4t4ogtx = Kapitel

d-kckryjj5 = Markierungen

d-y3qlwotc = Lesefortschritt
    .doc = Wo jedes Mitglied im Buch ist: ein Eintrag je Leser, verändert beim Lesen und mit seiner Geschichte behalten, sodass das Gelesene der Person über ihre Geräte folgt und niemandes anderes Lesen in ihrem erscheint.

d-defhqkyd-filter-added = Hinzugefügt

d-ra6ct5pp = Kapitel
    .doc = Ein Kapitel eines Buchs: wie der Inhalt es nennt, und seine Wörter.
    .noun = { $count ->
        [one] Kapitel
       *[other] Kapitel
    }
    .untitled = Kapitel

d-njsapppc = Titel

d-hc6oa77y = Inhalt

d-awonaulm = Buch
    .doc = Das Buch, dessen Kapitel es ist: eine Suche, die eine Stelle findet, öffnet es mit dem Buch einen Schritt entfernt.

d-ra6ct5pp-filter-book = Buch

d-ujgcntpf = Markierung
    .doc = Eine Stelle, die eine Person markiert hat, als Anker für die Seite: der Block, in dem sie steht, ihr erstes und letztes Zeichen in den Wörtern des Blocks, und die Wörter selbst.
    .noun = { $count ->
        [one] Markierung
       *[other] Markierungen
    }

d-nsx4szpu = Art
    .doc = `bookmark`, `highlight`, `note` oder `comment`.

d-eu36rgok = Kapitel

d-kkwkq4sx = Block

d-c7gbrwjv = Anfang

d-gwydxwhz = Ende

d-pjwr2noa = Auszug

d-jlprlqyv = Farbe

d-q6o2tid6 = Text
    .doc = Was eine Notiz oder ein Kommentar sagt.

d-qzbrg6g6 = Erstellt

d-jt22d5yp = Zu
    .doc = Die Markierung, auf die sich ein Kommentar bezieht, nach ihrer id.

d-gjbrlgkj = Buch
    .doc = Das Buch, in dem die Markierung steht: eine Seite davon steht einen Schritt von der Stelle entfernt.

d-vpgm2esg = Abschnitte
    .doc = Die Bereiche, die die Stelle abdeckt, in Lesereihenfolge: die Wörter eines Blocks, oder mehrere, wenn sie einen Block überschreitet.

d-ujgcntpf-filter-highlights = Markierungen

d-ujgcntpf-filter-notes = Notizen

d-ujgcntpf-filter-bookmarks = Lesezeichen

d-kfdvrrjc = Lesefortschritt
    .doc = Wo ein Mitglied in einem Buch ist.
    .noun = { $count ->
        [one] Lesefortschritt
       *[other] Lesefortschritte
    }

d-fw6cx373 = Wer
    .doc = Der Leser, der dieser Eintrag ist: jedes Mitglied hat seinen eigenen.

d-hrlsiabz = Kapitel
    .doc = Das offene Kapitel von 0 gezählt, der Block, bei dem seine Seite beginnt, die Seite darin, und wie weit unten die Spalte im fortlaufenden Modus steht (`0` oben bis `1` unten).

d-dozgglst = Block

d-j7r2dpph = Seite

d-t4pdkbb6 = Stelle

d-vpcehkho = Am
    .doc = Wann sie zuletzt gelesen haben.

d-kfdvrrjc-filter-who = Wer

d-kfdvrrjc-filter-chapter = Kapitel

d-kfdvrrjc-filter-block = Block

d-kfdvrrjc-filter-page = Seite

d-kfdvrrjc-filter-place = Stelle
d-kfdvrrjc-filter-finished = Beendet

d-kfdvrrjc-filter-at = Am

d-gtq4jwzo = Farbschema
    .doc = Eine Seitenfarbe, die ein Leser wählen kann: ihr Papier, ihre Schrift und die Farbe, die eine Auswahl annimmt.
    .noun = { $count ->
        [one] Farbschema
       *[other] Farbschemata
    }

d-yjaxgs5w = Name

d-zfe44ecr = Seite

d-giw4wwwc = Schrift

d-p6cg5shx = Akzent

d-2xhwxzlq = Mitgeliefert
    .doc = Ein Farbschema, das der Leser mitbringt: die Einstellungen behalten es und bieten keinen Weg, es zu löschen.

d-gtq4jwzo-filter-builtin = Mitgeliefert

d-5zqlbdnq = Gefunden
    .doc = Ein Buch, das Project Gutenberg auf eine Suche geantwortet hat und das auf das Herunterladen wartet.
    .noun = { $count ->
        [one] Gefundenes
       *[other] Gefundene
    }

d-cuehsj4a = Titel

d-5z23zsgs = Autor

d-5kd3qulh = Adresse
    .doc = Die Adresse, unter der sein EPUB zu lesen ist.

d-szdccseu = Umschlag

d-rgyfsse6 = Sprache

d-fhfwqqv3 = Suchbegriff
    .doc = Die Wörter, für die es gefunden wurde, sodass eine neue Suche die alten Antworten wegnimmt.

d-23x7amyr = Zusammenfassung

d-a4wvirdf = Themen

d-ddqwiftt = Download fehlgeschlagen

d-5zqlbdnq-filter-download_failed = Download fehlgeschlagen

d-in25mwb6 = Überwacht
    .doc = Ein Ordner auf einem Gerät, den die Bibliothek überwacht: jedes EPUB darin, jetzt oder später, wird ein Buch.
    .noun = { $count ->
        [one] überwachter Ordner
       *[other] überwachte Ordner
    }

d-zfzcnyj7 = Pfad
    .doc = Der Ordner, wie der Ordnerdialog des Systems ihn genannt hat: was `File.list` liest. Einen Ordner, den kein Dialog beantwortet hat, liest keine App.

d-idbgmutp = Name
    .doc = Wie der Ordner heißt, wo die Person ihn gewählt hat, damit die Einstellungen ihn zeigen können.

d-l4rfzd5q = Marke
    .doc = Die Überwachung, die dieses Gerät hält, sodass eine Änderung am Ordner die Suche der Bibliothek startet.

d-vs5vpxpc = Gegeben
    .doc = Die Pfade, für die sie schon Bücher gab, sodass eine Suche nur das Neue liest.

d-jeq7hhui = Lesen fehlgeschlagen

d-dafaqxgm = Hinzugefügt

d-in25mwb6-filter-scan_failed = Lesen fehlgeschlagen

d-in25mwb6-filter-added = Hinzugefügt

d-srrcatfl = Bibliothek
    .doc = Die Bibliothek des Arbeitsbereichs: die Bücher im Regal, die Bücher, die eine Online-Suche gefunden hat, die Seitenfarben und wie eine Seite für die hier Lesenden gesetzt ist.
    .noun = { $count ->
        [one] Bibliothek
       *[other] Bibliotheken
    }

d-rjqqjeka = Bücher

d-gark455v = Gefunden

d-gljnv4ps = Online-Suche

d-jjzs3lii = Fehlgeschlagene Suche

d-b2rhddat = Farbschemata

d-sndaeoib = Textgröße
    .doc = Die Größe des Textes als Vielfaches der Lesegröße, zwischen 0,8 und 2.

d-3fnv4dcf = Zeilenabstand
    .doc = Der Zeilenabstand als Vielfaches des eigenen der Schrift, zwischen 0,95 und 1,6.

d-5umaklng = Schriftart
    .doc = Die Schriftart, in der die Seite gesetzt ist.

d-4nrbbruw = Blocksatz
    .doc = Ob Absätze wie in einem Buch im Blocksatz stehen statt im Flattersatz.

d-q2xeecyu = Farbschema
    .doc = Die gewählte Seitenfarbe, nach Namen; die Sepiaseite, wo keine genannt ist.

d-7iepiv5z = Entwurf
    .doc = Der Name, unter dem eine eigene Seitenfarbe angelegt wird, und ihre Papier- und Schriftfarben.

d-wc5z47pj = Eigene Seitenfarbe

d-yiozk22e = Eigene Schriftfarbe

d-trpwrvrr = Ordner
    .doc = Die Ordner, die dieses Gerät nach Büchern überwacht.

d-srrcatfl-filter-text_size = Textgröße

d-srrcatfl-filter-line_spacing = Zeilenabstand

d-srrcatfl-filter-justified = Blocksatz
d-srrcatfl-filter-hide_finished = Beendete ausblenden

d-4xgt6ef3 = Füllen
    .doc = Womit eine neue Bibliothek beginnt: die Seitenfarben, die jeder Leser kennt, und die gewählte Sepiaseite.

d-euyhlcqi = Buch öffnen
    .doc = Fügt die EPUB-Datei `file` dem Regal hinzu und öffnet sie.
    .did = fügte ein Buch hinzu

d-euyhlcqi-file = Datei

d-umxlbp4p = Bücher ablegen
    .doc = Fügt die EPUB-Dateien hinzu, die eine Person auf dem Regal ablegt, jede wie `open_book` sie hinzufügt.

d-umxlbp4p-files = Dateien

d-ado2y6om = Bücher hinzufügen
    .doc = Eine einzelne ausgewählte Datei öffnet sich zum Lesen. Bei mehreren Dateien oder beim Ablegen bleibt das Regal sichtbar.
    .did = fügte Bücher hinzu
    .w-this-collection-no-longer-exists = Diese Sammlung existiert nicht mehr
    .w-choose-epub-files-to-add-books = Wähle EPUB-Dateien, um Bücher hinzuzufügen.
    .w-books-are-in = Bücher sind in „{ $name }“
    .w-already-in-your-library = Bereits in deiner Bibliothek
    .w-added-one-book = Ein Buch hinzugefügt
    .w-added-books = { $added } Bücher hinzugefügt

d-ado2y6om-collection = Sammlung

d-ado2y6om-open_single = Einzelnes Buch öffnen

d-ado2y6om-files = Dateien

d-vmft5yuq = Ordner überwachen
    .w-can-t-watch-this-folder-check = Ordner kann nicht überwacht werden. Prüfe den Zugriff und versuche es erneut.
    .doc = Überwacht den Ordner `path` nach Büchern: jedes EPUB darin, und jedes, das ankommt, wird ein Buch, und die Stelle der Person bleibt, wie bei einem selbst geöffneten.
    .did = überwachte einen Ordner für Bücher
    .w-a-folder-is-watched-through-the = Ein Ordner wird über den Ordnerdialog des Systems überwacht

d-vmft5yuq-path = Pfad

d-ap57yp5t = Ordner lesen
    .doc = Liest die EPUBs des Ordners `path` und gibt jedem Datei, die die Bibliothek noch nicht hält, ein Buch.

d-ap57yp5t-path = Pfad

d-3gvqo77t = Ordner geprüft
    .doc = Liest jeden überwachten Ordner erneut: was die Plattform ausführt, wenn sich einer ändert.

d-mjbtpsjr = Buch aus gemeinsamer Bibliothek entfernen
    .doc = Nimmt ein Buch samt seinen Kapiteln und Markierungen aus dem Regal.
    .did = entfernte ein Buch

d-s3xqrlmn = Kapitel wechseln
    .doc = Die Leseposition nur ändern, wenn in dieser Richtung ein weiteres Kapitel vorhanden ist.

d-s3xqrlmn-chapter = Kapitel

d-s3xqrlmn-step = Schritt

d-s3xqrlmn-paged = Seitenweise

d-xiofub57 = Stelle merken
    .doc = Wo die lesende Person in `b` ist: ihr eigener Eintrag, an Ort und Stelle verändert, sodass seine Geschichte sagt, wo und wann sie gelesen hat.

d-xiofub57-chapter = Kapitel

d-xiofub57-block = Block

d-xiofub57-page = Seite

d-xiofub57-place = Stelle

d-2c5okgm5 = Zur Stelle springen
    .doc = Die genaue Textstelle wird gespeichert, sobald das erste sichtbare Wort feststeht.

d-2c5okgm5-chapter = Kapitel

d-2c5okgm5-page = Seite

d-2c5okgm5-place = Stelle

d-liwol635 = Kapitel lesen
    .doc = Öffnet `c` in `b`: der Inhalt und wo die Person ist bleiben zusammen.

d-liwol635-c = C

d-5vlcfzhe = Seite zeigen
    .doc = Zeigt Seite `page` des offenen Kapitels des Buchs, von 0 gezählt (im Doppelseitenmodus eine Doppelseite).

d-5vlcfzhe-chapter = Kapitel

d-5vlcfzhe-block = Block

d-5vlcfzhe-page = Seite

d-hx37iaus = Stelle zeigen
    .doc = Kehrt auch nach einer Änderung der Seitengröße zu den markierten Wörtern zurück.
    .w-a-passage-stands-at-a-block = Eine Stelle steht bei einem Block

d-hx37iaus-chapter = Kapitel

d-hx37iaus-block = Block

d-hx37iaus-character = Zeichen

d-algei7uu = Stelle merken
    .doc = Wie weit unten die Person in der Spalte gescrollt hat.

d-algei7uu-chapter = Kapitel

d-algei7uu-block = Block

d-algei7uu-page = Seite

d-algei7uu-place = Stelle

d-o6ubqh53 = Sichtbare Blöcke
    .doc = Merkt den Block, bei dem die Seite beginnt, während die Person in der Spalte scrollt, damit ein Lesezeichen dort landet, wo sie ist.

d-o6ubqh53-blocks = Blöcke

d-o6ubqh53-chapter = Kapitel
d-o6ubqh53-place = Stelle

d-jafomspk = Kapitellängen
    .doc = Relative Längen in Lesereihenfolge.

d-ulmbnlvv = Position im Kapitel
    .doc = Anteil des Kapitels vor der aktuellen Textstelle.

d-kfdvrrjc-filter-within = Position im Kapitel

d-oyxehe6h = Textgröße setzen
    .doc = Setzt die Größe des Textes der Seite, innerhalb dessen, was sich lesen lässt.
    .did = änderte die Textgröße

d-oyxehe6h-size = Größe

d-x6jkfidp = Zeilenabstand setzen
    .doc = Setzt den Zeilenabstand der Seite.
    .did = änderte den Zeilenabstand

d-x6jkfidp-spacing = Abstand

d-x5djz5gg = Schriftart setzen
    .doc = Setzt die Schriftart, in der die Seite gesetzt ist.
    .did = wählte die Schriftart

d-x5djz5gg-face = Schriftart

d-wfzyizr4 = Blocksatz setzen
    .doc = Ob die Absätze der Seite im Blocksatz stehen.
    .did = änderte den Satz

d-wfzyizr4-on = An

d-iex2qhcv = Farbschema wechseln
    .doc = Geht zum nächsten Farbschema, das der Leser mitbringt: der Schnellwechsel seiner Leiste.
    .did = wechselte das Farbschema

d-uuny6qzl = Farbschema wählen
    .doc = Die Seitenfarbe, in der die Seite gesetzt ist, nach Namen.
    .did = wählte das Farbschema

d-uuny6qzl-name = Name

d-msgz7llr = Farbschema anlegen
    .doc = Eine eigene Seitenfarbe, aus einer Papier- und einer Schriftfarbe.
    .did = legte ein Farbschema an
    .w-a-palette-is-made-under-a = Ein Farbschema braucht einen Namen
    .w-this-palette-name-is-already-in = Dieser Name ist bereits vergeben
    .w-choose-different-paper-and-ink-colours = Wähle unterschiedliche Farben für Papier und Schrift

d-msgz7llr-name = Name

d-msgz7llr-page = Seite

d-msgz7llr-ink = Schrift

d-g5klupmx = Farbschema löschen
    .doc = Löscht eine eigene Seitenfarbe.
    .did = löschte ein Farbschema
    .w-the-reader-s-own-palettes-stay = Die mitgelieferten Farbschemata bleiben

d-g5klupmx-scheme = Farbschema

d-km4hezzj = Markieren
    .doc = Markiert die Stelle im offenen Kapitel von `b`: ihre Bereiche, jeder `block, start, end`.
    .did = markierte eine Stelle

d-km4hezzj-chapter = Kapitel

d-km4hezzj-ranges = Bereiche

d-km4hezzj-color = Farbe

d-l2my2cwb = Notiz hinzufügen
    .w-write-a-note-first = Schreib zuerst eine Notiz
    .doc = Schreibt eine Notiz zu der Stelle im offenen Kapitel von `b`.
    .did = schrieb eine Notiz

d-l2my2cwb-chapter = Kapitel

d-l2my2cwb-ranges = Bereiche

d-l2my2cwb-color = Farbe

d-l2my2cwb-text = Text

d-nvonvbnv = Lesezeichen setzen
    .doc = Setzt oder entfernt ein Lesezeichen bei einem bestimmten Wort im Kapitel.
    .did = setzte ein Lesezeichen oder nahm es weg

d-nvonvbnv-chapter = Kapitel

d-nvonvbnv-block = Block

d-nvonvbnv-character = Zeichen

d-y7xiu6cu = Kommentieren
    .w-choose-a-highlight-or-note-in = Wähle eine Markierung oder Notiz in diesem Buch
    .w-write-a-comment-first = Schreib zuerst einen Kommentar
    .doc = Kommentiert eine Markierung oder Notiz in diesem Buch.
    .did = kommentierte eine Markierung

d-y7xiu6cu-m = M

d-y7xiu6cu-text = Text

d-kyszv557 = Farbe ändern
    .w-choose-a-highlight-or-note-in = Wähle eine Markierung oder Notiz in diesem Buch
    .doc = Färbt eine Markierung um, und die Notizen dazu.
    .did = änderte die Farbe einer Markierung

d-kyszv557-m = M

d-kyszv557-color = Farbe

d-3c4owmt6 = Markierung löschen
    .w-choose-an-annotation-in-this-book = Wähle eine Anmerkung in diesem Buch
    .doc = Löscht eine Markierung, und die Kommentare dazu.
    .did = löschte eine Markierung

d-3c4owmt6-m = M

d-enyvtx2q = Bücher suchen
    .doc = Sucht bei Project Gutenberg nach EPUBs zum Herunterladen.
    .did = suchte nach Büchern

d-enyvtx2q-query = Suchbegriff

d-sq35zdfy = Gefundenes herunterladen
    .doc = Lädt das Buch herunter, das eine Online-Suche gefunden hat, und öffnet es.
    .did = lud ein Buch herunter

d-sq35zdfy-f = F

d-ob6iyicm = Gefundenes leeren
    .doc = Nimmt die Antworten einer Online-Suche weg.
    .did = leerte die online gefundenen Bücher

d-tavokm6y = Schriftartentitel
    .w-serif = Serif
    .w-sans = Sans
    .w-monospace = Monospace
    .w-libertinus = Libertinus
    .w-literata = Literata
    .w-eb-garamond = EB Garamond
    .w-source-serif = Source Serif

d-ngbcvx66 = Papier von
    .w-f5ead6 = #f5ead6

d-omlx7xsp = Tinte von
    .w-33291d = #33291d

d-tintxi6l = Treffer zählen
    .doc = Zählt die Treffer in Lesereihenfolge, ohne alle Fundstellen eines häufigen Buchstabens zu speichern.

d-tintxi6l-chapters = Kapitel

d-tintxi6l-words = Wörter

d-o2c5xprv = Treffer gesagt
    .w-no-matches = Keine Treffer
    .w-1-match = 1 Treffer
    .w-match-of = Treffer { $value } von { $count }

d-shnvpmub = Fortschritt von
    .w-finished = Fertig
    .w-chapter-of = Kapitel { $ch } von { $total }
    .w-unread = Ungelesen

d-cokuvuy5 = Autor anzeigen
    .w-unknown-author = Unbekannter Autor

d-d2wjakmu = Bücher importieren~present

d-oxd7kaud = Ordner überwachen~present

d-w4cgekcm = Stelle zeigen~present

d-vwfvgnvc = Farbschema anlegen~present

d-f2pjguwz = Farbschema löschen~present

d-yjz4l5l7 = Sammlung bearbeiten
    .doc = Ändere die Buchauswahl einer geteilten Sammlung in einem Schritt.
    .did = Sammlung geändert
    .w-choose-books-to-add-or-remove = Wähle Bücher zum Hinzufügen oder Entfernen aus.

d-yjz4l5l7-added = Hinzugefügt

d-yjz4l5l7-removed = Entfernt

d-m72wwvkp = Sammlung bearbeiten~present

d-yseykhty = Bibliothek
    .w-done = Fertig
    .w-select-books = Bücher auswählen
    .w-selected = { $len } ausgewählt
    .w-clear-selection = Auswahl aufheben
    .w-select-all = Alle auswählen
    .w-choose-books-to-manage-together = Mehrere Bücher gemeinsam verwalten
    .w-add-to-favorites = Zu Favoriten hinzufügen
    .w-remove-from-favorites = Aus Favoriten entfernen
    .w-add-to-collection = Zur Sammlung hinzufügen
    .w-more-actions = Weitere Aktionen
    .w-mark-finished = Als gelesen markieren
    .w-library = Bibliothek
    .w-unread = Ungelesen
    .w-no-collections-yet = Noch keine Sammlungen
    .w-collection-options = Sammlungsoptionen
    .w-choose-books = Bücher auswählen
    .w-mark-unread = Als ungelesen markieren
    .w-reading-progress = Lesefortschritt
    .w-continue-reading = Weiterlesen
    .w-book-options = Buchoptionen
    .w-books = Bücher
    .w-import-into-collection = In Sammlung importieren
    .w-add-books = Bücher hinzufügen
    .w-settings = Einstellungen
    .w-no-matching-books = Keine passenden Bücher gefunden
    .w-try-a-different-title-or-author = Versuche es mit einem anderen Titel oder Autor.
    .w-no-books-yet = Noch keine Bücher
    .w-added-last = Zuletzt hinzugefügt
    .w-last-read = Zuletzt gelesen
    .w-by-author = Nach Autor
    .w-by-title = Nach Titel
    .w-hide-finished = Beendete ausblenden
    .w-sort-and-display = Sortieren und anzeigen
    .w-list = Liste
    .w-small-covers = Kleine Buchcover
    .w-large-covers = Große Buchcover
    .w-my-archive = Mein Archiv
    .w-your-archive-is-empty = Dein Archiv ist leer
    .w-move-books-here-from-their-menu = Verschiebe Bücher über ihr Menü hierher. Leseposition und Notizen bleiben erhalten.
    .w-all-your-books-are-archived = Alle deine Bücher sind archiviert
    .w-open-my-archive = Mein Archiv öffnen
    .w-favorites = Favoriten
    .w-reading = In Arbeit
    .w-finished = Gelesen
    .w-all-books = Alle Bücher
    .w-find-books-online = Bücher online suchen
    .w-choose-an-epub-to-start-reading = Wähle eine EPUB-Datei zum Lesen aus.
    .w-rename-collection = Sammlung umbenennen…
    .w-delete-collection = Sammlung löschen…
    .w-this-collection-is-empty = Diese Sammlung ist leer
    .w-remove-from-collection = Aus Sammlung entfernen
    .w-rename-collection-2 = Sammlung umbenennen
    .w-rename = Umbenennen
    .w-collection-name = Name der Sammlung
    .w-a-collection-with-this-name-already = Eine Sammlung mit diesem Namen gibt es bereits
    .w-show-covers = Cover anzeigen
    .w-show-list = Liste anzeigen
    .w-no-favorites-yet = Noch keine Favoriten
    .w-no-unread-books = Keine ungelesenen Bücher
    .w-no-books-in-progress = Keine angefangenen Bücher
    .w-no-finished-books-yet = Noch keine gelesenen Bücher
    .w-finished-books-are-hidden = Gelesene Bücher sind ausgeblendet
    .w-choose-favorite-from-a-book-s = Wähle im Menü eines Buchs „Favorit“, damit es hier erscheint.
    .w-show-all-books = Alle Bücher anzeigen
    .w-read = Lesen
    .w-book-details = Buchdetails
    .w-favorite = Favorit
    .w-return-to-my-shelf = Zurück in mein Regal
    .w-move-to-my-archive = In mein Archiv verschieben
    .w-collections = Sammlungen
    .w-remove-from-shared-library = Aus gemeinsamer Bibliothek entfernen…
    .w-save = Speichern
    .w-cancel = Abbrechen
    .w-title = Titel
    .w-author = Autor
    .w-subject = Thema
    .w-language = Sprache
    .w-en-de-fr = de, en, fr…
    .w-choose-a-cover = Cover auswählen
    .w-remove-cover = Cover entfernen
    .w-collections-2 = Sammlungen…
    .w-new-collection = Neue Sammlung
    .w-these-books-are-no-longer-in = Diese Bücher sind nicht mehr in der Bibliothek
    .w-of-selected-books = { $total } von { $len } ausgewählten Büchern

d-cmr5ibgv = Leseeinstellungen
    .w-the-last-light-lingered-on-the = Das letzte Licht lag noch auf dem Wasser. Am anderen Ufer der Bucht gingen die ersten Lampen in den Fenstern an.
    .w-reset-reading-settings = Leseeinstellungen zurücksetzen
    .w-hide-controls-while-reading = Bedienelemente beim Lesen ausblenden
    .w-animate-page-turns = Umblättern animieren
    .w-reading-settings = Leseeinstellungen
    .w-text = Text
    .w-text-size = Textgröße
    .w-line-spacing = Zeilenabstand
    .w-justified-paragraphs = Absätze im Blocksatz
    .w-margins = Ränder
    .w-narrow = Schmal
    .w-medium = Mittel
    .w-wide = Breit
    .w-layout = Layout
    .w-one-page = Eine Seite
    .w-two-pages = Zwei Seiten
    .w-scrolled = Fortlaufend
    .w-reading-faces = Schriftarten
    .w-at = { $family } auf { $scale }×
    .w-hide = Ausblenden
    .w-show = Einblenden
    .w-how-large-reads = Wie groß { $font_title } liest
    .w-rename = Umbenennen
    .w-remove = Entfernen
    .w-the-name-it-shows-as = Der Name, unter dem sie erscheint
    .w-save-name = Namen speichern
    .w-cancel = Abbrechen
    .w-watched-folders = Überwachte Ordner
    .w-watch-a-folder = Ordner auswählen…
    .w-add-a-face = Schriftart hinzufügen
    .w-page-palettes = Seitenfarben
    .w-palette-name = Name der Farben
    .w-paper = Papier
    .w-ink = Schrift
    .w-edit-colour = Farbe bearbeiten
    .w-new-palette = Neues Farbschema
    .w-create-and-use = Erstellen und verwenden
    .w-everyone-can-use-this-palette-only = Alle können dieses Farbschema nutzen. Nur deine Seiten ändern sich.
    .w-this-palette-name-is-already-in = Dieser Name ist bereits vergeben
    .w-choose-different-paper-and-ink-colours = Wähle unterschiedliche Farben für Papier und Schrift
    .w-scan-incomplete = Unvollständig
    .w-retry = Erneut versuchen
    .w-scan-folder = Ordner durchsuchen
    .w-auto-import-on = Auto-Import aktiv
    .w-check-access-to-this-folder-and = Prüfe den Zugriff auf diesen Ordner und seine EPUB-Dateien und versuche es erneut.
    .w-paper-ink = Papier { $page }, Tinte { $ink }
    .w-delete = { $name } löschen

d-jnthvtdd = Gefundene Bücher
    .w-project-gutenberg = Project Gutenberg
    .w-search-by-title-or-author-or = Suche nach Titel oder Autor oder entdecke kostenlose EPUBs.
    .w-couldn-t-load-books-for = Bücher für „{ $failed_query }“ konnten nicht geladen werden
    .w-try-again = Erneut versuchen
    .w-results-for = Ergebnisse für „{ $query }“
    .w-clear-results = Ergebnisse löschen
    .w-no-epubs-found = Keine EPUBs gefunden
    .w-try-a-different-title-or-author = Versuche es mit einem anderen Titel oder Autor.
    .w-in-library = In der Bibliothek
    .w-download-failed = Download fehlgeschlagen
    .w-preview = Vorschau
    .w-open-in-library = In der Bibliothek öffnen
    .w-download-and-read = Herunterladen und lesen
    .w-explore = Entdecken
    .w-mystery = Krimis
    .w-arthur-conan-doyle = Arthur Conan Doyle
    .w-love-and-society = Liebe und Gesellschaft
    .w-jane-austen = Jane Austen
    .w-adventure = Abenteuer
    .w-jules-verne = Jules Verne

d-5ogtyowa = Buchvorschau
    .w-preview = Vorschau
    .w-project-gutenberg = Project Gutenberg
    .w-library = Bibliothek
    .w-epub = EPUB
    .w-epub-2 = EPUB · { $language }
    .w-open-in-library = In der Bibliothek öffnen
    .w-try-again = Erneut versuchen
    .w-couldn-t-download-this-book = Dieses Buch konnte nicht heruntergeladen werden
    .w-check-your-connection-and-try-again = Prüfe deine Verbindung und versuche es erneut.
    .w-download-and-read = Herunterladen und lesen
    .w-subjects = Themen

d-tntic6tx = Buchseite
    .w-the-last-light-lingered-on-the = Das letzte Licht lag noch auf dem Wasser. Am anderen Ufer der Bucht gingen die ersten Lampen in den Fenstern an.
    .w-custom-colour = Eigene Farbe
    .w-reset-reading-settings = Leseeinstellungen zurücksetzen
    .w-hide-controls-while-reading = Bedienelemente beim Lesen ausblenden
    .w-animate-page-turns = Umblättern animieren
    .w-ch = Kap. { $value }
    .w-book-options = Buchoptionen
    .w-selected-passage = Ausgewählte Textstelle
    .w-previous-match = Vorheriger Treffer
    .w-next-match = Nächster Treffer
    .w-book-details = Buchdetails
    .w-title = Titel
    .w-author = Autor
    .w-subject = Thema
    .w-language = Sprache
    .w-en-de-fr = de, en, fr…
    .w-choose-a-cover = Cover wählen
    .w-remove-cover = Cover entfernen
    .w-contents = Inhalt
    .w-justified-paragraphs = Absätze im Blocksatz
    .w-reading-settings = Leseeinstellungen
    .w-bookmarks = Lesezeichen
    .w-notes = Notizen
    .w-highlight = Markieren
    .w-note = Notiz
    .w-bookmark = Lesezeichen
    .w-dismiss = Verwerfen
    .w-write-a-note-on-the-passage = Schreib eine Notiz zu dieser Stelle
    .w-save-note = Notiz speichern
    .w-previous = Zurück
    .w-page-of = Seite { $page_number } von { $pages }
    .w-page = Seite { $page_number }
    .w-page-of-2 = Seite { $page_number } von { $pages } · { $book_pct }%
    .w-chapter-of-2 = Kapitel { $value } von { $total_chapters } · { $book_pct }%
    .w-go-to-location-chapter-of = Zur Stelle springen · Kapitel { $value } von { $total_chapters } · { $book_pct }%
    .w-go-to-location = Zur Stelle springen
    .w-of-book = ≈{ $percent } % des Buches
    .w-of-book-2 = { $percent } % des Buches
    .w-go = Springen
    .w-through-chapter = { $to_int } % des Kapitels
    .w-position-in-chapter = Position im Kapitel
    .w-page-of-3 = Seite { $value } von { $target_pages }
    .w-page-in-chapter = Seite im Kapitel
    .w-start-of-chapter = Kapitelanfang
    .w-current-chapter = Aktuelles Kapitel
    .w-return-to-passage = Zurück zur Textstelle
    .w-keep-reading-here = Hier weiterlesen
    .w-next = Weiter
    .w-one-page = Eine Seite
    .w-two-pages = Zwei Seiten
    .w-scrolled = Fortlaufend
    .w-bookmark-this-page = Lesezeichen für diese Seite
    .w-reading-progress = Lesefortschritt
    .w-annotations = Anmerkungen
    .w-theme = Farbschema
    .w-layout = Layout
    .w-margins = Ränder
    .w-narrow = Schmal
    .w-medium = Mittel
    .w-wide = Breit
    .w-text-size = Textgröße
    .w-line-spacing = Zeilenabstand
    .w-font = Schriftart
    .w-all-settings = Alle Einstellungen
    .w-done = Fertig
    .w-all = Alle
    .w-no-bookmarks-yet-use-the-bookmark = Noch keine Lesezeichen. Setze auf der Seite ein Lesezeichen, um die Stelle zu speichern.
    .w-no-notes-yet-select-a-passage = Noch keine Notizen. Wähle eine Textstelle und dann „Notiz hinzufügen“.
    .w-no-highlights-yet-select-a-passage = Noch keine Markierungen. Wähle eine Textstelle und dann „Markieren“.
    .w-bookmark-2 = Lesezeichen · { $location }
    .w-note-2 = Notiz · { $location }
    .w-highlight-2 = Markierung · { $location }
    .w-annotation-options = Optionen für Anmerkungen
    .w-copy-passage = Textstelle kopieren
    .w-edit-note = Notiz bearbeiten
    .w-change-colour = Farbe ändern
    .w-highlights = Markierungen
    .w-close = Schließen
    .w-no-annotations-yet-select-a-passage = Noch keine Anmerkungen. Wähle eine Textstelle aus, um sie zu markieren oder eine Notiz zu schreiben.
    .w-paged = paged
    .w-highlight-colour = Markierungsfarbe
    .w-note-colour = Notizfarbe
    .w-already-at-the-beginning-of-the = Bereits am Anfang des Buches
    .w-mark-finished = Als gelesen markieren
    .w-mark-as-reading = Wieder als „Wird gelesen“ markieren
    .w-previous-chapter = Vorheriges Kapitel
    .w-chapter-of = Kapitel { $value } von { $total_chapters }
    .w-go-to-end = Zum Ende
    .w-already-at-the-end-of-the = Das Ende des Buchs ist erreicht
    .w-next-chapter = Nächstes Kapitel
    .w-chapter = Kapitel { $value }
    .w-comment = Kommentieren
    .w-delete = Löschen
    .w-write-a-comment = Schreib einen Kommentar
    .w-add-note = Notiz hinzufügen
    .w-edit-comment = Kommentar bearbeiten
    .w-edit-your-comment = Bearbeite deinen Kommentar
    .w-save-comment = Kommentar speichern
    .w-updated-while-you-were-writing = Während des Schreibens aktualisiert
    .w-copy-draft = Entwurf kopieren
    .w-use-latest-version = Neueste Version übernehmen
    .w-annotation-removed = Anmerkung entfernt
    .w-this-passage-is-no-longer-saved = Diese Stelle ist nicht mehr gespeichert.
    .w-copy-comment = Kommentar kopieren
    .w-comment-options = Kommentaroptionen
    .w-send-comment = Kommentar senden
    .w-favorite = Favorit
    .w-return-to-my-shelf = Zurück in mein Regal
    .w-move-to-my-archive = In mein Archiv verschieben
    .w-collections = Sammlungen…
    .w-collections-2 = Sammlungen
    .w-these-books-are-no-longer-in = Diese Bücher sind nicht mehr in der Bibliothek
    .w-selected = { $len } ausgewählt
    .w-new-collection = Neue Sammlung
    .w-a-collection-with-this-name-already = Eine Sammlung mit diesem Namen gibt es bereits
    .w-of-selected-books = { $total } von { $len } ausgewählten Büchern
    .w-cancel = Abbrechen
    .w-copy = Kopieren
    .w-finished = Beendet
    .w-save = Speichern

d-uxr7ymrf = Kapitelseite
    .w-ch = Kap. { $value }
    .w-previous-match = Vorheriger Treffer
    .w-next-match = Nächster Treffer
    .w-open-book = Buch öffnen
    .w-return-to-passage = Zurück zur Textstelle
    .w-read-in = In { $title } lesen
    .w-continuous = fortlaufend

d-qzus6seo = Markierungsseite
    .w-a-bookmark = Ein Lesezeichen
    .w-chapter = Kapitel { $value }
    .w-show-it-in = In { $title } zeigen

d-hjpohooo = Buchzeile
    .w-favorite = Favorit

d-y5u3sdgx = Regalzeile
    .w-unfavorite = Favorit entfernen
    .w-favorite = Favorit
    .w-restore = Wiederherstellen
    .w-archive = Archivieren

d-4dzykgkv = Markierungszeile
    .w-chapter = Kapitel { $value }

d-so-tilo-ebook-keywords = buch, bücher, ebook, ebooks, epub, lesen, leser, roman, bibliothek, markierungen, anmerkungen

d-m5vjvjxn = Beendet
    .doc = Ob die Person das Buch beendet hat: was das Regal auslässt, wenn es beendete Bücher verbirgt.

d-rmk5y2dl = Sortieren nach
    .doc = Wie das Regal seine Bücher ordnet: `title`, `author` oder `added`, zuletzt hinzugefügte zuerst.

d-iw7jv3y3 = Beendete ausblenden
    .doc = Ob das Regal die Bücher auslässt, die eine Person beendet hat.

d-qj5mcwoj = Markierungsfarbe wählen
    .doc = Wendet die gewählte Farbe auf die Textstelle und ihre Kommentare an.
    .did = änderte eine Markierungsfarbe
    .w-choose-a-highlighter = Wähle eine Markierungsfarbe

d-qj5mcwoj-m = Markierung

d-qj5mcwoj-index = Index

d-nvitdnuw = Notiz hinzufügen~present

d-w3g36vsb = Kommentieren~present

d-5cgwwjpd = Markierungsfarbe wählen~present

d-qazz5dbn = Regalreihenfolge setzen
    .doc = Ordnet das Regal nach Titel, nach Autor oder nach den zuletzt hinzugefügten Büchern.
    .did = sortierte das Regal
    .w-a-shelf-is-sorted-by-title = Ein Regal wird nach Titel, Autor oder Hinzufügen sortiert

d-qazz5dbn-order = Reihenfolge

d-i7tvedeq = Regalansicht ändern
    .doc = Wechsle zwischen Liste und Buchcovern. Deine bevorzugte Covergröße bleibt erhalten.
    .did = Regalansicht geändert

d-i7tvedeq-listed = Als Liste anzeigen

d-ccddijcd = Covergröße wählen
    .doc = Wenn du eine Covergröße wählst, werden die Buchcover wieder angezeigt.
    .did = Covergröße geändert

d-ccddijcd-large = Große Buchcover

d-7c3mgmnh = Beendete ausblenden setzen
    .doc = Lässt die Bücher, die eine Person beendet hat, aus dem Regal, oder zeigt sie wieder.
    .did = änderte, ob beendete Bücher erscheinen

d-7c3mgmnh-hidden = Verborgen

d-4wmsw3oj = Beendet setzen
    .doc = Markiert `b` als beendet für die lesende Person oder beginnt es neu.
    .did = änderte, ob ein Buch beendet ist

d-4wmsw3oj-finished = Beendet

d-jibepfhs = Farbe ändern~present

d-obe5wyyn = Markierung löschen~present

d-rhst3sds = Anmerkung bearbeiten
    .doc = Ergänzt eine Markierung um eine Notiz oder bearbeitet eine eigene Notiz oder einen eigenen Kommentar.
    .w-choose-a-highlight-note-or-comment = Wähle eine Markierung, eine Notiz oder einen Kommentar in diesem Buch
    .w-only-the-author-can-edit-this = Nur die verfassende Person kann diese Anmerkung bearbeiten
    .w-write-something-first = Schreib zuerst etwas
    .w-this-annotation-has-changed-check-the = Diese Anmerkung wurde geändert. Prüfe vor dem Speichern die neueste Version.

d-rhst3sds-original = Original

d-rhst3sds-m = M

d-rhst3sds-text = Text

d-t53zqwaz = Die Passage kopieren
    .doc = Kopiert eine Passage, sodass sie überall eingefügt werden kann: was das Kopieren einer Auswahl tut.

d-t53zqwaz-text = Text

d-om3e7iv4 = Regalreihenfolge setzen~present

d-7n672gfq = Notiztext bearbeiten~present

# Schriftarten und Buchdetails
d-6xfhtrzr = Schriftart
    .doc = Eine Schriftart, in der die Seite gesetzt werden kann: eine Familie, die dieses Gerät hat, der Name, den eine Person ihr gegeben hat, wie groß sie neben den anderen liest, und ob sie in der Auswahl des Lesers erscheint.
    .noun = { $count ->
        [one] Schriftart
       *[other] Schriftarten
    }

d-jlawoyck = Familie
    .doc = Die Familie, in der die Schriftart gesetzt ist: `serif`, `mono`, eine Familie, die das Toolkit mitbringt, oder eine, die das Gerät hat.

d-w2n5kzdl = Name
    .doc = Der Name, den eine Person ihr gegeben hat; leer, solange sie heißt wie ihre Familie.

d-6pky4ug3 = Größe
    .doc = Die Textgröße, in der diese Schriftart liest, als Vielfaches der Seite, zwischen 0,7 und 1,4.

d-qxdff5v3 = Sichtbar
    .doc = Ob sie in der Schriftartenauswahl des Lesers erscheint.

d-7bsrqnib = Mitgeliefert
    .doc = Eine Schriftart, die der Leser mitbringt: die Einstellungen behalten sie und bieten keinen Weg, sie zu entfernen.

d-obt3nk5o = Schriftarten
    .doc = Die Schriftarten, in denen die Seite gesetzt werden kann: die, die der Leser mitbringt, und die Familien, die eine Person von diesem Gerät hinzugefügt hat.

d-23vpvbzy = Titel setzen
    .doc = Gibt `b` den Titel, unter dem eine Person es liest.
    .did = benannte ein Buch um
    .w-a-book-has-a-title = Ein Buch hat einen Titel

d-23vpvbzy-title = Titel

d-3cfv74w3 = Autor setzen
    .doc = Gibt `b` seinen Autor, oder lässt es ohne einen.
    .did = änderte den Autor eines Buchs

d-3cfv74w3-author = Autor

d-kg76tk4c = Thema setzen
    .doc = Gibt `b` die Themenzeile, die seine Karte und seine Regalfilter sagen.
    .did = änderte das Thema eines Buchs

d-kg76tk4c-subject = Thema

d-syhb3w3r = Sprache setzen
    .doc = Setzt die Sprache, in der `b` gesetzt ist, für seine Silbentrennung.
    .did = änderte die Sprache eines Buchs
    .w-a-book-is-set-in-a = Ein Buch ist in einer Sprache gesetzt

d-syhb3w3r-language = Sprache

d-np45fqzx = Cover setzen
    .doc = Legt `picture` als Cover auf `b`.
    .did = änderte das Cover eines Buchs

d-np45fqzx-picture = Bild

d-bxv72zcx = Buchdetails speichern
    .doc = Speichert die bearbeiteten Buchdetails in einem Schritt.
    .did = bearbeitete Buchdetails

d-bxv72zcx-title = Titel

d-bxv72zcx-author = Autor

d-bxv72zcx-subject = Thema

d-bxv72zcx-language = Sprache

d-bxv72zcx-picture = Bild

d-bxv72zcx-remove = Cover entfernen

d-6lnp7mta = Cover entfernen
    .doc = Nimmt ein Cover von `b`, damit seine Karte die eigene Kunst des Buchs zeichnet.
    .did = nahm das Cover eines Buchs ab

d-v5w4tpa7 = Schriftart hinzufügen
    .doc = Fügt die Familie `family`, die dieses Gerät hat, den Schriftarten des Lesers hinzu.
    .did = fügte eine Schriftart hinzu
    .w-a-face-has-a-family = Eine Schriftart hat eine Familie

d-v5w4tpa7-family = Familie

d-xkw5f5wc = Schriftart umbenennen
    .doc = Gibt der Schriftart `f` den Namen, unter dem eine Person sie liest; leer heißt sie wie ihre Familie.
    .did = benannte eine Schriftart um

d-xkw5f5wc-f = Schriftart
d-xkw5f5wc-name = Name

d-6l7hpiw4 = Schriftgröße setzen
    .doc = Setzt, wie groß die Schriftart `f` neben den anderen liest.
    .did = änderte die Größe einer Schriftart

d-6l7hpiw4-f = Schriftart
d-6l7hpiw4-size = Größe

d-5e53kwxp = Sichtbarkeit einer Schriftart setzen
    .doc = Sagt, ob die Schriftart `f` in der Auswahl des Lesers erscheint.
    .did = änderte, ob eine Schriftart erscheint

d-5e53kwxp-f = Schriftart
d-5e53kwxp-shown = Sichtbar

d-rvd4667o = Schriftart entfernen
    .doc = Nimmt eine eigene Schriftart der Person aus der Auswahl des Lesers.
    .did = entfernte eine Schriftart
    .w-the-reader-s-own-faces-stay = Die eigenen Schriftarten des Lesers bleiben

d-rvd4667o-f = Schriftart

d-vyxg67tn = Titel setzen
d-64m3byry = Sprache setzen
d-ujf5rwrf = Schriftart hinzufügen
d-o5nk6k7i = Schriftart entfernen

d-tqm7ii7z = Seitenränder
    .doc = Breite der Seitenränder: `narrow`, `medium` oder `wide`.

d-ronvjhop = Leselayout
    .doc = Standard-Leselayout: `paged`, `two_up` oder `continuous`.

d-glvlmx3v = Seitenränder setzen
    .doc = Setzt die Breite der Seitenränder: `narrow`, `medium` oder `wide`.
    .did = änderte die Seitenränder
    .w-margins-are-narrow-medium-or-wide = Seitenränder sind schmal, mittel oder breit

d-glvlmx3v-margin = Seitenränder

d-n5pr4yuh = Seitenränder nach Index setzen
    .doc = Setzt die Breite der Seitenränder per Auswahlindex (0 = schmal, 1 = mittel, 2 = breit).
    .did = änderte die Seitenränder

d-n5pr4yuh-index = Index

d-vtwwj6hs = Leselayout setzen
    .doc = Setzt das Leselayout: `paged` (eine Seite), `two_up` (zwei Spalten) oder `continuous` (fortlaufend).
    .did = änderte das Leselayout
    .w-reading-layout-is-paged-two-up = Das Leselayout ist eine Seite, zwei Seiten oder fortlaufend

d-vtwwj6hs-mode = Modus

d-mdv7i2qx = Leselayout nach Index setzen
    .doc = Setzt das Leselayout per Auswahlindex (0 = eine Seite, 1 = zwei Seiten, 2 = fortlaufend).
    .did = änderte das Leselayout

d-mdv7i2qx-index = Index

d-7eewzssh = Seitenränder setzen~present
d-q33bgrfq = Leselayout setzen~present

d-7bcvumwe = Favoriten

d-4sdasjae = Gruppen

d-defhqkyd-filter-catalogue_urls = Katalogadressen

d-defhqkyd-filter-favorites = Favoriten

d-defhqkyd-filter-groups = Gruppen

d-ks4nh5bo = Sammlungen

d-6bh3e4qf = Buchsammlung
    .doc = Eine gemeinsame Sammlung behält beim Umbenennen ihre Identität.
    .noun = { $count ->
        [one] Buchsammlung
       *[other] Buchsammlungen
    }

d-q47uflqz = Name

d-zekt47vz = Favoritenstatus ändern
    .did = Favoriten geändert

d-gn5krovl = Neue Sammlung
    .doc = Erstelle eine gemeinsame Sammlung und wähle anschließend Bücher aus.
    .did = Sammlung erstellt
    .w-a-collection-needs-a-name = Eine Sammlung braucht einen Namen
    .w-a-collection-with-this-name-already = Eine Sammlung mit diesem Namen gibt es bereits

d-gn5krovl-name = Name

d-z5xoivcb = Buch zur Sammlung hinzufügen
    .did = Buch zu einer Sammlung hinzugefügt

d-z5xoivcb-name = Name

d-xqhx3o2o = Sammlungszugehörigkeit festlegen
    .did = Sammlungen des Buches geändert

d-xqhx3o2o-collection = Sammlung

d-xqhx3o2o-included = Enthalten

d-x53svqmy = Sammlung umbenennen
    .did = Sammlung umbenannt
    .w-a-collection-needs-a-name = Eine Sammlung braucht einen Namen
    .w-a-collection-with-this-name-already = Eine Sammlung mit diesem Namen gibt es bereits

d-x53svqmy-name = Name

d-mzc5k34c = Sammlung umbenennen

d-rye3jtgy = Sammlungszugehörigkeit ändern
    .did = Sammlungen des Buches geändert

d-rye3jtgy-g = Sammlung

d-vg7xy6wb = Sammlung löschen und Bücher behalten
    .did = Sammlung gelöscht

d-4bitqw7j = Neue Sammlung

d-grkbewmw = Bücher zur Sammlung hinzufügen
d-ydm5cvo3 = Seiten
    .doc = Seitenzahl des zuletzt gesetzten Kapitels, bei fortlaufendem Text null.
d-kfdvrrjc-filter-pages = Seiten
d-dmaitjdg = Umblättern animieren
d-rly3b3o6 = Automatisch ausblenden
d-srrcatfl-filter-animate_turns = Umblättern animieren
d-srrcatfl-filter-auto_hide = Automatisch ausblenden
d-sxkenjxv = Kapitel gesetzt
    .doc = Ein angezeigtes Kapitel zählt schon vor dem ersten Umblättern als begonnen.
d-sxkenjxv-chapter = Kapitel
d-sxkenjxv-paged = Seitenweise
d-sxkenjxv-count = Anzahl
d-yrgbxb2j = Umblättern animieren
    .did = hat die Animation beim Umblättern geändert
d-yrgbxb2j-on = Ein
d-25ygdlbj = Bedienelemente ausblenden
    .did = hat das Ausblenden der Bedienelemente geändert
d-25ygdlbj-on = Ein
d-li56xpom = Importiert am
d-defhqkyd-filter-imported_at = Importiert am
d-6prk22ew = Zeichen
    .doc = Erstes sichtbares Zeichen im Absatz.
d-mkjhccdn = Zuletzt gelesen
d-kfdvrrjc-filter-character = Zeichen
d-kfdvrrjc-filter-last_read = Zuletzt gelesen
d-fkr6oqyy = Lesestatus wechseln
    .did = änderte den Lesestatus eines Buchs

d-ybps4msq = Als ungelesen markieren
    .did = hat ein Buch als ungelesen markiert
    .doc = Setzt nur die eigene Leseposition zurück.

d-qtxdkyda = Seitenpalette auswählen
    .did = Seitenpalette ausgewählt

d-qtxdkyda-names = Namen

d-qtxdkyda-index = Index


d-d7ddyfte = Favoriten ändern
    .doc = Ändert die ausgewählten Bücher gemeinsam.
    .did = Favoriten geändert

d-d7ddyfte-books = Bücher

d-d7ddyfte-favorite = Favorit

d-ciucnem3 = Bücher als gelesen markieren
    .did = Bücher als gelesen markiert

d-ciucnem3-books = Bücher

d-idcvahwd = Bücher als ungelesen markieren
    .did = Bücher als ungelesen markiert

d-idcvahwd-books = Bücher

d-v7yxwkhx = Sammlung bearbeiten
    .did = Sammlung geändert

d-v7yxwkhx-books = Bücher

d-v7yxwkhx-g = Sammlung

d-v7yxwkhx-included = Enthalten

d-ch3r7u6k = Bücher zur Sammlung hinzufügen
    .did = Bücher zur Sammlung hinzugefügt
    .w-a-collection-needs-a-name = Eine Sammlung braucht einen Namen

d-ch3r7u6k-books = Bücher

d-ch3r7u6k-name = Name

d-x7v35g5k = Bücher aus gemeinsamer Bibliothek entfernen
    .did = Bücher entfernt

d-x7v35g5k-books = Bücher

d-vdiihzqf = Bücher organisieren
    .doc = Ändert nur die ausgewählten Sammlungen und lässt alle anderen unverändert.
    .did = Bücher organisiert
    .w-these-books-are-no-longer-in = Diese Bücher sind nicht mehr in der Bibliothek

d-vdiihzqf-books = Bücher

d-vdiihzqf-added = Hinzugefügt

d-vdiihzqf-removed = Entfernt

d-vdiihzqf-name = Name

d-22eak6oe = Bücher organisieren~present

d-ac7lk32t = Archiviert von

d-defhqkyd-filter-archived_by = Archiviert von

d-56ckjfuj = Bücher archivieren
    .did = Archiv aktualisiert
    .w-archived-books = { $count } Bücher archiviert
    .w-restored-books = { $count } Bücher wiederhergestellt
    .w-archived = „{ $title }“ archiviert
    .w-restored = „{ $title }“ wiederhergestellt

d-56ckjfuj-books = Bücher

d-56ckjfuj-archive = Archivieren

d-r6kwyjmu = Persönliche Textgröße

d-r4l4dcc5 = Persönlicher Zeilenabstand

d-kh226dfb = Persönliche Schriftart

d-skgx5h24 = Persönlicher Blocksatz

d-kt2erag3 = Persönliche Umblätteranimation

d-y47sodfa = Automatisches Ausblenden beim Lesen

d-uwkj7elt = Persönliche Seitenränder

d-pfzy2lew = Persönliche Leseansicht

d-cg5x3s3y = Persönliches Farbschema

d-gdeouqhr = Persönliche Sortierung

d-7pb2g7h5 = Gelesene Bücher für mich ausblenden

d-auattukw = Persönliche Listenansicht

d-saqlxg4y = Große Buchcover für mich

d-adilpm6n = Leseeinstellungen zurücksetzen
    .did = Leseeinstellungen zurückgesetzt

d-scfc5725 = Farbschema erstellen
    .did = Farbschema erstellt

d-scfc5725-name = Name

d-scfc5725-paper = Papier

d-scfc5725-ink = Schrift

d-qw36s3np = Persönliche Schriftgröße

d-qmryggoz = Schrift in meiner Auswahl anzeigen

d-hl4wbge4 = Bücherregal
    .w-all-books = Alle Bücher
    .w-reading = In Arbeit
    .w-unread = Ungelesen
    .w-favorites = Favoriten
    .w-finished = Beendet
    .w-my-archive = Mein Archiv
    .w-no-books-here = Hier sind keine Bücher
