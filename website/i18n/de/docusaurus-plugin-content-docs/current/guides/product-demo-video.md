---
id: product-demo-video
title: So erstellst du ein Produktdemo-Video
sidebar_label: Produktdemo-Video
description: "Eine Produktdemo aufnehmen, mit Zooms und Layouts durch die App führen, den Kommentar bearbeiten, Untertitel hinzufügen und das Video exportieren."
keywords:
  - Produktdemo-Video
  - Software-Demo aufnehmen
  - Demo-Video mit Zoom und Untertiteln
  - Bildschirmaufnahme Anleitung
  - Teleprompter
---

# So erstellst du ein Produktdemo-Video

Beispiel Foto-App. Zeige, wie man ein Foto importiert, eine Farbe auswählt und die Palette teilt. Übertrage die drei Schritte auf dein Produkt.

[Demo mit Agent](../guides/agent-demo.md)

## Bevor du anfängst {#before-you-start}

- Installiere OpenScreen über die [Download-Seite](/download/). [Installation](../installation.md) beschreibt jede Plattform.
- Überleg dir, wo das Video angesehen wird. Davon hängt das Format ab: 16:9 für eine Website oder Doku-Seite, 9:16 für einen vertikalen Feed, 1:1 für einen quadratischen Platz.
- Bereite das Produkt vor: ein Demo-Konto, Beispieldaten, Benachrichtigungen aus.

## 1. Das Skript im Notizfenster schreiben {#1-write-the-script-in-the-notes-window}

Öffne **Notizen** in der Aufnahmeleiste. Schreibe pro Zeile eine Aktion und lass nach jedem Klick Zeit, das Ergebnis zu sehen.

## 2. Den Bildschirm oder ein Fenster aufnehmen {#2-record-the-screen-or-a-window}

Wähle für eine App ein Fenster, für mehrere Apps einen Bildschirm. Nutze unter macOS die Systemauswahl, sobald sie erscheint. Unter Wayland klickst du auf Aufnehmen und wählst die Quelle im Freigabedialog.

Schalte das Mikrofon ein und prüfe seine Pegelanzeige. Schalte Systemaudio ein, wenn das Produkt Töne macht, und die Webcam, wenn du im Bild sein willst.

Die ersten 2,5 Sekunden bleiben in der Gesamtansicht. Warte vor dem ersten Klick so lange und zeige danach kurz das Ergebnis.

Klicke auf **Aufnehmen**. Bei aktiviertem Drei-Sekunden-Countdown warte mit dem Sprechen, bis der Timer läuft.

Mache eine kurze Probeaufnahme. Prüfe Stimme und Kamerabild und achte darauf, dass keine privaten Benachrichtigungen oder Notizen zu sehen sind.

[Aufnahme](../recording.md)

## 3. Webcam-Layout und Hintergrund wählen {#3-choose-the-webcam-layout-and-background}

Prüfe vor der Wahl eines Kameralayouts, ob der Clip eine Kameraspur hat, oder [füge einen Avatar hinzu](../voice-and-avatar.md).

Drücke an der gewünschten Stelle `C` und wähle das Layout. Zeige Bildschirm und Kamera nebeneinander, blende die Kamera ins Bild ein oder zeige nur Kamera oder Bildschirm. Ziehe an den Rändern, um die Dauer anzupassen.

Wähle für eine Website Querformat und für einen mobilen Feed Hochformat. Vor einem ruhigen Hintergrund ist der Cursor leichter zu verfolgen.

## 4. Automatische Zooms hinzufügen {#4-add-automatic-zooms}

Aktiviere vor der Aufnahme den automatischen Zoom bei Klicks. Fehlt ein Klick, drücke an der passenden Stelle `Z` und setze den Fokus selbst.

Prüfe die Zooms anschließend. Klicke auf einen Zoom, um seine Stufe (eine Voreinstellung von 1.5× bis 3.5× oder jede eingetippte Stufe bis 5×), seinen Fokusmodus (Auto folgt dem Cursor, Manual hält einen festen Punkt) und eine optionale 3D-Kamera einzustellen. Mit `Z` fügst du einen Zoom von Hand hinzu, mit `Ctrl/Cmd+D` löschst du einen, den du nicht willst.

## 5. Über das Transkript schneiden und Leerlauf beschleunigen {#5-cut-from-the-transcript-and-speed-up-dead-time}

Öffne **Transkript**, wenn der Clip in der Zeitleiste liegt. Fehlt der Text, starte die Transkription und lade bei Bedarf ein Whisper-Modell herunter. Danach kannst du offline transkribieren.

- **Untertitel korrigieren.** Ersetze das falsch geschriebene Wort. Bei einer Aufnahme ändern Eingabe und `Backspace` das Skript und erhalten den Originalton. Um auch den Ton zu ändern, [prüfe die Spracherzeugung](../voice-and-avatar.md).
- **Einen Satz aus dem Video schneiden.** Markiere ihn und wähle **Cut video**. Beim Abspielen wird der durchgestrichene Text übersprungen. Über das Bedienelement am Schnitt stellst du die Stelle wieder her.
- **Einen Satz einfügen, ohne den nächsten zu überschreiben.** Klicke mit der rechten Maustaste an die Stelle, wähle **Insert clip** und tippe den Text. Das Bild bleibt für den Satz stehen, die folgenden Clips rücken nach hinten.

[Bearbeitung über das Transkript](../captions.md#transcript-editing)

Wähle einen Geschwindigkeitsbereich und ändere das Tempo. Probiere 2× für Wartezeiten oder 0,5× für schnelle Bewegungen. Prüfe beide Übergänge.

**Mehrere Takes zusammenfügen.** Wechsle zu **Media**, nutze **Import media**, falls ein Take noch nicht aufgeführt ist, und zieh seine Karte dann in die Clipzeile. Sie landet am Ende der Zeitleiste, und du ziehst sie an ihren Platz. Siehe [Mediathek](../media-library.md).

## 6. Private Daten unkenntlich machen, annotieren, Ton hinzufügen {#6-blur-private-data-annotate-add-sound}

Drücke `A`, um eine Annotation hinzuzufügen, und wähle dann ihren **Type**:

- **Blur**: Gaussian oder Mosaic, Rechteck oder Oval. Leg sie über E-Mail-Adressen, API-Schlüssel oder Kundennamen, dehne ihren Bereich über alle Frames aus, in denen sie zu sehen sind, und spule dann zur Kontrolle durch.
- **Text**: mit optionaler Animation (Fade, Rise, Pop, Slide Left, Typewriter oder Pulse).
- **Arrow**: acht Richtungen, einstellbare Strichstärke und Farbe.
- **Image**: ein JPG, PNG, GIF oder WebP, etwa ein Logo.

Öffne mit `M` das Audiomenü und füge eine Spur hinzu. Stelle die Lautstärke der Musik bei laufendem Kommentar so ein, dass jedes Wort verständlich bleibt.

Der Tab **Cursor** gestaltet den Zeiger aus Schritt 2 neu. Alle Werkzeuge stehen unter [Bearbeitung & Zeitleiste](../editing-timeline.md).

## 7. Untertitel einbrennen {#7-burn-in-captions}

Klicke im Tab **Transcript** auf **Captions** und schalte **Show captions** ein. Die Untertitel werden live aus dem Transkript gezeichnet, die Schnitte aus Schritt 5 gelten also ohne zusätzlichen Schritt auch für sie. Stelle Schrift, Größe, Fett, Farbe, Hintergrundfläche, Position und 1 bis 12 Wörter pro Zeile ein. Prüfe die Platzierung in der Vorschau nach jeder Änderung des Formats.

Damit Zuschauer Untertitel ein- und ausschalten können, wähle **SRT exportieren** oder **VTT exportieren** in den Untertiteleinstellungen. Blende die Untertitel vor dem Videoexport aus, damit sie nicht doppelt erscheinen. Ein Agent kann mit `exportCaptions` beide Formate speichern.

## 8. Exportieren {#8-export}

Beginne bei einer Produktdemo mit 1080p. Prüfe die Ausgabegröße nach einem Zuschnitt oder Layoutwechsel. **Quelle** leitet die Auflösung von den Clips ab.

**Exportieren.** Klicke in der oberen Leiste auf **Export**:

- **MP4**: Qualität **720p**, **1080p** oder **Source**; Bildrate 24 / 30 / 60 fps; Codec **H.264**.
- **GIF**: Bildrate 15 / 20 / 25 / 30 fps, Größe Small / Medium / Large / Original und ein Schalter **Loop**.

Es gibt kein Wasserzeichen. Für ein anderes Format änderst du die Einstellung und exportierst erneut.

Prüfe im exportierten Video Bildausschnitt, letzten Untertitel und Übergänge zwischen Aufnahme und synthetischer Stimme. Nutze für Skripte die [Befehlszeile](../cli.md#native-cli).

Bewahre die `.openscreen`-Datei mit den Quelldateien auf. Das Projekt wird automatisch gespeichert. Exportiere zum Teilen eine Kopie.

## Die Datei veröffentlichen {#publish-the-file}

OpenScreen hostet dein Video nicht, erstellt keine Freigabelinks und zählt keine Aufrufe. Lade die exportierte Datei dort hoch, wo dein Publikum sie ansieht.
