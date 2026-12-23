---
id: captions
title: Untertitel & Transkript
sidebar_position: 7
description: "Mit Whisper lokal transkribieren, Untertitel korrigieren, Videos schneiden oder einen Satz in OpenScreen einfügen."
keywords:
  - automatische Untertitel
  - Untertitel
  - Whisper-Transkription
  - Offline-Transkription
  - Untertitel übersetzen
  - Transkript bearbeiten
---

import DemoLoop from "@site/src/components/DemoLoop";

# Untertitel & Transkript

Öffne **Transkript**, wenn der Clip in der Zeitleiste liegt. Fehlt der Text, starte die Transkription und lade bei Bedarf ein Whisper-Modell herunter. Danach kannst du offline transkribieren.

## Transkribieren {#transcribing}

Bei separaten Tonspuren transkribiert Whisper nur das Mikrofon. Systemton und hinzugefügte Musik liefern kein Transkript. Prüfe bei importierten Videos den Ton der Quelldatei. Verschiebe `-voice.wav` und `-system.wav` zusammen mit der Aufnahme.

## Bearbeitung über das Transkript {#transcript-editing}

Öffne das Transkript mit Clips auf der Zeitleiste. Du kannst alle Clips unter Windows, macOS und Linux als fortlaufenden Text bearbeiten. Klicke auf ein Wort, um zum passenden Bild zu springen.

- **Untertitel korrigieren.** Ersetze das falsch geschriebene Wort. Bei einer Aufnahme ändern Eingabe und `Backspace` das Skript und erhalten den Originalton. Um auch den Ton zu ändern, [prüfe die Spracherzeugung](./voice-and-avatar.md).
- **Einen Satz aus dem Video schneiden.** Markiere ihn und wähle **Cut video**. Beim Abspielen wird der durchgestrichene Text übersprungen. Über das Bedienelement am Schnitt stellst du die Stelle wieder her.
- **Einen Satz einfügen, ohne den nächsten zu überschreiben.** Klicke mit der rechten Maustaste an die Stelle, wähle **Insert clip** und tippe den Text. Das Bild bleibt für den Satz stehen, die folgenden Clips rücken nach hinten.

Mit `Ctrl+Z` oder `⌘Z` machst du eine Änderung rückgängig. **Restore originals…** setzt Textänderungen, Schnitte, eingefügte Clips und erzeugte Aufnahmen gemeinsam zurück, auch nach erneutem Öffnen. Lies die Bestätigung aufmerksam durch.

<DemoLoop name="edit-by-transcript" />

## Untertitel {#captions}

Untertitel sind eine **Live-Ansicht des Transkripts**, kein erzeugter Text, den du danach pflegen musst. Änderst du das Transkript oder die Untertiteleinstellungen oder verschiebst du Clips auf der Zeitleiste, ziehen die Untertitel im nächsten Frame nach. Es gibt keinen Schritt zum Neuerzeugen und keine veraltete Kopie, die abgeglichen werden müsste.

Klicke im Tab **Transcript** des Inspektors auf **Captions**:

| Abschnitt | Einstellungen |
|---|---|
| **Show captions** | Hauptschalter für Vorschau und Export. |
| **Language** | *Original (transcript)* oder eine der Übersetzungsebenen, die du erzeugt hast. |
| **Text** | Schrift, Größe, Fett, Textfarbe. |
| **Background** | Fläche **None**, **Dark** oder **Light** hinter dem Text, und ihre Deckkraft. |

### Übersetzung {#translation}

Wähle die Zielsprache und klicke auf **Übersetzen**. OpenScreen sendet den Text an deinen [KI-Anbieter](./ai-editing.md). Wähle die Originalsprache, um zum Transkript zurückzukehren.

## Separate Untertiteldateien {#subtitle-files}

Damit Zuschauer Untertitel ein- und ausschalten können, wähle **SRT exportieren** oder **VTT exportieren** in den Untertiteleinstellungen. Blende die Untertitel vor dem Videoexport aus, damit sie nicht doppelt erscheinen. Ein Agent kann mit `exportCaptions` beide Formate speichern.

[Stimme und Avatar](./voice-and-avatar.md) · [Export](./export.md)
