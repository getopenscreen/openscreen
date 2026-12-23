---
id: editing-timeline
title: Bearbeitung & Zeitleiste
sidebar_position: 6
description: "Clips anordnen, Wellenformen lesen und Zooms, Schnitte, Kameralayouts, Tempo und Anmerkungen in OpenScreen anpassen."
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

Im [Transkript](./captions.md#transcript-editing) kannst du einen Namen berichtigen, einen Satz herausschneiden oder ein Standbild für eine zusätzliche Erklärung einfügen.

![OpenScreen unter Windows mit der Hintergrundauswahl neben der Vorschau und den Zoom- und Kameraspuren darunter](/img/guides/studio-en.webp)

## Schwebender Inspektor {#floating-inspector}

| Tab | Was er steuert |
|---|---|
| **Composition** | Wähle für eine Website Querformat und für einen mobilen Feed Hochformat. Vor einem ruhigen Hintergrund ist der Cursor leichter zu verfolgen. |
| **Camera layout** | Prüfe vor der Wahl eines Kameralayouts, ob der Clip eine Kameraspur hat, oder [füge einen Avatar hinzu](./voice-and-avatar.md). |
| **Audio** | Der Ausgabepegel, in Vorschau und Export gleich angewendet. |
| **Cursor** | Nur sinnvoll für Aufnahmen im bearbeitbaren Cursormodus, unter Windows, macOS oder Linux. Ein-/Ausblenden und automatisches Ausblenden, der Cursorstil mit seinem Schalter **3D cursor**, die Cursortypen (jeder Typ, den das Video zeigt, wie aufgezeichnet oder als Pfeil gezeichnet), Regler für Größe (bis zum Achtfachen des System-Cursors), Glättung und Bewegungsunschärfe, Klick-Bounce (None, Light, Strong) und **Click impact**, das den Bildschirm bei jedem Klick nach hinten drückt, unter jeder Kamera. |
| **Transcript** | Das zusammengeführte Transkript aller Clips, bearbeitbar, siehe [Bearbeitung über das Transkript](./captions.md#transcript-editing). Die Schaltfläche **Captions** darin schaltet Untertitel ein, gestaltet und übersetzt sie, siehe [Untertitel & Transkript](./captions.md#captions). |

Wählst du auf der Zeitleiste einen Bereich aus (einen Zoom-, Schnitt-, Annotations-, Geschwindigkeits- oder Full-Camera-Block), ersetzt ein Inspektor für diesen Bereich den Inhalt des Tabs. Er ist unten bei der jeweiligen Bereichsart beschrieben.

## Werkzeugleiste der Zeitleiste {#timeline-toolbar}

- **Auto-enhance** (Zauberstab-Symbol): ein Menü mit zwei einmaligen Durchläufen:
  - **Automatic zooms**: liest die aufgezeichneten Klicks und zoomt auf sie. Kein Netzwerk, kein Modell. Wie die Zooms gesetzt werden, erklärt [Auto zoom](/features/auto-zoom/).
  - **Smart cuts** (mit *With AI* markiert): übergibt die Aufgabe stattdessen dem KI-Agenten, der einen [verbundenen Anbieter](./ai-editing.md) braucht.
- **Speed** (`S`): fügt am Abspielkopf einen Geschwindigkeitsbereich ein.
- **Comment** (`A`): fügt am Abspielkopf eine Annotation ein.
- Stelle den Abspielkopf an den Anfang der Pause, drücke `T` und ziehe die Ränder des Schnitts über die Pause. Höre dir den Übergang an.
- **Add Zoom** (`Z`): setzt am Abspielkopf einen animierten Zoombereich.
- **Auto-Focus** (Fadenkreuz): ein Schalter. Ist er an, folgt jeder Zoombereich dem Cursor, und die Fokuseinstellung der einzelnen Zooms ist gesperrt.
- **Layout ändern** (`C`)

Zieh an den Rändern eines Bereichs, um die Größe zu ändern, oder zieh den Block, um ihn zu verschieben. Bereiche rasten am Abspielkopf, an den Rändern anderer Bereiche sowie an Anfang und Ende der Zeitleiste ein. `Ctrl/Cmd + C` / `Ctrl/Cmd + V` überträgt die Attribute eines ausgewählten Bereichs auf einen anderen Bereich derselben Art.

**Die Wellenform lesen.** Sind beide Kurven sichtbar, siehst du oben die aufgenommene oder erzeugte Stimme, unten den Systemton und zusätzliche Spuren. Punkte kennzeichnen Text, der noch eine Stimme braucht. Verschiebst du einen eingefügten Clip, folgen Text, Stimme und Bild gemeinsam.

### Zoombereiche {#zoom-regions}

Klicke auf einen Zoom-Block, um seinen Inspektor zu öffnen:
- **Zoom level**: vier Voreinstellungen (1.5× / 1.8× / 2.2× / 3.5×) und ein Feld für jede Stufe von 1× bis 5×.
- **3D camera**: Off, Screen turned left, Screen turned right oder 3D Orbit (eine Kamera, die sich mit dem Zoom bewegt und seinem Fokusmodus folgt).
- **Focus Mode**: Manual (die Fokusmarke in der Vorschau ziehen) oder Auto (folgt dem aufgezeichneten Cursor). Fest auf Auto, wenn der Schalter Auto-Focus in der Werkzeugleiste an ist.
- **Reset focus point**: setzt den Fokus im manuellen Modus wieder in die Mitte.

Zoombereiche aus **Auto-enhance → Automatic zooms** öffnen denselben Inspektor. Wie dieser Durchlauf arbeitet und wie er im Vergleich zu den automatischen Zooms anderer Rekorder abschneidet, steht unter [Auto zoom](/features/auto-zoom/).

### Schnittbereiche {#trim-regions}

Stelle den Abspielkopf an den Anfang der Pause, drücke `T` und ziehe die Ränder des Schnitts über die Pause. Höre dir den Übergang an.

[Bearbeitung über das Transkript](./captions.md#transcript-editing)

### Geschwindigkeitsbereiche {#speed-regions}

Wähle einen Geschwindigkeitsbereich und ändere das Tempo. Probiere 2× für Wartezeiten oder 0,5× für schnelle Bewegungen. Prüfe beide Übergänge.

### Layout ändern {#layout-regions}

Drücke an der gewünschten Stelle `C` und wähle das Layout. Zeige Bildschirm und Kamera nebeneinander, blende die Kamera ins Bild ein oder zeige nur Kamera oder Bildschirm. Ziehe an den Rändern, um die Dauer anzupassen.

Prüfe vor der Wahl eines Kameralayouts, ob der Clip eine Kameraspur hat, oder [füge einen Avatar hinzu](./voice-and-avatar.md).

### Effektbereiche {#effect-regions}

Wähle den Effekt auf der Zeitleiste. Verschiebe den Block für einen anderen Startzeitpunkt oder ziehe an den Rändern für die Dauer.

[Eigene Effekte](./effects.md)

### Annotationen {#annotations}

Vier Arten, wählbar in der Zeile **Type** im Inspektor. Beim Umschalten bleiben die Zeitspanne des Bereichs und seine Stelle im Bild erhalten.

Texte, Bilder und Pfeile liegen auf dem Bildrahmen: Zieh sie, wohin du willst, auch über den Abstand. Weder der Abstand noch die Größe der Aufnahme verschieben sie, und ein Formatwechsel behält ihre Form bei. Eine Unschärfe bleibt auf der Aufnahme, über dem, was sie verdeckt.

- **Text**: Inhalt, Größe (24, 32, 48 oder 72, oder jede daneben eingetippte Größe), Hintergrund (Keine / Dunkel / Hell), Textfarbe und eine Einblendanimation (None / Fade / Rise / Pop / Slide Left / Typewriter / Pulse). Der Auswahlrahmen ist der Text selbst: Zieh an einer Ecke, um ihn zu skalieren.
- **Image**: ein JPG, PNG, GIF oder WebP hochladen.
- **Arrow**: acht Richtungen, Strichstärke (1–20) und Farbe.
- **Blur**: eine Maske für den Datenschutz. Gaussian oder Mosaic, Rechteck oder Oval. Zieh und skaliere sie über der Aufnahme wie jede andere Annotation.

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
| Layout ändern | `C` |
| Add Audio | `M` |
| Bearbeitung über das Transkript | `V` |
| Auswahl duplizieren | `Ctrl/Cmd + D` |
| Play / Pause | `Space` |
| Undo | `Ctrl/Cmd + Z` |
| Redo | `Ctrl/Cmd + Shift + Z` (oder `+ Y`) |
| Delete Selected (alt) | `Del` / `⌫` |
| Frame Back / Forward | `←` / `→` |

## Deine Arbeit speichern {#saving-your-work}

Bewahre die `.openscreen`-Datei mit den Quelldateien auf. Das Projekt wird automatisch gespeichert. Exportiere zum Teilen eine Kopie.

Sichere vor größeren Änderungen eine Kopie des Projekts und der Quelldateien.

Wenn du so weit bist, geht es weiter mit [Export](./export.md).
