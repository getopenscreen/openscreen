---
id: editing-timeline
title: Edición y línea de tiempo
sidebar_position: 6
description: "Ordena clips, interpreta las formas de onda y ajusta zooms, cortes, disposición de cámara, velocidad y anotaciones en OpenScreen."
keywords:
  - editor de video con línea de tiempo
  - regiones de zoom
  - rampas de velocidad
  - anotaciones
  - suavizado del cursor
  - edición multipista
---

# Edición y línea de tiempo

El editor tiene tres modos, que se cambian desde el control segmentado de la barra superior:

| Modo | Para qué sirve |
|---|---|
| **Multimedia** | Los clips de tu proyecto: importar, buscar, revisar transcripciones, arrastrarlos a la línea de tiempo. Consulta [Biblioteca multimedia](./media-library.md). |
| **Editar** | La vista previa, el inspector flotante y la línea de tiempo completa. Aquí es donde realmente se edita el proyecto. |
| **Grabar** | Configuración previa de una nueva grabación: micrófono, cámara, audio del sistema, cursor. Consulta [Grabación](./recording.md#recording-from-the-editor-rec-mode). |

Todo lo que sigue describe el modo **Editar**: una vista previa redimensionable arriba y la línea de tiempo debajo. Arrastra el control que hay entre ambas para cambiar la proporción.

Abre la [transcripción](./captions.md#transcript-editing) para corregir un nombre, cortar una frase o congelar la imagen mientras añades una explicación.

![OpenScreen en Windows con los fondos junto a la vista previa y las pistas de zoom y cámara debajo](/img/guides/studio-en.webp)

## Inspector flotante {#floating-inspector}

| Panel | Qué controla |
|---|---|
| **Composición** | Usa un encuadre horizontal para una web y vertical para el móvil. Un fondo fijo ayuda a seguir el cursor. |
| **Disposición de cámara** | Comprueba que el clip tenga pista de cámara o [añade un avatar](./voice-and-avatar.md) antes de elegir una disposición con cámara. |
| **Audio** | El nivel de salida, que se aplica igual en la vista previa y en la exportación. |
| **Cursor** | Solo tiene sentido en grabaciones hechas en el modo de cursor editable, en Windows, macOS o Linux. Mostrar/ocultar y ocultar automáticamente, el estilo del cursor con su interruptor **Cursor 3D**, los tipos de cursor (cada tipo que muestra el video, dibujado tal como se grabó o como la flecha), controles deslizantes de tamaño (hasta ocho veces el cursor del sistema), suavizado y desenfoque de movimiento, el rebote al clic (Ninguno, Suave, Marcado) e **Impacto del clic**, que empuja la pantalla hacia atrás en cada clic con cualquier cámara. |
| **Transcripción** | La transcripción conjunta de todos los clips, editable: consulta [Edición de la transcripción](./captions.md#transcript-editing). Su botón **Subtítulos** activa los subtítulos, les da estilo y los traduce: consulta [Subtítulos y transcripción](./captions.md#captions). |

Al seleccionar una región en la línea de tiempo (un bloque de zoom, recorte, anotación, velocidad o cámara a pantalla completa), el contenido del panel se reemplaza por un inspector de esa región, que se describe más abajo junto a cada tipo de región.

## Barra de herramientas de la línea de tiempo {#timeline-toolbar}

- **Mejora automática** (ícono de varita): un menú con dos pasadas que se ejecutan una sola vez:
  - **Zooms automáticos**: lee los clics grabados y hace zoom en ellos. Sin red ni modelo. [Zoom automático](/features/auto-zoom/) explica cómo se colocan los zooms.
  - **Cortes inteligentes** (marcado *Con IA*): en su lugar, le encarga el trabajo al agente de IA, que necesita un [proveedor conectado](./ai-editing.md).
- **Velocidad** (`S`): agrega una región de cambio de velocidad en el cabezal de reproducción.
- **Comentario** (`A`): agrega una anotación en el cabezal de reproducción.
- Coloca el cabezal al inicio de la pausa, pulsa `T` y arrastra los bordes del corte hasta cubrirla. Escucha la transición.
- **Agregar zoom** (`Z`): coloca una región de zoom animada en el cabezal de reproducción.
- **Enfoque automático** (mira): interruptor; cuando está activado, todas las regiones de zoom siguen al cursor y el control de enfoque de cada zoom queda bloqueado.
- **Cambiar la disposición** (`C`)

Arrastra los bordes de una región para cambiar su tamaño, o arrastra el bloque para moverlo. Las regiones se ajustan al cabezal de reproducción, a los bordes de otras regiones y al inicio y el final de la línea de tiempo. `Ctrl/Cmd + C` / `Ctrl/Cmd + V` copia los atributos de una región seleccionada en otra región del mismo tipo.

**Interpretar la forma de onda.** Cuando aparecen las dos curvas, la superior representa la voz grabada o generada y la inferior, el audio del sistema y las pistas añadidas. Los puntos indican texto pendiente de voz. Al arrastrar un clip insertado se mueven juntos el texto, la voz y la imagen.

### Regiones de zoom {#zoom-regions}

Haz clic en un bloque de zoom para abrir su inspector:
- **Nivel de zoom**: cuatro niveles predefinidos (1.5× / 1.8× / 2.2× / 3.5×) y un campo para cualquier nivel de 1× a 5×.
- **Cámara 3D**: Desactivada, Pantalla girada a la izquierda, Pantalla girada a la derecha u Órbita 3D (una cámara que se mueve con el zoom y sigue su modo de enfoque).
- **Modo de enfoque**: Manual (arrastra el marcador de enfoque en la vista previa) o Auto (sigue el cursor grabado). Queda fijo en Auto cuando el interruptor de enfoque automático de la barra de herramientas está activado.
- **Restablecer punto de enfoque**: en el modo manual, vuelve a poner el enfoque en el centro.

Las regiones de zoom colocadas con **Mejora automática → Zooms automáticos** abren el mismo inspector. Cómo funciona esa pasada, y cómo se compara con los zooms automáticos de otros grabadores, se explica en [Zoom automático](/features/auto-zoom/).

### Regiones de recorte {#trim-regions}

Coloca el cabezal al inicio de la pausa, pulsa `T` y arrastra los bordes del corte hasta cubrirla. Escucha la transición.

[Edición de la transcripción](./captions.md#transcript-editing)

### Regiones de velocidad {#speed-regions}

Selecciona una región de velocidad y ajusta el ritmo. Prueba 2× para una espera larga o 0,5× para un gesto rápido. Comprueba ambos extremos.

### Cambiar la disposición {#layout-regions}

Pulsa `C` en la posición del cabezal y elige una disposición para ese tramo. Muestra pantalla y cámara lado a lado, superpón la cámara al vídeo o deja solo la cámara o la pantalla. Arrastra los bordes para ajustar la duración.

Comprueba que el clip tenga pista de cámara o [añade un avatar](./voice-and-avatar.md) antes de elegir una disposición con cámara.

### Regiones de efecto {#effect-regions}

Selecciona el efecto en la línea de tiempo. Mueve el bloque para cambiar el inicio o arrastra los bordes para ajustar la duración.

[Efectos personalizados](./effects.md)

### Anotaciones {#annotations}

Cuatro tipos, que se eligen en la fila **Tipo** del inspector. Cambiar de tipo conserva el tramo de la región y su lugar en la imagen.

Los textos, las imágenes y las flechas se colocan sobre el cuadro: arrástralos a donde quieras, también sobre el relleno. Ni el relleno ni el tamaño de la grabación los mueven, y un cambio de formato conserva su forma. Un desenfoque se queda sobre la grabación, encima de lo que oculta.

- **Texto**: contenido, tamaño (24, 32, 48 o 72, o cualquier tamaño escrito al lado), fondo (Ninguna / Oscura / Clara), color del texto y una animación de aparición (Ninguna / Desvanecimiento / Ascender / Aparecer / Deslizar izquierda / Máquina de escribir / Pulso). El recuadro de selección es el propio texto: arrastra una esquina para cambiar su tamaño.
- **Imagen**: sube un JPG, PNG, GIF o WebP.
- **Flecha**: ocho direcciones, grosor del trazo (1–20) y color.
- **Desenfoque**: una máscara de privacidad. Gaussiano o Mosaico, rectángulo u óvalo. Arrástrala y cambia su tamaño sobre la grabación como cualquier otra anotación.

## Estilo del cursor {#cursor-styling}

Si tu grabación tiene datos de cursor editables (captura nativa en el modo de cursor editable, en Windows, macOS o Linux; [Modo de cursor](./recording.md#cursor-mode) indica lo que graba cada plataforma), el panel Cursor te permite ajustar su estilo, tamaño, suavizado, desenfoque de movimiento, rebote al clic e impacto del clic con independencia de la captura original. La trayectoria subyacente del cursor se suaviza de forma determinista, así que lo que ves en la vista previa coincide con la exportación final.

## Atajos de teclado {#keyboard-shortcuts}

El ícono del engranaje de la barra superior abre el cuadro de diálogo de atajos, donde se pueden reasignar los que son configurables.

| Acción | Predeterminado |
|---|---|
| Agregar zoom | `Z` |
| Agregar recorte | `T` |
| Agregar velocidad | `S` |
| Agregar anotación | `A` |
| Cambiar la disposición | `C` |
| Añadir audio | `M` |
| Edición de la transcripción | `V` |
| Duplicar selección | `Ctrl/Cmd + D` |
| Reproducir / Pausar | `Space` |
| Deshacer | `Ctrl/Cmd + Z` |
| Rehacer | `Ctrl/Cmd + Shift + Z` (o `+ Y`) |
| Eliminar seleccionado (alt) | `Del` / `⌫` |
| Fotograma anterior / siguiente | `←` / `→` |

## Guardar tu trabajo {#saving-your-work}

Conserva el archivo `.openscreen` junto a los originales. El proyecto se guarda automáticamente. Exporta una copia para compartirla.

Guarda una copia del proyecto y sus originales antes de realizar cambios importantes.

Cuando estés listo, ve a [Exportación](./export.md).
