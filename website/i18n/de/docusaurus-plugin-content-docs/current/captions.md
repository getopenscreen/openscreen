---
id: captions
title: Untertitel & Transkript
sidebar_position: 7
description: "Transkribiere lokal mit Whisper, gestalte Untertitel und bearbeite Ton und Bild im Text. Lerne die Funktionen für Sprechertext, Stimme und Lippensynchronisation in der Windows-Vorschau von OpenScreen 3 kennen."
keywords:
  - automatische Untertitel
  - Untertitel
  - Whisper-Transkription
  - Offline-Transkription
  - Untertitel übersetzen
  - Transkript bearbeiten
---

# Untertitel & Transkript

Whisper transkribiert deine Aufnahme **auf deinem Gerät**. Sobald du das Modell heruntergeladen hast, funktioniert die Transkription offline. Das Transkript liefert den Text für die Untertitel und ermöglicht es dir, die Aufnahme direkt im Text zu bearbeiten.

Die folgenden Bedienelemente für Transkription und Untertitel beziehen sich auf OpenScreen 2.5.0. Wenn du die Windows-Vorschau von OpenScreen 3 ausprobierst, gehe direkt zum [neuen Transkript-Editor](#openscreen-3-on-windows). Übersetzung, Spracherzeugung und Lippensynchronisation sind optional und können Onlinedienste nutzen.

## Transkribieren {#transcribing}

Jeder Clip hat sein eigenes Transkript. Du startest es auf einem von zwei Wegen:

- Über die Arbeitsfläche **Media**: Wähle eine Asset-Karte aus und klicke auf **Regenerate**. Hier legst du unter **Regenerate as** auch eine der 100 Sprachen von Whisper fest, statt die automatische Erkennung (**Auto**) beizubehalten, und hier steht der Status jedes Assets (Pending transcription, Transcribing, Transcript ready, Transcription failed und die anderen, die unter [Mediathek](./media-library.md#media-mode) aufgeführt sind).
- Über den Tab **Transcript** im Inspektor des Editors: **Transcribe now** führt dieselbe Pipeline für das aktuelle Medium aus.

Die Engine whisper.cpp ist in der App enthalten, das Modell nicht. Der erste Durchlauf lädt es von huggingface.co herunter (ca. 264 MB, per SHA-256 geprüft und atomar geschrieben, sodass ein halber Download nie verwendet werden kann). Das ist der einzige Moment, in dem die Transkription eine Netzwerkverbindung braucht. Danach läuft sie komplett offline, auf einem Backend, das zur Laufzeit gewählt wird: Metal auf Apple Silicon; Vulkan unter Windows und Linux, mit CPU als Fallback; CPU auf Intel-Macs.

Die Zeitmarken der Wörter stammen aus Whispers eigenen DTW-Token-Zeitstempeln und werden dann am Audio selbst neu verankert: Jede Grenze wird auf den leisesten Moment direkt davor zurückgezogen. Deshalb landet ein über das Transkript gesetzter Schnitt dort, wo das Wort tatsächlich beginnt, und nicht eine Silbe zu spät.

## Untertitel {#captions}

Untertitel sind eine **Live-Ansicht des Transkripts**, kein erzeugter Text, den du danach pflegen musst. Änderst du das Transkript oder die Untertiteleinstellungen oder verschiebst du Clips auf der Zeitleiste, ziehen die Untertitel im nächsten Frame nach. Es gibt keinen Schritt zum Neuerzeugen und keine veraltete Kopie, die abgeglichen werden müsste.

Klicke im Tab **Transcript** des Inspektors auf **Captions**:

| Abschnitt | Einstellungen |
|---|---|
| **Show captions** | Hauptschalter für Vorschau und Export. |
| **Language** | *Original (transcript)* oder eine der Übersetzungsebenen, die du erzeugt hast. |
| **Text** | Schrift, Größe, Fett, Textfarbe. |
| **Background** | Fläche **None**, **Dark** oder **Light** hinter dem Text, und ihre Deckkraft. |
| **Position** | **Bottom** oder **Top**, mit dem Abstand von diesem Rand (0–50 % des Bildes); **Left**, **Center** oder **Right**, mit dem Abstand von dieser Seite (0–25 %, keiner bei Center). |
| **Line length** | Mindest- und Höchstzahl an Wörtern pro Zeile (1–12). Die Zeilen werden innerhalb dieses Bereichs gefüllt. |

Alles unter **Position** wird am **exportierten Bild** gemessen, nicht am Video darin. Untertitel bleiben an ihrem Platz, wenn du den Innenabstand änderst, und sie können im Randbereich sitzen: Setzt du den vertikalen Abstand auf 0, liegt der Text bündig am oberen oder unteren Bildrand. Lange Untertitel wachsen von dem Rand weg, an dem sie verankert sind: Ein Untertitel unten wächst nach oben, einer oben nach unten.

Die Größe wird in Pixeln bei einem 1080 Pixel hohen Bild angegeben und skaliert mit der tatsächlichen Ausgabe, sodass Untertitel bei 720p, 1080p oder Quellauflösung gleich aussehen. Vorschau und Export nutzen denselben Layout-Code: Was du siehst, wird eingebrannt. Im Editor und in der CLI ist eingebrannt die einzige Form: Keiner von beiden schreibt eine separate `.srt`- oder `.vtt`-Datei, deshalb kann niemand, der das Video ansieht, die Untertitel ausschalten. Ein Agent kann eine mit dem Werkzeug `exportCaptions` schreiben, getaktet auf das exportierte Video ([KI-Bearbeitung](./ai-editing.md#letting-an-agent-make-the-whole-video)). [Lokale Untertitel im Vergleich](/features/captions/) nennt Rekorder, die eine Untertiteldatei schreiben.

### Übersetzung {#translation}

Wähle eine Zielsprache und klicke auf **Translate**. Die Liste enthält fünfzehn Zielsprachen: Englisch, Französisch, Spanisch, Deutsch, Italienisch, Portugiesisch, Niederländisch, Polnisch, Türkisch, Russisch, Arabisch, Hindi, Japanisch, Koreanisch und Chinesisch.

Die Übersetzung läuft über den LLM-Anbieter, den du verbunden hast (siehe [KI-Bearbeitung](./ai-editing.md)). Sie ist die einzige Untertitelfunktion, die eine Netzwerkverbindung braucht. Gespeichert wird sie **neben** dem Transkript, nie darin: Originaltext und Zeitmarken bleiben unverändert, du kannst jederzeit zurück zu *Original* wechseln, und das Löschen einer Übersetzung lässt die Aufnahme genau so, wie sie war. Übersetzt du nach dem Hinzufügen von Material erneut, kostet das nur das neue Material, und alles, was das Modell nicht zurückgibt, fällt auf die Originalwörter zurück, statt erfunden zu werden.

:::note
Projekte, die mit dem älteren Ablauf „generate captions“ erstellt wurden, enthalten den Untertiteltext als echte Annotationen, die über der Live-Ebene gezeichnet würden. Der Bereich **Captions** erkennt sie und bietet an, sie zu entfernen. Er fragt vorher nach, weil dabei Daten gelöscht werden.
:::

## Bearbeitung über das Transkript {#transcript-editing}

### OpenScreen 3 unter Windows {#openscreen-3-on-windows}

Öffne **Edit → Transcript**. Neben dem Video siehst du den Text aller Clips. Die Zahlen am Rand zeigen Clipwechsel und Wiedergabezeit an. Punkte stehen für Sprechpausen. Klicke auf ein Wort oder in eine Pause, um zur entsprechenden Stelle im Video zu springen. Hast du einen Clip dupliziert, kannst du eine Kopie unabhängig von den anderen bearbeiten.

Angenommen, du hast bei einer Demo einen Satz vergessen. Zeigt der Bildschirm während einer Pause bereits den richtigen Schritt, klicke zwischen die Punkte und wähle **Overtype** (Überschreiben). Das Video läuft während des Satzes weiter. Soll das Bild stehen bleiben, wähle **Insert** (Einfügen). Damit fügst du einen Clip mit dem aktuellen Standbild ein und verschiebst den Rest der Demo nach hinten.

Das Menü am Cursor schlägt im gesprochenen Text **Insert** vor, in einer Pause oder bei einer Auswahl **Overtype**. Du kannst den Modus vor dem Tippen oder Aufnehmen wechseln. Vorhandene Wörter bleiben dabei an ihrem Platz. Brauchst du mehr Zeit für deinen Text, hält **Extend** das Bild entsprechend länger fest.

| Was du vorhast | So geht’s |
|---|---|
| Einen Transkriptionsfehler korrigieren | Markiere das Wort und tippe die Korrektur ein. Lass **Voice** ausgeschaltet, um den Ton zu behalten. Die Untertitel folgen dem Text. |
| Den gesprochenen Text ändern | Markiere die Stelle, bearbeite sie und aktiviere **Voice**. Du kannst alle weiteren Änderungen abschließen, bevor du die Medien erzeugst. |
| Die Sprache bei laufendem Video stummschalten | Markiere die Wörter und drücke `Backspace` (Rücktaste) oder wähle bei einem Wort **Erase voice**. Der Clip behält seine Länge, auch bei einem Standbild. |
| Ton und Bild schneiden | Markiere die Passage und drücke `Ctrl+Backspace` oder klicke auf die Schere. Die Zeitleiste verkürzt sich. |
| Eine Pause kürzen | Markiere nur Punkte und drücke `Backspace`. Du kannst die Taste auch am Ende der Pause drücken. |
| Etwas wiederherstellen | Bewege den Mauszeiger über eine Markierung bei den Zeitangaben, um ihre Funktion zu sehen. Mit einem Klick kannst du einen Schnitt rückgängig machen, aufgenommene Wörter samt Ton wiederherstellen oder eine erzeugte Stimme oder Kameraaufnahme entfernen. |

#### An der Cursorposition aufnehmen {#record-in-place}

Wähle die Stelle und klicke auf das Mikrofon oder drücke `Ctrl+M`. **Insert** hält das Bild fest, mit **Overtype** läuft das Video, während du sprichst. Beobachte die Pegelanzeige und beende die Aufnahme, wenn du fertig bist. Dann beginnt die lokale Transkription. Die Wörter erscheinen im Editor. Du kannst die Aufnahme anhören, bevor du **Keep recording** (Aufnahme behalten) oder **Text only** (nur Text) wählst.

#### Stimme oder Kamerabild hinzufügen {#add-voice-or-camera}

Markiere die Wörter und wähle **Voice**, **Camera** oder beides. Über **Fill in** am unteren Rand ergänzt du fehlende Medien in den betreffenden Passagen. Violette Wörter kennzeichnen eine angeforderte oder bereits erzeugte Stimme. Eine blaue Unterstreichung steht für ein angefordertes Kamerabild. Bei brauchbarem Ton kannst du ein Kamerabild hinzufügen und die Stimme behalten.

Öffne **Generate**, um die Passagen, die Medien im Cache und die neuen Anfragen zu prüfen. Falls etwas fehlt, folge dem Link zu **AI Settings → Voice & Lip-Sync**. Mit Kamera und Mikrofon kannst du eine zehnsekündige Referenz aufnehmen. Die Lippensynchronisation nutzt vorhandenes Videomaterial. Bewegungen können sich deshalb in längeren Passagen wiederholen.

Lies die Zusammenfassung, bevor du **Confirm generation** wählst. Neue Anfragen können den ausgewählten Text sowie Ton und Video an fal.ai senden und Guthaben verbrauchen. Während der Erzeugung kannst du an anderen Stellen im Editor weiterarbeiten. Mit **Cancel** brichst du den Vorgang ab.

Um nur das erzeugte Kamerabild zu entfernen, klicke auf seine Markierung am Rand. Wenn zuvor ein Webcam-Bild vorhanden war, siehst du es wieder, andernfalls nur den Bildschirm. Entfernst du eine erzeugte Stimme, bleibt dein eingegebener Text erhalten und du hörst wieder den ursprünglichen Ton oder die vorherige Stille.

### OpenScreen 2.5.0 {#openscreen-250}

Der Tab **Transcript** zeigt das zusammengeführte Transkript aller Clips auf der Zeitleiste. Er ist eine Live-Textansicht deiner Aufnahme:

- Wähle ein Wort oder mehrere Wörter aus und drücke `Backspace`/`Delete`, um diesen Abschnitt als übersprungen zu markieren. Er fällt aus Wiedergabe und Export heraus, genau wie ein Schnittbereich auf der Zeitleiste, nur eben über den Text gesteuert.
- Übersprungene Abschnitte erscheinen rot durchgestrichen. Fahr mit der Maus über einen davon, um ihn wiederherzustellen.
- Pausen werden direkt im Text markiert und lassen sich genauso schneiden oder wiederherstellen.

Kein Upload, keine Cloud: Das alles arbeitet mit dem Transkript, das schon in deinem Projekt liegt.
