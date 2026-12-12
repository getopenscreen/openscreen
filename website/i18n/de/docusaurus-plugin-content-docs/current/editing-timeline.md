---
id: editing-timeline
title: Bearbeitung & Zeitleiste
sidebar_position: 6
description: "Bearbeiten auf der Zeitleiste von OpenScreen: Zoom-, Schnitt- und Tempobereiche, Full-Camera-Segmente, Annotationen, Cursorgestaltung, schwebender Inspektor."
keywords:
  - Video-Zeitleiste
  - Zoombereiche
  - Geschwindigkeitsrampen
  - Annotationen
  - Cursor-Glättung
  - Mehrspur-Bearbeitung
---

# Bearbeitung & Zeitleiste

Der Editor hat drei Modi, die du über den Umschalter in der oberen Leiste wechselst:

| Modus | Wofür |
|---|---|
| **Media** | Die Clips deines Projekts: importieren, suchen, Transkripte ansehen, auf die Zeitleiste ziehen. Siehe [Mediathek](./media-library.md). |
| **Edit** | Die Vorschau, der schwebende Inspektor und die vollständige Zeitleiste. Hier wird das Projekt tatsächlich bearbeitet. |
| **Rec** | Vorbereitung einer neuen Aufnahme: Mikrofon, Kamera, Systemaudio, Cursor. Siehe [Aufnahme](./recording.md#recording-from-the-editor-rec-mode). |

Alles Folgende beschreibt den Modus **Edit**: oben eine Vorschau mit anpassbarer Größe, darunter die Zeitleiste. Zieh den Griff zwischen beiden, um die Aufteilung zu ändern.

## Schwebender Inspektor {#floating-inspector}

Über der Vorschau schwebt eine Symbolleiste mit fünf Tabs:

| Tab | Was er steuert |
|---|---|
| **Composition** | Ein Abschnitt für den Hintergrund (Bild, Volltonfarbe oder Verlauf hinter deiner Aufnahme; eigenes Bild hochladen oder eine Vorlage wählen), mit einer Zeile **Animation** (None, Drift, Aurora, Waves), die Verläufe und Bilder gleichermaßen bewegt, und einer Hintergrundunschärfe von 0 bis 100 %. Dann der Rahmen: Schatten (None, Light, Medium, Strong), Innenabstand, Eckenrundung und Bewegungsunschärfe. Die Zeile **Format** legt die Ausgabeform für Vorschau und Export fest: **Auto** (Standard für neue Projekte), bei dem sich das Bild mit einem gleichmäßigen Innenabstand als Rand um deine Aufnahme und das Webcam-Layout legt, die eigenen Formen deiner Clips unter **Original**, dazu 16:9, 9:16, 1:1, 4:3, 4:5, 16:10 und 10:16. |
| **Camera layout** | Webcam-Komposition: Bild-im-Bild, vertikal gestapelt, Doppelrahmen oder keine Webcam. Spiegeln und „Shrink on Zoom“. Für Bild-im-Bild: Kameraform (Quadrat, oder Original: die eigenen Proportionen der Kamera, eine Hochformat-Kamera bleibt also hochkant), Rundung (ganz rund wird eine quadratische Kamera zum Kreis), Größe und Position: einer von acht Plätzen am Rand, immer im gleichen Abstand dazu. Zieh die Webcam auf der Arbeitsfläche, und sie rastet am nächsten Platz ein. |
| **Audio** | Der Ausgabepegel, in Vorschau und Export gleich angewendet. |
| **Cursor** | Nur sinnvoll für Aufnahmen im bearbeitbaren Cursormodus, unter Windows, macOS oder Linux. Ein-/Ausblenden und automatisches Ausblenden, der Cursorstil mit seinem Schalter **3D cursor**, die Cursortypen (jeder Typ, den das Video zeigt, wie aufgezeichnet oder als Pfeil gezeichnet), Regler für Größe (bis zum Achtfachen des System-Cursors), Glättung und Bewegungsunschärfe, Klick-Bounce (None, Light, Strong) und **Click impact**, das den Bildschirm bei jedem Klick nach hinten drückt, unter jeder Kamera. |
| **Transcript** | Das zusammengeführte Transkript aller Clips, bearbeitbar, siehe [Bearbeitung über das Transkript](./captions.md#transcript-editing). Die Schaltfläche **Captions** darin schaltet Untertitel ein, gestaltet und übersetzt sie, siehe [Untertitel & Transkript](./captions.md#captions). |

Die **Stift**-Schaltfläche in derselben Leiste öffnet den Dialog **Edit clip** für den ausgewählten Clip: ein ziehbares Zuschnittrechteck mit Eingabefeldern für X/Y/W/H und Seitenverhältnis-Vorgaben, dazu Start- und Endpunkt des Clips. Der Zuschnitt gilt pro Clip, nicht pro Projekt.

Wählst du auf der Zeitleiste einen Bereich aus (einen Zoom-, Schnitt-, Annotations-, Geschwindigkeits- oder Full-Camera-Block), ersetzt ein Inspektor für diesen Bereich den Inhalt des Tabs. Er ist unten bei der jeweiligen Bereichsart beschrieben.

## Werkzeugleiste der Zeitleiste {#timeline-toolbar}

- **Automatisch verbessern** (Zauberstab-Symbol): ein Menü mit drei einmaligen Durchläufen:
  - **Automatische Zooms**: liest die aufgezeichneten Klicks und zoomt auf sie. Kein Netzwerk, kein Modell. Wie die Zooms gesetzt werden, erklärt [Auto zoom](/features/auto-zoom/).
  - **Stille schneiden**: liest den aufgezeichneten Ton und schneidet die Pausen von mindestens einer halben Sekunde als [Schnittbereiche](#trim-regions) heraus, außer dort, wo bestehende Schnitte oder der Rand eines Clips weniger als eine Fünftelsekunde einer Pause zum Schneiden übrig lassen. Eine Pause wird am eigenen Raumton der Aufnahme gemessen, und auf jeder Seite eines Schnitts, der auf Ton trifft, bleibt ein kurzes Stück Ton stehen. Bestehende Schnitte bleiben erhalten, ein zweiter Durchlauf fügt also nichts hinzu, und kein Clip wird je ganz herausgeschnitten. Kein Netzwerk, kein Modell. Der Eintrag erscheint nicht, wenn kein Clip aufgezeichneten Ton abspielt, und auch nicht, wenn die Zeitleiste ein Voiceover enthält, da die Pausen am eigenen Ton der Aufnahme gemessen werden und nicht an der Erzählung. Eine Aufnahme ohne Tonspur gilt erst dann als ohne Ton, wenn ihre Transkription das festgestellt hat: bis dahin erscheint der Eintrag weiterhin, und beim Ausführen meldet er, dass es keinen aufgezeichneten Ton gibt, aus dem sich Stille schneiden lässt.
  - **Smarte Schnitte** (mit *Mit KI* markiert): übergibt die Aufgabe stattdessen dem KI-Agenten, der einen [verbundenen Anbieter](./ai-editing.md) braucht.
- **Speed** (`S`): fügt am Abspielkopf einen Geschwindigkeitsbereich ein.
- **Comment** (`A`): fügt am Abspielkopf eine Annotation ein.
- **Trim** (`T`): setzt am Abspielkopf einen zwei Sekunden langen Schnitt („Schnittbereich“). Zieh an seinen Rändern, um die Größe zu ändern, wie bei jedem anderen Bereich.
- **Add Zoom** (`Z`): setzt am Abspielkopf einen animierten Zoombereich.
- **Auto-Focus** (Fadenkreuz): ein Schalter. Ist er an, folgt jeder Zoombereich dem Cursor, und die Fokuseinstellung der einzelnen Zooms ist gesperrt.
- **Full Camera** (`C`): fügt ein Segment ein, in dem die Webcam das ganze Bild füllt.

Zieh an den Rändern eines Bereichs, um die Größe zu ändern, oder zieh den Block, um ihn zu verschieben. Bereiche rasten am Abspielkopf, an den Rändern anderer Bereiche sowie an Anfang und Ende der Zeitleiste ein. `Ctrl/Cmd + C` / `Ctrl/Cmd + V` überträgt die Attribute eines ausgewählten Bereichs auf einen anderen Bereich derselben Art.

`Shift` + Scrollen verschiebt die Zeitleiste; `Ctrl` + Scrollen zoomt hinein und heraus. Beides steht als Hinweis neben den Wiedergabesteuerelementen.

### Zoombereiche {#zoom-regions}

Klicke auf einen Zoom-Block, um seinen Inspektor zu öffnen:
- **Zoom level**: vier Voreinstellungen (1.5× / 1.8× / 2.2× / 3.5×) und ein Feld für jede Stufe von 1× bis 5×.
- **3D camera**: Off, Screen turned left, Screen turned right oder 3D Orbit (eine Kamera, die sich mit dem Zoom bewegt und seinem Fokusmodus folgt).
- **Focus Mode**: Manual (die Fokusmarke in der Vorschau ziehen) oder Auto (folgt dem aufgezeichneten Cursor). Fest auf Auto, wenn der Schalter Auto-Focus in der Werkzeugleiste an ist.
- **Reset focus point**: setzt den Fokus im manuellen Modus wieder in die Mitte.

Zoombereiche aus **Automatisch verbessern → Automatische Zooms** öffnen denselben Inspektor. Wie dieser Durchlauf arbeitet und wie er im Vergleich zu den automatischen Zooms anderer Rekorder abschneidet, steht unter [Auto zoom](/features/auto-zoom/).

### Schnittbereiche {#trim-regions}

Ein geschnittener Abschnitt fällt aus Wiedergabe und Export heraus. Der Inspektor zeigt, wie viel Quellmaterial er verbirgt, und bietet nur eine Aktion, **Bring this part back**, die den Schnitt löscht. Oder drücke `Del`. Dieselben Schnitte kannst du auch über den Text machen, im [Transkript](./captions.md#transcript-editing). **Automatisch verbessern → Stille schneiden** legt ebenfalls Schnittbereiche an: Zieh jeden davon auf die passende Größe oder lösche ihn, und mit einem einzigen Rückgängig verschwinden alle auf einmal.

### Geschwindigkeitsbereiche {#speed-regions}

Eine Reihe von Vorgabe-Schaltflächen (0.5×, 1×, 1.5×, 2×, 4×) und ein freies Zahlenfeld für jede andere Geschwindigkeit von 0.25× bis 16×. Der Export gibt in beiden Fällen die tatsächliche Geschwindigkeit wieder.

### Full-Camera-Bereiche {#full-camera-regions}

Ein Abschnitt, in dem die Webcam das Bild füllt, statt in ihrem Layout-Rahmen zu sitzen. Praktisch für ein Intro mit dir vor der Kamera mitten in einer Bildschirmaufnahme. Nur sinnvoll, wenn die Aufnahme eine Webcam-Spur hat.

### Effektbereiche {#effect-regions}

Ein visueller Effekt, den ein KI-Agent für das Projekt geschrieben hat. Seine Reihe erscheint unter den Full-Camera-Segmenten, sobald das Projekt einen enthält: siehe [Eigene Effekte](./effects.md#in-the-editor).

### Annotationen {#annotations}

Vier Arten, wählbar in der Zeile **Type** im Inspektor. Beim Umschalten bleiben die Zeitspanne des Bereichs und seine Stelle im Bild erhalten.

Texte, Bilder und Pfeile liegen auf dem Bildrahmen: Zieh sie, wohin du willst, auch über den Abstand. Weder der Abstand noch die Größe der Aufnahme verschieben sie, und ein Formatwechsel behält ihre Form bei. Eine Unschärfe bleibt auf der Aufnahme, über dem, was sie verdeckt.

- **Text**: Inhalt, Größe (24, 32, 48 oder 72, oder jede daneben eingetippte Größe), Hintergrund (Keine / Dunkel / Hell), Textfarbe und eine Einblendanimation (None / Fade / Rise / Pop / Slide Left / Typewriter / Pulse). Der Auswahlrahmen ist der Text selbst: Zieh an einer Ecke, um ihn zu skalieren.
- **Image**: ein JPG, PNG, GIF oder WebP hochladen.
- **Arrow**: acht Richtungen, Strichstärke (1–20) und Farbe.
- **Blur**: eine Maske für den Datenschutz. Gaussian oder Mosaic, Rechteck oder Oval. Zieh und skaliere sie über der Aufnahme wie jede andere Annotation.

:::note
Freihand-Unschärfeformen lassen sich nicht mehr zeichnen. Vorhandene werden weiterhin gerendert, aber als ihr umschließendes Rechteck. Das deckt absichtlich zu viel ab, statt etwas, das du als privat markiert hast, im Export sichtbar zu lassen. Der Inspektor weist darauf hin, wenn er eine solche Form findet.
:::

## Cursorgestaltung {#cursor-styling}

Hat deine Aufnahme bearbeitbare Cursordaten (native Aufnahme im bearbeitbaren Cursormodus, unter Windows, macOS oder Linux; unter [Cursormodus](./recording.md#cursor-mode) steht, was jede Plattform aufzeichnet), kannst du im Tab **Cursor** Stil, Größe, Glättung, Bewegungsunschärfe, Klick-Bounce und Klick-Impact unabhängig von der Rohaufnahme einstellen. Der zugrunde liegende Cursorpfad wird deterministisch geglättet, die Vorschau entspricht also dem finalen Export.

## Tastenkürzel {#keyboard-shortcuts}

Das Zahnradsymbol in der oberen Leiste öffnet den Dialog für Tastenkürzel. Dort lassen sich die konfigurierbaren neu belegen.

| Aktion | Standard |
|---|---|
| Add Zoom | `Z` |
| Add Trim | `T` |
| Add Speed | `S` |
| Add Annotation | `A` |
| Add Full Camera | `C` |
| Add Audio | `M` |
| Record Voiceover | `V` |
| Delete Selected | `Ctrl/Cmd + D` |
| Play / Pause | `Space` |
| Bereichsattribute kopieren | `Ctrl/Cmd + C` |
| Bereichsattribute einfügen | `Ctrl/Cmd + V` |
| Open App (funktioniert aus jeder App) | `Ctrl/Cmd + Shift + O` |

Fest (nicht neu belegbar):

| Aktion | Tastenkürzel |
|---|---|
| Undo | `Ctrl/Cmd + Z` |
| Redo | `Ctrl/Cmd + Shift + Z` (oder `+ Y`) |
| Delete Selected (alt) | `Del` / `⌫` |
| Cycle Annotations Forward / Backward | `Tab` / `Shift + Tab` |
| Frame Back / Forward | `←` / `→` |
| Pan Timeline | `Shift + Scroll` |
| Zoom Timeline | `Ctrl + Scroll` |

## Deine Arbeit speichern {#saving-your-work}

Deine Bearbeitungen liegen in einer `.openscreen`-Projektdatei, getrennt von jedem exportierten Video und vollständig weiter bearbeitbar:

- **Save Project** (`Ctrl/Cmd + S`): speichert in die bestehende Datei oder fragt beim ersten Mal nach einem Speicherort.
- **Load Project** (`Ctrl/Cmd + O`): öffnet eine vorhandene `.openscreen`-Datei.
- **New Project** (`Ctrl/Cmd + N`): leert das aktuelle Projekt.

Die obere Leiste zeigt den Status **Saved** / **Unsaved** an. Wenn du mit ungespeicherten Änderungen schließt, wirst du gefragt, ob du speichern, verwerfen oder abbrechen willst.

Wenn du so weit bist, geht es weiter mit [Export](./export.md).
