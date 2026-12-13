# Die eigenen Texte der Laufzeit: die Einwilligung für Kamera und Mikrofon.
# $device ist `camera` oder `microphone`.
device-consent-question = { $device ->
    [camera] Darf { $app } die Kamera verwenden?
   *[microphone] Darf { $app } das Mikrofon verwenden?
}
device-consent-detail = { $device ->
    [camera] Ohne deine Erlaubnis erhält { $app } nichts von der Kamera. Deine Entscheidung gilt auf diesem Gerät, bis du sie auf einem deiner Geräte zurücknimmst.
   *[microphone] Ohne deine Erlaubnis erhält { $app } nichts vom Mikrofon. Deine Entscheidung gilt auf diesem Gerät, bis du sie auf einem deiner Geräte zurücknimmst.
}
device-consent-allow = Erlauben
device-consent-deny = Nicht erlauben

# Wo ein Agent dieser Anmeldung auf einem anderen Gerät der Person arbeitet: $device, wie es
# genannt wurde, $devices die hier bekannten.
other-devices-none = Hier ist keines deiner anderen Geräte bekannt.
other-devices-unknown = Keines deiner Geräte hier heißt { $device }. Deine Geräte hier: { $devices }.
other-devices-name-workspace = { $device } ist hier in mehr als einem deiner Arbeitsbereiche. Nenne einen mit --workspace.
other-devices-workspace = Wähle einen Arbeitsbereich, den der Agent auf beiden Geräten nutzen darf.
other-devices-workspace-changed = Der angeforderte Arbeitsbereich hat sich geändert. Verbinde dich erneut mit dem gewählten Arbeitsbereich.
other-devices-login = Auf diesem Computer gibt es keine gültige Anmeldung für diesen Agenten.
other-devices-program = Dieses Programm darf von diesem Computer aus noch nicht in diesem Arbeitsbereich arbeiten.
other-devices-key = Tilo konnte den Agentenschlüssel nicht prüfen. Prüfe, ob er für diesen Arbeitsbereich noch gültig ist.
other-devices-key-changed = Ein zugelassenes Programm kann während der Verbindung nicht zu einem anderen Agentenschlüssel wechseln.
other-devices-revoked = Du hast diesem Agenten den Zugriff entzogen.
other-devices-ended = Die Sitzung des Agenten ist beendet. Verbinde dich erneut, um es noch einmal zu versuchen.
other-devices-unavailable = Dieses Gerät ist in diesem Arbeitsbereich nicht verfügbar.
other-devices-unreachable = Tilo konnte das Gerät nicht erreichen. Prüfe, ob es eingeschaltet und verbunden ist.
other-devices-refused = Das andere Gerät hat die Verbindung des Agenten abgelehnt. { $reason }

# Warum ein Gerät der Person nicht in ihren eigenen Arbeitsbereich gelassen wird: das Gerät, das
# ihn hält, antwortet nicht. $device ist dieses Gerät, wie die Person es genannt hat.
own-workspace-device-away = Dein Server { $device } antwortet nicht. Prüfe, ob er eingeschaltet und mit dem Internet verbunden ist.
own-workspace-device-away-unnamed = Dein Server antwortet nicht. Prüfe, ob er eingeschaltet und mit dem Internet verbunden ist.
own-workspace-device-away-title = Dein Server ist nicht erreichbar
# Warum es sonst nicht hereingelassen wird: $kind ist das fragende Gerät, `phone` oder `computer`.
own-workspace-refused-title = { $kind ->
    [phone] Dein Arbeitsbereich hat dieses Telefon nicht hereingelassen
   *[computer] Dein Arbeitsbereich hat diesen Computer nicht hereingelassen
}
own-workspace-not-let-in = { $kind ->
    [phone] Erlaube dieses Telefon auf einem deiner anderen Geräte und öffne Tilo hier dann erneut.
   *[computer] Erlaube diesen Computer auf einem deiner anderen Geräte und öffne Tilo hier dann erneut.
}
own-workspace-sign-in-again = { $kind ->
    [phone] Dieses Telefon ist von Tilo abgemeldet. Melde dich mit einem Ticket von einem deiner anderen Geräte erneut an.
   *[computer] Dieser Computer ist von Tilo abgemeldet. Melde dich mit einem Ticket von einem deiner anderen Geräte erneut an.
}
own-workspace-too-old = { $kind ->
    [phone] Tilo auf diesem Telefon ist zu alt für deinen Arbeitsbereich. Aktualisiere es und öffne es dann erneut.
   *[computer] Tilo auf diesem Computer ist zu alt für deinen Arbeitsbereich. Aktualisiere es und öffne es dann erneut.
}
own-workspace-unreached-title = Dein Arbeitsbereich ist nicht erreichbar
own-workspace-unreached = { $kind ->
    [phone] Prüfe, ob dieses Telefon mit dem Internet verbunden ist.
   *[computer] Prüfe, ob dieser Computer mit dem Internet verbunden ist.
}

# Die eigenen Aktionen des Layouts, wie das Fensterverwaltung eines Workspace sie liest.
so-tilo-layout-read = Lies das Layout: die Workspaces, Streifen und Fenster darauf, die App und den Record, die jedes Fenster zeigt, und die anderen Workspaces, die der Aufrufer hier erreicht.
so-tilo-layout-place = Öffne ein Fenster einer App im Layout, als das des Aufrufers: neben dem vordersten Fenster, auf dem Record, das es nennt, oder dem der App eigenen. Ein Record, den ein Fenster bereits zeigt, bleibt, wo er ist.
so-tilo-layout-close = Schließe ein Fenster im Layout, überall wo es gezeigt wird. Sein Record bleibt im Workspace.
so-tilo-layout-position = Stelle ein Fenster an einen Punkt auf der Leinwand seines Workspaces, so wie es ein Ziehen zurücklässt, das es dort losgelassen hat: ein Anordnungsschritt für die ganze Geste.
so-tilo-layout-size = Gib einem Fenster eine Größe auf der Leinwand seines Workspaces, wie das Ziehen seiner Kante es tut.
so-tilo-layout-activate = Bringe ein Fenster vor seinen Streifen und seinen Workspace nach vorn, wie ein Druck auf seine Leiste es tut.

# Was der Paket-Cache eines Geräts anbietet, wie sein Daemon es veröffentlicht.
so-tilo-packages-collect = Zurückgewinnen, was nichts mehr braucht
so-tilo-packages-verify = Die installierten Apps gegen ihre Pakete prüfen
so-tilo-packages-install-dev = Eine gebaute App als Entwicklungsbuild dieses Geräts installieren
so-tilo-packages-runtime-install = Eine Laufzeit bauen und installieren
so-tilo-packages-runtime-fetch = Eine Laufzeit holen und installieren, die ein Repository anbietet
so-tilo-packages-runtime-remove = Eine Laufzeit entfernen
so-tilo-packages-runtime-pin = Eine Laufzeit behalten
so-tilo-packages-runtime-unpin = Eine Laufzeit freigeben, wenn nichts mehr auf ihr läuft
so-tilo-packages-image-add = Ein Umgebungsabbild hinzufügen
so-tilo-packages-image-remove = Ein Umgebungsabbild entfernen
so-tilo-packages-image-fetch = Ein Umgebungsabbild holen
so-tilo-packages-flatpak-remote-add = Ein Flatpak-Repository hinzufügen
so-tilo-packages-flatpak-remote-remove = Ein Flatpak-Repository entfernen
so-tilo-packages-flatpak-remote-enable = Ein Flatpak-Repository aktivieren
so-tilo-packages-flatpak-remote-disable = Ein Flatpak-Repository deaktivieren
so-tilo-packages-flatpak-flathub = Flathub hinzufügen
so-tilo-packages-flatpak = Was die Flatpak-Installation dieses Geräts enthält
so-tilo-packages-flatpak-catalogue = Die Apps, die ein Flatpak-Repository anbietet
so-tilo-packages-catalogue = Die Apps, die ein Tilo-Repository anbietet
so-tilo-packages-runtime-offer = Der Build einer Laufzeit, den ein Tilo-Repository anbietet

agent-tools-resource = Agentenwerkzeuge
agent-tools-list = Werkzeuge auflisten
agent-tools-list-detail = Listet die Werkzeuge, mit denen ein Agent in seiner Sitzung arbeitet.
agent-tools-call = Ein Werkzeug aufrufen
agent-tools-call-detail = Führt eines der Werkzeuge des Agenten als Schritt seiner Sitzung aus und antwortet, was es gesagt hat.

window-follow-resource = Fenster
window-follow-follow = Der Ansicht von jemandem folgen
window-follow-follow-detail = Sagt den Apps eines Arbeitsbereichs auf diesem Gerät, wessen Ansicht du folgst.
window-follow-handoff = Ein Fenster an ein anderes Gerät übergeben
window-follow-handoff-detail = Bittet eine App auf diesem Gerät um den nächsten Schritt, ihr Fenster auf ein anderes Gerät zu verschieben.

# Die Anrufe der Live-Sitzung eines Arbeitsbereichs, denen dieses Gerät beitritt und die es verlässt.
live-call-resource = Live-Sitzung
live-call-join = Beitreten
live-call-join-detail = Auf diesem Gerät einem Anruf dieses Arbeitsbereichs beitreten.
live-call-leave = Verlassen
live-call-leave-detail = Den Anruf verlassen, in dem dieses Gerät hier ist.

# Nearby Send between the person's devices, as the daemon carries it and their shell shows it.
nearby-send-resource = In der Nähe senden
nearby-send-offer = Eine Datei an ein Gerät senden
nearby-send-offer-detail = Bietet eine Datei, die dieses Gerät schon hält, einem anderen deiner Geräte an, das wählt, wo sie landet.
nearby-send-keep = Eine gesendete Datei behalten
nearby-send-keep-detail = Behält eine Datei, die ein anderes deiner Geräte angeboten hat, in dem Ordner, den du wählst.
nearby-send-refuse = Eine Datei ablehnen
nearby-send-refuse-detail = Lehnt eine Datei ab, die ein anderes deiner Geräte angeboten hat.
nearby-send-stop = Eine Übertragung anhalten
nearby-send-stop-detail = Hält eine Übertragung an, die hinaus- oder hereingeht.
nearby-send-again = Eine Datei erneut anbieten
nearby-send-again-detail = Bietet eine fehlgeschlagene Übertragung erneut an.
nearby-send-piece = Ein Stück einer angebotenen Datei lesen
nearby-send-piece-detail = Liest ein Stück einer Datei, die dieses Gerät angeboten hat, für das Gerät, das sie nimmt.
nearby-send-keep-question = „{ $name }“ von { $device } behalten?

## The actions of this device's timing diagnostics

so-tilo-device-diagnostics-set-timing = Jede App oder eine App mit diesen Schaltern messen oder das Messen beenden

## The actions of this device's server settings

so-tilo-device-server-set-service = Einen Dienst anbieten oder zurückziehen
so-tilo-device-server-set-work = Wessen Arbeit dieses Gerät annimmt
so-tilo-device-server-set-work-room = Einen Teil des Rechners freihalten
so-tilo-device-server-set-work-while-charging = Arbeit nur beim Laden annehmen

## Die Kopien, die die Geräte der Person füreinander tragen

so-tilo-clipboard-share = Teilen, was dieses Gerät kopiert hat
so-tilo-clipboard-receive = Annehmen, was ein anderes Gerät kopiert hat
so-tilo-nearby-receive = Das Angebot eines anderen Geräts annehmen, damit die Person hier darüber entscheiden kann

## Arbeitsbereiche, die das gründende Gerät für die anderen Geräte der Person anlegt


## Schlüssel, die die Person für ihre Programme bestätigt, von ihrer Wurzel hier beglaubigt

so-tilo-keys-certify = Einen Schlüssel für eines deiner Programme anlegen
keys-certify-question = Den Schlüssel „{ $name }“ anlegen, der in { $reach } als du handelt?
keys-certify-every-workspace = allen deinen Arbeitsbereichen
keys-certify-one-workspace = einem deiner Arbeitsbereiche

## Wo dieses Gerät ist

so-tilo-device-location-locate = Wo dieses Gerät gerade ist, als Breiten- und Längengrad

# A computer of the person's asks their identity to certify the key it unlocks its disk with at
# boot: what they read where they answer, and what the computer is told. $computer is its name.
boot-unlock-asked = Entsperren für { $computer } einrichten?
boot-unlock-detail = Es entsperrt seine Festplatte beim Start mit Hilfe deiner Geräte.
boot-unlock-unattended = Danach startet es, ohne dich erneut zu fragen.
boot-unlock-computer = Computer
boot-unlock-key = Startschlüssel
boot-unlock-declined = Du hast auf deinem anderen Gerät abgelehnt, daher entsperrt dieser Computer seine Festplatte nicht mit deinen Geräten. Er öffnet sich weiterhin mit seinem Passwort oder Wiederherstellungsschlüssel.
boot-unlock-unanswered = Auf deinem anderen Gerät hat niemand rechtzeitig geantwortet, daher entsperrt dieser Computer seine Festplatte nicht mit deinen Geräten. Versuche es noch einmal, wenn du an diesem Gerät bist.

# Ein Gerät von dir fragt beim frühen Start ein anderes deiner Geräte nach der Hälfte seines
# Datenträgerschlüssels, die es allein nicht lesen kann. $device ist das fragende Gerät, wie du es
# genannt hast; $slot sind Datenträger und Schlüsselslot. Der Code auf seinem Startbildschirm
# steht als Angabe daneben.
unlock-asked = { $device } entsperren?
unlock-detail = Es startet gerade und bittet dich um die Hälfte seines Datenträgerschlüssels, die dieses Gerät für es hält, für { $slot }. Vergleiche den Code mit dem auf seinem Startbildschirm.
unlock-code = Code auf seinem Bildschirm
unlock-gone = Das fragende Gerät wartet nicht mehr
unlock-unanswered = Niemand hat rechtzeitig geantwortet, daher wurde das Gerät nicht entsperrt

# Ein Programm auf diesem Computer, das seinen Dienst selbst erreicht, fragt nach etwas, das nur
# die Identität der Person signiert: $path ist die Datei des Programms, wie das System sie nennt.
devices-add-always-verb = Geräte hinzufügen
devices-add-always-for = für 24 Stunden
asked-by-program = ein Programm ({ $path })
asked-by-a-program = ein Programm
asked-program-unanswered = Keines deiner Geräte hat geantwortet, daher hat sich nichts geändert.

asked-program-vault = { $program } möchte die Passwörter öffnen, die du auf diesem Computer aufbewahrst.
asked-program-vault-seal = { $program } möchte die Passwörter speichern, die du auf diesem Computer aufbewahrst.
asked-program-sign = { $program } möchte als dieser Computer unterschreiben.
asked-program-agent = { $program } möchte hier als dein Agent arbeiten. Er darf ansehen, was dieser Computer für dich aufbewahrt, und fragt dich, bevor er etwas davon ändert.
asked-agent-unasked = Auf diesem Computer kann noch niemand gefragt werden, ob dieser Agent hier arbeiten darf; deshalb darf er es nicht.
asked-agent-waiting = Seine Person wird auf ihren Geräten gefragt, ob sie diesen Agenten zulässt. Versuche es erneut, sobald sie antwortet.
asked-program-over-ssh = { $program } über SSH auf { $host }
asked-program-unnamed = Ein Programm
asked-program-once = Einmal erlauben
asked-program-decline = Nicht erlauben
program-key-declined = Du hast das auf deinen Geräten nicht erlaubt, daher hat sich nichts geändert.
# Terminal opens the person's own shell on this computer, which asks them first.
asked-host-shell = Deine eigene Shell auf diesem Computer öffnen, die alles kann, was dein Konto kann
asked-host-shell-always = Immer erlauben
host-shell-not-allowed = Du hast deine eigene Shell auf diesem Computer nicht erlaubt.
program-key-unasked = Tilo fragt dich auf deinen Geräten, bevor ein Programm den Schlüssel dieses Computers verwendet, und kann sie noch nicht erreichen. Melde dich auf diesem Computer bei Tilo an und versuche es dann erneut.
boot-unlock-no-root-device = Keines deiner Geräte, die deine Identität bewahren, ist gerade erreichbar. Schalte eines ein, verbinde es mit dem Internet und melde dich an, dann versuche es noch einmal.

# Ein anderes Gerät der Person spricht eine Peer-Protokollversion, mit der dieses nicht
# zusammenarbeitet: $device ist der Name, den ihr Verzeichnis ihm gibt. Aktualisieren muss die
# Seite, die zurückliegt.
system-update-app-name = Updates
version-mismatch-updating-title = { $device } hat ein neueres Tilo
version-mismatch-updating-body = Dieser Rechner aktualisiert und startet neu, sobald der Bildschirm eine Weile gesperrt ist.
version-mismatch-needs-update-title = { $device } muss aktualisieren
version-mismatch-needs-update-body = Aktualisiere Tilo dort, dann arbeiten beide wieder zusammen.
version-mismatch-unknown-updating-title = Ein anderes Gerät hat ein neueres Tilo
version-mismatch-unknown-updating-body = Dieser Rechner aktualisiert und startet neu, sobald der Bildschirm eine Weile gesperrt ist.
version-mismatch-unknown-needs-update-title = Ein anderes Gerät muss aktualisieren
version-mismatch-unknown-needs-update-body = Aktualisiere Tilo dort, dann arbeiten beide wieder zusammen.

# Ein Gerät hat Änderungen daran geschickt, wer zu einem Arbeitsbereich gehört, die dieser Rechner
# nicht übernimmt: eine ältere Tilo-Version hat sie gemacht, oder sie wurden unterwegs verändert.
# $device ist der Name, den das Verzeichnis der Person dem Gerät gibt, $workspace der Name des
# Arbeitsbereichs und $owner der Name, den seine Mitgliederliste der Person gibt, der er gehört.
unsigned-members-title = Dieser Rechner hat Änderungen von { $device } an den Mitgliedern von { $workspace } nicht übernommen
unsigned-members-unknown-title = Dieser Rechner hat Änderungen eines anderen Geräts an den Mitgliedern von { $workspace } nicht übernommen
unsigned-members-some-workspace = einem Arbeitsbereich
unsigned-members-body = Sie stammen aus einer älteren Tilo-Version oder wurden unterwegs verändert. Das regelt sich von selbst, sobald das Gerät von { $owner } das nächste Mal startet; bis dahin behält dieser Rechner die Mitglieder, die er hatte.
unsigned-members-unknown-owner-body = Sie stammen aus einer älteren Tilo-Version oder wurden unterwegs verändert. Das regelt sich von selbst, sobald das Gerät der Person, der der Arbeitsbereich gehört, das nächste Mal startet; bis dahin behält dieser Rechner die Mitglieder, die er hatte.

# Ein Entwicklungsbuild, den die Person auf diesem Rechner installiert hat: $app ist der Name,
# unter dem er angezeigt wird. Er ist nicht vertrauenswürdiger Code, bis sie erlaubt, was er darf.
dev-build-installed-title = { $app } ist als Entwicklungsbuild installiert
dev-build-installed-body = Es ist nicht vertrauenswürdiger Code, den du hier installiert hast: Es bekommt nichts, bis du erlaubst, was es darf. Du kannst es im App Store entfernen.

so-tilo-browser-open = Browser öffnen

# The workspace's own folder on this device, as its actions list it.
device-files-open = In Dateien ablegen
device-files-new-folder = Einen Ordner anlegen
device-files-rename = Umbenennen
device-files-move = Verschieben
device-files-copy-into = Kopieren
device-files-trash = In den Papierkorb legen
device-files-restore = Zurücklegen
device-files-write-file = Eine Datei schreiben
device-files-purge = Endgültig löschen
device-files-compress = Komprimieren
device-files-extract = Entpacken
device-files-undo = Zurücknehmen
offload-place = Platzieren

# This device and the person's other devices, as their actions list them.
device-info = Dieses Gerät
device-logIn = Mit einem Ticket anmelden
device-issue = Ein Gerät hinzufügen
device-rename = Ein Gerät umbenennen
device-revoke = Ein Gerät widerrufen
device-identities = Die Identitäten auflisten
device-useIdentity = Eine Identität für neue Apps verwenden
device-removeIdentity = Eine Identität entfernen
device-protectIdentity = Den Schlüssel einer Identität schützen

# The device's own actions, its servers', its updates' and its settings', as its listing names them.
device-answerSignIn = Eine Anmeldung beantworten
device-approve = Die Anmeldung eines Browsers bestätigen
device-backup = Die Person sichern
device-booted = Ein Update ist gestartet
device-certifyKey = Einen Schlüssel zertifizieren
device-checkCallerProof = Den Nachweis eines Aufrufers prüfen
device-dev-id = Die Kennung eines Entwicklungsbuilds
device-drain = Einen Server leeren
device-endorseImage = Ein Systemabbild bestätigen
device-floor = Die Rollback-Grenze verschieben lassen
device-found = Als neue Person beginnen
device-journal = Das Journal eines Servers lesen
device-keepRecoveryKey = Den Wiederherstellungsschlüssel der Festplatte dieses Rechners behalten
device-openTerminal = Eine gehostete Terminal-Shell öffnen
device-openVault = Auf diesem Gerät gespeicherte Passwörter und andere Geheimnisse lesen
device-pause-updates = Updates auf einem Server anhalten
device-pending = Einen Browser anmelden
device-prepare = Die Update-Runde dieses Servers übernehmen
device-reboot = Einen Server neu starten
device-recoveryWords = Die Wiederherstellungswörter zeigen
device-releaseHalf = Die Entsperrhälfte eines Starts freigeben
device-remove = Eine Einstellung entfernen
device-renewCertificates = Meine Zertifikate hier erneuern
device-reported = Einen Schritt einer Anmeldung melden
device-restart = Einen Dienst auf einem Server neu starten
device-restore = Eine Person wiederherstellen
device-resume-updates = Updates auf einem Server wieder aufnehmen
device-rollback = Einen Server das vorherige System starten lassen
device-sealVault = Passwörter und andere Geheimnisse für die Speicherung auf diesem Gerät verschlüsseln
device-set = Eine Einstellung ändern
device-set-default-start = Tilo auf einem Server standardmäßig starten lassen
device-setUpUnlock = Das Entsperren der Festplatte dieses Computers einrichten
device-setProfile = Meiner Person einen Namen oder ein Bild geben
device-sign = Als dieses Gerät signieren
device-stage-update = Ein Update auf einem Server bereitstellen
device-status = Einen Server fragen, wie es ihm geht
device-terminalRecords = Die Umgebungen von Terminal lesen oder schreiben
device-update = Ein Gerät aktualisieren

# The workspace's environments, Wi-Fi passphrases and approved checks, as their listings name them.
environment-create = Eine Umgebung anlegen
environment-list = Die Umgebungen auflisten
wifi-lookup = Eine geteilte WLAN-Passphrase finden
wifi-share = Eine WLAN-Passphrase mit deinen Geräten teilen
approved-checks-run = Eine freigegebene Prüfung ausführen

# The seats' actions, as a computer's root listing names them.
seats-signed-in = Ein Konto hat sich angemeldet
seats-left = Ein Konto ist gegangen
seats-joined = Ein Konto ist die Person, der dieser Computer beigetreten ist
seats-certified = Meinen Schlüssel hier zertifizieren

# A workspace backup this device runs: the account it is kept in, and what is told when a run fails.
# $plan is the backup's name; $account the storage account's; $why the provider's own words.
backups-app-name = Datensicherung
backups-failed-title = { $plan } wurde nicht gesichert
backups-place-gone = Das Konto, in dem die Sicherung liegt, ist nicht mehr mit dem Arbeitsbereich verbunden. Wähle in der Datensicherung einen anderen Ort.
backups-disk-no-session = Auf diesem Gerät ist niemand angemeldet, deshalb erreicht es seine Laufwerke und Ordner nicht.
backups-place-no-files = { $account } hält keine Dateien für den Arbeitsbereich. Schalte seine Dateien in den Einstellungen ein oder wähle in der Datensicherung einen anderen Ort.
backups-place-unreachable = { $account } war nicht erreichbar: { $why }

# Warum das Gerät für eine App keine Webanfrage gestellt hat, wie die App es zeigt: $app ist der
# Name der App, $host der angefragte Server.
web-no-network = { $app } hat keine Berechtigung, das Netzwerk zu verwenden.
web-host-not-granted = { $app } hat keine Berechtigung, { $host } zu erreichen.
web-not-installed = { $app } ist auf diesem Computer nicht installiert und erreicht von hier aus kein Netzwerk.
web-bad-address = { $app } hat { $url } angefragt, das ist keine Webadresse.
web-unreachable = { $app } konnte { $host } nicht erreichen: { $reason }
web-timed-out = { $host } hat { $app } nicht innerhalb von { $seconds } Sekunden geantwortet.
web-private-address = { $app } kann { $host } nicht von einer geteilten Seite aus erreichen: Eine Seite erreicht nur das öffentliche Internet.
web-too-many-redirects = { $host } hat { $app } über zu viele Weiterleitungen weitergeschickt.

# Was ein Agent hört, dessen Person seinen Schlüssel widerrufen hat, wenn seine Verbindung endet.
agent-key-revoked = Der Zugriff dieses Agenten wurde widerrufen: seine Person hat ihm den Schlüssel entzogen, deshalb kann er nicht mehr für sie handeln. Verbinde ihn erneut, wenn er wieder zugelassen werden soll.

# Warum eine Geräteaktion, die nur die Wurzel der Person unterschreibt, über eine Verbindung
# abgelehnt wird, die keiner Person gehört, und was dann zu tun ist: Es lief nichts, und du
# bestätigst es selbst in Tilo auf einem deiner Geräte. Die Worte verraten nicht, ob dieser
# Computer deine Wurzel hält.
device-root-action-needs-your-press = Nichts wurde ausgeführt: Das bestätigst nur du selbst in Tilo auf einem deiner Geräte. Ein Programm kann das nicht für dich tun.

files-put-kept-out = Eine Regel hält dich davon ab, Dateien in diesen Ordner zu legen.
files-change-kept-out = Eine Regel hält dich davon ab, Dateien in diesem Ordner zu ändern.
files-change-any-kept-out = Das lässt sich nicht zurücknehmen: Eine Regel hält dich davon ab, einige Dateien des Arbeitsbereichs zu ändern.
files-keep-kept-out = Eine Regel hält dich davon ab, Dateien in „{ $folder }“ zu speichern.
files-workspace-gone = Dieses Gerät bewahrt die Dateien des Arbeitsbereichs nicht mehr auf.
files-change-taken-back = Du kannst die Dateien dieses Arbeitsbereichs nicht mehr ändern.
files-taken-kept-out = Das bleibt, wo es ist: Eine Regel hält dich von etwas darin fern.
files-put-refused = Du kannst diesem Arbeitsbereich keine Dateien hinzufügen: Dein Zugriff umfasst das nicht.
files-change-refused = Du kannst die Dateien dieses Arbeitsbereichs nicht ändern: Dein Zugriff umfasst das nicht.
files-read-refused = Du kannst die Dateien dieses Arbeitsbereichs nicht lesen: Dein Zugriff umfasst sie nicht.
files-not-served = Dieser Computer stellt die Dateien dieses Arbeitsbereichs nicht bereit.

# A caller other than the person's own plain client on this computer asks what only the shell runtime asks.
shell-runtime-asks-refused = nur die eigenen Programme der Person auf diesem Computer fragen nach den Umgebungen und Shells von Terminal oder nach den Geräten der Person

# Warum eine App nicht geöffnet oder ausgeführt wurde: dieser Computer dient dem Arbeitsbereich,
# aber die Kopie, die sagt, wessen Apps er vertraut, ist noch nicht geladen. Was die Person tun kann.
packages-workspace-not-loaded = Dieser Computer hat deinen Arbeitsbereich noch nicht geladen. Warte einen Moment und versuch es dann erneut.
# Warum eine App nicht geöffnet oder ausgeführt wurde: der Arbeitsbereich hat dem Schlüssel ihres
# Herausgebers das Vertrauen entzogen. $app ist der Name der App, $reason der genannte Grund.
apps-publisher-revoked = { $app } kann nicht geöffnet werden: Dieser Arbeitsbereich hat ihrem Herausgeber das Vertrauen entzogen ({ $reason }).
