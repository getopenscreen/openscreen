---
id: effects
title: Eigene Effekte
description: "Bitte einen KI-Agenten um einen visuellen Effekt, den die Einstellungen nicht bieten. Er schreibt einen GPU-Shader, den OpenScreen in der Vorschau und in jedem Export zeichnet."
keywords:
  - eigene Videoeffekte
  - Shader-Effekte
  - WGSL
  - KI-Videoeffekte
  - GPU-Effekte
---

# Eigene Effekte

Wenn die Einstellungen den Look nicht haben, den du suchst, bitte einen Agenten darum: eine Welle bei jedem Klick, eine Vignette, die atmet, eine Abblende ins Schwarze in den letzten Sekunden. Der Agent schreibt den Effekt als kleinen GPU-Shader, und OpenScreen zeichnet ihn in der Vorschau und in jedem Export, MP4 wie GIF, unter Windows, macOS und Linux.

Effekte kommen von einem Agenten: dem eingebauten Chat oder einem MCP-Client wie Claude Code oder Codex (siehe [KI-Bearbeitung](./ai-editing.md)). Sobald ein Effekt im Projekt ist, stellst du ihn selbst im Editor ein.

## Einen Effekt anfragen {#asking-for-an-effect}

Beschreibe den gewünschten Effekt, etwa „Blende das gesamte Bild samt Untertiteln in den letzten zwei Sekunden ins Schwarze aus.“ Prüfe das Ende in der Vorschau.

Ein Effekt weiß, wo der Cursor ist und wo jeder Klick gelandet ist, wo die Aufnahme und die Webcam nach Zooms und Layout im Video sitzen, und welcher Zeitpunkt gerade ist. So kann ein Lichthof der Maus folgen, und eine Welle kann von jedem Klick ausgehen, wohin der Zoom ihn auch verschoben hat.

## Im Editor {#in-the-editor}

Wähle den Effekt auf der Zeitleiste. Verschiebe den Block für einen anderen Startzeitpunkt oder ziehe an den Rändern für die Dauer.

Klicke auf einen Block, um seinen Inspektor zu öffnen:

- **Ein Regler für jede Einstellung**, die der Agent dem Effekt gegeben hat: ein Schieberegler, ein Schalter, eine Farbe oder ein Punkt.
- **Gilt für**, also wo der Effekt gezeichnet wird:
  - **Bild**, die Voreinstellung: die Aufnahme, die Webcam, der Cursor und der Hintergrund, unter deinen Annotationen und Untertiteln, die lesbar bleiben.
  - **Texte**: nur die Annotationen und Untertitel.
  - **Beides**: das ganze Bild, Text inklusive, für eine Abblende ins Schwarze, die auch die Untertitel bedeckt.

## Kosten {#cost}

Die Kosten werden aus dem Code geschätzt: Gezählt wird, wie oft der Effekt das Bild pro Pixel liest. Derselbe Code bekommt auf jedem Computer dieselbe Stufe. Nichts wird wegen seiner Kosten abgelehnt: Je schwerer der Effekt, desto kürzer der Abschnitt, der zu ihm passt.

| Stufe | Typische Effekte | Passt für |
|---|---|---|
| **Leicht** | Vignette, Farbkorrektur, Welle beim Klick | das ganze Video |
| **Mittel** | chromatische Aberration, leichte Unschärfe, Glitch | einige Dutzend Sekunden |
| **Schwer** | starke Unschärfe, Bokeh | einen Übergang, einen Höhepunkt |
| **Sehr schwer** | Raymarching, Simulationen | wenige Sekunden: Der Export bleibt exakt, aber langsamer, und die Vorschau kann auf einer kleinen GPU langsamer werden |

## Wenn ein Effekt nicht kompiliert {#if-an-effect-doesnt-compile}

Der Code eines Agenten wird kompiliert, bevor der Effekt angenommen wird. Code, der scheitert, wird mit dem Fehler des Compilers abgelehnt, und das Projekt ändert sich nicht.

## Für Agent-Entwickler {#for-agent-authors}

Prüfe mit `checkShaderEffect` den WGSL-Shader und den Rechenaufwand, ohne das Projekt zu ändern. Füge ihn mit `addEffect` hinzu, lies ihn mit `getEffect` aus, ändere ihn mit `setEffect` oder `setEffectDefinition` und entferne ihn mit `removeModifier`.

[OpenScreen verbinden](./guides/agent-demo.md#connect-openscreen)
