---
id: cli
title: "OpenScreen auf der Befehlszeile"
sidebar_label: CLI
description: "Projekte auflisten, Projektdateien prüfen, Szenen untersuchen und MP4 oder GIF mit openscreen-cli exportieren."
---

# OpenScreen auf der Befehlszeile

Projekte auflisten, Projektdateien prüfen, Szenen untersuchen und MP4 oder GIF mit openscreen-cli exportieren.

## Die CLI ausführen {#running-the-cli}

Die Beispiele setzen voraus, dass die ausführbare Datei im `PATH` liegt. Gib sonst den vollständigen Pfad an. Verwende in PowerShell im Programmordner `.\openscreen-cli.exe`.

- Windows · `openscreen-cli.exe`
- macOS · `/Applications/OpenScreen.app/Contents/MacOS/openscreen-cli`
- Linux (`.deb`) · `/usr/bin/openscreen-cli`

## Native Befehlszeile {#native-cli}

Verwende das mitgelieferte Programm `openscreen-cli` im Projektordner. Wähle einen noch freien Ausgabedateinamen. Der Export rendert die gespeicherten Medien lokal und startet keine Sprach- oder Avatarerzeugung.

### Projektdateien {#project-files}

Ersetze den Beispielpfad durch deinen Projektordner. `info` zeigt Dateiinformationen, `validate` prüft die Struktur. Mit `--json` lässt sich die Ausgabe in Skripten verarbeiten.

```sh
openscreen-cli projects list --projects-dir "/path/to/projects" --json
openscreen-cli info demo.openscreen --json
openscreen-cli validate demo.openscreen --json
```

## Export {#export}

Prüfe mit `scene` die Komposition bei gewünschter Größe und Bildrate. Übernimm die Maße für `export`. Für die MP4-Qualität stehen `balanced` und `high` zur Wahl.

```sh
openscreen-cli scene demo.openscreen --width 1920 --height 1080 --fps 30 --out scene.json
openscreen-cli export demo.openscreen --out demo-01.mp4 --width 1920 --height 1080 --fps 30 --quality high
openscreen-cli export demo.openscreen --out demo-01.gif --fps 15
```

## Displays, CI und Server {#displays-ci-and-servers}

Auf dem Exportrechner müssen Projekt, Medien und Grafiktreiber verfügbar sein. Nimm in der App oder mit den Werkzeugen des Agenten auf. Der folgende MCP-Befehl startet einen lokalen Server mit Lesezugriff.

```sh
openscreen-cli mcp --projects-dir "/path/to/projects"
```

[OpenScreen verbinden](./guides/agent-demo.md#connect-openscreen) · [Separate Untertiteldateien](./captions.md#subtitle-files)
