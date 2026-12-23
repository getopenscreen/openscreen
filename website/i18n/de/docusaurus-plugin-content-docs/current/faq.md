---
id: faq
title: "OpenScreen-FAQ: Lizenz, Datenschutz und Links"
sidebar_label: FAQ
description: "Lizenz, Offlinebetrieb, unterstützte Systeme, optionale Dienste und Fehlerbehebung in OpenScreen."
keywords:
  - OpenScreen FAQ
  - kostenlos für kommerzielle Nutzung
  - MIT-Lizenz
  - ohne Wasserzeichen
  - Bildschirmrekorder offline
  - OpenScreen Originalprojekt
---

# OpenScreen-FAQ

## Ist OpenScreen für kommerzielle Nutzung kostenlos? {#is-openscreen-free-for-commercial-use}

**Ja.** OpenScreen steht unter der [MIT-Lizenz](https://github.com/getopenscreen/openscreen/blob/main/LICENSE).

- Du darfst es nutzen, kopieren, verändern, weitergeben und verkaufen. Die einzige Bedingung: Copyright- und Lizenzhinweis müssen in Kopien der Software erhalten bleiben.
- Der Lizenztext gilt für die Software. Über die Videos, die du damit machst, sagt er nichts.
- Es gibt kein Konto, keine kostenpflichtige Stufe und keine Premium-Funktion.

## Fügt OpenScreen ein Wasserzeichen hinzu? {#does-openscreen-add-a-watermark}

**Nein.** MP4- und GIF-Exporte haben kein Wasserzeichen, und es gibt keine kostenpflichtige Version, die eines entfernt. Die Formate stehen unter [Export](./export.md).

## Funktioniert OpenScreen offline? {#does-openscreen-work-offline}

Aufnahme, Schnitt und Export funktionieren lokal und ohne Konto. Nach dem Modelldownload läuft Whisper auf deinem Computer. Optionale Onlinedienste für Chat, Übersetzung, Stimme und Lippensynchronisation können Kosten verursachen.

## Welche Daten verlassen meinen Computer? {#data-sharing}

Die optionale Spracherzeugung kann deinen Text und zum Klonen eine Stimmprobe an fal senden. Für die Lippensynchronisation werden Ton und ein Videoausschnitt übertragen. Diese Dienste können kostenpflichtig sein. Prüfe mit deinem Agenten die Anfragen über `reviewNarration`, bevor du die kostenpflichtige Generierung über `generateNarration` freigibst. Mehr dazu im [Leitfaden für Demos mit Agent](./guides/agent-demo.md).

[Stimme und Avatar](./voice-and-avatar.md#review) · [Datenschutzerklärung](/privacy/)

## Warum ist das Transkript leer? {#empty-transcript}

Bei separaten Tonspuren transkribiert Whisper nur das Mikrofon. Systemton und hinzugefügte Musik liefern kein Transkript. Prüfe bei importierten Videos den Ton der Quelldatei. Verschiebe `-voice.wav` und `-system.wav` zusammen mit der Aufnahme.

[Transkribieren](./captions.md#transcribing)

## Wie prüfe ich die Kosten vor der Spracherzeugung? {#check-generation-cost}

Öffne **Generieren…** und prüfe, welche Passagen eine Anfrage benötigen und welche lokale Ergebnisse nutzen. Prüfe vor dem Bestätigen die Preise des Anbieters. Lass dir vom Agenten zuerst das Ergebnis von `reviewNarration` zeigen.

[Stimme und Avatar](./voice-and-avatar.md) · [Demo mit Agent](./guides/agent-demo.md)

## Auf welchen Systemen läuft OpenScreen? {#which-systems-does-openscreen-run-on}

- **Windows x64** · Installer `.exe` oder portables `.zip`
- **macOS mit Apple-Chip** · `.dmg` oder App als `.zip`
- **Linux x86-64** · AppImage, `.deb` oder `.tar.gz`

Unter [Installation](./installation.md) stehen die Schritte für jede Plattform.

## Ist das das ursprüngliche OpenScreen-Projekt? {#is-this-the-original-openscreen-project}

**Es ist seine Fortführung.**

- Siddharth Vaddem hat OpenScreen entwickelt und das [ursprüngliche Repository](https://github.com/siddharthvaddem/openscreen) archiviert.
- Die Entwicklung ist mit seiner Zustimmung nach [getopenscreen/openscreen](https://github.com/getopenscreen/openscreen) umgezogen, unter demselben Namen und derselben MIT-Lizenz.
- Die archivierte README verweist jetzt auf dieses Repository. Etienne Lescot, einer der ursprünglichen Hauptbeitragenden, pflegt es.
- Das archivierte Repository bekommt keine Updates mehr. [Picking up OpenScreen (auf Englisch)](/blog/2026/06/15/picking-up-openscreen/) erklärt die Übergabe.

## Hat OpenScreen etwas mit openscreen.io oder openscreen.net zu tun? {#is-openscreen-related-to-openscreenio-or-openscreennet}

- **openscreen.io:** Nein. Das ist ein anderes Produkt, Open Screen, das sich auf seiner Website als Bildschirmrekorder für macOS vorstellt. OpenScreen steht in keiner Verbindung dazu.
- **openscreen.net:** Das ist keine offizielle OpenScreen-Website.

## Was sind die offiziellen OpenScreen-Links? {#what-are-the-official-openscreen-links}

| Was | Link |
|---|---|
| Website | [getopenscreen.com](https://getopenscreen.com/) |
| Quellcode, Releases und Issues | [github.com/getopenscreen/openscreen](https://github.com/getopenscreen/openscreen) |
| Discord | [getopenscreen.com/discord](https://getopenscreen.com/discord/) |
| Originalprojekt, archiviert und schreibgeschützt | [github.com/siddharthvaddem/openscreen](https://github.com/siddharthvaddem/openscreen) |

Fehlerberichte und Feature-Wünsche gehören in die [GitHub-Issues](https://github.com/getopenscreen/openscreen/issues).

## Was kann OpenScreen nicht? {#what-doesnt-openscreen-do}

- **Gehostetes Teilen.** Keine Freigabelinks, kein Cloudspeicher, keine Team-Arbeitsbereiche, keine Kommentare. Deine Dateien bleiben auf deiner Festplatte. Siehe [OpenScreen als Loom-Alternative](/alternatives/loom/).
- **Livestreaming.** Siehe [OpenScreen vs OBS Studio](/compare/openscreen-vs-obs/).
- **Mobilgeräte.** Keine Mobil-App und keine Aufnahme unter iOS oder Android.

## Wie fange ich an? {#how-do-i-get-started}

1. Hol dir den Installer für dein System von der [Download-Seite](/download/).
2. Folge der [Installation](./installation.md) für deine Plattform.
3. Nimm mit dem [Schnellstart](./quick-start.md) ein erstes Video auf, kürze und exportiere es.
