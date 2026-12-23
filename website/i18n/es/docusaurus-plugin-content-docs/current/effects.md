---
id: effects
title: Efectos personalizados
description: "Pide a un agente de IA un efecto visual que los ajustes no ofrecen. Escribe un shader de GPU que OpenScreen dibuja en la vista previa y en cada exportación."
keywords:
  - efectos de vídeo personalizados
  - efectos shader
  - WGSL
  - efectos de vídeo con IA
  - efectos GPU
---

# Efectos personalizados

Cuando los ajustes no tienen el aspecto que buscas, pídeselo a un agente: una onda en cada clic, una viñeta que respira, un fundido a negro en los últimos segundos. El agente escribe el efecto como un pequeño shader de GPU, y OpenScreen lo dibuja en la vista previa y en cada exportación, MP4 y GIF, en Windows, macOS y Linux.

Los efectos vienen de un agente: el chat integrado o un cliente MCP como Claude Code o Codex (consulta [Edición con IA](./ai-editing.md)). Una vez que el efecto está en el proyecto, lo ajustas tú mismo en el editor.

## Pedir un efecto {#asking-for-an-effect}

Describe el resultado, por ejemplo «Funde a negro toda la imagen durante los dos últimos segundos, incluidos los subtítulos». Revisa los últimos fotogramas en la vista previa.

Un efecto sabe dónde está el cursor y dónde cayó cada clic, dónde están la grabación y la cámara web en el vídeo tras los zooms y la disposición, y en qué momento está. Así, un halo puede seguir al ratón, y una onda puede salir de cada clic, allí donde el zoom lo haya llevado.

## En el editor {#in-the-editor}

Selecciona el efecto en la línea de tiempo. Mueve el bloque para cambiar el inicio o arrastra los bordes para ajustar la duración.

Haz clic en un bloque para abrir su inspector:

- **Un control para cada ajuste** que el agente dio al efecto: un deslizador, un interruptor, un color o un punto.
- **Se aplica a**, dónde se dibuja el efecto:
  - **Imagen**, por defecto: la grabación, la cámara web, el cursor y el fondo, bajo tus anotaciones y subtítulos, que siguen legibles.
  - **Textos**: solo las anotaciones y los subtítulos.
  - **Ambos**: el cuadro entero, texto incluido, para un fundido a negro que también cubra los subtítulos.

## Coste {#cost}

El coste se estima a partir del código, contando cuántas veces lee el efecto la imagen por cada píxel. El mismo código recibe el mismo nivel en todos los ordenadores. Nada se rechaza por su coste: cuanto más pesado es el efecto, más corto es el tramo que le conviene.

| Nivel | Efectos típicos | Conviene para |
|---|---|---|
| **Ligero** | viñeta, etalonaje, onda al hacer clic | todo el vídeo |
| **Medio** | aberración cromática, desenfoque pequeño, glitch | unas decenas de segundos |
| **Pesado** | desenfoque fuerte, bokeh | una transición, un momento destacado |
| **Muy pesado** | raymarching, simulaciones | unos segundos: la exportación sigue siendo exacta pero más lenta, y la vista previa puede ralentizarse en una GPU pequeña |

## Si un efecto no compila {#if-an-effect-doesnt-compile}

El código de un agente se compila antes de aceptar el efecto. El código que falla se rechaza con el error del compilador, y el proyecto no cambia.

## Para autores de agentes {#for-agent-authors}

Comprueba el shader WGSL y estima el coste de cálculo con `checkShaderEffect` sin modificar el proyecto. Añádelo con `addEffect`, consúltalo con `getEffect`, ajústalo con `setEffect` o `setEffectDefinition` y elimínalo con `removeModifier`.

[Conecta OpenScreen](./guides/agent-demo.md#connect-openscreen)
