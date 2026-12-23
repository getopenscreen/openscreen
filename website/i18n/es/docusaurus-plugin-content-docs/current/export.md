---
id: export
title: Exportar grabaciones de pantalla a MP4 o GIF
sidebar_position: 9
sidebar_label: Exportación
description: "Exporta desde OpenScreen a MP4 (720p, 1080p u origen, H.264) o a GIF animado, y cómo funcionan el render y la codificación en GPU en cada sistema."
keywords:
  - exportar a MP4
  - H.264
  - GIF animado
  - exportar video
  - 1080p
---

# Exportar grabaciones de pantalla a MP4 o GIF

Haz clic en **Exportar** en la barra superior para abrir el cuadro de diálogo de exportación.

## Formatos {#formats}

- **MP4**: calidad **720p**, **1080p** o **Source**; 24 / 30 / 60 fotogramas por segundo; códec **H.264**.
- **GIF**: 15 / 20 / 25 / 30 fotogramas por segundo, tamaño Small / Medium / Large / Original y un interruptor **Bucle de GIF**.

## Resolución {#resolution}

Empieza con 1080p para una demo. Revisa las dimensiones tras recortar o cambiar la disposición. Elige **Origen** para calcular la resolución a partir de los clips.

## Exportar {#exporting}

1. Configura el formato y la calidad, y haz clic en **Exportar**.
2. Elige dónde guardar en el cuadro de diálogo de archivos del sistema.
3. El cuadro de diálogo muestra el progreso real del codificador: fotogramas renderizados sobre el total, más un tiempo estimado, y luego una fase de escritura.
4. Si todo sale bien, **Mostrar en la carpeta** te lleva directamente al archivo.

Revisa el archivo exportado. Comprueba el encuadre, el último subtítulo y la transición entre voz grabada y generada. Para automatizarlo usa la [línea de comandos](./cli.md#native-cli).

## Archivos de subtítulos separados {#subtitle-files}

Para que el público pueda activar y desactivar los subtítulos, elige **Exportar SRT** o **Exportar VTT** en los ajustes de subtítulos. Ocúltalos antes de exportar el vídeo para evitar que aparezcan dos veces. Un agente puede guardar los mismos formatos con `exportCaptions`.

[Subtítulos](./captions.md#captions)

## Cómo se renderiza el MP4 {#how-mp4-is-rendered}

OpenScreen usa la captura nativa y la GPU para la vista previa y el renderizado final. El codificador depende del equipo y de los controladores.

La exportación a MP4 y a GIF funciona en Windows, macOS y Linux. Lo que cambia es la velocidad en Linux: H.264 usa la GPU solo cuando VAAPI y el dispositivo Vulkan lo admiten, y recurre a un codificador por software en caso contrario. La nota [Exportación MP4 en Linux](./installation.md#platform-differences) indica lo que necesita la ruta por GPU.

## Archivo exportado frente a archivo de proyecto {#exported-file-vs-project-file}

Conserva el archivo `.openscreen` junto a los originales. El proyecto se guarda automáticamente. Exporta una copia para compartirla.

[Guardar tu trabajo](./editing-timeline.md#saving-your-work)
