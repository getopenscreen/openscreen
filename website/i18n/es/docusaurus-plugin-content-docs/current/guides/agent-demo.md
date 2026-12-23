---
id: agent-demo
title: Crea una demo de producto con tu agente
sidebar_label: Demo con un agente
description: "Prepara el guion, la voz y el avatar con tu agente en OpenScreen y exporta la demo en MP4."
---

# Crea una demo de producto con tu agente

Elige una tarea que el público pueda repetir. En el vídeo de portada, creamos una paleta a partir de una foto y la compartimos. También puedes [grabar la demo tú mismo](./product-demo-video.md) y pasar a la edición.

## Dale instrucciones a tu agente {#give-your-agent-a-brief}

> Abre Nuance en el espacio de demostración. Enseña cómo soltar una foto, ajustar un color y copiar el enlace para compartir. Escribe un guion de tres planos y graba los pasos. Añade mi voz y mi avatar. Acerca la imagen cuando explique cada acción. Antes de generar contenido de pago, muéstrame qué enviarás y espera mi autorización. Guarda un MP4 a 1080p en mi equipo.

## Conecta OpenScreen {#connect-openscreen}

En los ajustes MCP del agente, añade el ejecutable `openscreen-mcp` (`openscreen-mcp.exe` en Windows) como servidor local por stdio. Sustituye la ruta de ejemplo por la ruta absoluta de tu carpeta de proyectos. Omite `--allow-edits` para acceder en modo de solo lectura.

```sh
openscreen-mcp --projects-dir "/path/to/projects" --allow-edits
```

El agente necesita herramientas adicionales para manejar la aplicación y grabar la pantalla. También puede importar una toma existente. Cierra el proyecto en el editor y conserva los originales en su ubicación.

Para las solicitudes de pago, el servidor stdio independiente lee `FAL_KEY` o `FAL_API_KEY` de su entorno de inicio. La aplicación puede usar la clave guardada. No incluyas claves en los mensajes ni en los argumentos de las herramientas. Al volver a conectarte, crea un punto de control nuevo antes de editar.

## De la grabación al MP4 {#from-recording-to-mp4}

1. **Prepara el montaje.** Pide al agente que cree un proyecto con `createProject`, guarde un punto de control con `createCheckpoint` e importe la grabación con `importRecording`. Si hay voz, `transcribeClip` usa un modelo Whisper instalado en tu equipo.

2. **Ajustar el guion.** Lee `getNarration` y pasa la `revision` devuelta a `editNarration` como `expectedRevision`. La operación `write` en modo `overtype` usa el tiempo existente. Usa `insert` para congelar la imagen. Prueba la primera frase con el identificador y la revisión actuales del proyecto.

    ```json
    {
      "projectId": "demo",
      "expectedRevision": "<revision>",
      "preview": true,
      "edit": {
        "op": "write",
        "mode": "insert",
        "target": {
          "start": 0,
          "end": 0
        },
        "text": "Let's turn a photo into a palette."
      }
    }
    ```

    Quita `preview` para guardar. Lee las posiciones actualizadas y solicita la voz y la cámara del pasaje con `setMedia`. Para mantener la voz existente, usa `voice: false` y `camera: true`.

3. **Elige un avatar.** Grábate de frente con la cámara fija. Pasa la ruta absoluta del MP4 en `avatarReference.videoSamplePath` para esta solicitud. Puedes adjuntar un WAV para clonar la voz. Usa solo imágenes y voces que tengas permiso para reproducir.

4. **Revisar el plan.** Ejecuta `reviewNarration` en local. Comprueba los ajustes pendientes, los resultados en caché, `paid` y las muestras elegidas. Pasa la misma referencia y el último `reviewId` a `generateNarration`. Usa `allowPaid: true` solo tras recibir autorización expresa. Si cambia el guion o algún archivo, repite la revisión. [Datos que recibe fal](../voice-and-avatar.md#review).

    Si `ready` es `false`, sigue las indicaciones de `setup` y vuelve a comprobarlo. Si usas `avatarReference`, `videoUsed` y `voiceSampleUsed` indican si se han seleccionado las muestras.

5. **Revisa la demo.** Ejecuta `validateDocument` y luego `exportVideo`. Comprueba las pausas y el rostro al iniciar cada zoom. Si solo falla la cámara, conserva la voz. En `outputPath` indica una ruta absoluta a un archivo `.mp4` nuevo. La exportación solo usa medios ya presentes en el proyecto.

:::note
Indica rutas absolutas locales para el MP4 (hasta 128 MiB) y, si lo necesitas, un WAV en `avatarReference.voiceSamplePath` (hasta 16 MiB). Cada archivo debe durar de 1 a 60 segundos. Una toma de cámara aprovechable tiene prioridad. La sincronización labial usa hasta ocho segundos de vídeo por pasaje. Los gestos pueden repetirse en frases largas.
:::
