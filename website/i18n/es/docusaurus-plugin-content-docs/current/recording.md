---
id: recording
title: Grabación de pantalla
sidebar_position: 4
sidebar_label: Grabación
description: "Graba una ventana o toda la pantalla con el HUD de OpenScreen: audio del sistema, micrófono, cámara web, modos de cursor, cuenta regresiva y captura nativa."
keywords:
  - grabar pantalla
  - grabar una ventana
  - grabar audio del sistema
  - grabar cámara web
  - ScreenCaptureKit
  - Windows Graphics Capture
  - PipeWire
---

# Grabación de pantalla

Elige una ventana o una pantalla. Activa el micrófono para narrar y el audio del sistema para que se oiga la aplicación. La cámara es opcional. Graba una toma breve, detén la grabación y reprodúcela en el editor.

## Elegir una fuente {#choosing-a-source}

Elige una ventana para mostrar una aplicación o una pantalla para cambiar de aplicación. En macOS usa el selector del sistema cuando aparezca. En Wayland pulsa Grabar y elige qué compartir en el diálogo del escritorio.

No existe la captura de una región: grabas una pantalla completa o una ventana, y después encuadras la imagen, clip por clip, en el editor.

## Audio {#audio}

- **Audio del sistema**: captura lo que se reproduce en el equipo. Se desactiva cuando empieza la grabación.
- **Micrófono**: graba tu voz. **Ajustes de dispositivos** (el engranaje) elige el dispositivo de entrada y muestra un medidor de nivel en vivo, para que confirmes el micrófono correcto antes de empezar.
- **Cámara web**: te graba como su propia pista, que se compone después en el editor. **Ajustes de dispositivos** elige la cámara y su calidad, con una vista previa.

La compatibilidad con el audio del sistema depende de tu sistema operativo: consulta las [diferencias entre plataformas](./installation.md#platform-differences).

Si hay pistas separadas, Whisper solo transcribe el micrófono. El audio del sistema y la música añadida no generan texto. Si importas un vídeo, escucha el archivo original. Conserva `-voice.wav` y `-system.wav` junto a la grabación si la mueves.

[Subtítulos y transcripción](./captions.md) · [Voz y avatar](./voice-and-avatar.md)

## Modo de cursor {#cursor-mode}

En Windows, macOS y Linux, un interruptor de modo de cursor alterna entre:
- **Cursor editable** (predeterminado): el cursor del sistema queda fuera de los píxeles y su movimiento se graba como datos, así que OpenScreen puede dibujar un cursor cuyo tema, tamaño y animación ajustas en el editor.
- **Cursor del sistema**: graba el cursor del sistema tal cual, sin editar.

Lo que captura el cursor editable depende de la plataforma:
- **Windows**: la forma real del cursor y los clics.
- **macOS**: la forma del cursor y los clics, que necesitan el permiso de Accesibilidad. En este modo, si presionas grabar sin ese permiso, en lugar de empezar se abre la ventana de permisos (consulta la [instalación en macOS](./installation.md#macos)).
- **Linux**: la posición y la forma mediante el portal ScreenCast, más los clics izquierdos cuando tu usuario tiene acceso de lectura al mouse, mediante una regla de udev (recomendada) o el grupo `input` (consulta [Clics del mouse en Wayland](./installation.md#mouse-clicks-on-wayland)).

## Controles de grabación {#recording-controls}

- **Grabar / Detener**: en reposo, su información emergente dice *Iniciar grabación* (*Por favor selecciona una fuente para grabar* si no elegiste ninguna fuente) y, durante la grabación, se muestra un contador `mm:ss` del tiempo transcurrido (se vuelve ámbar si está en pausa).
- **Pausar grabación / Reanudar grabación**: disponibles durante la grabación.
- **Reiniciar grabación**: descarta la toma actual y empieza de cero.
- **Cancelar grabación**: descarta la toma actual sin guardarla.
- **Abrir Studio**: cambia al editor (oculto durante la grabación).

## Cuenta regresiva {#countdown}

Pulsa **Grabar**. Si activaste la cuenta atrás de tres segundos, espera a que arranque el cronómetro antes de hablar.

Activa el zoom automático en los clics antes de grabar. Si falta un clic, pulsa `Z` en ese instante y coloca el punto de enfoque manualmente.

## Otros controles del HUD {#other-hud-controls}

- **Ajustes de dispositivos** (el engranaje): el micrófono y la cámara seleccionados, sin salir del HUD.
- **Abrir notas**: abre una pequeña ventana de notas con texto enriquecido, práctica para tener un guion o una lista de indicaciones mientras grabas. Se guarda localmente entre sesiones. La ventana permanece encima cuando el escritorio lo permite. En Wayland nativo, las notas pueden quedar detrás de otras ventanas porque el protocolo estándar no permite a las ventanas normales solicitar que se mantengan encima. Algunos escritorios ofrecen un ajuste propio, como «Mantener sobre las demás» en KDE. En macOS, las notas no aparecen encima del espacio de pantalla completa de otra aplicación.
- Controles de ventana para ocultar el HUD o salir de la app.

## Grabar desde el editor (modo Grabar) {#recording-from-the-editor-rec-mode}

No tienes que empezar desde el HUD. En el editor, cambia la barra superior a **Grabar** para obtener una página de preparación a tamaño completo en lugar de una píldora:

- **Audio del sistema**, **Micrófono**, **Cámara**: cada uno es una fila que se activa o desactiva; el micrófono y la cámara se despliegan en una lista de dispositivos, y la cámara muestra una vista previa en vivo para que te encuadres antes de empezar.
- **Cursor editable**: activado significa el cursor editable; desactivado, el cursor normal del sistema.

Haz una prueba corta. Escucha tu voz, comprueba el encuadre de la cámara y asegúrate de que no aparezcan notas ni notificaciones privadas.

Cuando detengas la grabación, ve a [Edición y línea de tiempo](./editing-timeline.md) para darle forma, o a [Biblioteca multimedia](./media-library.md) si vas a unir varias tomas.
