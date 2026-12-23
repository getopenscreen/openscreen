---
id: product-demo-video
title: Cómo hacer un video de demostración de producto
sidebar_label: Video de demostración
description: "Graba una demo, guía al público con zooms y cambios de disposición, edita la narración, añade subtítulos y exporta el vídeo."
keywords:
  - video de demostración de producto
  - cómo grabar una demo de software
  - video demo con zoom y subtítulos
  - tutorial para grabar la pantalla
  - teleprompter
---

# Cómo hacer un video de demostración de producto

Usemos una aplicación de fotos. Muestra cómo importar una imagen, elegir un color y compartir la paleta. Adapta estos tres pasos a tu producto.

[Demo con un agente](../guides/agent-demo.md)

## Antes de empezar {#before-you-start}

- Instala OpenScreen desde la [página de descarga](/download/). [Instalación](../installation.md) cubre cada plataforma.
- Decide dónde se verá el video. Eso determina la proporción: 16:9 para un sitio web o una página de documentación, 9:16 para un feed vertical, 1:1 para un espacio cuadrado.
- Prepara el producto: una cuenta de demostración, datos de ejemplo, notificaciones desactivadas.

## 1. Escribe el guion en la ventana de notas {#1-write-the-script-in-the-notes-window}

Abre **Notas** en la barra de grabación. Escribe una acción por línea y deja tiempo después de cada clic para ver el resultado.

## 2. Graba la pantalla o una ventana {#2-record-the-screen-or-a-window}

Elige una ventana para mostrar una aplicación o una pantalla para cambiar de aplicación. En macOS usa el selector del sistema cuando aparezca. En Wayland pulsa Grabar y elige qué compartir en el diálogo del escritorio.

Activa el micrófono y revisa su medidor de nivel. Activa el audio del sistema si el producto emite sonido, y la cámara web si quieres aparecer en pantalla.

Los primeros 2,5 segundos mantienen el plano general. Espera ese tiempo antes del primer clic y haz una pausa para mostrar el resultado.

Pulsa **Grabar**. Si activaste la cuenta atrás de tres segundos, espera a que arranque el cronómetro antes de hablar.

Haz una prueba corta. Escucha tu voz, comprueba el encuadre de la cámara y asegúrate de que no aparezcan notas ni notificaciones privadas.

[Grabación](../recording.md)

## 3. Elige la disposición de la cámara web y el fondo {#3-choose-the-webcam-layout-and-background}

Comprueba que el clip tenga pista de cámara o [añade un avatar](../voice-and-avatar.md) antes de elegir una disposición con cámara.

Pulsa `C` en la posición del cabezal y elige una disposición para ese tramo. Muestra pantalla y cámara lado a lado, superpón la cámara al vídeo o deja solo la cámara o la pantalla. Arrastra los bordes para ajustar la duración.

Usa un encuadre horizontal para una web y vertical para el móvil. Un fondo fijo ayuda a seguir el cursor.

## 4. Agrega zooms automáticos {#4-add-automatic-zooms}

Activa el zoom automático en los clics antes de grabar. Si falta un clic, pulsa `Z` en ese instante y coloca el punto de enfoque manualmente.

Luego revísalos. Haz clic en un zoom para definir su nivel (un valor predefinido de 1.5× a 3.5×, o cualquier nivel hasta 5× escrito a mano), su modo de enfoque (Auto sigue al cursor, Manual mantiene un punto fijo) y una cámara 3D opcional. Presiona `Z` para agregar un zoom a mano, y `Ctrl/Cmd+D` para eliminar uno que no quieras.

## 5. Corta desde la transcripción y acelera los tiempos muertos {#5-cut-from-the-transcript-and-speed-up-dead-time}

Abre **Transcripción** con el clip en la línea de tiempo. Si falta el texto, inicia la transcripción y deja que Whisper descargue el modelo si hace falta. Después podrás transcribir sin conexión.

- **Corregir un subtítulo.** Sustituye la palabra mal escrita. En un clip grabado, escribir o pulsar `Backspace` modifica el guion y conserva la toma. Para cambiar lo que se oye, [revisa la generación de voz](../voice-and-avatar.md).
- **Quitar una frase del vídeo.** Selecciónala y elige **Cut video**. La reproducción salta el pasaje tachado. Para recuperarlo, usa el control de restauración del corte.
- **Añadir una frase sin sobrescribir la siguiente.** Haz clic con el botón derecho en la posición deseada, elige **Insert clip** y escribe. La imagen se congela mientras suena la frase y los clips siguientes se desplazan.

[Edición de la transcripción](../captions.md#transcript-editing)

Selecciona una región de velocidad y ajusta el ritmo. Prueba 2× para una espera larga o 0,5× para un gesto rápido. Comprueba ambos extremos.

**Une varias tomas.** Cambia a **Multimedia**, usa **Importar contenido** si una toma todavía no aparece y luego arrastra su tarjeta a la fila de clips. Se coloca al final de la línea de tiempo y luego la arrastras a su lugar. Consulta [Biblioteca multimedia](../media-library.md).

## 6. Desenfoca los datos privados, anota y agrega sonido {#6-blur-private-data-annotate-add-sound}

Presiona `A` para agregar una anotación y luego elige su **Tipo**:

- **Desenfoque**: Gaussiano o Mosaico, rectángulo u óvalo. Colócalo sobre correos electrónicos, claves API o nombres de clientes, extiende su región a todos los fotogramas en que aparecen y luego recorre el video para comprobarlo.
- **Texto**: con una animación opcional (Desvanecimiento, Ascender, Aparecer, Deslizar izquierda, Máquina de escribir o Pulso).
- **Flecha**: ocho direcciones, con grosor del trazo y color ajustables.
- **Imagen**: un JPG, PNG, GIF o WebP, como un logotipo.

Pulsa `M` para abrir el menú de audio y añadir una pista. Ajusta la música mientras escuchas la narración para que se entienda cada palabra.

El panel **Cursor** cambia el estilo del puntero grabado en el paso 2. Todas las herramientas se describen en [Edición y línea de tiempo](../editing-timeline.md).

## 7. Incrusta los subtítulos {#7-burn-in-captions}

En el panel **Transcripción**, haz clic en **Subtítulos** y activa **Mostrar subtítulos**. Se dibujan en vivo a partir de la transcripción, así que los cortes del paso 5 se aplican sin ningún paso extra. Define la fuente, el tamaño, la negrita, el color, la placa de fondo, la posición y de 1 a 12 palabras por línea. Revisa la ubicación en la vista previa después de cualquier cambio de proporción.

Para que el público pueda activar y desactivar los subtítulos, elige **Exportar SRT** o **Exportar VTT** en los ajustes de subtítulos. Ocúltalos antes de exportar el vídeo para evitar que aparezcan dos veces. Un agente puede guardar los mismos formatos con `exportCaptions`.

## 8. Exporta {#8-export}

Empieza con 1080p para una demo. Revisa las dimensiones tras recortar o cambiar la disposición. Elige **Origen** para calcular la resolución a partir de los clips.

**Exporta.** Haz clic en **Exportar** en la barra superior:

- **MP4**: calidad **720p**, **1080p** o **Source**; 24 / 30 / 60 fotogramas por segundo; códec **H.264**.
- **GIF**: 15 / 20 / 25 / 30 fotogramas por segundo, tamaño Small / Medium / Large / Original y un interruptor **Bucle de GIF**.

No hay marca de agua. Para exportar en otra proporción, cambia el formato y vuelve a exportar.

Revisa el archivo exportado. Comprueba el encuadre, el último subtítulo y la transición entre voz grabada y generada. Para automatizarlo usa la [línea de comandos](../cli.md#native-cli).

Conserva el archivo `.openscreen` junto a los originales. El proyecto se guarda automáticamente. Exporta una copia para compartirla.

## Publica el archivo {#publish-the-file}

OpenScreen no aloja tu video, no crea enlaces para compartir ni cuenta reproducciones. Sube el archivo exportado adonde tu audiencia lo vaya a ver.
