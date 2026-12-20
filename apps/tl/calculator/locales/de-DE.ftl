# Rechner auf Deutsch. Keys are the declarations' stable ids (app.ids); the source's words are written from the package's sources.

d-so-tilo-calculator = Rechner

d-q3wxb24v = Rechnung
    .doc = Eine ausgerechnete Rechnung: was eingegeben wurde und was dabei herauskam.
    .noun = { $count ->
        [one] Rechnung
       *[other] Rechnungen
    }
    .untitled = Rechnung

d-22vu26uc = Ausdruck

d-y3tbavz4 = Ergebnis

d-napub57v = Kurve
    .doc = Eine über x gezeichnete Kurve im 2D-Graphen.
    .noun = { $count ->
        [one] Kurve
       *[other] Kurven
    }
    .untitled = y =

d-pxeb7d43 = Ausdruck

d-5jdf7feh = Sichtbar

d-napub57v-filter-visible = Sichtbar

d-x45zv3f4 = Fläche
    .doc = Eine über x und y gezeichnete Fläche im 3D-Graphen.
    .noun = { $count ->
        [one] Fläche
       *[other] Flächen
    }
    .untitled = z =

d-ia2fz4sd = Ausdruck

d-iuelnno5 = Sichtbar

d-x45zv3f4-filter-visible = Sichtbar

d-4ny5ora6 = Rechner
    .doc = Der Rechner des Arbeitsbereichs: was er ausgerechnet hat, Ältestes zuerst, und die Kurven und Flächen, die seine Graphen zeichnen.
    .noun = { $count ->
        [one] Rechner
       *[other] Rechner
    }

d-tb3paq5e = Rechnungen

d-7h4yz4ro = Kurven

d-zdfqnd3x = Flächen

d-7fufw4wl = Größe
    .doc = Eine Größe, in der Einheiten umgerechnet werden.

d-dxed54fx = Länge

d-y5xmt3pd = Masse

d-6gyqmlvo = Volumen

d-imlpucbn = Temperatur

d-af6omfqu = Zeit

d-xkibptw7 = Geschwindigkeit

d-q3io7nnf = Fläche

d-e4notqqc = Daten

d-d46t4e64 = Währung

d-qh2jrzar = Berechnen
    .did = hat gerechnet
    .doc = Rechnet einen Ausdruck aus und hält das Ergebnis im Verlauf fest.
    .w-that-expression-is-not-one-this = Diesen Ausdruck kann der Rechner nicht berechnen

d-qh2jrzar-expr = Ausdruck

d-qh2jrzar-in_degrees = In Grad

d-qh2jrzar-answer = Letztes Ergebnis

d-qh2jrzar-memory = Speicher

d-fvu56cw4 = Kopieren
    .did = hat aus dem Rechner kopiert
    .doc = Legt `text` in die Zwischenablage der Person, wie es das Kopieren des Systems tut.

d-fvu56cw4-text = Text

d-3vaurhz5 = Kurve hinzufügen
    .did = hat eine Kurve hinzugefügt
    .doc = Fügt dem 2D-Graphen eine Kurve hinzu.

d-3vaurhz5-formula = Formel

d-wq7vc4cq = Fläche hinzufügen
    .did = hat eine Fläche hinzugefügt
    .doc = Fügt dem 3D-Graphen eine Fläche hinzu.

d-wq7vc4cq-formula = Formel

d-tnpcw6th = Löschen
    .did = hat eine Kurve gelöscht
    .doc = Nimmt eine Kurve aus dem 2D-Graphen.

d-yxj5i5yd = Löschen
    .did = hat eine Fläche gelöscht
    .doc = Nimmt eine Fläche aus dem 3D-Graphen.

d-omv5xphz = Löschen
    .did = hat eine Rechnung entfernt
    .doc = Nimmt eine Rechnung aus dem Verlauf.

d-zwbiewmm = Rechnungen löschen
    .did = hat die Rechnungen gelöscht
    .doc = Löscht den Verlauf aller bisherigen Rechnungen.

d-5ddg7yoi = Berechnen

d-3ppmgyve = Rechner
    .w-log-2 = log₂
    .w-x-3 = x³
    .w-no-previous-calculations = Noch keine Berechnungen.
    .w-degrees = Grad
    .w-radians = Bogenmaß
    .w-mode = Modus
    .w-pad = Tastenfeld
    .w-numbers = Zahlen
    .w-f-x = f(x)
    .w-the-calculator-remembers-nothing-yet = Der Rechner erinnert sich noch an nichts
    .w-calculator = Rechner
    .w-convert = Umrechnen
    .w-2d-graph = 2D-Graph
    .w-3d-graph = 3D-Graph
    .w-type-a-calculation = Rechnung eingeben
    .w-result = Ergebnis
    .w-copy-calculation = Rechnung kopieren
    .w-copy-result = Ergebnis kopieren
    .w-copy-answer = Letztes Ergebnis kopieren
    .w-m = M+
    .w-the-expression-is-no-number-yet = Der Ausdruck ist noch keine Zahl
    .w-m-2 = M−
    .w-mr = MR
    .w-mc = MC
    .w-m-3 = M { $said }
    .w-ac = AC
    .w-delete = Löschen
    .w-text = π
    .w-e = e
    .w-sin = sin
    .w-cos = cos
    .w-tan = tan
    .w-ln = ln
    .w-log = log
    .w-asin = asin
    .w-acos = acos
    .w-atan = atan
    .w-x = x²
    .w-1-x = 1/x
    .w-ans = ans
    .w-x-2 = |x|
    .w-text-2 = ⁿ√
    .w-e-2 = eˣ
    .w-sinh = sinh
    .w-cosh = cosh
    .w-tanh = tanh
    .w-text-3 = Γ
    .w-mod = mod
    .w-earlier = Früher
    .w-quantity = Größe
    .w-a-rate-has-to-come-from = Ein Kurs muss irgendwoher kommen: Tilo hat hier keine Wechselkursquelle, deshalb rechnet diese Seite Einheiten um und kein Geld.
    .w-amount = Betrag
    .w-use-a-decimal-point-for-example = Punkt statt Komma verwenden, zum Beispiel 1.8
    .w-from = Von
    .w-swap = Tauschen
    .w-to = Nach
    .w-the-curves-over-x = Die Kurven über x
    .w-zoom-out = Verkleinern
    .w-zoom-in = Vergrößern
    .w-reset = Zurücksetzen
    .w-left = Links
    .w-right = Rechts
    .w-taller = Höher
    .w-shorter = Flacher
    .w-point-at-the-graph-to-read = Zeige auf den Graphen, um einen Wert zu lesen; ziehe zum Verschieben, scrolle zum Zoomen
    .w-functions = Funktionen
    .w-the-surfaces-over-x-and-y = Die Flächen über x und y
    .w-orbit-left = Nach links drehen
    .w-orbit-right = Nach rechts drehen
    .w-tilt-up = Nach oben neigen
    .w-tilt-down = Nach unten neigen
    .w-surfaces = Flächen

d-ef6s7d6m = Rechnung
    .w-log-2 = log₂
    .w-x-3 = x³
    .w-no-previous-calculations = Noch keine Berechnungen.
    .w-degrees = Grad
    .w-radians = Bogenmaß
    .w-mode = Modus
    .w-pad = Tastenfeld
    .w-numbers = Zahlen
    .w-f-x = f(x)
    .w-the-calculator-remembers-nothing-yet = Der Rechner erinnert sich noch an nichts
    .w-calculator = Rechner
    .w-convert = Umrechnen
    .w-2d-graph = 2D-Graph
    .w-3d-graph = 3D-Graph
    .w-type-a-calculation = Rechnung eingeben
    .w-result = Ergebnis
    .w-copy-calculation = Rechnung kopieren
    .w-copy-result = Ergebnis kopieren
    .w-copy-answer = Letztes Ergebnis kopieren
    .w-m = M+
    .w-the-expression-is-no-number-yet = Der Ausdruck ist noch keine Zahl
    .w-m-2 = M−
    .w-mr = MR
    .w-mc = MC
    .w-m-3 = M { $said }
    .w-ac = AC
    .w-delete = Löschen
    .w-text = π
    .w-e = e
    .w-sin = sin
    .w-cos = cos
    .w-tan = tan
    .w-ln = ln
    .w-log = log
    .w-asin = asin
    .w-acos = acos
    .w-atan = atan
    .w-x = x²
    .w-1-x = 1/x
    .w-ans = ans
    .w-x-2 = |x|
    .w-text-2 = ⁿ√
    .w-e-2 = eˣ
    .w-sinh = sinh
    .w-cosh = cosh
    .w-tanh = tanh
    .w-text-3 = Γ
    .w-mod = mod
    .w-earlier = Früher
    .w-quantity = Größe
    .w-a-rate-has-to-come-from = Ein Kurs muss irgendwoher kommen: Tilo hat hier keine Wechselkursquelle, deshalb rechnet diese Seite Einheiten um und kein Geld.
    .w-amount = Betrag
    .w-use-a-decimal-point-for-example = Punkt statt Komma verwenden, zum Beispiel 1.8
    .w-from = Von
    .w-swap = Tauschen
    .w-to = Nach
    .w-the-curves-over-x = Die Kurven über x
    .w-zoom-out = Verkleinern
    .w-zoom-in = Vergrößern
    .w-reset = Zurücksetzen
    .w-left = Links
    .w-right = Rechts
    .w-taller = Höher
    .w-shorter = Flacher
    .w-point-at-the-graph-to-read = Zeige auf den Graphen, um einen Wert zu lesen; ziehe zum Verschieben, scrolle zum Zoomen
    .w-functions = Funktionen
    .w-the-surfaces-over-x-and-y = Die Flächen über x und y
    .w-orbit-left = Nach links drehen
    .w-orbit-right = Nach rechts drehen
    .w-tilt-up = Nach oben neigen
    .w-tilt-down = Nach unten neigen
    .w-surfaces = Flächen

d-pdp63xkv = Was nicht ging
    .w-the-expression-ends-where-a-value = Der Ausdruck endet, wo ein Wert stehen müsste
    .w-use-a-decimal-point-commas-separate = Punkt statt Komma verwenden. Kommas trennen Argumente.
    .w-a-bracket-is-not-closed = Eine Klammer ist nicht geschlossen
    .w-there-is-a-character-a-calculation = Ein Zeichen gehört nicht in eine Rechnung
    .w-there-is-nothing-by-that-name = Diesen Namen gibt es hier nicht
    .w-there-is-no-function-by-that = Eine Funktion dieses Namens gibt es nicht
    .w-that-function-is-given-the-wrong = Diese Funktion bekommt die falsche Anzahl an Werten
    .w-the-integral-is-written-in-a = Das Integral ist so geschrieben, dass dieser Rechner es nicht lesen kann
    .w-there-is-more-after-the-calculation = Nach der Rechnung steht noch etwas
    .w-that-is-not-a-calculation = Das ist keine Rechnung

d-2so3oy4c = Kurven
    .w-y-f-x = y = f(x)
    .w-nothing-graphed-yet = Noch nichts gezeichnet

d-gdbpqtv2 = Flächen
    .w-z-f-x-y = z = f(x, y)
    .w-nothing-graphed-yet = Noch nichts gezeichnet

d-so-tilo-calculator-keywords = rechnen, mathe, mathematik, grundrechnen, wissenschaftlicher rechner, zahlen, taschenrechner, kcalc, qalculate

d-p5ftuuiy = Spur gesagt
    .w-x-y = x = { $said }, y = { $said2 }
