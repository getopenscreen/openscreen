---
id: recording
title: Bildschirmaufnahme
sidebar_position: 4
sidebar_label: Aufnahme
description: "Mit dem HUD von OpenScreen ein Fenster oder den ganzen Bildschirm aufnehmen: Systemaudio, Mikrofon, Webcam, Cursormodi, Countdown, native Aufnahme je Plattform."
keywords:
  - Bildschirm aufnehmen
  - Fenster aufnehmen
  - Systemaudio aufnehmen
  - Webcam aufnehmen
  - ScreenCaptureKit
  - Windows Graphics Capture
  - PipeWire
---

# Bildschirmaufnahme

Wähle ein Fenster oder einen Bildschirm. Aktiviere das Mikrofon für deinen Kommentar und den Systemton, wenn man die App hören soll. Die Webcam ist optional. Nimm eine kurze Sequenz auf, stoppe die Aufnahme und spiele sie im Editor ab.

## Quelle auswählen {#choosing-a-source}

Wähle für eine App ein Fenster, für mehrere Apps einen Bildschirm. Nutze unter macOS die Systemauswahl, sobald sie erscheint. Unter Wayland klickst du auf Aufnehmen und wählst die Quelle im Freigabedialog.

Eine Bereichsaufnahme gibt es nicht: Du nimmst einen ganzen Bildschirm oder ein Fenster auf und schneidest das Bild danach im Editor zu, Clip für Clip.

## Audio {#audio}

- **System audio**: nimmt auf, was auf dem Rechner abgespielt wird. Deaktiviert, sobald die Aufnahme läuft.
- **Microphone**: nimmt deine Stimme auf. **Device settings** (das Zahnrad) wählt das Eingabegerät und zeigt eine Live-Pegelanzeige. So prüfst du, ob das richtige Mikrofon gewählt ist, bevor es losgeht.
- **Webcam**: nimmt dich als eigene Spur auf, die später im Editor ins Bild gesetzt wird. **Device settings** wählt die Kamera und ihre Qualität, mit einer Vorschau.

Ob Systemaudio unterstützt wird, hängt vom Betriebssystem ab, siehe [Unterschiede zwischen den Plattformen](./installation.md#platform-differences).

Bei separaten Tonspuren transkribiert Whisper nur das Mikrofon. Systemton und hinzugefügte Musik liefern kein Transkript. Prüfe bei importierten Videos den Ton der Quelldatei. Verschiebe `-voice.wav` und `-system.wav` zusammen mit der Aufnahme.

[Untertitel & Transkript](./captions.md) · [Stimme und Avatar](./voice-and-avatar.md)

## Cursormodus {#cursor-mode}

Unter Windows, macOS und Linux wechselt ein Schalter für den Cursormodus zwischen:
- **Use editable cursor** (Standard): Der Systemcursor bleibt aus dem Bild heraus, und seine Bewegung wird als Daten aufgezeichnet. So kann OpenScreen im Editor einen Cursor zeichnen, dessen Theme, Größe und Animation du festlegst.
- **Use system cursor**: nimmt den Systemcursor unverändert auf, so wie er ist.

Was das bearbeitbare Overlay erfasst, hängt von der Plattform ab:
- **Windows**: die echte Cursorform und Klicks.
- **macOS**: Cursorform und Klicks, wofür die Berechtigung „Bedienungshilfen“ nötig ist. Fehlt sie, öffnet ein Klick auf Aufnahme in diesem Modus das Berechtigungsfenster, statt die Aufnahme zu starten (siehe [Installation unter macOS](./installation.md#macos)).
- **Linux**: Position und Form über das ScreenCast-Portal, dazu Linksklicks, wenn dein Benutzer Lesezugriff auf die Maus hat, über eine udev-Regel (empfohlen) oder die Gruppe `input` (siehe [Mausklicks unter Wayland](./installation.md#mouse-clicks-on-wayland)).

## Aufnahmesteuerung {#recording-controls}

- **Record / Stop**: Im Ruhezustand lautet ihr Tooltip *Start recording* (*Choose a screen or window to record*, wenn keine Quelle gewählt ist), und während der Aufnahme läuft ein Timer `mm:ss` (bei pausierter Aufnahme wird er bernsteinfarben).
- **Pause recording** / **Resume recording**: während der Aufnahme verfügbar.
- **Restart recording**: verwirft den aktuellen Take und beginnt neu.
- **Cancel recording**: verwirft den aktuellen Take, ohne zu speichern.
- **Open Studio**: wechselt in den Editor (während der Aufnahme ausgeblendet).

## Countdown {#countdown}

Klicke auf **Aufnehmen**. Bei aktiviertem Drei-Sekunden-Countdown warte mit dem Sprechen, bis der Timer läuft.

Aktiviere vor der Aufnahme den automatischen Zoom bei Klicks. Fehlt ein Klick, drücke an der passenden Stelle `Z` und setze den Fokus selbst.

## Weitere Bedienelemente im HUD {#other-hud-controls}

- **Device settings** (das Zahnrad): das gewählte Mikrofon und die Kamera, ohne das HUD zu verlassen.
- **Notizen öffnen**: öffnet ein kleines Notizfenster mit Textformatierung, praktisch für ein Skript oder einen Ablaufzettel während der Aufnahme. Der Inhalt wird zwischen Sitzungen lokal gespeichert. Das Fenster bleibt im Vordergrund, soweit der Desktop dies unterstützt. Unter nativem Wayland können die Notizen hinter anderen Fenstern liegen, weil das Standardprotokoll normalen Fenstern keine Möglichkeit bietet, dauerhaft im Vordergrund zu bleiben. Manche Desktop-Umgebungen bieten eine eigene Einstellung, etwa „Immer im Vordergrund“ in KDE. Unter macOS erscheinen die Notizen nicht über dem Vollbild-Space einer anderen App.
- Fenster-Bedienelemente, um das HUD auszublenden oder die App zu beenden.

## Aus dem Editor aufnehmen (Modus Aufnahme) {#recording-from-the-editor-rec-mode}

Du musst nicht im HUD anfangen. Stelle im Editor die obere Leiste auf **Aufnahme**, dann bekommst du statt der Leiste eine ganze Seite zur Vorbereitung:

- **Systemton**, **Mikrofon**, **Kamera**: jeweils eine Zeile mit Ein/Aus. Mikrofon und Kamera klappen zu einer Geräteliste auf, und die Kamera zeigt eine Live-Vorschau, damit du dich vor dem Start ins Bild rücken kannst.
- **Bearbeitbarer Cursor**: Eingeschaltet steht für den bearbeitbaren Overlay-Cursor, ausgeschaltet für den einfachen Systemcursor.

Mache eine kurze Probeaufnahme. Prüfe Stimme und Kamerabild und achte darauf, dass keine privaten Benachrichtigungen oder Notizen zu sehen sind.

Wenn die Aufnahme gestoppt ist, geht es unter [Bearbeitung & Zeitleiste](./editing-timeline.md) mit dem Schnitt weiter, oder unter [Mediathek](./media-library.md), wenn du mehrere Takes zusammensetzt.
