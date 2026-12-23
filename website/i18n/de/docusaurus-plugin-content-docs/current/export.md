---
id: export
title: Bildschirmaufnahmen als MP4 oder GIF exportieren
sidebar_position: 9
sidebar_label: Export
description: "Aus OpenScreen als MP4 (720p, 1080p oder Quellauflösung, H.264) oder animiertes GIF exportieren, und wie GPU-Rendering und Encoding je System laufen."
keywords:
  - MP4 exportieren
  - H.264
  - animiertes GIF
  - Video exportieren
  - 1080p
---

# Bildschirmaufnahmen als MP4 oder GIF exportieren

Klicke in der oberen Leiste auf **Export**, um den Exportdialog zu öffnen.

## Formate {#formats}

- **MP4**: Qualität **720p**, **1080p** oder **Source**; Bildrate 24 / 30 / 60 fps; Codec **H.264**.
- **GIF**: Bildrate 15 / 20 / 25 / 30 fps, Größe Small / Medium / Large / Original und ein Schalter **Loop**.

## Auflösung {#resolution}

Beginne bei einer Produktdemo mit 1080p. Prüfe die Ausgabegröße nach einem Zuschnitt oder Layoutwechsel. **Quelle** leitet die Auflösung von den Clips ab.

## Exportieren {#exporting}

1. Stelle Format und Qualität ein und klicke auf **Export**.
2. Wähle im Dateidialog des Systems einen Speicherort.
3. Der Dialog zeigt den echten Fortschritt des Encoders: gerenderte Frames und Gesamtzahl, dazu eine geschätzte Restzeit, danach eine Schreibphase.
4. Bei Erfolg springst du mit **Show in folder** direkt zur Datei.

Prüfe im exportierten Video Bildausschnitt, letzten Untertitel und Übergänge zwischen Aufnahme und synthetischer Stimme. Nutze für Skripte die [Befehlszeile](./cli.md#native-cli).

## Separate Untertiteldateien {#subtitle-files}

Damit Zuschauer Untertitel ein- und ausschalten können, wähle **SRT exportieren** oder **VTT exportieren** in den Untertiteleinstellungen. Blende die Untertitel vor dem Videoexport aus, damit sie nicht doppelt erscheinen. Ein Agent kann mit `exportCaptions` beide Formate speichern.

[Untertitel](./captions.md#captions)

## Wie MP4 gerendert wird {#how-mp4-is-rendered}

OpenScreen nutzt die native Bildschirmaufnahme und rendert Vorschau und Export auf der GPU. Der Encoder hängt von Hardware und Treibern ab.

Export als MP4 und als GIF funktioniert unter Windows, macOS und Linux. Unterschiede gibt es bei der Geschwindigkeit unter Linux: H.264 nutzt die GPU nur, wenn VAAPI und das Vulkan-Gerät es unterstützen, und weicht andernfalls auf einen Software-Encoder aus. Der Hinweis [MP4-Export unter Linux](./installation.md#platform-differences) listet, was der GPU-Pfad braucht.

## Exportierte Datei und Projektdatei {#exported-file-vs-project-file}

Bewahre die `.openscreen`-Datei mit den Quelldateien auf. Das Projekt wird automatisch gespeichert. Exportiere zum Teilen eine Kopie.

[Deine Arbeit speichern](./editing-timeline.md#saving-your-work)
