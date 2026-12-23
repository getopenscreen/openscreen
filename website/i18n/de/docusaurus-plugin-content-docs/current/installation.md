---
id: installation
title: OpenScreen unter Windows, macOS und Linux installieren
sidebar_label: Installation
sidebar_position: 2
description: "OpenScreen auf Windows x64, einem Mac mit Apple-Chip oder Linux x86-64 installieren und Aufnahmeberechtigungen prüfen."
---

# OpenScreen unter Windows, macOS und Linux installieren

[Lade OpenScreen für dein System herunter](/download/). Sichere vor einem Update deine Projekte und Aufnahmen.

## Systemanforderungen {#system-requirements}

- **Windows x64** · Installer `.exe` oder portables `.zip`
- **macOS mit Apple-Chip** · `.dmg` oder App als `.zip`
- **Linux x86-64** · AppImage, `.deb` oder `.tar.gz`

## macOS {#macos}

Öffne auf einem Mac mit Apple-Chip und macOS 13 oder neuer die `.dmg` und ziehe OpenScreen in den Programme-Ordner. Erlaube bei Bedarf den Zugriff auf Mikrofon und Kamera.

- **macOS 15.2 und neuer:** Du wählst den Bildschirm oder das Fenster in der Systemauswahl von Apple aus, und diese Auswahl ist deine Zustimmung. Die Berechtigung **Bildschirmaufnahme** ist deshalb nicht nötig. Systemaudio fragt eine eigene, engere Berechtigung ab: **Nur Aufnahme von Systemaudio**.
- **macOS 13 bis 15.1:** OpenScreen nutzt seine eigene Quellenauswahl und braucht **Bildschirmaufnahme**, was auch Systemaudio abdeckt. Unter macOS 15.0 und 15.1 fragt macOS außerdem von Zeit zu Zeit, ob OpenScreen ohne die Systemauswahl direkt auf den Bildschirm zugreifen darf: Erlaube den Zugriff.

**Bedienungshilfen** braucht der standardmäßige bearbeitbare Cursor, um Cursorform und Klicks aufzuzeichnen: In diesem Modus öffnet ein Klick auf Aufnahme ohne diese Berechtigung das Berechtigungsfenster, und die Aufnahme startet, sobald du die Berechtigung erteilt und erneut auf Aufnahme geklickt hast.

## Windows {#windows}

Starte die `.exe` oder entpacke die portable `.zip` vollständig, bevor du OpenScreen öffnest. Wähle ein Fenster oder einen Bildschirm. Bleibt der Pegel bei null, prüfe, ob Windows Desktop-Apps den Mikrofonzugriff erlaubt.

## Linux {#linux}

Öffne die `.deb` mit der Paketverwaltung, mache das AppImage ausführbar oder entpacke die `.tar.gz` und starte das enthaltene Programm. Unter Wayland müssen PipeWire und das Freigabeportal deiner Desktopumgebung laufen.

### Mausklicks unter Wayland {#mouse-clicks-on-wayland}

Wayland bietet kein Portal für Eingabeereignisse. OpenScreen liest das Drücken der linken Maustaste deshalb direkt über die evdev-Schnittstelle des Kernels (`/dev/input/event*`). Standardmäßig sind diese Gerätedateien `root:input` vorbehalten. Eine Aufnahme kann einen Klick deshalb nur dann von einer normalen Cursorbewegung unterscheiden, wenn dein Benutzer sie lesen darf.

Ohne diesen Zugriff geht nichts kaputt: Die Aufnahme funktioniert genau wie vorher, und jede Cursorposition wird einfach als Bewegung aufgezeichnet.

Der Umfang ist bewusst eng: Die Klickerfassung nutzt nur das Drücken der linken Maustaste (`BTN_LEFT`) und ignoriert alle anderen Ereignisse, Tastatureingaben werden also nie aufgezeichnet. Um das Auslesen auch dort ganz abzuschalten, wo die Berechtigung besteht, setze `OPENSCREEN_DISABLE_CLICK_CAPTURE=1` in der Umgebung, aus der OpenScreen gestartet wird.

#### Empfohlen: udev-Regel (minimale Rechte) {#recommended-udev-rule-least-privilege}

Auf Systemen, auf denen systemd-logind den lokalen Arbeitsplatz (Seat) verwaltet, ist es sicherer, diesem Seat Zugriff (`TAG+="uaccess"`) ausschließlich auf Zeigegeräte (Mäuse und Touchpads) zu geben und Tastaturen ausdrücklich auszuschließen. Das setzt die `uaccess`-Unterstützung von udev voraus. Zugriff hat dann nur der gerade angemeldete, aktive Benutzer des Seats, und deine Tastatur bleibt außen vor:

1. Lege die udev-Regeldatei `/etc/udev/rules.d/70-openscreen-mouse.rules` an (das Präfix `70-` ist wichtig, damit sie vor den Seat-Regeln von systemd läuft):

```bash
sudo tee /etc/udev/rules.d/70-openscreen-mouse.rules << 'EOF'
KERNEL=="event*", SUBSYSTEM=="input", ENV{ID_INPUT_MOUSE}=="1", ENV{ID_INPUT_KEYBOARD}!="1", TAG+="uaccess"
KERNEL=="event*", SUBSYSTEM=="input", ENV{ID_INPUT_TOUCHPAD}=="1", ENV{ID_INPUT_KEYBOARD}!="1", TAG+="uaccess"
EOF
```

2. Lade die Regeln neu und wende sie an:

```bash
sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=input
```

Ob dein Benutzer Zugriff auf die evdev-Gerätedateien der Maus hat (zum Beispiel `user:<dein-benutzername>:rw-`), prüfst du mit:

```bash
getfacl /dev/input/event*
```

## Unterschiede zwischen den Plattformen {#platform-differences}

OpenScreen nutzt die native Bildschirmaufnahme und rendert Vorschau und Export auf der GPU. Der Encoder hängt von Hardware und Treibern ab.

| | macOS | Windows | Linux |
|---|---|---|---|
| Aufnahme-Pipeline | ScreenCaptureKit | Windows Graphics Capture | PipeWire |
| Eigener Cursor / Klickeffekte | ✅, Klicks und Cursorform brauchen die Berechtigung „Bedienungshilfen“ | ✅ | ✅ unter Wayland, die Klickerfassung braucht Zugriff auf die evdev-Geräte der Maus ([Details](#mouse-clicks-on-wayland)) |
| Systemaudio | Funktioniert ohne Einrichtung; eigene Berechtigungsabfrage ab macOS 15.2, in älteren Versionen durch „Bildschirmaufnahme“ abgedeckt | Funktioniert ohne Einrichtung | Braucht PipeWire als Soundserver (Standard ab Ubuntu 22.10, Fedora 34) |
| MP4-Export | ✅ | ✅ | ✅, H.264 auf der GPU über VAAPI, wenn der Grafik-Stack es zulässt (siehe Hinweis unten), sonst in Software |
| GIF-Export | ✅ | ✅ | ✅ |

:::note MP4-Export unter Linux
Der GPU-Compositor hinter der Live-Vorschau und dem MP4-Export hat drei Backends (Direct3D 11 unter Windows, Metal unter macOS, wgpu/WGSL unter Linux) und ist in allen drei Builds enthalten. Unter Linux übergibt ein H.264-Export jedes zusammengesetzte Bild ohne CPU-Kopie an `h264_vaapi`, wenn der GPU-Treiber VAAPI bereitstellt *und* das Vulkan-Gerät das Bild als dmabuf weitergeben kann (`VK_KHR_external_memory_fd` und `VK_EXT_external_memory_dma_buf`). Fehlt davon etwas (kein Render-Node, ein Treiber ohne VAAPI, ein Vulkan-Gerät ohne diese Erweiterungen), weicht der Export auf einen Software-Encoder aus und dauert einfach länger; sonst ändert sich nichts.
:::

Weiter: Der [Schnellstart](./quick-start.md) führt dich durch deine erste Aufnahme.
