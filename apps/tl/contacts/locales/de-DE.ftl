# Kontakte auf Deutsch. Keys sind die stabilen ids der Deklarationen (app.ids); die Wörter der Quelle stehen in den Quellen des Pakets.

d-so-tilo-contacts = Kontakte

d-g4vf2are = Eintrag
    .doc = Eine Möglichkeit, jemanden zu erreichen, und was sie ist: eine Telefonnummer, die die private ist, ein Postfach, das das der Arbeit ist.
    .noun = { $count ->
        [one] Eintrag
       *[other] Einträge
    }

d-fzyd2a52 = Bezeichnung
    .doc = Was für eine Nummer oder Adresse es ist: privat, Arbeit, mobil.

d-b4cilqkx = Wert

d-cxjt3f6x = Adresse
    .doc = Wohin die Post einer Person geht, so geschrieben, wie Post hier adressiert wird.
    .noun = { $count ->
        [one] Adresse
       *[other] Adressen
    }

d-5iipld72 = Bezeichnung
    .doc = Was für ein Ort es ist: privat, Arbeit.

d-zpxsouby = Straße

d-txsphfy2 = Stadt

d-g55zwvsh = Region

d-xuayok2l = Postleitzahl

d-xlbwdlve = Land

d-w5adcbsy = Kontakt
    .doc = Jemand, mit dem der Arbeitsbereich in Verbindung bleibt.
    .noun = { $count ->
        [one] Kontakt
       *[other] Kontakte
    }
    .untitled = Noch kein Name

d-zut4kvim = Name

d-rfhxkccf = Wo sie arbeiten
    .doc = Wo sie arbeiten.

d-7wq5grnt = Rolle
    .doc = Was sie dort tun.

d-dg7b4wfh = Website

d-fc62qk5v = Geburtstag
    .doc = Der Tag ihrer Geburt; das Jahr kann ihr Geburtsjahr sein oder fehlen.

d-4lfazbdq = Notizen
    .doc = Alles, was über sie festzuhalten lohnt.

d-lurugxra = Telefonnummern

d-hfbs4gxe = E-Mail-Adressen

d-orxuftuv = Adressen

d-vea52w55 = Gruppen
    .doc = Die Gruppen, in denen sie sind, nach Namen: eine Gruppe besteht, solange ihr Name bei jemandem steht.

d-ur3qshor = Favorit

d-kvhikhu4 = Foto
    .doc = Ihr Bild, nach dem Ort seiner Bytes: eine `data:`-Adresse, die ein Foto in einer vCard trug, oder eine Inhaltsadresse, die jemand hier hinterlegt hat.

d-szrijd7k = Person
    .doc = Die id der Person, die das Verzeichnis des Arbeitsbereichs für diese Karte hält, sobald sie mit den Apps geteilt ist; leer bis dahin und nachdem sie nicht mehr geteilt wird.

d-w5adcbsy-filter-favorites = Favoriten

d-w5adcbsy-filter-groups = Gruppen

d-qeo6ddcm = Gruppe
    .doc = Eine Gruppe, die das Buch als Ort anbietet: die Menschen darin, über ein gemeinsames Wort versammelt.
    .noun = { $count ->
        [one] Gruppe
       *[other] Gruppen
    }

d-jn6l7z6v = Name

d-etcwj7o5 = Adressbuch
    .doc = Das Adressbuch des Arbeitsbereichs.
    .noun = { $count ->
        [one] Adressbuch
       *[other] Adressbücher
    }

d-qfj7l6eu = Kontakte

d-uyyz5pg2 = Gruppen

d-glpbyz4c = Feld fürs Zusammenführen
    .doc = Was ein Zusammenführen von der Karte nehmen darf, die geht: die Werte, von denen jede Karte einen hat.

d-ftc5rtae = Ihr Name

d-44vcd3nc = Wo sie arbeiten

d-flwktecf = Was sie dort tun

d-foct2e7s = Ihre Website

d-feye5m7e = Der Tag ihrer Geburt

d-5m5rhfwk = Was über sie geschrieben ist

d-smciqs6j = Neuer Kontakt
    .doc = Ein neuer Kontakt, benannt nach dem, was dort getippt wurde, wo er entstand; der Eintrag eines Buchs gibt den Namen, den er bekommt, damit nichts „Noch kein Name“ bleibt, wenn jemand einen getippt hat.
    .did = hat einen Kontakt hinzugefügt

d-smciqs6j-name = Name

d-zwp7xkyi = Umbenennen
    .doc = Benennt einen Kontakt um.
    .did = hat einen Kontakt umbenannt
    .w-name-the-contact = Kontakt benennen

d-zwp7xkyi-name = Name

d-kp6evyhz = Zu Favoriten hinzufügen
    .doc = Setzt einen Kontakt zu den Favoriten oder nimmt ihn heraus.

d-kp6evyhz-on = An

d-2ctxgtyd = Telefonnummer hinzufügen
    .doc = Gibt einem Kontakt eine Telefonnummer, als Nummer `number` und Art `label`, wo der Aufrufer sie schon kennt.
    .did = hat die Telefonnummer { $number } hinzugefügt

d-2ctxgtyd-number = Nummer

d-2ctxgtyd-label = Bezeichnung

d-spe2pxo4 = Telefonnummer entfernen
    .doc = Nimmt eine der Telefonnummern eines Kontakts weg.

d-spe2pxo4-phone = Telefon

d-ts6f5mgs = E-Mail-Adresse hinzufügen
    .doc = Gibt einem Kontakt ein Postfach, als `address` und Art `label`, wo der Aufrufer sie schon kennt.
    .did = hat die E-Mail-Adresse { $address } hinzugefügt

d-ts6f5mgs-address = Adresse

d-ts6f5mgs-label = Bezeichnung

d-infpb6bb = E-Mail-Adresse entfernen
    .doc = Nimmt eines der Postfächer eines Kontakts weg.

d-infpb6bb-mail = E-Mail

d-qgoswgkz = Adresse hinzufügen
    .doc = Gibt einem Kontakt eine Postadresse zum Ausfüllen.
    .did = hat eine Adresse hinzugefügt

d-xr3q4wsk = Adresse entfernen
    .doc = Nimmt eine der Adressen eines Kontakts weg.

d-xr3q4wsk-address = Adresse

d-pa7wwp6r = Zu Gruppe hinzufügen
    .doc = Setzt einen Kontakt in eine Gruppe und macht die Gruppe zum Ort des Buchs, wenn sie neu ist: dieselbe Gruppe, wie sie auch geschrieben wird, damit „Arbeit“ und „arbeit“ ein Ort sind.
    .w-a-group-needs-a-name = Eine Gruppe braucht einen Namen

d-pa7wwp6r-c = C

d-pa7wwp6r-name = Name

d-qafligvf = Aus Gruppe entfernen
    .doc = Nimmt einen Kontakt aus einer Gruppe.

d-qafligvf-name = Name

d-vi6ajqma = Neue Gruppe
    .doc = Beginnt eine Gruppe, die das Buch als Ort anbietet, noch mit niemandem darin.
    .w-a-group-needs-a-name = Eine Gruppe braucht einen Namen

d-vi6ajqma-name = Name

d-ivtvy7sy = Löschen
    .doc = Löscht einen Kontakt aus dem Buch und mit ihm die Person, die die Apps des Arbeitsbereichs von ihm kennen, wo das Fenster das Verzeichnis übergibt: womit Mail, Kalender und Nachrichten ihn erreichen, geht mit.
    .did = hat einen Kontakt gelöscht

d-ivtvy7sy-c = C

d-ivtvy7sy-directory = Verzeichnis

d-76ulubho-directory = Verzeichnis

d-76ulubho = Kontakte zusammenführen
    .doc = Führt die Karte, die geht, in die, die bleibt: jede Nummer, jedes Postfach, jede Adresse und jede Gruppe beider sind die Karte, die bleibt, die Felder aus `take` kommen von der Karte, die geht, und die Karte, die geht, wird gelöscht.
    .did = hat ein Duplikat zusammengeführt
    .w-a-contact-cannot-be-merged-into = Ein Kontakt kann nicht in sich selbst zusammengeführt werden

d-76ulubho-keep = Bleibt

d-76ulubho-goes = Geht

d-76ulubho-take = Nimm

d-4jncxnhw = Als vCard exportieren
    .export = vCard
    .doc = Ein Kontakt als Datei: seine Karte, nach ihm benannt.

d-4jncxnhw-version = Format

d-5ceccmwk = Alle als vCard exportieren
    .export = vCard 4.0
    .doc = Jeder Kontakt als eine vCard-Datei, die ein anderes Adressbuch ganz liest.

d-5ceccmwk-version = Format

d-mcisoxmg = Alle als vCard 3.0 exportieren
    .export = vCard 3.0
    .doc = Jeder Kontakt als eine vCard-3.0-Datei, die ein Adressbuch öffnet, das keine 4.0-Karte liest.

d-jxsjnwj2 = vCards importieren
    .doc = Importiert die vCards einer Datei, die eine Person mit dem Buch geöffnet hat: was das System ausführt, wenn hier eine Kartei-Datei geöffnet wird. Der Import ist der eigene Auftrag des Buchs, er läuft also weiter, was das Fenster auch tut.

d-jxsjnwj2-file = Datei

d-btp4fqga = vCards jetzt importieren
    .doc = Importiert die Kontakte, die eine vCard-Datei enthält, als den eigenen Auftrag des Buchs: die Karten kommen in Ladungen, auch ohne offenes Fenster, sodass ein Import, den ein Agent startet, bis zum Ende läuft, und der Bericht bleibt am Buch, sobald die letzte Ladung lief. Antwortet den Pfad des Auftrags, der sagt, wie weit er ist, und ihn bis zum Ende begleitet.
    .did = hat den Import von Kontakten gestartet

d-btp4fqga-file = Datei

d-lcnj23sa = Kontakte hinzufügen
    .doc = Die Karten `cards`, die Worte einer vCard-Datei, als Kontakte dieses Buchs und was aus jeder wurde: was ein Import, ein Agent oder ein Skript einem Buch in einem Aufruf übergibt.
    .did = fügte Kontakte hinzu

d-lcnj23sa-cards = Karten

d-l64bjt6g = Eine Karte einer vCard hinzufügen
    .doc = Der Kontakt, den eine vCard-Karte nennt, im Buch angelegt, oder keiner für eine Karte, die niemanden nennt.
    .did = hat eine Karte hinzugefügt

d-l64bjt6g-card = Karte

d-xdqrpoil = Den Kontakt für eine Adresse finden
    .doc = Der Kontakt, den das Buch für `address` hält, als Aktion: wonach eine Person, ein Agent oder eine andere App fragt, bevor sie dorthin schreibt.

d-xdqrpoil-address = Adresse

d-jz6v4veg = Konto verknüpfen
    .doc = Bindet `account` von `service` an die Person: das `confirm-endpoint` des Verzeichnisses, oder `confirm-account`, wo der Dienst einen Kontobereich nennt.
    .did = hat ein Konto verknüpft
    .w-a-service-names-the-account-s = Ein Dienst nennt die Art des Kontos
    .w-an-account-address-or-identifier-is = Eine Kontoadresse oder Kennung ist nötig

d-jz6v4veg-d = V

d-jz6v4veg-person = Person

d-jz6v4veg-service = Dienst

d-jz6v4veg-scope = Bereich

d-jz6v4veg-account = Konto

d-o2qwok2w = Verknüpfung ändern
    .doc = Ändert das Konto, das eine Verknüpfung nennt, nach der Regel des Verzeichnisses, dass eine geänderte Adresse geprüft werden muss, bevor etwas dorthin geht.
    .did = hat eine Verknüpfung geändert
    .w-an-account-address-or-identifier-is = Eine Kontoadresse oder Kennung ist nötig

d-o2qwok2w-d = V

d-o2qwok2w-person = Person

d-o2qwok2w-endpoint = Endpunkt

d-o2qwok2w-service = Dienst

d-o2qwok2w-scope = Bereich

d-o2qwok2w-account = Konto

d-rlngk4rk = Verknüpfung entfernen
    .doc = Nimmt eine Verknüpfung weg: Nachrichten von diesem Konto erreichen diesen Kontakt nicht mehr, und was schon angekommen ist, bleibt.
    .did = hat eine Verknüpfung entfernt

d-rlngk4rk-d = V

d-rlngk4rk-person = Person

d-rlngk4rk-endpoint = Endpunkt

d-nhasu5my = Diese Karte teilen
    .doc = Teilt diese Karte mit den Apps des Arbeitsbereichs, unter der Person, die sie ist: den Namen, die Nummern und die Postfächer, die eine andere App von einem Kontakt liest, bevor sie dorthin schreibt.
    .did = hat eine Karte geteilt

d-nhasu5my-d = V

d-nhasu5my-person = Person

d-nhasu5my-c = C

d-4oatdkw2 = Diese Karte teilen
    .doc = Teilt eine Karte, die die Apps des Arbeitsbereichs noch nicht kennen: eine eigene Person wird für sie angelegt, damit Mail, Kalender und Nachrichten sie nennen und über ihre Nummern und Postfächer finden können.
    .did = hat eine Karte geteilt

d-4oatdkw2-d = T

d-4oatdkw2-c = C

d-kqf6yzpo = Diese Karte nicht mehr teilen
    .doc = Nimmt den Kontakt aus dem Verzeichnis und lässt seine Karte im Buch: was die Apps von ihm lesen, nennt ihn nicht mehr, und die Karte ist keine Person des Verzeichnisses mehr, bis sie erneut geteilt wird.
    .did = hat eine Karte nicht mehr geteilt

d-kqf6yzpo-d = V

d-kqf6yzpo-c = C

d-kqf6yzpo-person = Person

d-ts4v4mxm = Favorit~present

d-oqpua326 = Gruppe~present

d-dysygpdo = Neue Gruppe~present

d-qwoobxzv = Zusammenführen in~present

d-6o6vmpkz = Adressbuchfenster
    .w-to-review = Zur Prüfung
    .w-dismiss = Schließen
    .w-importing = { $filename } wird importiert
    .w-cards = { $cards } Karten
    .w-sort = Sortieren
    .w-by-name = Nach Name
    .w-by-organization = Nach Organisation
    .w-contacts = Kontakte
    .w-all-contacts = Alle Kontakte
    .w-file = Datei
    .w-import-vcards = vCards importieren…
    .w-contact-name = Name des Kontakts
    .w-no-contacts-yet = Noch keine Kontakte
    .w-type-a-name-below-or-import = Gib unten einen Namen ein oder importiere eine vCard.
    .w-nobody-here = Niemand hier
    .w-other = Sonstige

d-dfmc6gmk = Kontaktzeile
    .w-favorite = Favorit
    .w-call = Anrufen
    .w-text = Nachricht
    .w-write = Schreiben

d-nhhj3wnt = Kontaktseite

d-z4nzsmh2 = Kontaktseite
    .w-name = Name
    .w-favorite = Favorit
    .w-done = Fertig
    .w-edit = Bearbeiten
    .w-call = Anrufen
    .w-text = Nachricht
    .w-write = Schreiben

d-k6q2b6fa = Profil
    .w-phone-number = Telefonnummer
    .w-call = Anrufen
    .w-text = Nachricht
    .w-email = E-Mail
    .w-website = Website
    .w-addresses = Adressen
    .w-birthday = Geburtstag
    .w-groups = Gruppen
    .w-notes = Notizen
    .w-possibly-the-same-person = Möglicherweise dieselbe Person

d-27v2ohih = Kontaktfelder
    .w-organization = Organisation
    .w-enter-organization = Organisation eingeben
    .w-job-title = Position
    .w-enter-job-title = Berufsbezeichnung eingeben
    .w-website = Website
    .w-https = https://
    .w-open = Öffnen
    .w-birthday = Geburtstag
    .w-the-year = Das Jahr
    .w-part-of-it = Gehört dazu
    .w-left-out = Ohne Jahr
    .w-phones = Telefonnummern
    .w-email = E-Mail
    .w-addresses = Adressen
    .w-groups = Gruppen
    .w-connected-accounts = Verknüpfte Konten
    .w-possibly-the-same-person = Möglicherweise dieselbe Person
    .w-notes = Notizen
    .w-anything-worth-remembering-about-them = Alles, was über sie festzuhalten lohnt
    .w-delete-this-contact = Diesen Kontakt löschen

d-6ltzv265 = Telefonnummern
    .w-no-numbers-yet = Noch keine Nummern.
    .w-home = Zuhause
    .w-phone-number = Telefonnummer
    .w-remove-phone = Telefonnummer entfernen
    .w-add-phone = Telefonnummer hinzufügen
    .w-call = Anrufen
    .w-text = Nachricht
    .w-nothing-to-dial-in-this-number = In dieser Nummer gibt es nichts zu wählen

d-qkxolihp = E-Mail-Adressen
    .w-write = Schreiben
    .w-not-an-address-a-message-can = Keine Adresse, an die eine Nachricht gehen kann
    .w-no-mailboxes-yet = Noch keine Postfächer.
    .w-work = Geschäftlich
    .w-email-address = E-Mail-Adresse
    .w-remove-email = E-Mail-Adresse entfernen
    .w-add-email = E-Mail-Adresse hinzufügen

d-5dnmy6vv = Adressen
    .w-no-addresses-yet = Noch keine Adressen.
    .w-home = Zuhause
    .w-street = Straße
    .w-remove-address = Adresse entfernen
    .w-city = Stadt
    .w-region = Region
    .w-postal-code = Postleitzahl
    .w-country = Land
    .w-add-address = Adresse hinzufügen

d-znqezbnm = Duplikate
    .w-merge-into-this-card = In diese Karte zusammenführen
    .w-they-share = Sie teilen { $shared_with }.
    .w-select-all = Alle auswählen
    .w-select-none = Keine auswählen
    .w-take-their-name = Namen übernehmen
    .w-take-their-organization = Organisation übernehmen
    .w-take-their-job-title = Position übernehmen
    .w-take-their-website = Website übernehmen
    .w-take-their-birthday = Geburtstag übernehmen
    .w-take-their-notes = Notizen übernehmen
    .w-name = Name
    .w-organization = Organisation
    .w-job-title = Position
    .w-website = Website
    .w-birthday = Geburtstag
    .w-notes = Notizen
    .w-phone-numbers = Telefonnummern
    .w-email-addresses = E-Mail-Adressen
    .w-groups = Gruppen
    .w-this-card = Diese Karte
    .w-the-other-card = Die andere Karte

d-425344oj = Gruppen
    .w-not-in-a-group = In keiner Gruppe.
    .w-add-to-a-group = Zu einer Gruppe hinzufügen

d-7ka3b3ve = Kontakte
    .w-no-contacts-yet = Noch keine Kontakte

d-4mv5jww4 = Verknüpfungen
    .w-no-account-of-the-workspace-is = Noch kein Konto des Arbeitsbereichs ist dieser Kontakt.
    .w-associated = Verknüpft
    .w-needs-review = Prüfung nötig
    .w-service-account = Dienstkonto { $scope }
    .w-change = Ändern
    .w-remove-association = Verknüpfung entfernen
    .w-service-such-as-messages = Dienst, etwa Messages
    .w-service-account-where-the-service-names = Dienstkonto, wo der Dienst eines nennt
    .w-account-address-or-identifier = Kontoadresse oder Kennung
    .w-keep-this-account = Dieses Konto behalten
    .w-cancel = Abbrechen
    .w-share-this-card-with-the-apps = Diese Karte mit den Apps teilen
    .w-stop-sharing-this-card = Diese Karte nicht mehr teilen
    .w-the-workspace-s-apps-do-not = Die Apps des Arbeitsbereichs kennen diesen Kontakt noch nicht. Die Karte zu teilen lässt sie ihn nennen; ein Konto wird durch Prüfen verknüpft.

d-wio6wz72 = Prüfen
    .w-service-such-as-messages = Dienst, etwa Messages
    .w-service-account-where-the-service-names = Dienstkonto, wo der Dienst eines nennt
    .w-account-address-or-identifier = Kontoadresse oder Kennung
    .w-review-this-account = Dieses Konto prüfen

d-doi7lzy6 = Einwilligung
    .w-tilo-does-not-check-that-the = Tilo prüft nicht, ob das Konto wirklich ihres ist. Es zu verknüpfen teilt keine Dateien und gewährt keine Rechte.

d-6kvgemtj = Bestätigen~present

d-bhmovs5j = Ändern~present

d-bfuqzfia = Kontakt finden oder hinzufügen
    .doc = Sucht den Kontakt, den der Arbeitsbereich unter `name` führt, oder legt einen an: was jemanden aus einem anderen Dienst , etwa einer Aufgabe, die ihm vor seinem Beitritt gegeben wurde, auf eine Karte bringt, egal wie viele Importe ihn nennen.
    .did = hat einen Kontakt gefunden
    .w-name-the-contact = Kontakt benennen

d-so-tilo-contacts-keywords = kontakte, adressbuch, personen, telefon, e-mail, vcard

d-bfuqzfia-name = Name

d-zfqz2htt = Benannt oder neu~present

d-q3um3t7j = Kennung
    .doc = Die eigene Kennung der Karte in dem Format, das sie herbrachte (die `UID` einer vCard): woran ein erneutes Lesen derselben Datei sie findet, damit ein Buch einmal importiert wird, so oft seine Datei auch gelesen wird.

d-35oinh4z = Importkarte
    .untitled = Eine Karte zur Prüfung
    .doc = Eine Karte, die eine vCard-Datei enthielt und deren Kennung ein Kontakt des Buchs schon mit anderem Inhalt hat: Das Buch führt sie, bis jemand sagt, welche Karte die Person ist, und nichts an dem Kontakt, den das Buch führt, ändert sich vorher.
    .noun = { $count ->
        [one] Importkarte
       *[other] Importkarten
    }

d-op5ercnd = Karte
    .doc = Die Worte, die die Datei für die Karte schrieb, erneut gelesen, wenn jemand sie übernimmt.

d-a4s7qvbf = Name
    .doc = Wie die Karte die Person nennt, damit eine Prüfung sie benennt.

d-kcnlll33 = Kennung
    .doc = Die Kennung, die die Karte in ihrem Format führt: der Kontakt des Buchs, der sie zu sein sagt.

d-rsywb3bl = Bestehender Kontakt
    .doc = Der Kontakt des Buchs, dessen Kennung sie nennt, solange das Buch ihn führt.

d-35oinh4z-filter-existing = Bestehender Kontakt

d-5zvrpq56 = Importbericht
    .noun = { $count ->
        [one] Importbericht
       *[other] Importberichte
    }
    .doc = Was ein Import tat: wie viele Karten das Buch übernahm, wie viele es schon führte und wie viele warten, bis jemand sagt, welche Karte die Person ist.

d-ydus2juj = Importiert
    .doc = Wie viele Karten zu Kontakten wurden.

d-bqy264j6 = Unverändert
    .doc = Wie viele Karten das Buch schon unverändert führte.

d-jm2un2fr = Zu prüfen
    .doc = Wie viele Karten einen Kontakt des Buchs ändern und in der Prüfung des Buchs warten.

d-sikc2jgn = Nicht gelesen
    .doc = Wie viele Karten die Datei enthielt, die diese App nicht übernehmen konnte.

d-azh3qbqs = Gesehen
    .doc = Ob die Person das Ergebnis gelesen hat: ein gelesener Bericht ist kein Hinweis mehr.

d-jzj4nmcl = Ausgang je Karte
    .doc = Was eine Karte einer Datei für das Buch ist.

d-ry76oxel = Übernommen
    .doc = Die Karte ist jetzt ein Kontakt.

d-g5ihbvrg = Vorhanden
    .doc = Das Buch führte sie schon, unverändert.

d-rnflvy5o = Zu prüfen
    .doc = Die Karte ändert einen Kontakt des Buchs und wartet in der Prüfung des Buchs.

d-t7zhhkyy = Übersprungen
    .doc = Die Karte nennt niemanden, den diese App übernehmen kann.

d-zc4aqhgg = Zur Prüfung
    .doc = Karten einer Datei, deren Kennung das Buch schon mit anderem Inhalt hat: jede wartet, bis jemand sagt, welche Karte die Person ist.

d-5zvrpq56-filter-imported = Importiert

d-5zvrpq56-filter-unchanged = Unverändert

d-5zvrpq56-filter-awaiting = Zu prüfen

d-5zvrpq56-filter-skipped = Nicht gelesen

d-5zvrpq56-filter-seen = Gesehen

d-i7k6s5iv = Importlauf
    .doc = Der Import, der gerade läuft: die Datei, deren Karten der eigene Auftrag des Buchs ladungsweise übernimmt, und der Pfad des Auftrags, an dem die Zeile liest, wie weit er ist.
    .noun = { $count ->
        [one] Importlauf
       *[other] Importläufe
    }

d-gb4ogkr2 = Dateiname
    .doc = Wie die Datei heißt, wie die Zeile des Fensters sie nennt.

d-etcwj7o5-filter-last_import = Letzter Import

d-scky6ngy = Letzter Import
    .doc = Was der letzte Import tat, bis die Person ihn gelesen hat.

d-5ekvqkm6 = Importbericht schließen
    .doc = Die Person hat gelesen, was der letzte Import tat: Der Hinweis zeigt es nicht mehr.

d-eng26pua = Eine Karte einer vCard einsortieren
    .doc = Bringt eine Karte einer vCard-Datei ins Buch: übernimmt sie als Kontakt, findet das Buch sie schon unverändert, legt sie zur Prüfung vor, wenn sie etwas anderes über einen Kontakt mit derselben Kennung sagt, oder lehnt eine Karte ab, die niemanden nennt. `uid` ist die Kennung, die der Aufrufer einer Karte gibt, deren Datei keine nennt, damit er den Kontakt wiederfindet, den er macht.
    .did = hat eine Karte einsortiert

d-eng26pua-card = Karte

d-eng26pua-uid = Kennung

d-ktpgvkx4 = Als neuen Kontakt importieren
    .doc = Übernimmt eine Karte, die zur Prüfung wartete, als eigenen Kontakt neben dem, den das Buch unter der genannten Kennung führt: Die Karte der Datei ist die der Person, und die Karte, die das Buch behielt, behält alles Eigene. Ihre Kennung ist neu, weil die beiden Karten jetzt zwei sind.
    .did = hat eine Karte als neuen Kontakt importiert

d-ktpgvkx4-p = Zu prüfende Karte

d-26oiuqrc = Bestehenden Kontakt behalten
    .doc = Lässt den Kontakt, den das Buch führt, wie er ist, und nimmt die Karte der Datei aus der Prüfung.
    .did = hat einen bestehenden Kontakt behalten

d-26oiuqrc-p = Zu prüfende Karte

d-srkiqvld = Import ablehnen
    .doc = Der Bericht eines Imports von `skipped` Karten und sonst nichts: was eine Datei antwortet, die nicht gelesen werden konnte.

d-srkiqvld-skipped = Nicht gelesen

d-yq5wfs7z = Import berichten
    .doc = Was ein Import tat, am Buch geführt, damit der Hinweis des Fensters es liest und beantwortet.

d-yq5wfs7z-imported = Importiert

d-yq5wfs7z-unchanged = Unverändert

d-yq5wfs7z-awaiting = Zu prüfen

d-yq5wfs7z-skipped = Nicht gelesen

d-26oqffl5 = Karten prüfen
    .w-nothing-waits-for-review = Nichts wartet auf Prüfung
    .w-these-cards-name-a-contact-the = Diese Karten nennen einen Kontakt, den das Buch führt, und sagen etwas anderes über ihn. Übernimm eine Karte als eigenen Kontakt, oder lass die Karte des Buchs, wie sie ist.

d-feo5aoss = Zu prüfende Karte
    .w-the-book-keeps-under-the-same = Das Buch führt { $name } unter derselben Kennung.
    .w-name = Name
    .w-organization = Organisation
    .w-job-title = Position
    .w-website = Website
    .w-notes = Notizen
    .w-phone-numbers = Telefonnummern
    .w-email-addresses = E-Mail-Adressen
    .w-groups = Gruppen
    .w-in-the-book = Im Buch
    .w-in-the-card = In der Karte
    .w-the-contact-it-named-is-gone = Der Kontakt, den sie nannte, ist nicht mehr im Buch; die Karte kann trotzdem für sich hereinkommen.
    .w-import-as-new = Als neu importieren
    .w-keep-existing = Bestehenden behalten

d-z62dycv3 = Gegenüberstellung

d-32tuvb6l = Mit Jahr
    .doc = Ob das Jahr zum Geburtstag gehört: ein ohne Jahr geführter Geburtstag ist der Tag, auf den er jedes Jahr fällt, wie ihn viele Adressbücher führen.

d-2bwzp3iz = Reihenfolge
    .doc = Die Reihenfolgen, in denen das Fenster die Menschen eines Buchs auflistet: nach Name und danach, wo sie arbeiten.

d-g7sih7as = Name
    .doc = Nach Name, ohne auf Groß- und Kleinschreibung zu achten.

d-oejs3zct = Organisation
    .doc = Nach der Organisation, bei der sie arbeiten, und innerhalb einer nach Name.

d-5xqjhh2n = vCard-Format
    .doc = Die Versionen des Kartenformats, die ein anderes Adressbuch liest.

d-ipm55zgk = vCard 3.0
    .doc = vCard 3.0, das ältere Adressbücher lesen: Daten mit Bindestrichen und Arten in Großbuchstaben.

d-4vlms6uf = vCard 4.0
    .doc = vCard 4.0, das aktuelle Format: Daten in seiner kurzen Form und Arten in Kleinschreibung.

d-brgsmbes = Monatswort
    .w-january = Januar
    .w-february = Februar
    .w-march = März
    .w-april = April
    .w-may = Mai
    .w-june = Juni
    .w-july = Juli
    .w-august = August
    .w-september = September
    .w-october = Oktober
    .w-november = November
    .w-december = Dezember

d-egcmsdld = Importtitel
    .w-no-contacts-were-imported = Es wurden keine Kontakte importiert
    .w-imported-1-contact = 1 Kontakt importiert
    .w-imported-contacts = { $imported } Kontakte importiert

d-y6pio4ne = Importworte
    .w-already-current = { $unchanged } bereits aktuell
    .w-1-card-needs-review = 1 Karte muss geprüft werden
    .w-cards-need-review = { $awaiting } Karten müssen geprüft werden
    .w-could-not-be-read = { $skipped } konnten nicht gelesen werden

d-qekysgef = Das Jahr des Geburtstags
    .doc = Führt einen Geburtstag mit seinem Jahr oder ohne: Ein ohne Jahr geführter Geburtstag ist der Tag, auf den er jedes Jahr fällt, wie ihn viele Adressbücher führen.
    .did = hat das Jahr des Geburtstags geändert

d-qekysgef-on = An

d-jdajyfbl = Jahr des Geburtstags~present

d-inkvofy4 = Den vCard-Text exportieren
    .doc = Jeder Kontakt als Text einer Kartendatei, oder der eine, den `name` nennt: für einen Agenten oder ein Skript, das die Karten weitergibt, wo der Dateiauswähler einer Person es nicht kann, als die Adresse, unter der die Bytes liegen. Ein Name, den das Buch zweimal führt, wird abgelehnt statt geraten.
    .w-name-one-contact-the-book-keeps = Einen Kontakt nennen, den das Buch unter diesem Namen führt, oder den Namen weglassen

d-inkvofy4-name = Name

d-do6vedet = vCard-Text exportieren~present

d-uabfn7an = Problem
    .doc = Warum der Import gar nicht lief; leer, wenn er lief.

d-ttsqug2q = Stand
    .doc = Wie weit der Auftrag eines Imports ist und was seine Karten wurden: was eine Ladung antwortet, das der Eintrag des Auftrags für die Zeile des Fensters und für den Bericht trägt.
    .noun = { $count ->
        [one] Stand
       *[other] Stände
    }

d-haa53oku = Erledigt
    .doc = Wie viele Bytes der Datei die Ladungen gelesen haben, von wie vielen sie hält.

d-s7nt4ams = Gesamt

d-q3zt5ypt = Fertig
    .doc = Ob die Ladung, die antwortete, die letzte war.

d-sjdfduqd = Importiert

d-oemtfdnj = Unverändert

d-oqvv36r3 = Zu prüfen

d-fu6erjag = Übersprungen

d-rvezx6sk = Problem

d-ttsqug2q-filter-done = Erledigt

d-ttsqug2q-filter-total = Gesamt

d-ttsqug2q-filter-finished = Fertig

d-ttsqug2q-filter-imported = Importiert

d-ttsqug2q-filter-unchanged = Unverändert

d-ttsqug2q-filter-awaiting = Zu prüfen

d-ttsqug2q-filter-skipped = Übersprungen

d-n4223ya6 = Auftrag
    .doc = Der Pfad des Auftrags, `devices/<device>/jobs/<job>`.

d-b7onl7kn = Import
    .doc = Der Import, der gerade läuft, wenn einer läuft: seine Zeile sagt, wie weit sein Auftrag ist.

d-etcwj7o5-filter-import = Import

d-u2g2fa5u = Import anhalten
    .doc = Hält den laufenden Import an: seine Ladungen enden, und was er übernommen hat, bleibt.

d-ce4xuadq = Import startete nicht
    .doc = Warum ein Import nicht startete, für den Hinweis behalten: antwortet keins, wie der Start.

d-ce4xuadq-why = Warum

d-tnxb4dh3 = Die nächsten Karten eines Imports nehmen
    .doc = Eine Ladung eines Imports: nimmt die nächsten Karten der Datei als Kontakte des Buchs, findet die Karte, die das Buch schon unter der Kennung einer Karte führt, über ihren Schlüssel, und antwortet, was der Import geworden ist.

d-tnxb4dh3-file = Datei

d-tnxb4dh3-j = J

d-3c5hstkw = Importiert
    .doc = Schreibt, was der Import tat, sobald seine letzte Ladung lief: der Bericht, den der Hinweis des Fensters liest.

d-3c5hstkw-j = J

d-ze4542uu = Karten
    .doc = Wie viele Karten abgelegt wurden und was aus ihnen wurde.

d-sv2usvtx = Übertrag
    .doc = Die Karte, die ein Stück der Datei unfertig ließ und die nächste Ladung ganz liest.

d-ttsqug2q-filter-cards = Karten

d-bxeu57tn = Stück
    .doc = Ein Stück einer als Text gelesenen Datei: die Wörter, die es hält, und wie viele Bytes sie sind.
    .noun = { $count ->
        [one] Stück
       *[other] Stücke
    }

d-yu4earb2 = Gelesen

d-av33rnk4 = Text

d-bxeu57tn-filter-read = Gelesen

d-qkvv2x5m = Die Karten einer vCard ablegen
    .doc = Legt die Karten, die die Wörter einer vCard-Datei halten, als Kontakte des Buchs ab und antwortet, was aus ihnen wurde: der eine Weg einer Karte ins Buch, ob ein Aufruf eine Karte ablegt oder eine Ladung.
    .did = legte Karten ab

d-qkvv2x5m-cards = Karten

d-qkvv2x5m-id = Id

d-z4nmbjdb = vCard-Version
    .doc = Die Versionen des Kartenformats, die ein anderes Adressbuch liest.

d-z4nmbjdb-file = Datei
d-kps45fad = Kontaktbezeichnung
    .w-mobile = Mobil
    .w-work = Geschäftlich
    .w-home = Zuhause
    .w-main = Haupt
    .w-other = Andere

d-gecyuzup = Erreichbare Arten
    .w-mobile = Mobil
    .w-home = Zuhause
    .w-work = Geschäftlich
    .w-main = Haupt
    .w-other = Andere

d-fsee664v = Vorrangskontakte aktualisieren
    .doc = Veröffentlicht die Vorrangskontakte erneut, nachdem sich der Name einer mit einem Stern versehenen Karte oder eine Adresse geändert hat, wie der Datensatz jetzt steht: was dem Datensatz folgt statt dem Druck, der ihn mit einem Stern versehen hat.

d-fsee664v-c = K

d-fvu3tw6r = Priorität
    .doc = Die Namen und Adressen der mit einem Stern versehenen Karten, wie die Vorrangskontakte sie zuletzt übernommen haben: eine Änderung hier ist eine zu veröffentlichende Änderung, und derselbe Wert noch einmal ist nichts zu tun.

d-5jietqyu = Den Benachrichtigungen sagen, wer Ihre Favoriten sind
    .doc = Sagt dem Benachrichtigungsdienst, welche Kontakte der Person von sich hören lassen dürfen: die Karten, die sie mit einem Stern versehen hat, mit den Adressen, von denen ihre Nachrichten kommen, damit diese Nachrichten Fokus und Nicht stören durchbrechen dürfen. Die Sterne liest sie aus dem Buch selbst, damit ihre Frage nennt, was das Buch verlässt, und sonst nichts.

d-ktxdjapv = Vorrangskontakte
    .doc = Wer die Vorrangskontakte sind und die Adressen, von denen ihre Nachrichten kommen, wie die Datensätze jetzt stehen: was Contacts veröffentlicht und was ein Agent oder ein Skript liest, um zu wissen, wer durchbrechen darf.

d-vtejahtn = Neuer Kontakt
