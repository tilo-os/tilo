# Was der Ankunftsbildschirm sagt, wenn ein Schritt langsam ist oder die Seite
# nicht weiterkommt; Aufbau und Regeln in en-US.ftl.

## Statt einer Zeile, wenn ein Schritt des Hereinkommens langsam ist
arrival-slow-loading = Tilo lädt noch.
arrival-slow-connecting = Verbindet sich noch mit dem Arbeitsbereich.
arrival-slow-starting = Tilo startet noch.
arrival-slow-opening = Der Arbeitsbereich öffnet sich noch.
arrival-slow-drawing = Die Grafik startet noch. Ohne Grafikkarte dauert das länger.
# Steht mit „Noch einmal versuchen“ daneben, wenn ein Schritt lange nicht
# weiterkommt; die Seite wartet währenddessen weiter.
arrival-stalled = Das dauert länger, als es sollte. Warte weiter oder versuch es noch einmal.

## Statt einer Zeile, wenn die Seite nicht hineinkommt oder nicht weiter kann
# { $workspace } ist der Name des Arbeitsbereichs; eine Nachricht auf
# -unnamed steht, wo die Seite ihn nicht kennt.
arrival-retry = Noch einmal versuchen
arrival-failed-offline = Du bist offline. Änderungen bleiben auf diesem Gerät und gehen raus, sobald die Verbindung wieder da ist.
arrival-failed-disconnected = Dieser Browser ist nicht mit dem Arbeitsbereich verbunden. Änderungen bleiben auf diesem Gerät. Lade die Seite neu, um dich wieder zu verbinden.
arrival-failed-admission = Der Arbeitsbereich kann die Änderungen dieses Browsers gerade nicht annehmen. Die Änderungen bleiben auf diesem Gerät.
arrival-failed-saving = Deine Änderungen sind noch nicht auf diesem Gerät gespeichert. Lass diesen Tab offen und versuch es noch einmal.
# Ein privates Fenster oder eines, in dem Website-Daten aus sind: der Browser
# gibt der Seite keinen Dateispeicher, also zeichnet der Desktop hier, aber
# seine Apps behalten keine eigenen Dateien.
arrival-failed-files = Dieses Fenster behält keine Dateien, deshalb können Apps hier keine eigenen Dateien speichern. Öffne Tilo in einem normalen Fenster, um mit ihnen zu arbeiten.
arrival-failed-renderer = Der Desktop zeichnet nicht mehr. Versuch es noch einmal, um ihn neu zu starten, oder lade die Seite neu.
arrival-refusal-heading = { $workspace } ist im Moment nur mit Einladung offen
arrival-refusal-heading-unnamed = Dieser Arbeitsbereich ist im Moment nur mit Einladung offen
arrival-refusal-body = Bitte jemanden darin um einen Einladungslink und füge ihn hier ein. Bist du auf einem anderen Gerät schon darin, füge den Link ein, den „Pair a new device“ dort erzeugt.
arrival-refusal-sign-in-heading = Melde dich an, um { $workspace } zu öffnen
arrival-refusal-sign-in-heading-unnamed = Melde dich an, um diesen Arbeitsbereich zu öffnen
arrival-refusal-sign-in-body = Nur die Leute darin können diesen Arbeitsbereich öffnen. Melde dich als eine von ihnen an, oder füge einen Einladungslink ein, den dir jemand geschickt hat.
arrival-refusal-sign-in-wait-body = Nur die Leute darin können diesen Arbeitsbereich öffnen. Wenn du dazugehörst, melde dich an. Neu bei Tilo? Gerade geht es nur mit Einladung: Hinterlass deine E-Mail-Adresse, und wir schicken dir eine.
arrival-invite-link = Einladungs- oder Kopplungslink
arrival-invite-placeholder = Einladungs- oder Kopplungslink einfügen
arrival-invite-open = Öffnen
arrival-invite-not-a-link = Das ist kein Einladungs- oder Kopplungslink. Füge den ganzen Link ein.
arrival-refusal-wait-heading = Ein Arbeitsbereich für dich, dein Team und deine KI-Agenten
arrival-refusal-wait-body = Tilo geht im Moment nur mit Einladung. Hinterlass deine E-Mail-Adresse, und wir schicken dir eine.
arrival-wait-email = E-Mail-Adresse
arrival-wait-placeholder = du@beispiel.de
arrival-wait-join = Auf die Warteliste
arrival-wait-inbox = Schau in dein Postfach: Wir haben einen Link an { $email } geschickt, mit dem du bestätigst.
arrival-wait-again-prompt = Nichts angekommen?
arrival-wait-again = Noch mal senden
arrival-wait-again-sent = Erneut gesendet. Wir schicken höchstens einen Link pro Stunde, schau also auch im Spam-Ordner nach.
arrival-wait-listed = Du stehst auf der Liste ({ $email })
arrival-wait-confirmed = Du stehst auf der Liste.
arrival-wait-invited = Du bist eingeladen: Der Link ist in deinem Postfach.
arrival-wait-invited-no-mail = Du bist eingeladen: Wer dich eingeladen hat, schickt dir den Link.
arrival-wait-expired = Dieser Link gilt nicht mehr. Trag deine Adresse noch einmal ein.
arrival-wait-change = Doch nicht?
arrival-wait-leave = Nimm mich von der Liste
arrival-wait-left = Du stehst nicht mehr auf der Liste.
arrival-wait-leave-too-many = Gerade kommen zu viele Versuche aus deinem Netz. Versuch es später noch einmal.
arrival-wait-privacy = Wir nutzen deine E-Mail-Adresse nur, um dir eine Einladung zu schicken.
arrival-wait-privacy-mail = Wir schicken dir einen Link zum Bestätigen, dann deine Einladung. Sonst nichts.
arrival-wait-no-mail = Von hier kommt keine E-Mail: Wer dich einlädt, schickt dir den Link.
arrival-wait-contact = Fragen oder Austragen: { $contact }
arrival-wait-invalid = Das sieht nicht nach einer E-Mail-Adresse aus.
arrival-wait-too-many = Gerade kommen zu viele Anmeldungen aus deinem Netz. Versuch es später noch einmal.
arrival-wait-full = Die Warteliste ist im Moment voll. Versuch es in ein paar Tagen noch einmal.
arrival-wait-failed = Das hat nicht geklappt. Versuch es gleich noch einmal.
arrival-private-heading = Arbeitsbereich öffnen
arrival-private-body = Melde dich an oder nutze einen Einladungslink.
arrival-sign-in-open = Anmelden
arrival-sign-in-not-member = Du bist angemeldet, aber diese Identität ist noch nicht in { $workspace }. Trag dich auf die Warteliste ein oder bitte jemanden darin um eine Einladung.
arrival-sign-in-not-member-unnamed = Du bist angemeldet, aber diese Identität ist noch nicht in diesem Arbeitsbereich. Bitte jemanden darin um eine Einladung.
arrival-invite-toggle = Du hast einen Einladungslink?

## The reconnect screen: the page was not let in yet and tries again
# { $time } is how long until the next try, such as "40 s" or "2 min 05 s".
arrival-reconnect-unreachable = { $workspace } ist nicht erreichbar
arrival-reconnect-unreachable-unnamed = Der Arbeitsbereich ist nicht erreichbar
arrival-reconnect-unreachable-body = Vielleicht startet er gerade neu. Prüfe deine Verbindung oder versuche es später noch einmal.
arrival-reconnect-unreachable-local-body = { $host } startet vielleicht gerade neu, oder dieser Browser vertraut seinem Zertifikat nicht. Öffne ihn, um das zu prüfen.
arrival-reconnect-refused = Beitritt zu { $workspace } fehlgeschlagen
arrival-reconnect-refused-unnamed = Beitritt zum Arbeitsbereich fehlgeschlagen
arrival-reconnect-refused-body = Der Arbeitsbereich hat diesen Browser noch nicht eingelassen.
arrival-reconnect-offline = Du bist offline
arrival-reconnect-offline-body = Prüfe deine Netzwerkverbindung.
arrival-reconnect-busy = { $workspace } ist ausgelastet
arrival-reconnect-busy-unnamed = Der Arbeitsbereich ist ausgelastet
arrival-reconnect-busy-body = Der Arbeitsbereich kann gerade keine weitere Verbindung annehmen.
arrival-reconnect-next = Nächster Versuch in { $time }
arrival-reconnect-trying = Wird versucht …
arrival-reconnect-waiting-online = Warte auf das Netzwerk …
arrival-reconnect-try-now = Jetzt versuchen
arrival-reconnect-stop = Versuche stoppen
arrival-reconnect-resume = Weiter versuchen
arrival-reconnect-manual = Die automatischen Versuche sind gestoppt.
arrival-reconnect-stopped = Die automatischen Versuche sind gestoppt. Du kannst diesen Tab schließen.
arrival-reconnect-finishing = Dieser Versuch läuft noch. Weitere Versuche starten nicht automatisch.
arrival-reconnect-details = Technische Details
arrival-reconnect-copy = Details kopieren
arrival-reconnect-copied = Kopiert
arrival-reconnect-copy-failed = Kopieren hat nicht geklappt. Markiere den Text stattdessen.

# The entry page's failure screen (failure-screen.mjs): a heading per case,
# named for the workspace where the page knows it, and a body that says the
# cause and what to do. `{ $server }` is the address of the server the page could
# not reach; `{ $step }` one of the entry-failure-step lines.
entry-failure-removed = Du wurdest aus { $workspace } entfernt
entry-failure-removed-unnamed = Du wurdest aus diesem Arbeitsbereich entfernt
entry-failure-removed-body = Um zurückzukommen, bitte jemanden darin um eine neue Einladung.
entry-failure-cooling-down = { $workspace } lässt dein Netz gerade nicht herein
entry-failure-cooling-down-unnamed = Dieser Arbeitsbereich lässt dein Netz gerade nicht herein
entry-failure-cooling-down-body = Jemand aus deinem Netz wurde daraus entfernt. Bitte jemanden darin um eine Einladung oder versuch es morgen wieder.
entry-failure-invitation-only = { $workspace } ist gerade nur mit Einladung offen
entry-failure-invitation-only-unnamed = Dieser Arbeitsbereich ist gerade nur mit Einladung offen
entry-failure-invitation-only-body = Bitte jemanden darin um einen Einladungslink und öffne ihn hier.
entry-failure-gone = { $workspace } gibt es nicht mehr
entry-failure-gone-unnamed = Diesen Arbeitsbereich gibt es nicht mehr
entry-failure-gone-body = Er wurde zurückgesetzt, seit dieser Browser ihn zuletzt geöffnet hat.
entry-failure-deleted = { $workspace } wurde gelöscht
entry-failure-deleted-unnamed = Dieser Arbeitsbereich wurde gelöscht
entry-failure-deleted-body = Die Person, der er gehört, hat ihn gelöscht. Er lässt sich nicht mehr öffnen.
entry-failure-no-access = { $workspace } hat diesen Browser nicht hereingelassen
entry-failure-no-access-unnamed = Dieser Arbeitsbereich hat diesen Browser nicht hereingelassen
entry-failure-no-access-body = Du bist nicht darin, oder es gibt ihn nicht mehr. Bitte jemanden darin um einen Einladungslink.
entry-failure-refused = { $workspace } ließ sich nicht öffnen
entry-failure-refused-unnamed = Dieser Arbeitsbereich ließ sich nicht öffnen
entry-failure-refused-body = { $reason }
entry-failure-device-key-busy = { $workspace } ist in deinen anderen Tabs offen
entry-failure-device-key-busy-unnamed = Dieser Arbeitsbereich ist in deinen anderen Tabs offen
entry-failure-device-key-busy-body = Dieser Browser kann ihn nur in einigen Tabs zugleich öffnen. Schließ einen der anderen und versuch es dann noch einmal.
entry-failure-offline = Du bist offline
entry-failure-offline-unnamed = Du bist offline
entry-failure-offline-body = Der Arbeitsbereich öffnet sich hier, sobald du wieder online bist.
entry-failure-unreachable = Keine Verbindung zu { $server }
entry-failure-unreachable-unnamed = Keine Verbindung zu { $server }
entry-failure-unreachable-body = Diese Seite lädt, deine Verbindung funktioniert also. Vielleicht startet der Host gerade neu: Versuch es gleich noch einmal.
entry-failure-unreachable-local = Keine Verbindung zu { $server }
entry-failure-unreachable-local-unnamed = Keine Verbindung zu { $server }
entry-failure-unreachable-local-body = Diese Seite lädt, deine Verbindung funktioniert also. Entweder ist der Host aus, oder dieser Browser vertraut seinem Zertifikat nicht. Öffne { $server }, um zu sehen, was davon, und versuch es dann noch einmal.
entry-failure-no-connection = Keine Verbindung zu { $server }
entry-failure-no-connection-unnamed = Keine Verbindung zu { $server }
entry-failure-no-connection-body = Auch diese Seite antwortet nicht. Prüf deine Verbindung und versuch es dann noch einmal.
entry-failure-host-refused = { $server } hat diesem Tab den Zugang zu { $workspace } verweigert
entry-failure-host-refused-unnamed = { $server } hat diesem Tab den Zugang verweigert
entry-failure-host-refused-body = Er sagte: { $reason }.
entry-failure-host-silent = { $server } hat diesen Tab nicht in { $workspace } gelassen
entry-failure-host-silent-unnamed = { $server } hat diesen Tab nicht hereingelassen
entry-failure-host-silent-body = Er hat geantwortet, diesen Tab aber warten lassen. Versuch es gleich noch einmal.
entry-failure-certificate = { $server } hat diesen Browser nicht angenommen
entry-failure-certificate-unnamed = { $server } hat diesen Browser nicht angenommen
entry-failure-certificate-body = Er hat das Zertifikat abgelehnt, mit dem sich dieser Browser anmeldet.
entry-failure-incompatible = { $server } konnte nicht lesen, was diese Seite geschickt hat
entry-failure-incompatible-unnamed = { $server } konnte nicht lesen, was diese Seite geschickt hat
entry-failure-incompatible-body = Diese Seite und { $server } laufen vielleicht mit verschiedenen Tilo-Versionen. Versuch es noch einmal, dann lädt die Seite neu.
entry-failure-join-stopped = { $server } hat das Beitreten dieses Tabs zu { $workspace } beendet
entry-failure-join-stopped-unnamed = { $server } hat das Beitreten dieses Tabs beendet
entry-failure-join-stopped-body = Er sagte: { $reason } Versuch es noch einmal.
entry-failure-host-error = { $server } konnte { $workspace } nicht öffnen
entry-failure-host-error-unnamed = { $server } konnte diesen Arbeitsbereich nicht öffnen
entry-failure-host-error-body = Er hat mit einem Fehler geantwortet. Falls er gerade neu gestartet ist, öffnet ihn ein neuer Versuch gleich.
entry-failure-desktop = { $workspace } ist nicht gestartet
entry-failure-desktop-unnamed = Dieser Arbeitsbereich ist nicht gestartet
entry-failure-desktop-body = { $step } Deine Fenster und Dokumente bleiben in diesem Browser, ein neuer Versuch macht also da weiter, wo du warst.
entry-failure-stopped = { $workspace } funktioniert nicht mehr
entry-failure-stopped-unnamed = Der Desktop funktioniert nicht mehr
entry-failure-stopped-body = Deine Fenster und Dokumente bleiben in diesem Browser, ein neuer Versuch macht also da weiter, wo du warst.
entry-failure-loading = { $workspace } ließ sich nicht öffnen
entry-failure-loading-unnamed = Tilo ließ sich nicht öffnen
entry-failure-loading-body = { $step } Versuch es noch einmal.
entry-failure-step-load = Es blieb beim Laden von Tilo stehen.
entry-failure-step-join = Es blieb beim Beitreten zum Arbeitsbereich stehen.
entry-failure-step-open = Es blieb beim Einrichten des Desktops stehen.
entry-failure-step-draw = Es blieb beim Zeichnen des ersten Bildes stehen.
entry-failure-the-host = der Host
entry-failure-refused-fallback = Dieser Link oder diese Einladung lässt sich nicht verwenden.
entry-failure-open-host = { $server } öffnen
entry-failure-others = Oder öffne einen anderen deiner Arbeitsbereiche
entry-failure-elsewhere = Oder öffne stattdessen eines davon

## Die 24 Wiederherstellungswörter, einmal gezeigt, sobald eine Person
## hereingelassen wird; Aufbau und Regeln in en-US.ftl.
recovery-words-reveal = Wiederherstellungswörter anzeigen? Wer sie sieht, kann deine Identität übernehmen. Achte darauf, dass niemand deinen Bildschirm sieht.
recovery-words-heading = Deine 24 Wiederherstellungswörter
recovery-words-body = Diese 24 Wörter sind der einzige Weg zurück in Tilo, wenn du alle Geräte verlierst. Schreib sie der Reihe nach auf und bewahre sie sicher auf. Wer sie hat, kann sich als du ausgeben.
recovery-words-copy = Kopieren
recovery-words-copied = Kopiert
recovery-words-confirm = Ich habe sie aufgeschrieben

## Eine von einem anderen Gerät angebotene Browser-Seite
window-page-from = Browser von { $name }
window-page-offered = Geteilter Browser
window-page-choose = Geteilte Seite auswählen
window-page-description = Beim Scrollen zusehen
window-page-watching = Live-Ansicht ohne Steuerung
window-page-panning = Ansicht nur hier verschieben
window-page-fit = Einpassen
window-page-fit-label = Ganze Ansicht einpassen
window-page-actual-label = Auf diesem Gerät in Originalgröße anzeigen
window-page-leave = Live-Ansicht verlassen
window-page-back = Zur App
window-page-watch = Live ansehen
window-page-connecting = Verbindung wird hergestellt…
window-page-waiting = Warten auf die geteilte Seite…
window-page-late = Die geteilte Seite ist noch nicht angekommen.
window-page-retry = Erneut versuchen
window-page-ended = Die Freigabe der Seite wurde beendet.
window-page-disconnected = Die Verbindung zur geteilten Seite wurde unterbrochen.
window-page-failed = Die geteilte Seite konnte nicht angezeigt werden.

## Zwischen geöffneten Ansichten wechseln
stage-navigation = Arbeitsbereichsansichten
stage-both = Nebeneinander
stage-open = Daneben öffnen
stage-replace = Zweite Ansicht ersetzen
stage-close = Zweite Ansicht schließen
stage-resize = Größe der Ansichten ändern
search-result-unavailable = Dieses Ergebnis ist nicht verfügbar.
workspace-search-unavailable = Die Suche im Arbeitsbereich ist nicht verfügbar.
stage-unavailable = Dieser Eintrag ist nicht verfügbar. Prüfe deinen Zugriff oder versuche es erneut.
window-tabs = Tabs
window-unavailable = Dieses Fenster ist nicht verfügbar.
window-new = Neuer Tab
window-close = Tab { $name } schließen
window-from = Von { $site }
window-back = Vorherige Startadresse
window-forward = Nächste Startadresse
window-again = Startadresse in neuem Tab öffnen…
window-history-warning = Hier wird die Startadresse neu geladen. Deine Eingaben können verloren gehen.
window-history-cancel = Abbrechen
window-history-keep = Seite behalten und neuen Tab öffnen…
window-history-reload = Hier neu laden
window-confirm-start = Startadresse auf { $site } öffnen
window-resume = { $site }/ öffnen
window-address-wait = Adresse nicht geöffnet. Drücke die Eingabetaste erneut, sobald die Tabs verfügbar sind.
window-address-invalid = Prüfe die Webadresse und versuche es erneut.
window-search-missing = Die Suche ist in dieser Ansicht nicht verfügbar.
window-page-find-missing = Die Seitensuche ist hier nicht verfügbar. Versuche bei eingebetteten Seiten die Suchfunktion deines Browsers.
window-filter-missing = Der Bibliotheksfilter ist in dieser Sitzung nicht verfügbar.
window-history-missing = Der Befehl für den Verlauf ist in dieser Sitzung nicht verfügbar. Die Liste kann unvollständig sein.
window-bookmarks-missing = Der Befehl für Lesezeichen ist in dieser Sitzung nicht verfügbar. Die Liste kann unvollständig sein.
window-command-refused = Der Arbeitsbereich hat diesen Befehl abgelehnt. Prüfe deine Zugriffsrechte.
window-command-cancelled = Befehl abgebrochen.
window-command-offline = Die Verbindung zum Arbeitsbereich fehlt. Prüfe deine Verbindung.

assistant-model-device = Modelle auf
setting-unconfirmed = Die gespeicherte Einstellung konnte nicht bestätigt werden.
assistant-device-failed = Der Computer konnte in diesem Tab nicht gewechselt werden.
assistant-send = Senden
assistant-start-chat = Chat starten
assistant-starting-chat = Chat wird gestartet…
assistant-review-draft = Das Gespräch hat sich geändert. Prüfe deinen Entwurf vor dem Senden.

workspace-members-read = Die Mitglieder des Arbeitsbereichs konnten nicht geladen werden.
workspace-access-read = Die Berechtigungen des Arbeitsbereichs konnten nicht geladen werden.
workspace-read-denied = Bitte einen Eigentümer des Arbeitsbereichs, deinen Zugriff zu prüfen.
workspace-read-network = Dein Tilo-Host ist nicht erreichbar. Prüfe deine Verbindung und versuche es erneut.
workspace-read-help = Wende dich an einen Eigentümer des Arbeitsbereichs, wenn das Problem weiter auftritt.
editor-leave = Unbestätigte Änderungen verwerfen?
editor-keep = Weiter bearbeiten
editor-discard = Änderungen verwerfen
editor-unsaved = Deine Änderungen konnten nicht gespeichert werden. Kopiere sie, bevor du die Seite verlässt.

press-permission = Dieser Versuch wurde wegen fehlender Berechtigung abgelehnt.
press-unavailable = Die Aktion war bei diesem Versuch nicht verfügbar.
press-calculator-display = Die Rechneranzeige konnte nicht aktualisiert werden.
press-calculator-earlier = Diese Meldung betrifft eine frühere Berechnung. { $notice }
press-calculator-earlier-unsent = Eine frühere Berechnung wurde nicht an den Arbeitsbereich gesendet.
press-calculator-earlier-unconfirmed = Es ist unklar, ob eine frühere Berechnung im Verlauf des Arbeitsbereichs gespeichert wurde.
press-calculator-unsent = Diese Berechnung wurde nicht an den Arbeitsbereich gesendet.
press-calculator-unconfirmed = Ob diese Berechnung im Verlauf des Arbeitsbereichs gespeichert wurde, ist unklar.
press-calendar-navigation = Der Arbeitsbereich konnte diese Datumsauswahl nicht übernehmen.
press-find-refused = Die Seitensuche wurde abgelehnt.
press-find-failed = Die Seitensuche ist fehlgeschlagen.
press-failed = Dieser Versuch ist fehlgeschlagen.
press-unconfirmed = Das Ergebnis dieses Versuchs konnte nicht bestätigt werden.
press-cancelled = Dieser Versuch wurde abgebrochen.
press-refused = Diese Anfrage wurde abgelehnt.
press-confirmation = Diese Anfrage erforderte eine Bestätigung.
press-signature = Diese Anfrage erforderte eine Gerätesignatur.
press-changed = Der Eintrag hatte sich geändert. Prüfe die aktuelle Version.
press-declined = Die Genehmigung für diese Anfrage wurde abgelehnt.
