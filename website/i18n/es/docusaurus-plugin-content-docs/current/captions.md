---
id: captions
title: Subtítulos y transcripción
sidebar_position: 7
description: "Transcribe en local con Whisper, corrige subtítulos, corta vídeo o inserta una frase en OpenScreen."
keywords:
  - subtítulos automáticos
  - subtitular video
  - transcripción con Whisper
  - transcripción sin conexión
  - traducir subtítulos
  - editar video desde la transcripción
---

import DemoLoop from "@site/src/components/DemoLoop";

# Subtítulos y transcripción

Abre **Transcripción** con el clip en la línea de tiempo. Si falta el texto, inicia la transcripción y deja que Whisper descargue el modelo si hace falta. Después podrás transcribir sin conexión.

## Transcribir {#transcribing}

Si hay pistas separadas, Whisper solo transcribe el micrófono. El audio del sistema y la música añadida no generan texto. Si importas un vídeo, escucha el archivo original. Conserva `-voice.wav` y `-system.wav` junto a la grabación si la mueves.

## Edición de la transcripción {#transcript-editing}

Abre la transcripción con clips en la línea de tiempo. Puedes editar todos los clips como un texto continuo en Windows, macOS y Linux. Haz clic en una palabra para ir al fotograma correspondiente.

- **Corregir un subtítulo.** Sustituye la palabra mal escrita. En un clip grabado, escribir o pulsar `Backspace` modifica el guion y conserva la toma. Para cambiar lo que se oye, [revisa la generación de voz](./voice-and-avatar.md).
- **Quitar una frase del vídeo.** Selecciónala y elige **Cut video**. La reproducción salta el pasaje tachado. Para recuperarlo, usa el control de restauración del corte.
- **Añadir una frase sin sobrescribir la siguiente.** Haz clic con el botón derecho en la posición deseada, elige **Insert clip** y escribe. La imagen se congela mientras suena la frase y los clips siguientes se desplazan.

Para deshacer una acción usa `Ctrl+Z` o `⌘Z`. **Restore originals…** restablece a la vez el texto, los cortes, las inserciones y las tomas generadas, incluso si vuelves a abrir el proyecto. Lee el aviso antes de confirmar.

<DemoLoop name="edit-by-transcript" />

## Subtítulos {#captions}

Los subtítulos son una **vista en vivo de la transcripción**, no un texto generado que luego tienes que mantener. Si cambias la transcripción, cambias los ajustes de los subtítulos o mueves clips en la línea de tiempo, los subtítulos se actualizan en el siguiente fotograma: no hay paso de regeneración ni copias desactualizadas que conciliar.

En el panel **Transcripción** del inspector, haz clic en **Subtítulos**:

| Sección | Controles |
|---|---|
| **Mostrar subtítulos** | Interruptor general para la vista previa y la exportación. |
| **Idioma** | *Original (transcripción)* o cualquier capa de traducción que hayas generado. |
| **Texto** | Fuente, tamaño, negrita, color del texto. |
| **Fondo** | Placa **Ninguna**, **Oscura** o **Clara** detrás del texto, y su opacidad. |

### Traducción {#translation}

Elige el idioma de destino y pulsa **Traducir**. OpenScreen envía el texto al [proveedor de IA configurado](./ai-editing.md). Selecciona el idioma original para volver a la transcripción.

## Archivos de subtítulos separados {#subtitle-files}

Para que el público pueda activar y desactivar los subtítulos, elige **Exportar SRT** o **Exportar VTT** en los ajustes de subtítulos. Ocúltalos antes de exportar el vídeo para evitar que aparezcan dos veces. Un agente puede guardar los mismos formatos con `exportCaptions`.

[Voz y avatar](./voice-and-avatar.md) · [Exportación](./export.md)
