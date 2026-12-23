---
id: media-library
title: Biblioteca multimedia y clips
sidebar_position: 5
description: "Administra fuentes y clips en OpenScreen: importa videos; recorta, encuadra y reordena clips en una línea de tiempo, y define el tamaño de salida."
keywords:
  - biblioteca multimedia
  - clips de video
  - recortar video
  - encuadrar video
  - línea de tiempo
---

# Biblioteca multimedia y clips

Añade tus tomas en **Medios** y elige en la línea de tiempo los tramos que quieres conservar.

## Modo Multimedia {#media-mode}

Importa un vídeo en **Medios**. Si aún no está en la línea de tiempo, arrástralo a la fila de clips. Usa `M` para añadir audio y las [anotaciones de imagen](./editing-timeline.md#annotations) para un logotipo.

[Transcribir](./captions.md#transcribing)

## Clips en la línea de tiempo {#clips-on-the-timeline}

La fila inferior de la línea de tiempo es la tira de clips. Cada clip muestra su propia forma de onda.

**Interpretar la forma de onda.** Cuando aparecen las dos curvas, la superior representa la voz grabada o generada y la inferior, el audio del sistema y las pistas añadidas. Los puntos indican texto pendiente de voz. Al arrastrar un clip insertado se mueven juntos el texto, la voz y la imagen.

- **Arrastra para reordenar.** Las regiones de arriba siguen a su clip: un zoom que colocaste en un clip se queda en ese clip cuando lo mueves.
- **Doble clic** (o el lápiz de un clip) abre **Editar clip**: puntos de entrada y salida con un rango que puedes recorrer, y un rectángulo de recorte con controles arrastrables, campos numéricos X/Y/A/Al y proporciones predefinidas. El recorte de imagen es por clip.
- **Eliminar clip** lo quita de la línea de tiempo; la fuente permanece en la biblioteca multimedia.
- **Suelta una fuente de video en la fila de clips** para añadirla al final de la línea de tiempo y luego arrástrala a su lugar.

Los clips siempre son contiguos: sin huecos ni superposiciones. Al quitar o reordenar uno, la regla se reajusta para cerrar el hueco.

## Tamaño de salida {#output-size}

El control **Formato** del panel **Composición** define la forma del cuadro; **Original** muestra las formas reales de los clips de tu proyecto. Cada clip se ajusta dentro de ese cuadro, así que funciona mezclar en una misma línea de tiempo una grabación de pantalla 16:9 con una captura de teléfono 9:16. Consulta [Exportación](./export.md#resolution) para saber qué resolución se obtiene. **Auto** solo se ofrece mientras todos los clips comparten la misma forma y la misma disposición de cámara: entonces ajusta el cuadro a su alrededor, con el relleno.

## Empezar un proyecto {#starting-a-project}

**Nuevo proyecto** pide un nombre y un punto de partida:

- **Grabación de pantalla**: pasa directamente al [modo Grabar](./recording.md#recording-from-the-editor-rec-mode).
- **Importar contenido**: abre el selector de archivos.

Conserva el archivo `.openscreen` junto a los originales. El proyecto se guarda automáticamente. Exporta una copia para compartirla.

## Gestionar grabaciones {#managing-recordings}

Al eliminar un proyecto también puedes enviar sus grabaciones a la papelera. Solo se ofrecen las grabaciones de OpenScreen que no se usan en otros proyectos. Los vídeos importados se conservan.

**Gestionar grabaciones**, en el menú de OpenScreen, lista todas las tomas de tu carpeta de grabaciones, de la más reciente a la más antigua, con su tamaño y los proyectos que las usan. Marca las que quieras quitar, o usa **Seleccionar sin usar**, y luego **Eliminar**: van a la Papelera del sistema (**Papelera de reciclaje** en Windows) junto con sus archivos de cursor y cámara. Si un proyecto todavía usa una toma seleccionada, la confirmación nombra ese proyecto, que perderá ese contenido. Si la Papelera las rechaza, OpenScreen pregunta antes de eliminarlas definitivamente. Las tomas que usa el proyecto abierto en el editor aparecen en la lista, pero no se pueden eliminar.
