---
id: captions
title: Subtítulos y transcripción
sidebar_position: 7
description: "Transcribe en tu equipo con Whisper, da formato a los subtítulos y edita el audio y el video desde el texto. Descubre la narración, la voz y la sincronización labial en la versión preliminar de OpenScreen 3 para Windows."
keywords:
  - subtítulos automáticos
  - subtitular video
  - transcripción con Whisper
  - transcripción sin conexión
  - traducir subtítulos
  - editar video desde la transcripción
---

# Subtítulos y transcripción

Whisper transcribe la grabación **en tu dispositivo**. Una vez descargado el modelo, la transcripción funciona sin conexión. El texto sirve de base para los subtítulos y te permite editar la grabación.

Los controles de transcripción y subtítulos que se describen a continuación corresponden a OpenScreen 2.5.0. Si estás probando la versión preliminar de OpenScreen 3 para Windows, ve al [nuevo editor de transcripciones](#openscreen-3-on-windows). La traducción, la generación de voz y la sincronización labial son opcionales y pueden usar servicios en línea.

## Transcribir {#transcribing}

Cada clip tiene su propia transcripción. Puedes generarla de dos maneras:

- Desde la vista **Multimedia**: selecciona la tarjeta de un recurso y haz clic en **Regenerar**. Aquí también puedes forzar uno de los 100 idiomas de Whisper en **Regenerar en**, en lugar de dejarlo en detección **Auto**, y aquí se ve el estado de cada recurso (Transcripción pendiente, Transcribiendo, Transcripción lista, Error de transcripción y los demás que se enumeran en [Biblioteca multimedia](./media-library.md#media-mode)).
- Desde el panel **Transcripción** del inspector del editor: **Transcribir ahora** ejecuta el mismo proceso sobre el contenido actual.

El motor whisper.cpp viene incluido en la app; el modelo no. La primera vez se descarga desde huggingface.co (~264 MB, verificado con SHA-256 y escrito de forma atómica para que nunca se use una descarga a medias): es el único momento en que la transcripción necesita red. Después funciona totalmente sin conexión, con un backend que se elige en tiempo de ejecución: Metal en Apple Silicon, Vulkan en Windows y Linux con respaldo en CPU, y CPU en los equipos Mac con Intel.

Los tiempos de cada palabra salen de las marcas de tiempo DTW que el propio Whisper asigna a los tokens, y luego se vuelven a anclar en el audio mismo: cada límite se desplaza hacia atrás, al momento más silencioso justo antes de él. Por eso un corte hecho desde la transcripción cae donde realmente empieza la palabra y no una sílaba más tarde.

## Subtítulos {#captions}

Los subtítulos son una **vista en vivo de la transcripción**, no un texto generado que luego tienes que mantener. Si cambias la transcripción, cambias los ajustes de los subtítulos o mueves clips en la línea de tiempo, los subtítulos se actualizan en el siguiente fotograma: no hay paso de regeneración ni copias desactualizadas que conciliar.

En el panel **Transcripción** del inspector, haz clic en **Subtítulos**:

| Sección | Controles |
|---|---|
| **Mostrar subtítulos** | Interruptor general para la vista previa y la exportación. |
| **Idioma** | *Original (transcripción)* o cualquier capa de traducción que hayas generado. |
| **Texto** | Fuente, tamaño, negrita, color del texto. |
| **Fondo** | Placa **Ninguna**, **Oscura** o **Clara** detrás del texto, y su opacidad. |
| **Posición** | **Abajo** o **Arriba**, con la distancia desde ese borde (0–50 % del cuadro); **Izquierda**, **Centro** o **Derecha**, con la distancia desde ese lado (0–25 %, ninguna para Centro). |
| **Longitud de línea** | Mínimo y máximo de palabras por línea (1–12). Las líneas se llenan dentro de ese rango. |

Todo lo de **Posición** se mide respecto al **cuadro exportado**, no respecto al video que contiene. Los subtítulos se quedan donde los pusiste cuando cambias el relleno, y pueden quedar sobre el área de relleno: pon la distancia vertical en 0 y el texto queda pegado al borde superior o inferior del cuadro. Los subtítulos largos crecen alejándose del borde al que están anclados: uno anclado abajo crece hacia arriba, y uno anclado arriba crece hacia abajo.

El tamaño se expresa en píxeles sobre un cuadro de 1080 píxeles de alto y se escala con la salida real, así que los subtítulos se ven igual en 720p, en 1080p o a la resolución de origen. La vista previa y la exportación comparten el mismo código de diseño: lo que ves es lo que se incrusta. En el editor y en la CLI, los subtítulos solo existen incrustados: ninguno de los dos escribe un archivo `.srt` ni `.vtt` aparte, así que quien vea el archivo no puede desactivarlos. Un agente puede escribir uno con la herramienta `exportCaptions`, sincronizado con el video exportado ([Edición con IA](./ai-editing.md#letting-an-agent-make-the-whole-video)). La [comparativa de subtítulos locales](/features/captions/) menciona grabadores que sí escriben un archivo de subtítulos.

### Traducción {#translation}

Elige un idioma de destino y haz clic en **Traducir**. El menú desplegable incluye quince idiomas de destino: inglés, francés, español, alemán, italiano, portugués, neerlandés, polaco, turco, ruso, árabe, hindi, japonés, coreano y chino.

La traducción pasa por el proveedor de LLM que hayas conectado (consulta [Edición con IA](./ai-editing.md)): es la única función de subtítulos que necesita red. Se guarda **junto a** la transcripción, nunca dentro de ella: el texto original y sus tiempos no se tocan, puedes volver a *Original* en cualquier momento, y eliminar una traducción deja la grabación exactamente como estaba. Volver a traducir después de agregar material solo cuesta el material nuevo, y lo que el modelo no devuelva se queda con las palabras originales en lugar de inventarse.

:::note
Los proyectos creados con el antiguo flujo de "generar subtítulos" guardan el texto de los subtítulos como anotaciones reales, que se dibujarían encima de la capa en vivo. El panel Subtítulos las detecta y ofrece quitarlas; antes pregunta, porque elimina datos.
:::

## Edición de la transcripción {#transcript-editing}

### OpenScreen 3 en Windows {#openscreen-3-on-windows}

Abre **Edit → Transcript**. Junto al video verás el texto de todos los clips. Los números del margen indican los cambios de clip y el tiempo de reproducción. Los puntos representan los silencios. Haz clic en una palabra o en un silencio para ir a ese momento del video. Si duplicaste un clip, puedes editar una copia sin cambiar las demás.

Imagina que olvidaste una frase durante una demostración. Si en un silencio ya se ve el paso correcto en pantalla, haz clic entre los puntos y elige **Overtype** (sobrescribir). El video seguirá avanzando durante la frase. Si necesitas detener la imagen, elige **Insert** (insertar). Se añade un clip que congela el fotograma actual y desplaza el resto de la demostración.

El menú junto al cursor propone **Insert** en un pasaje hablado y **Overtype** en un silencio o una selección. Puedes cambiar de modo antes de escribir o grabar. Las palabras existentes se quedan en su sitio. Si necesitas más tiempo para el texto, usa **Extend** para mantener la imagen fija el tiempo adicional.

| Qué quieres hacer | Cómo hacerlo |
|---|---|
| Corregir un error de transcripción | Selecciona la palabra y escribe la corrección. Deja **Voice** desactivado para conservar el audio. Los subtítulos se actualizan con el texto. |
| Cambiar lo que se oye | Selecciona el pasaje, edítalo y activa **Voice**. Puedes terminar las demás modificaciones antes de generar los medios. |
| Silenciar la voz mientras sigue el video | Selecciona las palabras y pulsa `Backspace` (Retroceso), o usa **Erase voice** en una palabra. El clip conserva su duración incluso con la imagen congelada. |
| Cortar sonido e imagen | Selecciona el pasaje y pulsa `Ctrl+Backspace` o haz clic en las tijeras. La línea de tiempo se acorta. |
| Acortar un silencio | Selecciona solo puntos y pulsa `Backspace`. También puedes pulsar la tecla al final del silencio. |
| Recuperar un pasaje | Pasa el puntero sobre un marcador del margen de tiempos para ver qué restaura. Haz clic para deshacer un corte, recuperar las palabras y el sonido grabados o quitar la voz o la cámara generada. |

#### Grabar en la posición del cursor {#record-in-place}

Elige un punto y haz clic en el micrófono o pulsa `Ctrl+M`. **Insert** congela la imagen y **Overtype** reproduce el video mientras hablas. Observa el medidor de nivel y detén la grabación cuando termines. Entonces empieza la transcripción local. Las palabras aparecen en el editor y puedes escuchar la toma antes de elegir **Keep recording** (conservar la grabación) o **Text only** (solo texto).

#### Añadir voz o cámara {#add-voice-or-camera}

Selecciona las palabras y elige **Voice**, **Camera** o ambas. Para completar los pasajes a los que les faltan medios, usa los controles **Fill in** de la parte inferior. El color violeta indica que se ha solicitado o generado voz. El subrayado azul indica una solicitud de cámara. Si el audio es utilizable, puedes añadir una cámara sin cambiar la voz.

Abre **Generate** para revisar los pasajes, los medios en caché y las nuevas solicitudes. Si falta algo, sigue el enlace a **AI Settings → Voice & Lip-Sync**. Puedes grabar una referencia de diez segundos con tu cámara y micrófono. La sincronización labial usa video existente, así que los movimientos pueden repetirse en un pasaje más largo.

Lee el resumen antes de elegir **Confirm generation**. Las nuevas solicitudes pueden enviar el texto, el sonido y el video seleccionados a fal.ai y consumir créditos. Puedes seguir trabajando en otras partes del editor durante la generación. Usa **Cancel** para detenerla.

Para quitar solo la cámara generada, haz clic en su marcador del margen. Volverás a ver la cámara original si la había. En caso contrario, solo verás la pantalla. Al quitar una voz generada se conserva el texto que escribiste y se recupera el sonido o el silencio anterior.

### OpenScreen 2.5.0 {#openscreen-250}

El panel **Transcripción** muestra la transcripción conjunta de todos los clips de la línea de tiempo. Es una vista de texto en vivo de tu grabación:

- Selecciona una palabra o un rango de palabras y presiona `Backspace`/`Delete` para marcar ese tramo como omitido: se elimina de la reproducción y de la exportación, exactamente como una región de recorte en la línea de tiempo, solo que desde el texto.
- Los tramos omitidos aparecen tachados en rojo. Pasa el mouse sobre uno para restaurarlo.
- Los silencios aparecen marcados dentro del texto y se pueden recortar o restaurar de la misma forma.

Sin subidas ni nube: todo se hace sobre la transcripción que ya está en tu proyecto.
