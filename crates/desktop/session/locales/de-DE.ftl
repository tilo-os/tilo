# Hinweise, die die Sitzung der Person zeigt: knapper Speicher, ankommende
# Medien-Codecs, eine beendete Sitzung oder ein angehaltener Computer, ein
# Update, das auf einen Neustart wartet, und eine Grafik, die nicht mehr
# reagiert.
battery-app-name = Energie
battery-low-title = Akku fast leer
battery-low-body = Noch { $percent } %. Lade das Gerät an, um weiterzuarbeiten.
battery-critical-title = Akku kritisch leer
battery-critical-suspend-body = Noch { $percent } %. Die Arbeit wird gesichert und das Gerät schläft ein.
battery-critical-plug-body = Noch { $percent } %. Lade das Gerät bitte jetzt an.

idle-inhibit-unnamed-app = Eine App

remote-use-hold = Fernzugriff von einem anderen deiner Geräte

device-agents-not-accepted = Dieses Gerät nimmt keine Agenten von deinen anderen Geräten an. Schalte in seinen Einstellungen unter Geräte „Agenten von meinen anderen Geräten annehmen“ ein.
device-agent-stopped = Du hast diesen Agenten auf diesem Gerät gestoppt.

storage-app-name = Speicher
storage-volume-home = deine Dateien
storage-volume-system = das System
storage-low-title = Der Speicher ist fast voll
storage-low-body = Noch { $free } frei für { $volume }. Lösche große Downloads oder öffne Einstellungen, Speicher, um Platz zu schaffen.
storage-full-title = Der Speicher ist voll
storage-full-body = Nur noch { $free } frei für { $volume }. Neue Dateien und Änderungen werden eventuell erst gespeichert, wenn wieder Platz ist. Alles andere funktioniert weiter.

graphics-app-name = Grafik
graphics-stopped-title = Grafik reagiert nicht mehr
graphics-stopped-body = Alles funktioniert weiter, ist aber möglicherweise langsamer, bis du den Computer neu startest.
files-mount-app-name = Dateien
app-folder-refused-app = Tilo
app-folder-refused-title = { $app } wurde neu gestartet
app-folder-refused-body = Es wurde neu gestartet, weil der Arbeitsbereich es nicht mehr auf { $folder } zugreifen lässt.
files-mount-not-yours-title = Das sind die Dateien von { $name }
files-mount-not-yours-body = Auf diesem Computer öffnet sie nur das Konto von { $name }. Melde dich als { $name } an, um sie zu nutzen.
files-mount-unowned-title = Die Dateien auf diesem Computer sind noch nicht geöffnet
files-mount-unowned-body = Sie öffnen sich für die Person, der sie gehören, sobald diese Person sich hier anmeldet.
files-mount-yours-title = Deine Dateien auf diesem Computer sind noch nicht geöffnet
files-mount-yours-body = Sie öffnen sich, sobald der Dateidienst dieses Computers für dich neu startet. Ein Neustart des Computers startet ihn.

codec-app-name = Video- und Audioformate
codec-hardware-ready = Hardware-H.264/HEVC ist bereit
codec-installed = Mehr Video- und Audioformate sind eingeschaltet
codec-installed-mesa-waiting = { $applies } Hardware-H.264/HEVC folgt, sobald ein passender Treiber veröffentlicht ist.
codec-failed = Mehr Video- und Audioformate konnten nicht eingeschaltet werden
codec-failed-retry = Öffne Einstellungen, Updates, um es erneut zu versuchen.
codec-failed-with-error = { $error } Öffne Einstellungen, Updates, um es erneut zu versuchen.

crash-notice-app-name = Desktop
crash-notice-title = Der Desktop wurde neu gestartet
crash-notice-froze-body = Er reagierte um { $time } nicht mehr. Ein Bericht darüber bleibt auf diesem Computer.
crash-notice-crashed-body = Er wurde um { $time } unerwartet beendet. Ein Bericht darüber bleibt auf diesem Computer.
crash-notice-stopped-title = Der Computer wurde neu gestartet
crash-notice-stopped-body = Er wurde vor diesem Start unerwartet angehalten. Ein Bericht darüber bleibt auf diesem Computer.

identity-backup-app-name = Tilo-Identität
identity-backup-reminder-title = Deine Identität ist noch nicht gesichert
identity-backup-reminder-body = Es gibt sie nur auf diesem Computer. Eine Sicherung bringt sie zurück, wenn dieser Computer verloren geht; unter Geräte kannst du sie jederzeit sichern.
identity-backup-reminder-now = Sichern
identity-backup-reminder-off = Nicht mehr erinnern
identity-backup-failed-title = Die Sicherung wurde nicht geöffnet

system-update-app-name = Updates
system-update-restart-title = Neu starten, um die Updates abzuschließen
system-update-restart-body = Deine Fenster sind nach dem Neustart wieder da.
power-restart = Neu starten

## Was dieser Computer vom eigenen Update nicht lesen konnte und deshalb nicht

## ausgeführt hat. Der nächste Blick liest es erneut.
update-state-unreadable-title = Der Update-Stand ließ sich nicht lesen
update-state-unreadable-body = Dieser Computer konnte nicht lesen, wie weit das letzte Update gekommen ist, und hat daher nichts unternommen. Er versucht es von selbst erneut; unter Einstellungen, Updates steht, was er weiß.

## Eine Version, die dieser Computer versucht hat, startete innerhalb ihrer

## Versuche nicht, und der Bootloader ging auf die Version zurück, die zuvor

## lief: einmal gesagt, mit dem Ort, an dem die fehlgeschlagenen Versuche

## hinterlassen haben, was sie fanden.
system-update-went-back-title = Zurück auf die vorherige Version
system-update-went-back-body = { $what } startete nach { $tries } Versuchen nicht, deshalb ist dieser Computer auf { $running } zurückgegangen. Was die fehlgeschlagenen Versuche hinterlassen haben: { $summary }.
system-update-went-back-unnamed = Die neue Version
system-update-went-back-several-tries = mehreren
system-update-went-back-runs-before = die vorherige Version

## Das bereitgestellte Update ließ sich nicht im laufenden Betrieb anwenden und

## wurde zurückgenommen: einmal je Update gesagt, mit dem Neustart, der es

## abschließt.
system-update-live-failed-title = Das Update braucht einen Neustart
system-update-live-failed-body = Es ließ sich nicht im laufenden Betrieb abschließen, deshalb hat sich noch nichts geändert. Starte den Computer neu, um es abzuschließen.

## Die Liste der eigenen Arbeitsbereiche, die dieser Computer aufbewahrt hat,

## ließ sich nicht lesen: er beginnt die Liste neu, statt nichts zu zeigen.
workspaces-app-name = Arbeitsbereiche
workspace-not-founded-title = { $name } ließ sich nicht im Arbeitsbereichsdienst dieses Computers speichern
workspace-not-founded-body = Der Arbeitsbereich ist vorerst nur auf diesem Computer, und diese Sitzung versucht es erneut. { $reason }

## Der gespeicherte Schreibtisch dieses Geräts ließ sich nicht öffnen: der

## eigene Schreibtisch liegt weiterhin auf der Platte, und diese Sitzung startet

## leer, damit nichts darüber geschrieben wird.

## Der Schreibtisch, den Tilo vor dieser Version führte, der nicht übernommen

## wurde: er liegt unverändert auf der Platte, und diese Sitzung behält ihren

## eigenen.

## Ein Fenster, das dieses Gerät offen ließ und dessen App nicht zurückkam.
shell-window-not-installed = { $app } ist auf diesem Rechner nicht installiert
shell-window-installed-nowhere = Es ist auf diesem Rechner nicht installiert
shell-window-would-not-start = { $app } konnte nicht gestartet werden
shell-window-did-not-open = { $app } wurde gestartet, hat aber kein Fenster geöffnet
shell-window-waits-for-host = { $app } wartet darauf, dass { $host } dieses Gerät aufnimmt
shell-window-not-allowed = Dieser Arbeitsbereich lässt { $app } hier nicht öffnen

## Ein Fenster, das die Aufzeichnung der Person aufbewahrt hat und dessen

## gespeicherter Zustand sich in dieser Version nicht lesen lässt: sein Tab

## sagt, warum das Fenster nicht hier ist, statt dass der Platz verschwindet.



send-to-agent-unnamed = Agent
send-to-resource = Senden an
send-to-refused-title = Nicht an { $to } gesendet

## Die Registratur der Programme, die die Person heruntergeladen hat, lässt sich

## nicht lesen: keine ihrer Apps wird aufgelistet, und keine ist fort.
refused-write-app = Änderungen
refused-write-title = { $device } hat deine Änderung nicht angenommen
refused-write-action-title = { $device } hat „{ $action }“ nicht angenommen
refused-write-part-title = { $device } hat { $refused } der { $of } Änderungen in „{ $action }“ nicht angenommen
refused-write-body = Deine Änderung bleibt auf den Geräten, die sie angenommen haben: { $reason }.
refused-write-not-your-step = Du kannst hier nur deine eigenen Änderungen rückgängig machen.

## Eine Einstellung, die die Person geändert hat, wurde nicht dort abgelegt, wo die
## Programme dieses Rechners sie lesen: sie ist gespeichert, und sie handeln
## womöglich noch nach dem, was vorher eingestellt war.
settings-app-name = Einstellungen
settings-not-shared-title = Einige Programme haben die Änderung nicht erhalten
settings-not-shared-body = Einige Programme auf diesem Gerät verwenden möglicherweise noch die vorherige Einstellung.
settings-not-changed-title = Einstellungen nicht geändert
settings-unanswered-title = Änderung nicht bestätigt
settings-unanswered-body = Dieses Gerät hat nicht geantwortet. Prüfe die Angaben unter „{ $sections }“, bevor du es erneut versuchst.
settings-refused-body = Dein Arbeitsbereich hat die Änderung unter „{ $sections }“ nicht übernommen.

## Diese Sitzung nimmt an der Zusammenarbeit des Arbeitsbereichs nicht teil: was
## die Person hier tut, erreicht kein anderes Gerät, und nichts von anderen erreicht
## sie hier. Der Grund ist der, den die Sitzung genannt bekommen hat.
collab-app-name = Tilo
collab-unavailable-title = Zusammenarbeit nicht verfügbar
collab-unavailable-body = Was du hier tust, bleibt auf diesem Rechner: es erreicht deine anderen Geräte und die Menschen, mit denen du arbeitest, nicht, und nichts von ihnen erreicht dich. { $reason }

## Warum ein Gerät oder ein Arbeitsbereich eine Änderung nicht angenommen hat,

## als Fortsetzung des Satzes davor.
refusal-reason-revoked = dem Gerät wurde der Zugang entzogen
refusal-reason-expired = die Bescheinigung des Geräts ist abgelaufen
refusal-reason-not-certified = das empfangende Gerät hat das Zertifikat des Absenders noch nicht bestätigt
refusal-reason-forbidden = das darf es nicht ändern
refusal-reason-malformed = die Änderung war nicht lesbar
refusal-reason-waiting = sie wartet auf frühere Änderungen
refusal-reason-conflict = eine andere Änderung hält ihren Platz
refusal-reason-full = dort ist kein Platz mehr
refusal-reason-other = der Grund ist nicht bekannt
refusal-reason-unsigned = sie ändert, wer zum Arbeitsbereich gehört, und stammt aus einer älteren Tilo-Version oder wurde unterwegs verändert
refusal-reason-not-your-step = nur wer sie gemacht hat, darf sie rückgängig machen

# Was eine Person am geteilten Schreibtisch eines Arbeitsbereichs geändert hat,
# ist dort nicht angekommen: die Änderung bleibt auf diesem Gerät.
shell-not-shared-app = Geteiltes Layout
shell-not-shared-title = { $workspace } hat dein Layout nicht übernommen
# Dasselbe für einen Arbeitsbereich, den niemand benannt hat, und für einen, den dieses Gerät vor
# dem Hinweis verlassen hat: Einen Namen gibt es dann nicht.
shell-not-shared-title-unnamed = Ein Arbeitsbereich ohne Namen hat dein Layout nicht übernommen
shell-not-shared-title-gone = Ein Arbeitsbereich, in dem dieses Gerät nicht mehr ist, hat dein Layout nicht übernommen
shell-not-shared-body = Es bleibt auf diesem Gerät: { $reason }.

# Das Gerät einer mitarbeitenden Person spricht eine andere Tilo-Protokollversion:
# die beiden arbeiten wieder zusammen, sobald eines von ihnen aktualisiert.

# Was jemand in der Suche, auf einer Karte oder in einer Mitteilung gewählt
# hat, ist nicht geschehen, und die Zeile ist fort: die Mitteilung sagt, was
# gefragt war und warum es nicht geschah.
action-failed-app = Tilo
action-failed-title = { $what } hat nicht funktioniert
action-failed-body = { $reason }
action-failed-that-row = Das Öffnen dieses Suchergebnisses
action-failed-that-notification = Das Ausführen dieser Mitteilung
action-failed-that-app = Das Öffnen dieser App
action-failed-no-workspace = Es ist kein Arbeitsbereich offen.
action-failed-that-settings = Das Öffnen der Einstellungen
action-failed-that-files = Diese Datei in Dateien anzuzeigen
action-failed-that-change = Das Öffnen dieser Änderung
action-failed-that-agent = Den Zugriff dieses Agenten zurückzunehmen
downloaded-apps-app-name = Heruntergeladene Apps
downloaded-apps-unreadable-title = Deine heruntergeladenen Apps ließen sich nicht lesen
downloaded-apps-unreadable-body = Dieser Rechner konnte die Liste der Programme, die du zu deinen Apps hinzugefügt hast, nicht lesen, deshalb werden sie jetzt nicht aufgelistet. Nichts wurde entfernt: sie sind weiterhin auf diesem Computer.

## Ein Anzeigewerkzeug wollte eine Anzeigeanordnung erneut anwenden, die die

## Person gerade zurückgesetzt hatte.
display-tool-reapply-refused = { $tool } wollte eine Anzeigeanordnung erneut anwenden, die du zurückgesetzt hast
display-tool-reapply-refused-unknown = Ein Anzeigewerkzeug wollte eine Anzeigeanordnung erneut anwenden, die du zurückgesetzt hast

## Die eigenen Ressourcen der Sitzung: die Eingabegeräte, der Bildschirm, das

## Nachtlicht, die Lupe, die Bildschirme, die Zwischenablage und die Fragen zu

## den Apps der Person.
session-input = Eingabegeräte
session-toggle-touchpad = Touchpad ein- oder ausschalten
session-param-touchpad-on = Ob das Touchpad an ist; weglassen zum Umschalten
session-next-input-source = In der nächsten Tastatureingabequelle tippen
session-screen = Bildschirm
session-lock = Bildschirm sperren
session-log-out = Abmelden
session-power-menu = Das Energiemenü anzeigen
session-night-light = Nachtlicht
session-night-light-toggle = Nachtlicht ein- oder ausschalten
session-param-night-light-on = Ob das Nachtlicht an ist; weglassen zum Umschalten
session-magnifier = Lupe
session-magnifier-toggle = Lupe ein- oder ausschalten
session-magnifier-zoom-in = Stärker vergrößern
session-magnifier-zoom-out = Weniger vergrößern
session-displays = Bildschirme
session-input-devices = Eingabegeräte
session-privacy = Privatsphäre
session-workspace-access = Zugriff im Arbeitsbereich
session-access-revoke = Zugriff zurücknehmen
session-access-set-outside = Einer App den Ausgang erlauben oder verwehren
session-access-set-drive = Einer App eines deiner Geräte überlassen oder es ihr entziehen
session-access-set-role = Einem Mitglied eine andere Rolle geben
session-access-remove-member = Ein Mitglied entfernen
session-access-next-default = Die nächste App öffnet diese Art hier
session-access-next-personal-default = Die nächste App öffnet diese Art für dich
session-access-define-role = Eine Rolle anlegen oder umbenennen
session-access-set-custom-role = Einem Mitglied eine eigene Rolle des Arbeitsbereichs geben
session-access-remove-custom-role = Eine eigene Rolle des Arbeitsbereichs entfernen
session-access-set-document-access = Festlegen, wer ein Dokument lesen darf
session-access-set-agent-answer = Beantworten, was ein Agent in einer App tun darf
session-access-reset-agent-answers = Die Antworten eines Agenten auf seine Zulassung zurückstellen
session-access-set-agent-device = Einen Agenten ein Gerät nutzen lassen oder davon fernhalten
session-access-reset-agent-exception = Vor einer immer erlaubten Aktion wieder fragen
session-access-grant = Jemandem eine Berechtigung über seine Rolle hinaus geben
session-access-grant-drives = Einer App erlauben, eines deiner Geräte zu steuern
session-access-transfer-ownership = Den Arbeitsbereich einem anderen Mitglied übergeben
session-access-review-activity = Nachsehen, was im Arbeitsbereich getan wurde
session-access-add-emoji = Ein Bild zu den Emoji des Arbeitsbereichs hinzufügen
session-access-remove-emoji = Eines der Emoji des Arbeitsbereichs entfernen
session-workspace-access-no-workspace = Hier ist kein Arbeitsbereich geöffnet
session-access-you = Du
session-access-allows-read = Darf es lesen
session-access-allows-write = Darf es lesen und ändern
session-access-allows-folder = Darf den Ordner lesen
session-access-allows-folder-write = Darf den Ordner lesen und ändern
session-access-no-records = Dieses Gerät führt keine Liste gewählter Dateien
session-access-already-gone = Dieser Zugriff ist bereits weg
session-keyboard = Tastatur
session-spares = Bereitgehaltene Prozesse
wireless-unavailable = Kabellose Bildschirme sind gerade nicht verfügbar
wireless-unavailable-detail = Versuch es gleich noch einmal.
wireless-search-failed = Die Suche nach kabellosen Bildschirmen ist fehlgeschlagen
wireless-search-failed-detail = Prüfe, ob WLAN an ist, und versuch es dann erneut.
wireless-connect-failed = Die Verbindung ist fehlgeschlagen
wireless-connect-failed-detail = Prüfe, ob der Bildschirm an und in der Nähe ist, und versuch es dann erneut.
wireless-lost = Die Verbindung zum Bildschirm ist abgebrochen
wireless-lost-detail = Verbinde dich erneut, wenn er wieder da ist.
wireless-stop-failed = Das Teilen ließ sich nicht beenden
wireless-stop-failed-detail = Versuch es erneut.
session-displays-next = Nächste Bildschirmanordnung
session-displays-set = Bildschirme anordnen
session-displays-open-sheet = Wählen, wo der Schreibtisch erscheint
session-displays-close-sheet = Das Bildschirmfenster schließen
session-display-builtin = Eingebauter Bildschirm
session-display-external = Externer Bildschirm
session-clipboard = Zwischenablage
clipboard-not-kept-title = Eine Kopie wurde nicht behalten
clipboard-not-kept-body = { $reason }
session-quick-settings = Schnelleinstellungen
session-shell-styles = Schreibtischstile
session-style-make = Zu meinem machen
session-style-check = Ein Stilpaket prüfen
session-style-install = Ein Stilpaket installieren
session-turn-conversation = Ganze Unterhaltung
session-devices = Geräte
session-media-ask-title = { $media } hier fortsetzen?
session-media-ask-body = { $app } hat an dieser Stelle auf { $device } aufgehört.
session-media-ask-continue = Hier fortsetzen
session-media-ask-decline = Nein, dort lassen
session-media-no-app-title = Keine App hier kann es abspielen
session-media-no-app-body = Für { $media } von { $device } fehlt diesem Gerät eine App.
session-media-failed-title = { $media } wurde hier nicht fortgesetzt
session-media-failed-body = { $app } hat es nicht übernommen: { $error }
session-media-gone = Diese Übergabe ist vorbei.
session-media-no-player = Hier spielt nichts Medien ab.
session-wifi-shared-title = Passwort für { $network } mit { $devices } geteilt
session-wifi-shared-body = Sie treten dem Netz bei, ohne das Passwort einzugeben.
session-wifi-refused-title = Passwort konnte nicht mit { $devices } geteilt werden: { $error }
session-wifi-refused-body = Deine Geräte fragen danach, wenn sie beitreten.
session-wifi-your-devices = deinen anderen Geräten
session-device-and = { $first } und { $second }
session-continuity = Von einem anderen Gerät fortsetzen
session-continuity-page-unavailable = Die Seite ist nicht mehr verfügbar. Öffne sie auf deinem anderen Gerät und versuche es erneut.
session-continuity-page-unreachable = Dein anderes Gerät antwortet nicht. Stelle sicher, dass es online ist, und versuche es erneut.
session-speakers = Lautsprecher
session-devices-press = Eines deiner Geräte drücken
session-devices-another = einem anderen deiner Geräte
session-tether-app = Verbindung teilen
session-tether-asked = { $device } wird nach seiner Verbindung gefragt
session-tether-asked-body = Dort wird zugestimmt, dann tritt dieses Gerät seinem Hotspot bei.
session-tether-joined = Verbindung von { $device } wird genutzt
session-tether-joined-body = Beende es jederzeit unter Geräte; spätestens nach einer Stunde endet es von selbst.
session-tether-sharing = Diese Verbindung wird mit { $device } geteilt
session-tether-sharing-body = Der Hotspot endet, wenn { $device } fertig ist, spätestens nach einer Stunde.
session-tether-not-shared = Keine Verbindung geteilt
session-tether-declined = { $device } hat abgelehnt.
session-tether-not-started = { $device } konnte seinen Hotspot nicht starten.
session-tether-not-joined = Dieses Gerät konnte dem Hotspot von { $device } nicht beitreten.
session-tether-given-up = { $device } hat nicht rechtzeitig geantwortet oder ist weg.
session-tether-ended = Verbindung wird nicht mehr geteilt
session-tether-ended-body = { $device } und dieses Gerät teilen keine Verbindung mehr.
session-tether-unknown = Dieses Gerät gehört nicht zu deinen.
session-tether-same = Ein Gerät kann nicht seine eigene Verbindung nutzen.
session-tether-already = Dieses Gerät nutzt bereits die Verbindung eines anderen Geräts.
session-tether-ask-title = Verbindung dieses Geräts mit { $device } teilen?
session-tether-ask-body = Dieses Gerät startet einen Hotspot, dessen Passwort nur deine Geräte kennen, höchstens für eine Stunde.
session-tether-ask-share = Teilen
session-tether-ask-decline = Nicht teilen
session-remote-app = Deine Geräte
session-remote-camera = Kamera
session-remote-microphone = Mikrofon
session-remote-scanner = Scanner
session-remote-controller = Gamecontroller
session-remote-asked = { $device } wird um { $what } gebeten
session-remote-asked-body = Die Zustimmung kommt auf dem Gerät selbst.
session-remote-using = { $what } von { $device } in { $app } in Verwendung
session-remote-using-body = Endet, wenn { $app } nicht mehr vorne ist oder du es unter Geräte beendest.
session-remote-lent = { $device } verwendet { $what } dieses Geräts
session-remote-lent-body = Unter Geräte jederzeit beenden.
session-remote-not-shared = Nichts geteilt
session-remote-declined = { $device } hat abgelehnt.
session-remote-given-up = { $device } hat nicht rechtzeitig geantwortet oder ist weg.
session-remote-failed = { $device } und dieses Gerät konnten es nicht starten: { $why }
session-remote-ended = Teilen beendet
session-remote-ended-body = { $device } und dieses Gerät teilen { $what } nicht mehr.
session-remote-no-front = Öffne zuerst die App, in der du es verwenden willst.
session-remote-no-controller = Hier ist kein Gamecontroller angeschlossen.
session-remote-realtime-off = Echtzeitsitzungen sind unter Einstellungen, Continuity aus.
session-remote-controllers-off = Gamecontroller sind unter Einstellungen, Continuity aus.
session-remote-ask-title = { $device } { $what } dieses Geräts für { $app } verwenden lassen?
session-remote-ask-body = Jeweils fünf Minuten lang, solange { $app } dort vorne bleibt.
session-remote-ask-controller-title = Mit dem Gamecontroller von { $device } hier { $app } spielen lassen?
session-remote-ask-controller-body = Er erreicht nur { $app }, fünf Minuten lang, und endet, sobald eine andere App nach vorne kommt.
session-remote-ask-allow = Erlauben
session-remote-ask-decline = Nicht erlauben
session-bluetooth-app = Bluetooth
session-bluetooth-moved = { $accessory } ist umgezogen
session-bluetooth-moved-body = Es funktioniert jetzt auf { $device }.
session-bluetooth-moving = { $accessory } wird verschoben
session-bluetooth-moving-body = Es wird danach auf { $device } funktionieren.
session-bluetooth-no-identity = Dieser Rechner ist keines deiner Geräte.
session-bluetooth-not-connected = Es ist hier nicht verbunden.
session-bluetooth-not-connected-there = Es konnte auf { $device } nicht verbinden.
session-bluetooth-not-paired-there = { $device } hat es nicht gekoppelt.
session-bluetooth-not-released = Dieses Gerät konnte es nicht loslassen.
session-bluetooth-moving-already = Es wird schon verschoben.
session-bluetooth-stayed = { $accessory } bleibt hier
session-bluetooth-taken = { $accessory } ist jetzt hier
session-bluetooth-taken-body = { $device } hat es verschoben.
session-bluetooth-target-away = Das andere Gerät ist nicht online.
session-bluetooth-target-unknown = Das andere Gerät ist keines deiner Geräte.
session-bluetooth-timed-out = Der Umzug hat zu lange gedauert.
session-bluetooth-unknown = Das ist keine Bluetooth-Adresse.
session-notifications = Benachrichtigungszentrum
session-time = Uhrzeit
session-clock = Uhr

session-nearby-send = In der Nähe senden
session-windows = Fenster
session-windows-new-strip = In einen neuen Streifen
session-windows-delete-strip = Den Streifen löschen
session-tray = Statusleiste
session-invite = Einladen
session-agents = Agenten
session-styles = Stile
session-wallpaper = Hintergrundbild
wallpaper-not-a-picture = Diese Datei ist kein Bild
session-live = Gerade aktiv
session-folders = Ordner
session-browse-label = Dateifrage
session-browse-unreadable = Dieser Ordner lässt sich nicht öffnen.
session-browse-outside = Diese Frage zeigt nur ihren eigenen Ordner.
session-browse-over = Diese Frage ist beendet
session-search = Suche
session-launchpad = Willkommen
session-notice = Hinweis
session-notice-press = Die Schaltfläche des Hinweises drücken
session-notice-hide = Den Hinweis verwerfen
session-notifications-dismiss = Die Benachrichtigung verwerfen
session-notifications-act = Die Aktion der Benachrichtigung ausführen
session-notifications-clear = Das Benachrichtigungszentrum leeren
session-notifications-undo-clear = Die verworfenen Benachrichtigungen zurückholen
session-notifications-reply = In der Benachrichtigung antworten
session-notifications-open = Die Benachrichtigung öffnen
session-notifications-hand-to-agent = Die Benachrichtigung an deinen Agenten übergeben

## A notification another of the person's devices projected here: the app it

## came from and the device that showed it first.
notification-from-device = { $app } von { $device }
notification-from-device-only = Von { $device }

## A notification a program sent from a terminal, with no app this device

## knows behind it: the person reads where it came from, never a bare

## command name.
notification-sender-terminal = Terminal

## The person asked to report a problem and this computer has nowhere to

## send one: the report box says so where they asked, rather than opening

## on an address that would never carry it.
session-feedback-nowhere = Ein Problem melden
session-feedback-nowhere-body = Dieser Rechner ist nicht dafür eingerichtet, Berichte an Tilo zu schicken.
# The files a report carries by default, as the chips on its box and the files in Chat name them.
session-report-recording = Aufnahme
session-report-picture = Bildschirmfoto
session-apps = Apps
session-apps-uninstall = Eine App deinstallieren
session-apps-uninstall-no-workspace = Diese App läuft in keinem Arbeitsbereich, den Sie ändern dürfen.
session-param-app = Der Name der App

## A timer Clocks ran in the background has come due.
clock-due-title = Uhren
clock-due-body = Die Zeit ist abgelaufen

## Ein Laufwerk wurde eingesteckt und lässt sich öffnen oder auswerfen.
drives-app-name = Laufwerke
drives-medium-title = { $name } ({ $size })
drives-unnamed = Wechseldatenträger
drives-body = Eingesteckt. Öffne es, um zu sehen, was darauf ist, oder wirf es aus, bevor du es abziehst.
drives-open = Öffnen
drives-eject = Auswerfen

## Was beim Deinstallieren einer App oder beim Entfernen aus den Apps herauskam.
app-list-app-name = Apps
app-list-gone-title = App nicht gefunden
app-list-gone-body = Sie ist nicht mehr unter deinen Apps.

app-list-uninstalled = { $name } deinstalliert
app-list-uninstalled-file = Ihre Datei liegt im Papierkorb.
app-list-uninstalled-files = Alle ihre Kopien liegen im Papierkorb.
app-list-removed = { $name } aus deinen Apps entfernt
app-list-add-failed = { $name } konnte nicht zu deinen Apps hinzugefügt werden
app-list-locate-failed = { $name } wurde nicht gefunden
app-list-remove-failed = { $name } konnte nicht aus deinen Apps entfernt werden
app-list-uninstall-failed = { $name } konnte nicht deinstalliert werden

## Was aus dem Aufwecken eines schlafenden Geräts wurde.
device-wake-app-name = Geräte
device-wake-rejoined = { $device } ist wach
device-wake-not-rejoined = { $device } ist nicht aufgewacht
device-wake-not-rejoined-body = Es hat ein Aufwecksignal bekommen, ist aber nicht zurück. Vielleicht ist es aus oder hat keinen Strom.
device-wake-failed = { $device } konnte nicht aufgeweckt werden
device-wake-failed-body = In seinem Netzwerk konnte kein Aufwecksignal gesendet werden.

## Was ein Screenreader über einen Zeiger sagt: wem er gehört und über

## welchem Fenster er steht.

## Was die Statusanzeige über die Maschine in einer Zeile sagt, für einen

## Reader, der sie hört statt ihre Symbole zu sehen.
status-battery = Akku { $percent } %
status-battery-charging = Akku { $percent } %, wird geladen
status-muted = Stummgeschaltet
status-offline = Offline
status-volume = Lautstärke { $percent } %
status-wifi = WLAN
status-wifi-named = WLAN: { $name }
status-wired = Kabelgebunden
status-wired-named = Kabelgebunden: { $name }

## Der Schreibtisch wartet, während das Zertifikat dieses Geräts nach der Uhr

## außerhalb seiner Gültigkeit liegt: Die Identität auf der Platte ist intakt,

## und der Bildschirm sagt, bis wann die Uhr laufen muss, bevor der

## Schreibtisch von selbst aufgeht.
identity-clock-wait-title = Warten auf die Uhr
identity-clock-wait-body = Deine Tilo-Identität ist sicher. Der Schreibtisch öffnet, sobald Datum und Uhrzeit dieses Computers stimmen.
identity-clock-wait-not-yet-valid = Deine Tilo-Identität ist sicher. Dein Zertifikat beginnt am { $valid }, die Uhr dieses Computers zeigt { $now }. Der Schreibtisch öffnet von selbst, sobald die Uhr diesen Zeitpunkt erreicht oder du Datum und Uhrzeit einstellst.
identity-clock-wait-expired = Deine Tilo-Identität ist sicher. Dein Zertifikat galt bis { $until }, die Uhr dieses Computers zeigt { $now }. Der Schreibtisch öffnet von selbst, sobald Datum und Uhrzeit richtig eingestellt sind.
session-not-started-title = Tilo ist nicht gestartet
session-not-started-body = Nichts, was du hier tust, würde gespeichert. Melde dich ab und wieder an. Startet Tilo dann immer noch nicht, starte neu und wähle im Startmenü „Tilo Repair Mode“.

## Die Shell wartet darauf, dass Tilos Dienst auf diesem Computer antwortet, wer
## dieses Konto für ihn ist. Ein Start, der das Netz abwartet, antwortet erst
## nach einer Weile: Sobald er antwortet, wird die Person übernommen und der
## Schreibtisch öffnet sich.
session-starting-title = Tilo startet…
session-starting-body = Der Schreibtisch öffnet sich von selbst, sobald Tilos Dienst auf diesem Computer antwortet.

## wie die Einblendung die Tastatur nennt, deren Beleuchtung sie gerade ändert.
osd-keyboard-name = Tastatur

## Was ein Einfügen kopierter Dateien in einen Ordner ergeben hat.
paste-app-name = Dateien
paste-refused-title = Nichts wurde eingefügt
paste-nothing-to-paste = Jeder Name war schon belegt, oder die Dateien liegen bereits in diesem Ordner.
paste-not-a-folder = { $path } ist kein Ordner.
paste-stopped = { $reason }
paste-failed-title = Einige Dateien wurden nicht eingefügt
paste-failed-body = { $failed } von { $total } wurden nicht eingefügt. { $name }: { $reason }
paste-undone-title = Das letzte Einfügen wurde nicht fertig
paste-undone-body = { $landed } von { $total } waren schon eingefügt. Die bleiben; der Rest liegt wieder, wo er war.
paste-undone-trouble = { $landed } von { $total } waren schon eingefügt. Die bleiben; der Rest konnte noch nicht zurückgelegt werden: { $reason }

## Was die eigenen Zeilen des Schreibtischs sagen: die Frage auf dem Avatar der

## Person, der Tray-Eintrag einer laufenden Anwendung und wie die Personenliste heißt.
session-answer-ask = Antworten
session-ask-later = Später fragen
session-tray-open = Öffnen
session-live-press = Drücken
session-live-close = Beenden
session-live-collapse = Nicht in der Leiste zeigen
session-live-expand = Als Karte zeigen
session-live-fold = Zurück in die Leiste
session-live-seek = Springen zu
session-live-move = Karte verschieben
session-agents-stop = Stoppen
session-people = Personen

## Wer hier ist: die eigenen Aktionen der Personenliste, die die Gesichter der

## Leiste und die Karte einer Person wie die jeder anderen App aufrufen.
people-show = Öffnen, wer hier ist
people-close = Schließen, wer hier ist
people-show-person = Eine Person zeigen
people-show-person-person = Die Person, wie die Liste sie nennt
people-follow = Folgen
people-follow-person = Die Person, wie die Liste sie nennt
people-unfollow = Nicht mehr folgen
people-wave = Winken
people-wave-person = Die Person, wie die Liste sie nennt
people-message = Nachricht
people-message-person = Die Person, wie die Liste sie nennt
people-go-to = Dorthin gehen, wo sie arbeiten
people-go-to-person = Die Person, wie die Liste sie nennt
people-join-call = Am Anruf teilnehmen
people-join-call-person = Die Person, wie die Liste sie nennt
people-join-call-channel = Der Anruf, dem du beitrittst
people-name = Dein Name
people-name-name = Der Name, den alle hier sehen
people-doing = Was du machst
people-doing-text = Was du machst, in deinen eigenen Worten
people-availability = Wie verfügbar du bist
people-availability-availability = Wie verfügbar du bist: verfügbar, vertieft, abwesend oder inaktiv
people-pair-device = Ein Gerät hinzufügen
people-settings = Deine Einstellungen öffnen
people-settings-link = Die Einstellungsseite als `settings://devices_access`; deine eigene, wenn leer

## Wie der Sperrbildschirm heißt, solange er oben ist.
session-lock-screen = Sperrbildschirm

## Was ein in einen anderen Arbeitsbereich verschobenes Fenster fragt, was es

## sagt, wenn die App dort nicht gestartet ist, und was es sagt, wenn der Eintrag,

## den das Fenster zeigt, nicht mitkommen konnte.
window-move-app-name = Arbeitsbereiche
window-move-ask-title = { $app } nach { $workspace } verschieben?
window-move-ask-copy-title = { $app } nach { $workspace } kopieren?
window-move-ask-what = Verschieben: Die App startet dort neu, mit den Berechtigungen, die dieser Arbeitsbereich ihr gibt, und dieses Fenster schließt sich.
window-move-ask-carries = Verschieben: Was das Fenster zeigt, geht samt Änderungen dorthin, und dieses Fenster schließt sich.
window-move-ask-copies = Kopieren: Was das Fenster zeigt, bleibt hier, und dort öffnet sich eine Kopie. Ab dann hat jede ihre eigenen Änderungen.
window-move-ask-fresh = Neu öffnen: Die App öffnet sich dort ohne etwas aus diesem Fenster, und dieses Fenster bleibt, wie es ist.
window-move-ask-blocked = Ein anderes Fenster in { $workspace } zeigt dasselbe, deshalb lässt es sich nicht verschieben. Kopiere es oder schließe zuerst das andere Fenster.
window-move-ask-they-see = Alle in { $workspace } sehen, was dorthin geht.
window-move-ask-they-lose = Wird es verschoben, verlieren alle anderen in { $workspace } den Zugriff darauf.
window-move-ask-you-leave = Wird es verschoben, läuft es in { $workspace } nicht mehr, und was dieser Arbeitsbereich führt, bleibt dort.
window-move-ask-carry = Verschieben
window-move-ask-copy = Kopieren
window-move-ask-open-fresh = Neu öffnen
window-move-ask-stay = Lassen
window-move-stayed-title = { $app } wurde nicht nach { $place } verschoben
window-move-stayed-body = Das Fenster blieb in { $workspace }: { $reason }.
window-move-unopened-title = { $app } wurde in { $place } nicht geöffnet
window-move-unopened-body = Das Fenster in { $workspace } ist, wie es war: { $reason }.
window-move-reason-record = sein Eintrag lässt sich nicht in diesen Arbeitsbereich verschieben
window-move-reason-protected = der Inhalt dieses Fensters bleibt auf diesem Gerät
window-move-reason-page = mit „Hier öffnen“ kannst du eine verfügbare Seite auf deinem anderen Gerät unabhängig öffnen
window-move-reason-unsaved = die App hat nicht gesichert, was sie zeigt
window-move-reason-storage = dieser Rechner konnte ihn dort nicht ablegen
window-move-reason-no-window = die App hat dort kein Fenster geöffnet
window-move-reason-no-start = die App ist dort nicht gestartet
window-move-reason-offline = { $device } ist offline
window-move-reason-no-answer = { $device } hat es nicht geöffnet
window-move-reason-not-installed = { $app } ist auf { $device } nicht installiert
window-move-offer-title = Du kannst { $app } nicht zu { $workspace } hinzufügen
window-move-offer-reader = Du kannst { $workspace } nur lesen, also entscheidet { $owner }, ob es dorthin kommt.
window-move-offer-moves = Wird es angenommen, zieht der Inhalt des Fensters dorthin und verlässt { $workspace }.
window-move-offer-copies = Wird es angenommen, kommt eine Kopie des Fensterinhalts dorthin, und dieser bleibt in { $workspace }.
window-move-offer-withdraw = Du kannst die Anfrage zurückziehen, bis sie beantwortet ist.
window-move-offer-ask = { $owner } um Annahme bitten
window-move-offer-the-owner = die Eigentümerin oder den Eigentümer
window-move-offered-title = { $owner } um Annahme von { $title } gebeten
window-move-offered-body = Es kommt nach { $workspace }, sobald es angenommen wird. Das Fenster bleibt bis dahin, wie es ist.
window-move-offered-withdraw = Zurückziehen
record-offer-app = Arbeitsbereiche
record-offer-someone = Jemand
record-offer-ask-title = { $title } von { $who } annehmen?
record-offer-ask-move = { $who } kann { $workspace } nur lesen. Nimmst du an, zieht es aus { $from } hierher, als deine Änderung, die du rückgängig machen kannst.
record-offer-ask-copy = { $who } kann { $workspace } nur lesen. Nimmst du an, kommt eine Kopie aus { $from } hierher, als deine Änderung, die du rückgängig machen kannst.
record-offer-ask-accept = Annehmen
record-offer-ask-decline = Ablehnen
record-offer-taken-title = { $title } ist jetzt hier
record-offer-taken-body = Es ist in { $workspace }, als deine Änderung.
record-offer-untaken-title = { $title } wurde nicht hinzugefügt
record-offer-reason-refused = Dieser Arbeitsbereich hat es nicht angenommen.
record-offer-reason-storage = Dieser Computer konnte es nicht behalten.
record-offer-accepted-title = { $who } hat { $title } angenommen
record-offer-accepted-move = Es ist nach { $workspace } gezogen.
record-offer-accepted-copy = Eine Kopie ist jetzt in { $workspace }.
record-offer-declined-title = { $who } hat { $title } abgelehnt
record-offer-declined-body = Es bleibt in { $workspace }.

## The person's own card in the top bar: what it offers about who they are.
profile-action-pair-device = Gerät hinzufügen
profile-action-settings = Einstellungen
profile-action-devices-access = Geräte und Zugriff
profile-name-not-saved = Dein Name wurde nicht gespeichert
profile-picture-not-found = Das Bild liegt nicht mehr dort, wo du es gewählt hast
profile-picture-not-saved = Dein Bild wurde nicht gespeichert

## A capture, while the capture studio's bar is down: the card the floating

## layer and the bar's pill show, and what its controls do.
capture-recording-title = Bildschirmaufnahme
capture-recording-stop = Beenden
capture-recording-pause = Pausieren
capture-recording-resume = Fortsetzen
capture-replay-title = Wiederholungspuffer
capture-replay-save = Speichern
capture-replay-stop = Beenden
capture-shot-title = Bildschirmfoto
capture-shot-copy = Kopieren
capture-shot-mark = Markieren
capture-shot-open = Öffnen
capture-shot-reveal = Im Ordner zeigen
capture-shot-dismiss = Fertig
capture-failed-not-saved = Das Bildschirmfoto konnte nicht gespeichert werden
capture-failed-not-saved-permission = Tilo darf nicht in { $folder } schreiben
capture-failed-not-saved-no-room = in { $folder } ist kein Platz mehr frei
capture-failed-not-saved-read-only = { $folder } ist schreibgeschützt
capture-failed-not-saved-folder = es gibt keinen Ordner { $folder }
capture-failed-not-saved-other = das System ließ Tilo nicht in { $folder } schreiben
capture-failed-copy-instead = Stattdessen kopieren
capture-failed-dismiss = Fertig
capture-target-display = Der ganze Schreibtisch
capture-target-window = Ein Fenster
capture-target-region = Ein Bereich des Schreibtischs

# The agent the session makes in a workspace that keeps none, when a person
# asks from the canvas (shell.md §8.1).
session-agent-name = Assistent

style-failed-app-name = Shell
style-failed-title = Dein Stil konnte nicht angezeigt werden
style-failed-body = { $style } konnte nicht angezeigt werden, daher zeigt die Shell Streifen. Deine Wahl bleibt erhalten.

press-refused-app-name = Shell
press-refused-title = Diese Aktion wurde nicht ausgeführt
press-refused-body = { $reason }

## Someone mentioned the person in a record of the workspace.
mention-notice-title = { $name } hat dich in ‘{ $place }’ erwähnt
mention-notice = { $name } hat dich erwähnt
mention-notice-someone = Jemand
mention-notice-open = Öffnen

## What a call says it wants a device for, when the call asks the person

## to allow its camera, microphone or screen.
call-microphone-reason = um im Anruf gehört zu werden
call-camera-reason = um im Anruf gesehen zu werden
call-camera-test-picture = Testbild
call-screen-reason = um diesen Bildschirm im Anruf zu teilen
call-card-mute = Stummschalten
call-card-unmute = Stummschaltung aufheben
call-card-deafen = Ton aus
call-card-undeafen = Ton an
call-card-leave = Verlassen
call-card-open = Öffnen
call-card-joining = Beitreten
call-card-reconnecting = Verbindung wird wiederhergestellt
call-card-muted = Stumm
call-card-deafened = Ton aus
call-card-connected = Verbunden
call-card-continue = Auf { $device } fortsetzen
call-card-moving = Wechselt zu { $device }
call-move-app = Anrufe
call-move-ask-title = Anruf von { $device } übernehmen?
call-move-ask-body = Du bleibst im Anruf in { $app }: Er kommt so herüber, wie er ist, mit Mikrofon und Kamera wie zuvor, und verlässt { $device }, sobald er hier läuft.
call-move-ask-take = Anruf übernehmen
call-move-ask-decline = Nicht jetzt
call-move-stayed-title = Der Anruf bleibt auf diesem Gerät
call-move-reason-declined = Er wurde auf { $device } nicht übernommen.
call-move-reason-no-answer = { $device } hat nicht rechtzeitig geantwortet.
call-move-reason-late = Er wurde auf { $device } zu spät übernommen.
call-move-reason-not-live = Der Anruf konnte auf { $device } nicht starten.
call-move-not-taken-title = Der Anruf konnte hier nicht starten
call-move-not-taken-body = Du bist auf { $device } weiterhin im Anruf.

## What the window names
session-resource-keyboard = Bildschirmtastatur
session-resource-diagnostics = Sitzungsdiagnose
session-diagnostics-profile-start = Die Bilder der Sitzung profilieren
session-diagnostics-profile-stop = Das Profilieren der Sitzung beenden
session-diagnostics-profile-status = Was Profiler und Heap der Sitzung tun
session-resource-window-menu = Fenstermenü

## Die Zeilen des Ein/Aus-Menüs, wie Palette, Skript und Agent sie lesen.
session-power-lock = Bildschirm sperren
session-power-log-out = Abmelden
session-power-switch-user = Benutzer wechseln
session-power-suspend = Bereitschaft
session-power-restart = Neu starten
session-power-shut-down = Ausschalten
session-resource-surfaces = Oberflächen
session-resource-power-menu = Ein/Aus-Menü
session-resource-display-confirm = Anzeigeänderung
session-resource-power-hold = Abmelden?
session-resource-shortcut-guide = Tastenkürzel
session-resource-keyboard-focus = Tastaturfokus
session-resource-layout = Layout
session-resource-layout-history = Layoutverlauf
session-strip-width = Leiste, { $width } % breit
session-place = Fenster

## Was die Aktionen des Layouts sagen, wo die Palette, ein Skript und ein Agent sie lesen.

session-action-undo = Die letzte Änderung am Layout rückgängig machen
session-action-redo = Die letzte Änderung am Layout wiederholen
session-action-clear-recents = Den Verlauf der Person leeren
session-action-clear-recents-app = Die App, deren Verlauf geleert wird, nach ihrer ID
session-action-clear-recents-kind = Der Typ, dessen Verlauf geleert wird, wie seine App ihn veröffentlicht
session-action-pin = Einen Platz anheften, damit die Änderungen eines Agenten ihn in Ruhe lassen
session-action-pin-pinned = Ob er angeheftet ist
session-action-position = Einen Platz an einen Punkt der Fläche stellen, wie ein Ziehen, das ihn dort losließ
session-action-position-x = Sein x auf der Fläche
session-action-position-y = Sein y auf der Fläche
session-action-size = Einem Platz eine Größe geben, wie das Ziehen an seiner Kante
session-action-size-width = Seine Breite in Pixeln der Fläche
session-action-size-height = Seine Höhe in Pixeln der Fläche
session-action-drawn = Melden, wie hoch ein mitwachsender Platz gerade gezeichnet wird, wie seine Fläche es sieht
session-action-drawn-height = Seine gezeichnete Höhe in Pixeln der Fläche
session-action-close = Einen Platz schließen
session-action-activate = Einen Platz vor seine Leiste holen
session-action-move = Einen Platz in eine Zeile bewegen, oder als Tab in eine Leiste
session-action-move-row = Die Zeile, in die er kommt
session-action-move-strip = Die Leiste, deren Tab er wird, in der Zeile dieser Leiste
session-action-move-before = Der Platz, vor den er in dieser Leiste kommt
session-action-float = Einen Platz über die Fenster seines Arbeitsbereichs schweben lassen, wo ihn jedes Mitglied sieht
session-action-float-corner = Die Ecke der Arbeitsfläche, von der er seinen Abstand hält: oben links, oben rechts, unten rechts (die Vorgabe) oder unten links
session-action-float-dx = Sein Abstand von der Seitenkante dieser Ecke, in Pixeln der Fläche
session-action-float-dy = Sein Abstand von der oberen oder unteren Kante dieser Ecke, in Pixeln der Fläche
session-action-float-width = Seine Breite in Pixeln der Fläche
session-action-float-height = Seine Höhe in Pixeln der Fläche
session-action-snap-back = Einen schwebenden Platz zurück unter die Fenster seines Arbeitsbereichs holen
session-action-snap-back-row = Die Zeile, in die er kommt; seine eigene, wenn ausgelassen
session-action-snap-back-before = Der Platz, vor den er in dieser Zeile kommt
session-action-resize = Eine Leiste in der Breite ändern
session-action-resize-permille = Ihre Breite in Promille der Zeile
session-action-maximize-strip = Eine Leiste maximieren, sodass sie allein steht und die Shell füllt
session-action-maximize-strip-on = Ob sie die Shell füllt
session-action-show = Eine andere Ressource in einem Platz zeigen, und den Platz lassen, wo er ist
session-action-show-place = Der Platz, nach seiner Ressource
session-action-show-resource = Die Ressource, die er von nun an zeigt
session-action-show-view = Die Ansicht, durch die er sie zeigt
session-action-retry-query = Erneut suchen, was die Suche eines Platzes nennt
session-action-retry-query-place = Der Platz, nach seiner Ressource
session-action-place = Eine Ressource als eine ihrer Ansichten auf die Fläche stellen
session-action-place-workspace = Der Arbeitsbereich, auf dessen Fläche er steht, nach seiner Kennung; der vorn, wenn ausgelassen
session-action-place-row = Die Zeile, in der er steht; die vordere Zeile, wenn ausgelassen
session-action-place-strip = Die Leiste, in der er steht; eine neue, wenn ausgelassen
session-action-place-place = Die Kennung, die der neue Platz nimmt; eine neue, wenn ausgelassen
session-action-place-resource = Die Ressource, die er zeigt
session-action-place-view = Die Ansicht, durch die er sie zeigt
session-action-place-x = Sein x auf der Fläche
session-action-place-y = Sein y auf der Fläche
session-action-place-width = Seine Breite in Pixeln der Fläche
session-action-place-height = Seine Höhe in Pixeln der Fläche
session-action-place-float = Lässt ihn über den Fenstern seines Arbeitsbereichs an dieser Ecke der Arbeitsfläche schweben: oben links, oben rechts, unten rechts (die Vorgabe) oder unten links
session-action-place-dx = Der Abstand eines schwebenden Platzes von der Seitenkante dieser Ecke, in Pixeln der Fläche
session-action-place-dy = Der Abstand eines schwebenden Platzes von der oberen oder unteren Kante dieser Ecke, in Pixeln der Fläche
session-action-place-found = Was ein Text findet, auf die Fläche stellen oder als Tab in eine Leiste
session-action-place-found-text = Was zu finden und zu platzieren ist
session-action-place-found-view = Die Ansicht, durch die er es zeigt
session-action-place-found-strip = Die Leiste, der er als Tab beitritt, nach ihrer Kennung; eine eigene Leiste, wenn ausgelassen
session-action-place-found-x = Sein x auf der Fläche
session-action-place-found-y = Sein y auf der Fläche
session-action-open = Eine Ressource mit ihrer eigenen Ansicht öffnen, neben dem, worin die Anfrage steht
session-action-open-resource = Die Ressource, die er zeigt
session-action-open-view = Die Ansicht, durch die er sie zeigt
session-action-open-beside = Die Ressource, neben deren Platz er steht, nach ihrer Adresse; der Platz vorn, wenn ausgelassen
session-action-show-match = Einen Treffer der Suche in diesem Platz zeigen
session-action-show-match-resource = Die Ressource, die die Zeile nennt
session-action-retry = Erneut danach suchen
session-action-remove-row = Eine leere Leiste aus ihrem Arbeitsbereich entfernen
session-action-remove-row-row = Die Leiste, über ihre Ressource

## Actions

so-tilo-session-switch-workspace = Zum Arbeitsbereich wechseln
so-tilo-session-invite-invitations = Einladungen auflisten
so-tilo-session-invite-issue-invitation = Einladungslink erstellen
so-tilo-session-invite-show-invite = Personen einladen
so-tilo-session-invite-show-connect = Agent oder Computer verbinden
so-tilo-session-invite-show-pair-device = Gerät hinzufügen
so-tilo-session-invite-open-link = Einen Link öffnen
so-tilo-session-invite-cancel-invitation = Einladung zurückziehen
so-tilo-desktop-overlays-show-surface = Bereich ein- oder ausblenden
so-tilo-desktop-overlays-walk-switcher = Fenster wechseln
so-tilo-desktop-overlays-select-switcher = Fenster im Umschalter wählen
so-tilo-desktop-overlays-commit-switcher = Zum gewählten Fenster wechseln
so-tilo-desktop-overlays-pick-emoji = Das gewählte Emoji in das Feld schreiben, in das die Person tippt, und die Auswahl schließen.
so-tilo-desktop-overlays-close-emoji = Die Emoji-Auswahl schließen, ohne etwas zu schreiben

## Actions

so-tilo-session-clipboard-clear = Den Verlauf leeren
so-tilo-session-clipboard-copy = Text kopieren
so-tilo-session-clipboard-paste = Eine Kopie einfügen
so-tilo-session-clipboard-paste-files = Dateien einfügen
so-tilo-session-clipboard-pin = Die Kopie anheften
so-tilo-session-clipboard-remove = Eine Kopie aus dem Verlauf entfernen
so-tilo-session-devices-found = Auf diesem Gerät neu beginnen
so-tilo-session-continuity-take = Die App eines anderen Geräts hier fortsetzen
so-tilo-session-continuity-dismiss = Das Fortsetzen-Angebot wegwischen
so-tilo-session-devices-hand-off = Zubehör weitergeben
so-tilo-session-devices-log-in = Mit einem Ticket anmelden
so-tilo-session-devices-press = Eines der Geräte drücken
so-tilo-session-displays-brightness-down = Dunkler
so-tilo-session-displays-brightness-up = Heller
so-tilo-session-displays-close-sheet = Die Anzeigeeinstellungen schließen
so-tilo-session-displays-next-mode = Nächste Anordnung
so-tilo-session-displays-open-sheet = Die Anzeigeeinstellungen öffnen
so-tilo-session-displays-set-brightness = Die Helligkeit setzen
so-tilo-session-displays-set-display-brightness = Die Helligkeit einer Anzeige setzen
so-tilo-session-displays-set-mode = Diese Anordnung verwenden
so-tilo-session-keyboard-invoke-action = Eine der Aktionen ausführen, die das Feld vorne neben dem Tippen anbietet
so-tilo-session-keyboard-keep = Ein Wort so behalten, wie es getippt wurde
so-tilo-session-keyboard-learn = Ein Wort nach einem anderen lernen
so-tilo-session-keyboard-paste = Einfügen
so-tilo-session-keyboard-preedit = Den getippten Wortteil zeigen
so-tilo-session-keyboard-press-key = Eine Taste drücken
so-tilo-session-keyboard-set-layouts = Die Tastaturbelegungen festlegen
so-tilo-session-keyboard-set-visible = Die Bildschirmtastatur zeigen
so-tilo-session-keyboard-teach = Lernen, wo Tipper auf einem Buchstaben landen
so-tilo-session-keyboard-type-text = Text tippen
so-tilo-session-notifications-act = Eine Aktion wählen
so-tilo-session-notifications-clear = Alle löschen
so-tilo-session-notifications-dismiss = Verwerfen
so-tilo-session-notifications-notify = Benachrichtigung senden
so-tilo-session-notifications-hand-to-agent = An den Agenten geben
so-tilo-session-notifications-open-notice = Öffnen
so-tilo-session-notifications-set-quiet = Meldungen zurückhalten
so-tilo-session-notifications-undo-clear = Die gelöschten Benachrichtigungen zurückholen
so-tilo-session-quick-settings-hide-control = Ein Element entfernen
so-tilo-session-quick-settings-move-control = Ein Element verschieben
so-tilo-session-quick-settings-reset-controls = Das Panel zurücksetzen
so-tilo-session-quick-settings-show-control = Ein Element hinzufügen
so-tilo-session-send-to-send = Senden an
so-tilo-desktop-overlays-close-surface = Eine Oberfläche schließen
so-tilo-desktop-overlays-open-surface = Eine Oberfläche öffnen
so-tilo-desktop-window-menu-choose = Eine Zeile wählen
so-tilo-desktop-window-menu-close = Das Fenstermenü schließen
so-tilo-desktop-window-menu-open = Das Fenstermenü öffnen
so-tilo-desktop-power-menu-close = Das Ein/Aus-Menü schließen
so-tilo-desktop-power-menu-open = Das Ein/Aus-Menü öffnen

## Die Beschreibung eines Parameters wird als `<Label>-<Argument>` gelesen.

session-toggle-touchpad-on = Ob das Touchpad an ist; weglassen zum Umschalten
session-night-light-toggle-on = Ob das Nachtlicht an ist; weglassen zum Umschalten
session-apps-uninstall-app = Der Name der App

## Eine Datei an einen Empfänger geben, der nicht eines der eigenen Geräte ist.

airdrop-verify-title = AirDrop-Empfänger überprüfen
airdrop-verify-detail = Datei: { $name }
    Größe: { $bytes } Bytes
    Empfänger: { $endpoint }
    Den SHA-256-Zertifikatsfingerabdruck des Empfängers als 64 Hexadezimalziffern von dessen vertrauenswürdiger Konsole oder einem anderen unabhängig geprüften Weg eingeben. Dies sendet die bereitgestellte Datei einmal, nur wenn der Fingerabdruck übereinstimmt. Abbrechen, wenn der Empfänger nicht geprüft werden kann.
airdrop-verify-send-once = Einmal senden
airdrop-verify-fingerprint = Fingerabdruck des Empfängers
program-asks-gone = Das Programm, das gefragt hat, ist beendet; frag dort noch einmal
airdrop-verify-cancel = Abbrechen
airdrop-error-verification = Fingerabdruck stimmt nicht überein. Keine Datei gesendet.

so-tilo-session-notifications-reply = In einer Benachrichtigung mit Antwortfeld antworten
session-osd = Anzeige

## Banners

session-banners = Hinweise
so-tilo-session-banners-open-banner = Die Benachrichtigung öffnen
so-tilo-session-banners-dismiss = Die Benachrichtigung schließen
so-tilo-session-banners-act = Auf der Benachrichtigung wählen
so-tilo-session-banners-reply = Auf die Benachrichtigung antworten
so-tilo-session-banners-snooze = Die Benachrichtigung später erneut zeigen
so-tilo-session-banners-focus-newest = Den neuesten Hinweis fokussieren
so-tilo-session-banners-read = Ganz lesen
so-tilo-session-banners-answer-call = Den Anruf annehmen
so-tilo-session-banners-decline-call = Den Anruf ablehnen

## The Devices section's rows: what a device says of itself, and what a press on it does.
devices-row-offline = Offline
devices-row-online = Online
devices-row-nearby = In der Nähe
devices-row-play-here = { $media } hier abspielen
devices-refused-send = Was hier läuft, hat { $device } nicht erreicht. Drücke es noch einmal.
devices-refused-no-workspace = Was hier läuft, gehört zu keinem Arbeitsbereich, also kann kein Gerät es übernehmen.
devices-row-wake = Aufwecken
devices-row-action-dismiss = Verwerfen
devices-row-action-send = Senden
devices-row-action-stop = Beenden
devices-row-allow-audio = Diese Tonübertragung einmal erlauben
devices-row-audio-app = Ton der fokussierten App
devices-row-audio-choose = Wähle unten ein Gerät
devices-row-decline-audio = Diese Tonübertragung ablehnen
devices-row-requested-allow-once = { $source } fragt danach
devices-row-send-here = Nimmt den Ton dieses Geräts
so-tilo-desktop-confirm-approve = Die Aktion ausführen, nach der die Frage fragt
so-tilo-desktop-confirm-cancel = Nichts ausführen und die Frage schließen

## Die Aktivität des Arbeitsbereichs, einer App als `so.tilo.activity` gereicht.

so-tilo-activity = Aktivität
session-this-computer = Dieser Computer

session-host-account = Hosting-Konto

session-yours = Dein Tilo

daemon-reconnecting = Verbinde…
window-awaiting-readmission = Die Verbindung zur App wurde unterbrochen. Versuche es gleich noch einmal. Falls das nicht hilft, schließe ihre Fenster und öffne die App erneut.
daemon-unreachable = Der Dienst dieses Geräts läuft nicht; verbinde…
daemon-sign-in-again = Melde dich erneut an, um diese Sitzung wieder zu verbinden

# Deleting a workspace: the question the desktop asks wherever deleting was
# asked for, drawn like every other question the person answers.
workspace-delete-title = { $name } löschen?
workspace-delete-body = Alles in diesem Arbeitsbereich geht mit ihm: seine Fenster, seine Gruppen, seine Geschichte. Er verschwindet von jedem Gerät, auf dem er ist.
workspace-delete-confirm = Löschen
workspace-delete-keep = Behalten

# Adding a program the person downloaded to their apps, and uninstalling an app.
add-app-title = { $name } zu den Apps hinzufügen?
add-app-add = Zu den Apps hinzufügen
add-app-decline = Nicht hinzufügen
add-app-move = In „Programme“ verschieben
add-app-move-detail = Bewahrt sie im Ordner „Programme“ in deinen Dateien auf
uninstall-title = { $name } deinstallieren?
uninstall-action = Deinstallieren
uninstall-cancel = Abbrechen
uninstall-files = { $count ->
    [one] Ihre Datei kommt in den Papierkorb, wo du sie wiederherstellen kannst.
   *[other] Alle { $count } Kopien kommen in den Papierkorb, wo du sie wiederherstellen kannst.
}
uninstall-home-folder = Persönlicher Ordner

## The tablet pad map: what each button, ring and strip of a pad does now.
session-pad-map = Tablett-Übersicht
pad-map-hint = Wird angezeigt, solange die Taste gedrückt ist
pad-map-button = Taste { $number }
pad-map-ring = Ring { $number }
pad-map-strip = Streifen { $number }
pad-map-entry = { $control }: { $action }
pad-map-mode-switch = Nächster Modus (jetzt { $mode } von { $modes })
pad-map-shows-map = Zeigt diese Übersicht
pad-map-app-decides = Legt die App fest
pad-map-nothing = Tut nichts
pad-map-dial-scroll = Blättern
pad-map-dial-zoom = Zoomen
pad-map-dial-brush-size = Pinselgröße
pad-map-dial-volume = Lautstärke
pad-map-dial-brightness = Helligkeit

display-confirm-keep = Behalten
display-confirm-revert = Zurücksetzen
display-confirm-countdown = Wird in { $seconds } s zurückgesetzt
display-confirm-applying = Wird angewendet …
display-confirm-answer-pending = Die Antwort zur Anzeige wird gespeichert…
display-confirm-tool-title = Die Anzeigeänderung von { $tool } behalten?
display-confirm-title = Diese Anzeigeeinstellungen behalten?
display-confirm-always = Behalten und bei { $tool } nicht mehr fragen
display-confirm-a11y-description = Ein Anzeigewerkzeug hat einen Bildschirm geändert, den du gerade benutzt, oder einen Modus gewählt, den er noch nie gezeigt hat. Dabei kann er schwarz bleiben. Eingabe behält die Änderung; Escape oder Abwarten stellt die vorherige Anordnung wieder her.
# Abmelden oder Herunterfahren, während eine App ungespeicherte Arbeit hält: die
# Frage nennt die Apps und lässt die Person fortfahren oder bleiben.
power-hold-log-out-title = Abmelden?
power-hold-log-out-body = { $apps }. Beim Abmelden werden sie geschlossen.
power-hold-shut-down-title = Herunterfahren?
power-hold-shut-down-body = { $apps }. Beim Herunterfahren werden sie geschlossen.
power-hold-log-out-anyway = Trotzdem abmelden
power-hold-shut-down-anyway = Trotzdem herunterfahren
power-hold-cancel = Bleiben

guide-title = Tastenkürzel
guide-reopen-hint = Navigationskürzel lassen sich hier ändern
guide-done = Fertig
guide-press-new-shortcut = Neues Tastenkürzel für „{ $action }“ drücken
guide-listening-cancel = Abbrechen
guide-rebind-needs-modifier = Füge druckbaren Tasten Super, Strg, Alt oder Umschalt hinzu.
guide-rebind-in-use = Wird bereits für „{ $action }“ verwendet. Drücke ein anderes Tastenkürzel.
guide-rebind-reserved = F1 und Drucken sind vom Desktop reserviert.
guide-rebind-unsupported = Dieses Tastenkürzel wird nicht unterstützt. Drücke ein anderes.
guide-rebind-taken-by-action = Wird bereits zum Ausführen einer Aktion verwendet. Drücke ein anderes Tastenkürzel.
guide-rebind-save-failed = Das Tastenkürzel konnte nicht gespeichert werden. Drücke ein anderes.
guide-reset-in-use = Ein Standardwert wird bereits für „{ $action }“ verwendet. Ändere zuerst dieses Tastenkürzel.
guide-reset-taken-by-action = Ein Standardwert führt jetzt eine Aktion aus. Ändere zuerst dieses Tastenkürzel.
guide-reset-invalid = Die Standard-Tastenkürzel konnten nicht wiederhergestellt werden.
guide-reset-save-failed = Die Standardwerte konnten nicht wiederhergestellt werden.
guide-navigation-heading = Navigationskürzel bearbeiten
guide-essentials-heading = Desktop-Grundlagen
guide-group-windows = Fenster und Arbeitsbereiche
guide-group-search = Suche und System
guide-group-capture = Aufnahme und Anzeige
guide-pointer = Zeiger: Fenster anklicken fokussiert es, Tabs oder Gruppen ziehen ordnet sie an, einen Rand ziehen ändert die Größe
guide-controller-intro = Mit dem Stick oder Steuerkreuz bewegen. Halte { $guide }, um Fenster anzuordnen. In einem Vollbildspiel erreichen nur Kombinationen mit { $guide } den Desktop.
guide-row-move-focus = Fokus bewegen
guide-row-select = Auswählen
guide-row-back = Zurück
guide-row-app-actions = Aktionen dieser App
guide-row-search = Suche
guide-row-tabs = Tabs
guide-row-workspaces = Arbeitsbereiche
guide-overview = Übersicht
guide-row-this-guide = Diese Hilfe
guide-row-windows = Fenster
guide-row-strips = Leisten
guide-row-move-window = Fenster verschieben
guide-row-quick-settings = Schnelleinstellungen
guide-reset = Auf Standard zurücksetzen
guide-row-move-tab = Tab verschieben
guide-row-maximize = Maximieren oder wiederherstellen
guide-row-move-group = Gruppe verschieben
guide-row-resize = Größe ändern
guide-row-move-group-strip = Gruppe in Leiste verschieben
guide-unassigned = Nicht belegt
guide-unassigned-inline = nicht belegt
guide-strip-jump = Direkt zu einer Leiste mit { $first } … { $last }; Leiste 1 ist die oberste
guide-app-tab-chords = { $next }, { $previous } und { $reopen } gehen zuerst an die App; die Tab-Kürzel des Desktops hier wirken immer
guide-published-heading = Deine Tastenkürzel
guide-touch-intro = Drei Finger bewegen sich entlang der Fenster und zwischen Streifen; vier Finger wechseln den Arbeitsbereich.
guide-touch-focus-next-window = Nächstes Fenster fokussieren
guide-touch-focus-previous-window = Vorheriges Fenster fokussieren
guide-touch-strip-above = Streifen darüber
guide-touch-strip-below = Streifen darunter
guide-touch-previous-workspace = Vorheriger Arbeitsbereich
guide-touch-next-workspace = Nächster Arbeitsbereich
guide-touch-open-overview = Übersicht öffnen
guide-touch-close-overview = Übersicht schließen
guide-browser-keys = In einem Browser-Tab gehören { $close }, { $new }, { $window } und { $switch } dem Browser; nutze die Tasten hier oder installiere Tilo als App, dann wirken sie in Tilo
guide-host-desktop-keys = Dieser Desktop läuft in einem Fenster eines anderen, und der behält Super; nutze die Tasten hier oder öffne den Desktop auf einem eigenen Bildschirm, dann wirkt Super in Tilo
shortcut-name-focus-previous-window = Vorheriges Fenster fokussieren
shortcut-name-focus-next-window = Nächstes Fenster fokussieren
shortcut-name-previous-tab = Vorheriger Tab
shortcut-name-next-tab = Nächster Tab
shortcut-name-attach-tab-left = Tab in die Gruppe links verschieben
shortcut-name-attach-tab-right = Tab in die Gruppe rechts verschieben
shortcut-name-maximize-window = Fenster maximieren
shortcut-name-restore-window = Fenster wiederherstellen
shortcut-name-previous-strip = Leiste darüber
shortcut-name-next-strip = Leiste darunter
shortcut-name-previous-workspace = Vorheriger Arbeitsbereich
shortcut-name-next-workspace = Nächster Arbeitsbereich
shortcut-name-move-group-left = Gruppe nach links verschieben
shortcut-name-move-group-right = Gruppe nach rechts verschieben
shortcut-name-resize-narrower = Fenster schmaler machen
shortcut-name-resize-wider = Fenster breiter machen
shortcut-name-move-group-to-previous-strip = Gruppe in die Leiste darüber verschieben
shortcut-name-move-group-to-next-strip = Gruppe in die Leiste darunter verschieben
shortcut-name-reopen-closed-tab = Geschlossenen Tab wieder öffnen
shortcut-name-search = Überall suchen
shortcut-name-emoji-picker = Emoji
shortcut-name-workspace-overview = Übersicht
shortcut-name-quick-settings = Schnelleinstellungen
shortcut-name-lock = Bildschirm sperren
shortcut-name-toggle-fullscreen = Vollbild
shortcut-name-detach-tab = Tab in neue Gruppe verschieben
shortcut-name-open-files = Dateien öffnen
shortcut-name-notifications = Benachrichtigungen
shortcut-name-clipboard-history = Verlauf der Zwischenablage
shortcut-name-ask-agent = Agent zur Auswahl fragen
shortcut-name-say-something = Hier etwas sagen
shortcut-name-report-problem = Problem melden
peek-apps = Apps
peek-agent-search = Agent und Suche
shortcut-switch-windows = Fenster wechseln
shortcut-close-tab = Tab schließen
shortcut-new-window = Neues Fenster
shortcut-duplicate-tab = Neuer Tab dieser App
shortcut-strip-switcher = Leistenwechsler
shortcut-screenshot = Bildschirmfoto
shortcut-display-layout = Anzeigeanordnung
shortcut-capture-screenshot = Bildschirmfoto aufnehmen
shortcut-open-terminal = Terminal öffnen
shortcut-picture-in-picture = Bild im Bild
shortcut-save-recent-replay = Letzte Aufnahme speichern
keyboard-shortcuts-resource = Tastenkürzel
keyboard-shortcuts-list = Kürzel auflisten
keyboard-shortcuts-list-description = Jedes Kürzel des Desktops mit seinen aktuellen und voreingestellten Tasten.

directory-title = Einem Arbeitsbereich beitreten
directory-search = Öffentliche Arbeitsbereiche suchen oder Link oder Code einfügen
directory-link-or-code = Mit Link oder Code beitreten
directory-loading = Öffentliche Arbeitsbereiche werden gesucht…
directory-empty-title = Noch keine öffentlichen Arbeitsbereiche
directory-empty = Gib eine Website wie tilo.sh ein und drücke die Eingabetaste, um ihre Arbeitsbereiche zu sehen.
directory-no-match-title = Nichts passt zu „{ $query }“
directory-no-match = Drücke die Eingabetaste, um es als Website nachzuschlagen.
directory-failed-title = Arbeitsbereiche konnten nicht gelesen werden
directory-error-no-workspace = diese Website bietet keine öffentlichen Arbeitsbereiche an
directory-error-unreachable = die Website war nicht erreichbar
directory-error-unreadable = die Website hat etwas geantwortet, das kein Verzeichnis ist
directory-error-status = die Website teilt ihre Arbeitsbereiche gerade nicht
directory-error-invitation-gone = Dieser Einladungslink funktioniert nicht mehr. Bitte die Person, die ihn geschickt hat, um einen neuen.
directory-error-invitation-broken = dieser Link öffnet nicht die Einladung, die er nennt
directory-here-more = +{ $count }
directory-sites-unread = Einige Websites konnten nicht gelesen werden, daher ist diese Liste unvollständig: { $error }
directory-listing-gone = Dieser Arbeitsbereich wird nicht mehr aufgeführt. Lies die Website erneut.
directory-join = Beitreten
directory-open = Öffnen
directory-joining = Wird beigetreten…
directory-join-named = { $name } beitreten
directory-joining-named = { $name } wird beigetreten
directory-open-named = { $name } öffnen
directory-try-again = Erneut versuchen
directory-community-tag = von { $host }
directory-already-joining = Du trittst { $name } bereits bei. Es öffnet sich, sobald es bereit ist.
directory-join-failed = { $name } konnte nicht beigetreten werden: { $error }
directory-join-unreachable = Beitritt zu { $name } nicht abgeschlossen. Prüfe die Verbindung dieses Rechners und ob das Gerät, das den Arbeitsbereich aufbewahrt, eingeschaltet ist.
directory-join-unreachable-line = Prüfe die Verbindung dieses Rechners und ob das Gerät, das den Arbeitsbereich aufbewahrt, eingeschaltet ist.
directory-code-failed = Mit diesem Link oder Code konnte nicht beigetreten werden: { $error }
directory-join-failed-line = Nicht beigetreten: { $error }
directory-here-now = { $count } gerade hier
directory-active-today = Heute aktiv
directory-active-week = Diese Woche aktiv
directory-quiet = Zuletzt ruhig
directory-members = { $count ->
    [one] 1 Mitglied
   *[other] { $count } Mitglieder
}
directory-joins-as = Du trittst als { $role } bei
directory-role-viewer = Betrachter
directory-role-commenter = Kommentierende
directory-role-editor = Bearbeitende
directory-role-moderator = Moderierende
directory-role-owner = Eigentümer
# Inviting people: the link into the workspace in front, and the links that
# still work.
invite-title = Personen einladen
invite-title-workspace = Personen in „{ $workspace }“ einladen
invite-description = Erstelle einen Link, der jemanden in diesen Arbeitsbereich bringt.
invite-close = Schließen
invite-refusal = Du kannst niemanden in diesen Arbeitsbereich einladen. Wer dazukommt, entscheidet seine Inhaberin oder sein Inhaber.
invite-role-label = Beitritt als
invite-for-label = Dieser Link ist für
invite-anyone = Alle mit diesem Link
invite-joined = { $names } ist beigetreten.
invite-joined-someone = Jemand ist beigetreten.
invite-create = Link erstellen
invite-create-another = Noch einen Link erstellen
invite-making = Der Link wird erstellt…
invite-link-label = Der Link
invite-copy = Link kopieren
invite-code-alt = Der Einladungslink als Code zum Scannen
invite-lasting-minutes = { $minutes ->
    [one] Gilt für die nächste Minute.
   *[other] Gilt für die nächsten { $minutes } Minuten.
}
invite-lasting-hours = { $hours ->
    [one] Gilt für die nächste Stunde.
   *[other] Gilt für die nächsten { $hours } Stunden.
}
invite-for-anyone = Für alle mit dem Link
invite-for-person = Für { $name }
invite-for-someone = Für eine Person, die dieser Arbeitsbereich kennt
invite-pending-title = Links, die noch gelten
invite-revoke = Zurücknehmen
invite-copied = Kopiert
invite-revoked = Der Link gilt nicht mehr.
invite-no-answer = Kein Link erstellt: Der Arbeitsbereich hat nicht geantwortet.
invite-failed = Kein Link erstellt: { $reason }
invite-revoke-failed = Der Link wurde nicht zurückgenommen: { $reason }
session-resource-workspace-directory = Einem Arbeitsbereich beitreten
session-resource-invite-sheet = Personen einladen

dictation-title = Diktat
dictation-ask-title = In dieses Feld diktieren?
dictation-ask-body = Das Mikrofon hört einmal zu, nur bis du aufhörst, und das Audio bleibt auf diesem Gerät. Vorher wird nichts aufgenommen.
dictation-ask-caption = Deine Wörter gehen in das Feld, in dem du warst.
dictation-allow = Erlauben
dictation-deny = Jetzt nicht
dictation-preparing = Das fokussierte bearbeitbare Feld wird geprüft…
dictation-loading = Lokale Erkennung wird geladen. Das Mikrofon ist aus.
dictation-listening = Mikrofon an. Sprich, dann setze ein.
dictation-live-preview = Vorschau: { $text }
dictation-stopping-microphone = Mikrofon wird gestoppt…
dictation-finishing = Mikrofon aus. Dein Text wird fertiggestellt…
dictation-stopping = Diktat wird beendet…
dictation-finish = Einsetzen
dictation-cancel = Abbrechen
dictation-recovery-title = Das Feld hat keine Wörter angenommen
dictation-microphone-off = Mikrofon aus
dictation-recovery-too-long = Der Text ist zu lang, um ihn in einem Schritt einzusetzen. Er bleibt 10 Minuten privat aufbewahrt. Kopieren legt ihn in deine Zwischenablage; Verwerfen löscht ihn.
dictation-recovery-vocabulary = Dein persönliches Wörterbuch hat sich geändert. Beginne ein neues Diktat, um die neuen Wörter zu nutzen. Das Gehörte bleibt 10 Minuten privat aufbewahrt; Kopieren legt es in deine Zwischenablage, Verwerfen löscht es.
dictation-recovery-kept = 10 Minuten privat aufbewahrt.
dictation-copied = Kopiert. Füge es in das Feld deiner Wahl ein; der private Entwurf bleibt, bis du ihn verwirfst oder 10 Minuten vergehen.
dictation-copy-failed = Die Zwischenablage ist nicht verfügbar. Dein Transkript bleibt weiterhin privat aufbewahrt; versuche es noch einmal oder verwirf es.
dictation-copy = Kopieren
dictation-discard = Verwerfen
dictation-unavailable-title = Diktieren ist nicht möglich
dictation-unavailable = Lokales Diktieren ist nicht verfügbar. Es wurde kein Text eingesetzt.
dictation-editable-required = Fokussiere ein bearbeitbares Feld. Passwörter nehmen kein Diktat an.
dictation-unsupported-field = Diktieren wird in Terminal-Feldern noch nicht unterstützt. Fokussiere ein anderes bearbeitbares Feld.
dictation-busy = Das vorige Diktat wird noch beendet. Versuche es gleich noch einmal.
dictation-target-changed = Das Feld hat gewechselt. Das Diktat wurde ohne Einsetzen von Text abgebrochen.
dictation-timeout = Das Diktat ist abgelaufen. Es wurde kein Text eingesetzt.
dictation-model-required = Installiere ein freigegebenes lokales Sprachmodell, bevor du diktierst.
dictation-language-unavailable = Dieses Sprachmodell unterstützt die gewünschte Sprache nicht.
dictation-microphone-unavailable = Kein Zugriff auf das Mikrofon. Prüfe dein Eingabegerät.
dictation-vocabulary-unavailable = Dein persönliches Wörterbuch hat sich geändert oder ist nicht verfügbar. Das Diktat wurde beendet; beginne ein neues.
dictation-audio-interrupted = Das Mikrofon-Audio wurde unterbrochen. Es wurde kein Text eingesetzt.
dictation-close = Schließen
dictation-open-settings = Einrichten
session-resource-dictation = Diktat

display-sheet-title = Anzeige
display-sheet-saving-layout = Anordnung wird gespeichert…
display-rejected = Diese Anordnung konnte nicht angewendet werden: { $reason }
display-sheet-a11y-description = Super+P oder die Pfeiltasten wechseln zwischen den Anordnungen, Eingabe übernimmt die erreichte; 1 bis 4 wählen sofort eine, Escape schließt.
display-mode-extend = Erweitern
display-mode-extend-detail = Ein Desktop über alle Bildschirme
display-mode-mirror = Spiegeln
display-mode-mirror-detail = Dasselbe Bild auf jedem Bildschirm
display-mode-builtin-only = Nur dieser Bildschirm
display-mode-builtin-only-detail = Externe Bildschirme werden ausgeschaltet
display-mode-external-only = Nur extern
display-mode-external-only-detail = Der eingebaute Bildschirm wird ausgeschaltet
display-sheet-one-display = Kein weiterer Bildschirm angeschlossen
display-sheet-one-display-detail = Schließe einen per Kabel an oder wähle einen drahtlosen Bildschirm.
wireless-heading = Drahtlose Bildschirme
wireless-share-audio = Audio teilen
wireless-stream = Stream
wireless-stream-auto = Automatisch
wireless-stream-fixed = Fest
wireless-stream-fps = { $fps } fps
wireless-credential-label = PIN oder Passwort des Empfängers
wireless-credential-placeholder = PIN oder Empfängerpasswort
wireless-credential-hint = Leer lassen, außer der Empfänger fragt danach. Eingabe verbindet.
wireless-scanning = Bildschirme werden gesucht …
wireless-scanning-detail = Halte den Empfänger wach und im selben Netzwerk.
wireless-none = Keine Bildschirme gefunden
wireless-none-detail = Prüfe, ob WLAN an ist und der Bildschirm zum Übertragen bereit ist.
wireless-search-again = Erneut suchen
wireless-try-again = Erneut versuchen
wireless-device-detail = { $protocol }, { $detail }
wireless-connected = Verbunden
wireless-connecting = Wird verbunden …
wireless-connect = Verbinden
wireless-stop = Beenden
wireless-wait = Warten
wireless-protocols = Miracast, Google Cast, AirPlay und FCast
session-resource-display-sheet = Anzeige
session-resource-workspace-settings = Arbeitsbereichseinstellungen

## Display change

## Dictation

## Shortcut guide

## Was die Navigationszeilen der Tastatur bewegen, und was sonst zu den Tasten zu wissen ist: Fenster, Tabs, Leisten und Arbeitsbereiche heißen wie in den Controller-Zeilen oben

## Die Kürzelnamen des Katalogs, die der Leitfaden auflistet

## Public workspaces

## Display sheet

## The system sheets the shell asks with on an app's or a service's behalf
portal-secret-incomplete = Fülle zuerst aus, was die Frage verlangt.
portal-allow = Erlauben
portal-deny = Ablehnen
portal-allow-once = Einmal erlauben
portal-allow-session = Für diese Sitzung erlauben
portal-allow-always = Immer erlauben

## Zugriff auf eine Fähigkeit
portal-access-title = { $app } möchte { $what } verwenden
portal-access-detail = Nichts wird geteilt, solange du es nicht erlaubst.
portal-access-screenshot = deinen Bildschirm als Bild
portal-access-screencast = deinen Bildschirm
portal-access-remote-desktop = deinen Bildschirm und deine Eingaben
portal-access-camera = deine Kamera
portal-access-microphone = dein Mikrofon
portal-access-speaker = deine Lautsprecher
portal-access-location = deinen Standort
portal-access-print = deine Drucker
portal-access-usb = deine USB-Geräte
portal-access-input-capture = deine Tastatur und deinen Zeiger
portal-access-global-shortcuts = globale Tastenkürzel
portal-access-notification = deine Benachrichtigungen
portal-access-secret = deine gespeicherten Passwörter
portal-access-host-shell = die Shell des Geräts
portal-access-generic = { $capability }
portal-access-network = das Internet
portal-network-hosts = { $app } möchte diese Seiten erreichen. Alle in diesem Arbeitsbereich sehen das und können es zurücknehmen.
portal-network-any = { $app } möchte jede Website erreichen. Alle in diesem Arbeitsbereich sehen das und können es zurücknehmen.
portal-network-site = Seite
portal-network-calls = Anrufe dürfen Audio und Video an jede Internetadresse senden.
portal-network-site-domain = jede Adresse unter { $domain }
app-network-declined-title = { $app } wurde nicht geöffnet
app-network-declined = Du hast es hier nicht ins Internet gelassen.
app-network-not-here-title = { $app } wurde nicht geöffnet
app-network-not-here = Dieser Computer ist nicht in diesem Arbeitsbereich.
app-network-not-kept-title = { $app } kann nicht ins Internet
app-network-not-confirmed = Dieses Gerät hat die Netzwerkberechtigung noch nicht erhalten. Öffne die App erneut, sobald der Arbeitsbereich verbunden ist.
agent-answers-not-kept-title = Was { $agent } darf, wurde nicht übernommen
## Der native Teil eines Pakets
native-part-title = { $app } möchte ein eigenes natives Programm auf diesem Gerät ausführen
native-part-process = Es läuft als eigener Prozess außerhalb der Sandbox der App-Sprache, mit nur dem, was die Sandbox der App erlaubt.
native-part-gpu = Es verwendet die Grafikkarte direkt.
native-part-revoke = Du kannst das in den Einstellungen unter Berechtigungen zurücknehmen. Der Rest der App funktioniert auch ohne.
native-part-off-title = { $app } läuft ohne sein eigenes Programm
native-part-off = Du hast ihm nicht erlaubt, auf diesem Gerät sein eigenes Programm auszuführen. Der Rest der App funktioniert.
native-part-no-vulkan = Sein Programm zeichnet mit Vulkan-Grafik, die dieses Gerät nicht hat. Der Rest der App funktioniert.

## Die weiteren Fragen des Portals
portal-account-title = Deine Identität mit { $app } teilen?
portal-account-detail = { $app } fragt nach deinem Namen und deiner Konto-Kennung.
portal-email-title = Die Nachricht öffnen, die { $app } vorbereitet hat?
portal-email-detail = Prüfe die Nachricht, bevor sie weitergegeben wird.
portal-email-to = An: { $addresses }
portal-email-cc = Cc: { $addresses }
portal-email-bcc = Bcc: { $addresses }
portal-email-subject = Betreff: { $subject }
portal-email-attachments = Anhänge: { $count }
portal-background-title = { $app } weiterlaufen lassen?
portal-background-background = Im Hintergrund laufen lassen
portal-background-running = Laufen lassen, solange sein Fenster offen ist
portal-background-active = Nur im Vordergrund laufen lassen
portal-wallpaper-title = Das Hintergrundbild von { $app } setzen?
portal-wallpaper-detail = { $app } ändert { $where }.
portal-wallpaper-background = deinen Schreibtischhintergrund
portal-wallpaper-lockscreen = deinen Sperrbildschirm
portal-wallpaper-both = deinen Schreibtischhintergrund und Sperrbildschirm
portal-print-title = { $app } „{ $title }“ drucken lassen?
portal-print-detail = { $copies ->
    [one] 1 Kopie, auf dem Drucker, den du wählst.
   *[other] { $copies } Kopien, auf dem Drucker, den du wählst.
}
portal-screenshot-title = { $app } einen Bildschirmausschnitt geben?
portal-screenshot-detail = Es bekommt ein Bild des Bildschirms, wie er jetzt ist.
portal-usb-title = { $app } USB-Geräte geben?
portal-usb-detail = { $app } bekommt die angehakten Geräte, bis es nicht mehr fragt oder eins abgezogen wird.
portal-app-choice-title = Womit öffnen?
portal-app-choice-detail = { $app } möchte { $what } öffnen
portal-app-choice-detail-any = Wähle die App, die es öffnet
portal-launcher-title = { $app } „{ $name }“ zu deinen Apps hinzufügen lassen?
portal-launcher-detail = Das mitgelieferte Bild wurde geprüft.
portal-launcher-app-icon = Das eigene Bild der App
portal-launcher-monogram-icon = Tilo-Monogramm
portal-launcher-web-icon = Tilo-Websymbol
portal-launcher-bad-name = Gib dem Starter einen Namen, ohne Steuerzeichen.
portal-shortcuts-title = { $app } globale Tastenkürzel festlegen lassen?
portal-shortcuts-detail = Wähle eine Zeile und drücke dann die Tasten. Rücktaste löscht sie.
portal-shortcut-reserved = Von Tilo belegt. Wähle ein anderes.
portal-shortcut-taken = Von { $app } belegt. Wähle ein anderes.
portal-share-title = Deinen Bildschirm mit { $app } teilen?
portal-share-detail = { $app } sieht, was du teilst, und nichts sonst.
portal-remote-title = { $app } diesen Rechner steuern lassen?
portal-remote-detail = { $app } sieht den geteilten Bildschirm und steuert die Eingaben, die du erlaubst.
portal-remote-devices = Es möchte steuern: { $devices }

## Anmeldung als Administrator
portal-auth-heading = Administratorzugriff
portal-auth-approve = Authentifizieren
portal-auth-cancel = Abbrechen
portal-auth-ended = Die Anmeldung endete unerwartet.
portal-auth-rejected = Dieses Passwort wurde nicht angenommen.

## The questions the session shows on the portal sheet: apps' access, the

## administrator's, a network's secrets and a device pairing.
portal-connect = Verbinden
portal-remember-device = Auf diesem Gerät merken
portal-secret-required = Fülle alle Pflichtfelder aus.
portal-secret-wifi-length = Ein WLAN-Passwort hat 8 bis 63 Zeichen oder 64 Hexadezimalziffern.
portal-sim-unlock-failed = Die SIM konnte nicht entsperrt werden. Versuche es erneut.
portal-sim-pin-wrong = Diese PIN ist falsch.
portal-sim-puk-title = SIM gesperrt
portal-sim-puk-lead = Zu viele falsche PINs haben die SIM für „{ $network }“ gesperrt. Gib die PUK vom Kartenhalter der SIM ein und wähle eine neue PIN.
portal-sim-puk-wrong = Diese PUK ist falsch.
portal-network-this-network = dieses Netzwerk
portal-network-password = Passwort
portal-network-key = Schlüssel
portal-network-user-name = Benutzername
portal-network-private-key-password = Passwort des privaten Schlüssels
portal-network-anonymous-identity = Anonyme Identität (optional)
portal-network-wifi-title = WLAN-Passwort erforderlich
portal-network-enter-password = Gib das Passwort für „{ $network }“ ein.
portal-network-wired-sign-in-title = Anmeldung am kabelgebundenen Netzwerk
portal-network-sign-in-title = Netzwerkanmeldung
portal-network-sign-in-lead = „{ $network }“ benötigt deinen Benutzernamen und dein Passwort.
portal-network-vpn-title = VPN-Anmeldung
portal-network-vpn-lead = Gib die Zugangsdaten für „{ $network }“ ein.
portal-network-sim-pin-title = SIM-PIN erforderlich
portal-network-sim-pin-lead = Gib die PIN ein, um die SIM für „{ $network }“ zu entsperren.
portal-network-sim-pin = SIM-PIN
portal-network-mobile-title = Passwort für mobiles Breitband erforderlich
portal-network-dsl-title = DSL-Passwort erforderlich
portal-network-retry = Der letzte Versuch hat nicht funktioniert. Prüfe die Eingabe und versuche es erneut.
portal-network-wps = Du kannst auch die WPS-Taste am Router drücken.
portal-network-cert-pinned = Das Zertifikat des Netzwerks wird mit der Zertifizierungsstelle dieser Verbindung geprüft.
portal-network-cert-pinned-domain = Das Zertifikat des Netzwerks wird mit der Zertifizierungsstelle dieser Verbindung geprüft. Es muss zu { $domain } gehören.
portal-network-cert-system = Das Zertifikat des Netzwerks wird mit den vertrauenswürdigen Zertifizierungsstellen des Systems geprüft.
portal-network-cert-system-domain = Das Zertifikat des Netzwerks wird mit den vertrauenswürdigen Zertifizierungsstellen des Systems geprüft. Es muss zu { $domain } gehören.
portal-network-cert-unchecked = Das Zertifikat des Netzwerks wird nicht geprüft. Fahre nur in einem Netzwerk fort, dem du vertraust.
network-cannot-join-title = { $network } konnte nicht verbunden werden
network-cannot-join-body = Gib das Passwort ein, um dich zu verbinden.
network-cannot-join-action = Passwort eingeben
bluetooth-prompt-title-confirm-passkey = Zeigt { $device } diesen Code an?
bluetooth-prompt-title-display = Gib das auf { $device } ein
bluetooth-prompt-title-request-passkey = Gib den auf { $device } angezeigten Code ein
bluetooth-prompt-title-request-pin = Gib die PIN für { $device } ein
bluetooth-prompt-title-confirm-pairing = Mit { $device } koppeln?
bluetooth-prompt-title-authorize-service = { $device } verbinden lassen?
bluetooth-prompt-explain-confirm-passkey = Vergleiche ihn mit dem Code auf dem anderen Gerät. Wenn sie sich unterscheiden, versucht etwas anderes, sich zu koppeln. Lehne dann ab.
bluetooth-prompt-explain-display = Gib diesen Code auf dem anderen Gerät ein, um die Kopplung abzuschließen.
bluetooth-prompt-explain-request = Der Code wird auf dem Gerät angezeigt, das du koppelst. Viele Tastaturen verlangen, dass du ihn eintippst und die Eingabetaste drückst.
bluetooth-prompt-explain-confirm-pairing = Dieses Gerät kann keinen Code zum Vergleichen anzeigen, es gibt also nichts zu prüfen. Fahre nur fort, wenn du diese Kopplung selbst gestartet hast.
bluetooth-prompt-explain-authorize-service = Ein bereits gekoppeltes Gerät möchte einen neuen Dienst nutzen. Gekoppelte Geräte können Eingaben und Audio an diesen Computer senden.
bluetooth-prompt-digits-entered = { $entered } von 6 Ziffern eingegeben
bluetooth-prompt-service = Für { $service }
bluetooth-service-audio = Audio
bluetooth-service-calls = Anrufe
bluetooth-service-remote-control = Mediensteuerung
bluetooth-service-input = Eingabe
bluetooth-service-contacts = Kontakte
bluetooth-service-messages = Nachrichten
bluetooth-service-files = Dateiübertragung
bluetooth-service-network = Verbindungsfreigabe
bluetooth-prompt-cancel = Abbrechen
portal-allowed-title = Dauerhaft erlaubt
portal-allowed-detail = { $app } darf { $what } jetzt ohne Nachfrage nutzen. Nimm es zurück, damit Tilo beim nächsten Mal wieder fragt.
portal-revoke = Zurücknehmen




## Tilos API am Socket der Anmeldung: ein Programm dieser Anmeldung möchte als
## die Person handeln, und nur ihr Ja zu genau diesem Programm erlaubt es.
api-program-admission = { $program } als dich handeln lassen
api-program-admission-detail = Das Programm unter { $path } möchte Tilo als dich nutzen: lesen und ändern, was deine Arbeitsbereiche enthalten. Erlaube es nur, wenn du es gestartet hast.
api-program-declined = Du hast dieses Programm nicht als dich handeln lassen.
api-program-unidentified = Dieser Computer konnte nicht erkennen, welches Programm sich verbunden hat, daher wird es nicht bedient.
agent-forward-device = Wähle ein Gerät aus, mit dem du dich verbinden möchtest.
agent-forward-confined = Agenten in dieser Umgebung können nur auf diesem Gerät arbeiten.
agent-forward-ended = Diese Sitzung wird beendet. Verbinde dich nach der Anmeldung erneut.
agent-key-invalid = Dieser Agentenschlüssel ist ungültig.
api-program-nobody-asked = Hier kann dieses Programm noch niemand als dich handeln lassen, daher wird es nicht bedient.

## The shortcut catalogue on the action API: every desktop shortcut with its

## live and default chords, as the shortcut guide shows them.

## Ein Agent fragt seine Person etwas in eigenen Worten: eine Entscheidung

## oder etwas, das nur sie weiß.
agent-ask-title = { $agent } fragt dich
agent-ask-send = Senden
agent-ask-decline = Nicht antworten
agent-ask-not-now = Später fragen
agent-ask-secret-title = { $agent } braucht ein Passwort von dir
agent-ask-password = Passwort
agent-ask-sign-in = Anmelden
agent-ask-notice-app = Agenten
agent-ask-answer = Antworten
agent-ask-pick = Wähle eine Antwort.

## Die Fragen des Zusammenarbeitsnetzes: ein Agent auf dem Rechner eines

## Arbeitsbereichs fragt seine Person um Erlaubnis für eine Aktion, und ein

## Gerät bittet sein Geschwistergerät um den Schlüssel, mit dem es startet.

## Wie die Ressource jeder Karte heißt, nach ihrer Art benannt, mit

## Bindestrichen statt Punkten (`power.session` ist `power-session`). Der

## Name, den eine Karte deklariert, ist der englische Text dazu, sodass ein

## Desktop in einer anderen Sprache die Ressource in dieser Sprache benennt.
power-session = Ein/Aus
workspace-settings-document-access = Datenzugriff
workspace-settings-document-label = Gilt für
workspace-settings-access-all-apps = Alle Apps im Workspace
workspace-settings-access-app-default = { $app }: Standardzugriff
workspace-settings-document-everyone = Alle
workspace-settings-document-inherit = Vererben
workspace-settings-document-no-access = Kein Zugriff
workspace-settings-document-view = Darf ansehen
workspace-settings-document-edit = Darf bearbeiten
workspace-settings-document-empty = Es gibt keine gemeinsamen Dokumente zu verwalten.
workspace-settings-custom-roles = Benutzerdefinierte Rollen
workspace-settings-create-role = Rolle erstellen
workspace-settings-role-name = Rollenname
workspace-settings-rename-role = Umbenennen
workspace-settings-save-role = Rolle speichern
workspace-settings-delete-role = Diese Rolle löschen?
workspace-settings-delete-role-detail = Ihre Berechtigungen und Mitgliederzuweisungen werden entfernt.
workspace-settings-keep-role = Rolle behalten
workspace-settings-delete-role-confirm = Rolle löschen

## What a program's question shows on the asking view.
portal-auth-action = Aktion
portal-network-asker = Netzwerk
portal-sim-puk = PUK
portal-sim-new-pin = Neue PIN
portal-sim-new-pin-again = Neue PIN wiederholen
portal-sim-pins-differ = Die beiden neuen PINs stimmen nicht überein.
portal-sim-attempts-left = { $count ->
    [one] Noch 1 Versuch
   *[other] Noch { $count } Versuche
}
portal-launcher-name = Name
portal-files-title = Dateien für { $app } wählen
portal-files-writable-folder = { $app } kann den Inhalt des gewählten Ordners ändern.
portal-usb-writable = { $device } (beschreibbar)
bluetooth-prompt-code = Code

## Der Agenten-Socket: die Programme einer abgeschlossenen Umgebung arbeiten in
## deren Arbeitsbereich.
agent-environment-no-workspace = Hier gibt es keinen Arbeitsbereich zum Arbeiten.
api-program-in-environment = { $program } in der Umgebung „{ $environment }“
agent-environment-workspace-refused = Von hier aus kannst du keinen Agenten in diesem Arbeitsbereich arbeiten lassen.
agent-environment-workspace = Ein Programm in einer Umgebung arbeitet nur im Arbeitsbereich dieser Umgebung.
agent-environment-workspace-gone = Der Arbeitsbereich, in dem dieses Programm arbeiten wollte, existiert nicht mehr.

## Ein Programm dieser Anmeldung bittet darum, in einem Arbeitsbereich als Agent
## zu arbeiten.
agent-admission = In „{ $workspace }“ als Agent { $agent } arbeiten
agent-admission-detail = Der Arbeitsbereich speichert die gewählte Rolle. Du kannst sie in den Einstellungen ändern.
agent-admission-known = { $agent } arbeitet bereits in diesem Arbeitsbereich. Wenn du ihn erneut zulässt, bleiben die Antworten erhalten, die du ihm gegeben hast.
agent-admission-now = Was er jetzt tun darf
agent-admission-custom = Seine Berechtigungen sind in den Einstellungen des Arbeitsbereichs einzeln gesetzt
agent-preset-observer-name = Beobachter
agent-preset-contributor-name = Mitwirkender
agent-preset-operator-name = Betreiber
agent-preset-observer = Ein { $role } darf nur lesen.
agent-preset-contributor = Ein { $role } darf lesen und Änderungen vornehmen, die du rückgängig machen kannst. Vor Aktionen außerhalb von Tilo fragt er dich.
agent-preset-operator = Ein { $role } darf lesen, Änderungen vornehmen und außerhalb von Tilo handeln. Erforderliche Bestätigungen bleiben bestehen.
# Das Aufnahmestudio: was aus einem Bildschirmfoto wurde, das an eines der
# anderen Geräte der Person unterwegs ist oder in die Dateien dieses
# Arbeitsbereichs geschrieben wird, und warum eine Aufnahme nicht so ausfiel,
# wie die Person sie wollte.
session-resource-captures = Aufnahmen
screenshot-send-saving = Wird in die Dateien dieses Arbeitsbereichs gespeichert…
screenshot-send-sending = Wird an { $device } gesendet…
screenshot-send-offered = { $device } angeboten; nimm es dort an, um es zu speichern
screenshot-send-saved = In den Dateien dieses Arbeitsbereichs als { $name } gespeichert
screenshot-send-sync-off = Die Gerätesynchronisierung läuft nicht
screenshot-send-offline = Dieses Gerät ist nicht mehr online
screenshot-send-gone = Das Bildschirmfoto { $path } ist nicht mehr da
screenshot-send-not-kept = Es gibt kein Bildschirmfoto zum Senden
screenshot-send-no-folder = { $path } liegt in keinem Ordner
screenshot-send-no-workspace = In dieser Sitzung ist kein Arbeitsbereich geöffnet
screenshot-send-no-file-name = { $path } hat keinen Dateinamen
screenshot-send-create-failed = { $path } kann nicht erstellt werden: { $error }
screenshot-send-save-failed = Speichern in den Dateien dieses Arbeitsbereichs nicht möglich: { $error }
screenshot-send-too-many = In { $path } ist jeder Name vergeben
screenshot-send-too-large = Ein Nearby-Versand trägt bis zu { $limit }; dieses Bildschirmfoto ist { $size } groß
screenshot-send-refused = Das Bildschirmfoto wurde nicht angeboten: { $reason }

capture-failed-recording-not-started = Eine Aufnahme wurde nicht gestartet: { $why }
capture-failed-recording-stopped = Die Aufnahme wurde beendet: { $why }
capture-failed-replay-not-started = Die letzte halbe Minute konnte nicht behalten werden: { $why }
capture-failed-replay-stopped = Die letzte halbe Minute wird nicht mehr behalten: { $why }
capture-failed-sound-lost = Die Aufnahme enthält keinen weiteren Ton: ihre Quelle endete
capture-failed-not-taken = Ein Bildschirmfoto wurde nicht aufgenommen: { $why }
capture-failed-not-written = Das Bildschirmfoto konnte nicht gespeichert werden: { $why }
capture-failed-not-written-permission = Tilo darf nicht in { $folder } schreiben
capture-failed-not-written-no-room = in { $folder } ist kein Platz mehr frei
capture-failed-not-written-read-only = { $folder } ist schreibgeschützt
capture-failed-not-written-folder = es gibt keinen Ordner { $folder }
capture-failed-not-written-other = das System ließ Tilo nicht in { $folder } schreiben
capture-failed-not-copied = Ein Bildschirmfoto wurde gespeichert, aber nicht kopiert: { $why }
capture-failed-not-read = Ein Bildschirmfoto wurde nicht kopiert: { $why }
capture-failed-not-marked = Das Bildschirmfoto konnte nicht zum Markieren geöffnet werden: { $why }
capture-failed-clip-not-saved = Ein Ausschnitt des gerade Geschehenen wurde nicht gespeichert: { $why }
capture-failed-not-opened = { $path } konnte nicht geöffnet werden: { $why }

captures = Aufnahmestudio
so-tilo-captures-annotate = Das letzte Bildschirmfoto markieren
so-tilo-captures-choose = Wählen, was die Leiste aufnimmt
so-tilo-captures-open = Das Aufnahmestudio öffnen
so-tilo-captures-pause-recording = Die Aufnahme pausieren
so-tilo-captures-record = Den Bildschirm aufnehmen
so-tilo-captures-resume-recording = Die Aufnahme fortsetzen
so-tilo-captures-save-replay = Die letzten 30 Sekunden sichern
so-tilo-captures-screenshot = Ein Bildschirmfoto aufnehmen
so-tilo-captures-keep-replay = Die letzten 30 Sekunden behalten
so-tilo-captures-stop-replay = Die letzten 30 Sekunden nicht mehr behalten
so-tilo-captures-send = Das letzte Bildschirmfoto senden
so-tilo-captures-copy-last = Das letzte Bildschirmfoto kopieren
so-tilo-captures-open-last = Die letzte Aufnahme öffnen
so-tilo-captures-reveal-last = Die letzte Aufnahme in den Dateien zeigen
so-tilo-captures-dismiss = Das Aufnahmestudio schließen
so-tilo-captures-stop-recording = Die Aufnahme beenden
so-tilo-captures-markup-undo = Die letzte Markierung rückgängig machen
so-tilo-captures-markup-redo = Die letzte rückgängig gemachte Markierung wiederherstellen
so-tilo-captures-markup-keep = Das markierte Bild speichern
so-tilo-captures-markup-copy = Das markierte Bild kopieren
so-tilo-captures-markup-cancel = Den Markierungseditor schließen

## Why the session refuses an app what is not its own: the notification centre's
## and its banners' verbs.

notification-app-holds-back = Eine App kann keine Banner zurückhalten.
notification-app-priority-contacts = Außer der Kontakte-App legt keine App die wichtigen Kontakte fest.
notification-app-clears = Eine App kann die Mitteilungszentrale nicht leeren.
notification-app-undoes-clear = Eine App kann nicht zurückholen, was geleert wurde.
notification-app-closes-reading = Eine App kann die Benachrichtigung, die gerade gelesen wird, nicht schließen.
notification-app-posts = Eine App veröffentlicht ihre eigenen Benachrichtigungen, nie die der Sitzung.
notification-none-by-id = Keine Benachrichtigung ist { $id }.
notification-not-on-screen = Benachrichtigung { $name } ist nicht mehr auf dem Bildschirm.
notification-none-on-screen = Keine Benachrichtigung ist auf dem Bildschirm.
notification-none-in-group = Unter dieser Gruppe sind keine Benachrichtigungen aufgeführt.
