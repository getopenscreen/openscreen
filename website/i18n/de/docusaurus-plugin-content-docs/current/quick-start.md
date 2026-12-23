---
id: quick-start
title: So nimmst du deinen Bildschirm mit OpenScreen auf
sidebar_label: Schnellstart
sidebar_position: 3
description: "Deine erste Bildschirmaufnahme mit OpenScreen in sechs Schritten aufnehmen, kürzen und exportieren: vom Aufnahme-HUD bis zur fertigen MP4 oder GIF."
keywords:
  - Bildschirmaufnahme Anleitung
  - Schnellstart
  - Bildschirm aufnehmen
  - Video kürzen
  - MP4 exportieren
---

# So nimmst du deinen Bildschirm mit OpenScreen auf

Dieser Schnellstart führt dich durch Aufnahme, Kürzen und Export deines ersten Videos. Falls du OpenScreen noch nicht installiert hast, lies zuerst [Installation](./installation.md).

## 1. Das Aufnahme-HUD öffnen {#1-open-the-recording-hud}

Nach dem Start zeigt OpenScreen eine kleine schwebende Leiste (das HUD) am unteren Bildschirmrand. Sie bleibt über allen anderen Fenstern und fängt keine Klicks ab, solange du sie nicht benutzt.

![Aufnahmeleiste unter Linux mit ausgeschaltetem Mikrofon, ausgeschalteter Webcam und deaktiviertem Systemton](/img/guides/recording-bar.webp)

## 2. Auswählen, was aufgenommen wird {#2-pick-what-to-record}

Wähle für eine App ein Fenster, für mehrere Apps einen Bildschirm. Nutze unter macOS die Systemauswahl, sobald sie erscheint. Unter Wayland klickst du auf Aufnehmen und wählst die Quelle im Freigabedialog.

## 3. Audio und Webcam einschalten (optional) {#3-turn-on-audio-and-webcam-optional}

- **System audio**: nimmt auf, was auf deinem Rechner abgespielt wird.
- **Microphone**: nimmt deine Stimme auf; das Zahnrad (*Device settings*) wählt das Mikrofon und zeigt seinen Pegel.
- **Webcam**: wird als separate Spur aufgenommen, die du später im Editor platzierst; dasselbe Zahnrad wählt die Kamera.

## 4. Aufnehmen {#4-record}

Klicke auf **Aufnehmen**. Bei aktiviertem Drei-Sekunden-Countdown warte mit dem Sprechen, bis der Timer läuft.

- **Pause / Resume**: pausieren und fortsetzen
- **Restart**: den aktuellen Take verwerfen und neu beginnen
- **Cancel**: verwerfen, ohne zu speichern

Klicke auf **Stop**, wenn du fertig bist.

## 5. Das Studio öffnen {#5-open-the-studio}

Klicke auf **Open Studio** (oder warte, bis es sich nach dem Stoppen von selbst öffnet), um deine Aufnahme in den Editor zu laden.

Mache eine kurze Probeaufnahme. Prüfe Stimme und Kamerabild und achte darauf, dass keine privaten Benachrichtigungen oder Notizen zu sehen sind.

## 6. Kürzen und exportieren {#6-trim-and-export}

Stelle den Abspielkopf an den Anfang der Pause, drücke `T` und ziehe die Ränder des Schnitts über die Pause. Höre dir den Übergang an.

- Klicke in der oberen Leiste auf **Export**, prüfe Format und Qualität und klicke auf **Export**.
- Wenn der Export fertig ist, findest du deine Datei über **Show in folder**.

Bewahre die `.openscreen`-Datei mit den Quelldateien auf. Das Projekt wird automatisch gespeichert. Exportiere zum Teilen eine Kopie.

[Bearbeitung & Zeitleiste](./editing-timeline.md) · [Bearbeitung über das Transkript](./captions.md#transcript-editing) · [Stimme und Avatar](./voice-and-avatar.md) · [Export](./export.md)
