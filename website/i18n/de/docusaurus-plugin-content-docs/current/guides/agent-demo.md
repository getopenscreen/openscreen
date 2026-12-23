---
id: agent-demo
title: Eine Produktdemo mit deinem Agenten erstellen
sidebar_label: Demo mit Agent
description: "Plane in OpenScreen mit deinem Agenten eine Demo, bearbeite den Sprechertext, füge einen Avatar hinzu und exportiere eine MP4-Datei."
---

# Eine Produktdemo mit deinem Agenten erstellen

Wähle eine Aufgabe, die das Publikum nachmachen kann. Im Film auf der Startseite entsteht aus einem Foto eine Farbpalette, die anschließend geteilt wird. Du kannst die [Demo auch selbst aufnehmen](./product-demo-video.md) und gleich mit dem Schnitt beginnen.

## Gib deinem Agenten einen Auftrag {#give-your-agent-a-brief}

> Öffne Nuance im Demo-Arbeitsbereich. Zeige, wie man ein Foto hineinzieht, eine Farbe anpasst und den Freigabelink kopiert. Schreibe ein Drehbuch mit drei Einstellungen und nimm die Schritte auf. Füge meine Stimme und meinen Avatar hinzu. Zoome bei jedem Schritt auf die Stelle, die ich gerade erkläre. Zeige mir vor jeder kostenpflichtigen Generierung, was du senden wirst, und warte auf meine Zustimmung. Speichere das Video lokal als MP4 in 1080p.

## OpenScreen verbinden {#connect-openscreen}

Füge in den MCP-Einstellungen des Agenten das Programm `openscreen-mcp` (unter Windows `openscreen-mcp.exe`) als lokalen stdio-Server hinzu. Ersetze den Beispielpfad durch den absoluten Pfad zu deinem Projektordner. Lass `--allow-edits` für reinen Lesezugriff weg.

```sh
openscreen-mcp --projects-dir "/path/to/projects" --allow-edits
```

Um die App zu bedienen und den Bildschirm aufzunehmen, braucht der Agent eigene Werkzeuge. Er kann auch eine vorhandene Aufnahme importieren. Schließe das Projekt im Editor und lass die Originaldateien an ihrem Speicherort.

Für kostenpflichtige Anfragen liest der eigenständige stdio-Server `FAL_KEY` oder `FAL_API_KEY` aus seiner Startumgebung. Die Desktop-App kann ihren gespeicherten Schlüssel verwenden. Schreibe Schlüssel nie in Prompts oder Werkzeugparameter. Lege nach dem erneuten Verbinden vor der Bearbeitung einen neuen Prüfpunkt an.

## Von der Aufnahme zur MP4-Datei {#from-recording-to-mp4}

1. **Schnitt vorbereiten.** Bitte den Agenten, mit `createProject` ein Projekt anzulegen, mit `createCheckpoint` einen Sicherungspunkt zu setzen und mit `importRecording` die Aufnahme zu importieren. Für gesprochene Inhalte verwendet `transcribeClip` ein lokal installiertes Whisper-Modell.

2. **Skript bearbeiten.** Lies `getNarration` und übergib die erhaltene `revision` als `expectedRevision` an `editNarration`. `write` im Modus `overtype` nutzt die verfügbare Zeit. `insert` hält das Bild an. Teste den ersten Satz mit der aktuellen Projekt-ID und Revision.

    ```json
    {
      "projectId": "demo",
      "expectedRevision": "<revision>",
      "preview": true,
      "edit": {
        "op": "write",
        "mode": "insert",
        "target": {
          "start": 0,
          "end": 0
        },
        "text": "Let's turn a photo into a palette."
      }
    }
    ```

    Entferne `preview` zum Speichern. Lies die aktualisierten Positionen und fordere mit `setMedia` Stimme und Kamera für diese Passage an. Mit `voice: false` und `camera: true` behältst du die vorhandene Stimme.

3. **Avatar auswählen.** Nimm dich von vorn mit feststehender Kamera auf. Gib für diese Anfrage den absoluten Pfad der MP4-Datei in `avatarReference.videoSamplePath` an. Zum Klonen der Stimme kannst du eine WAV-Datei hinzufügen. Verwende Gesichter und Stimmen nur mit Einwilligung der Personen.

4. **Plan prüfen.** Rufe lokal `reviewNarration` auf. Prüfe fehlende Einstellungen, Cache-Treffer, `paid` und die ausgewählten Proben. Übergib `generateNarration` dieselbe Referenz und die letzte `reviewId`. Verwende `allowPaid: true` nur nach ausdrücklicher Zustimmung. Prüfe nach Änderungen an Text oder Dateien erneut. [An fal übermittelte Daten](../voice-and-avatar.md#review).

    Ist `ready` gleich `false`, folge den Hinweisen in `setup` und prüfe erneut. Bei `avatarReference` zeigen `videoUsed` und `voiceSampleUsed`, ob deine Proben ausgewählt wurden.

5. **Ergebnis ansehen.** Führe erst `validateDocument`, dann `exportVideo` aus. Achte auf Pausen und auf das Gesicht zu Beginn jedes Zooms. Wenn du nur das Kamerabild ändern möchtest, behalte die Tonspur. Gib für `outputPath` einen absoluten Pfad zu einer neuen `.mp4`-Datei an. Der Export verwendet nur bereits im Projekt vorhandene Medien.

:::note
Gib absolute lokale Pfade für die MP4-Datei (bis 128 MiB) und optional für eine WAV-Datei in `avatarReference.voiceSamplePath` (bis 16 MiB) an. Beide müssen jeweils 1–60 Sekunden lang sein. Eine geeignete Webcam-Aufnahme hat Vorrang. Die Lippensynchronisation verwendet bis zu acht Sekunden Video je Passage. Bei langen Sätzen können sich Gesten wiederholen.
:::
