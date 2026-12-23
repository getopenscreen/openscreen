---
id: media-library
title: Mediathek & Clips
sidebar_position: 5
description: "Quellen und Clips in OpenScreen verwalten: Videos importieren, Clips auf einer Zeitleiste kürzen, zuschneiden und umsortieren, Ausgabegröße festlegen."
keywords:
  - Mediathek
  - Videoclips
  - Video kürzen
  - Video zuschneiden
  - Zeitleiste
---

# Mediathek & Clips

Füge deine Aufnahmen unter **Medien** hinzu und wähle in der Zeitleiste die gewünschten Abschnitte aus.

## Media-Modus {#media-mode}

Importiere ein Video unter **Medien**. Fehlt es in der Zeitleiste, ziehe es auf die Clipspur. Nutze `M` für Audio und [Bildanmerkungen](./editing-timeline.md#annotations) für ein Logo.

[Transkribieren](./captions.md#transcribing)

## Clips auf der Zeitleiste {#clips-on-the-timeline}

Die unterste Zeile der Zeitleiste ist die Clipleiste. Jeder Clip zeigt seine eigene Wellenform.

**Die Wellenform lesen.** Sind beide Kurven sichtbar, siehst du oben die aufgenommene oder erzeugte Stimme, unten den Systemton und zusätzliche Spuren. Punkte kennzeichnen Text, der noch eine Stimme braucht. Verschiebst du einen eingefügten Clip, folgen Text, Stimme und Bild gemeinsam.

- **Zum Umsortieren ziehen.** Die Bereiche darüber folgen ihrem Clip: Ein Zoom, den du auf einen Clip gelegt hast, bleibt auf diesem Clip, wenn der Clip verschoben wird.
- **Doppelklick** (oder der Stift auf einem Clip) öffnet **Edit clip**: Start- und Endpunkt mit einem Bereich, den du mit der Maus durchspulen kannst, und ein Zuschnittrechteck mit ziehbaren Anfassern, numerischen Werten X/Y/W/H und Seitenverhältnis-Vorgaben. Der Zuschnitt gilt pro Clip.
- **Delete clip** entfernt ihn von der Zeitleiste; die Quelle bleibt in der Mediathek.
- **Zieh eine Videoquelle auf die Clipzeile**, um sie ans Ende der Zeitleiste anzufügen, und schieb sie dann an ihren Platz.

Clips schließen immer direkt aneinander an: keine Lücken, keine Überlappungen. Wenn du einen entfernst oder verschiebst, rückt der Rest auf dem Zeitlineal nach.

## Ausgabegröße {#output-size}

Die Einstellung **Format** im Tab **Composition** legt die Form des Bildes fest; unter **Original** stehen die tatsächlichen Formen der Clips in deinem Projekt. Jeder Clip wird in dieses Bild eingepasst. Eine Bildschirmaufnahme in 16:9 und eine Handyaufnahme in 9:16 lassen sich deshalb auf einer Zeitleiste mischen. Welche Auflösung dabei herauskommt, steht unter [Export](./export.md#resolution). **Auto** wird nur angeboten, solange alle Clips dieselbe Form und dasselbe Webcam-Layout haben: Dann legt es das Bild mit dem Innenabstand um sie herum.

## Ein Projekt beginnen {#starting-a-project}

**New project** fragt nach einem Namen und einem Ausgangspunkt:

- **Screen recording**: springt direkt in den [Rec-Modus](./recording.md#recording-from-the-editor-rec-mode).
- **Import media**: öffnet die Dateiauswahl.

Bewahre die `.openscreen`-Datei mit den Quelldateien auf. Das Projekt wird automatisch gespeichert. Exportiere zum Teilen eine Kopie.

## Aufnahmen verwalten {#managing-recordings}

Wenn du ein Projekt löschst, kannst du auch seine Aufnahmen in den Papierkorb verschieben. Zur Auswahl stehen nur Aufnahmen von OpenScreen, die kein anderes Projekt nutzt. Importierte Videos bleiben erhalten.

**Aufnahmen verwalten** im OpenScreen-Menü listet alle Aufnahmen in deinem Aufnahmeordner auf, die neueste zuerst, mit ihrer Größe und den Projekten, die sie verwenden. Hake die zu entfernenden an oder nutze **Unbenutzte auswählen**, dann **Löschen**: Sie landen samt Cursor- und Kameradateien im Papierkorb des Systems. Wird eine ausgewählte Aufnahme noch von einem Projekt verwendet, nennt die Rückfrage dieses Projekt, denn ihm fehlen danach diese Medien. Verweigert der Papierkorb das, fragt OpenScreen nach, bevor die Dateien endgültig gelöscht werden. Aufnahmen, die das im Editor geöffnete Projekt verwendet, werden aufgeführt, können aber nicht gelöscht werden.
