---
id: installation
title: Instalar OpenScreen en Windows, macOS y Linux
sidebar_label: Instalación
sidebar_position: 2
description: "Instala OpenScreen en Windows x64, un Mac con chip de Apple o Linux x86-64 y comprueba los permisos de grabación."
---

# Instalar OpenScreen en Windows, macOS y Linux

[Descarga OpenScreen](/download/) para tu sistema. Si vas a actualizar, guarda antes una copia de tus proyectos y grabaciones.

## Requisitos del sistema {#system-requirements}

- **Windows x64** · Instalador `.exe` o `.zip` portátil
- **macOS con chip de Apple** · `.dmg` o aplicación en `.zip`
- **Linux x86-64** · AppImage, `.deb` o `.tar.gz`

## macOS {#macos}

En un Mac con chip de Apple y macOS 13 o posterior, abre el `.dmg` y arrastra OpenScreen a Aplicaciones. Autoriza el micrófono y la cámara si los vas a usar.

- **macOS 15.2 y posteriores:** eliges la pantalla o la ventana en el selector del sistema de Apple, y esa elección es tu consentimiento, así que no hace falta el permiso **Grabación de pantalla**. El audio del sistema pide su propio permiso, más limitado: **Solo grabación del audio del sistema**.
- **macOS 13 a 15.1:** OpenScreen usa su propio selector de fuente y necesita **Grabación de pantalla**, que también cubre el audio del sistema. En las versiones 15.0 y 15.1, macOS además pregunta de vez en cuando si OpenScreen puede acceder directamente a la pantalla, sin el selector del sistema: permítelo.

**Accesibilidad** es lo que necesita el cursor editable predeterminado para registrar la forma del cursor y los clics: en ese modo, si presionas grabar sin haberlo concedido, se abre la ventana de permisos, y la grabación empieza cuando lo concedes y vuelves a presionar grabar.

## Windows {#windows}

Ejecuta el instalador `.exe` o descomprime el `.zip` portátil completo antes de abrir OpenScreen. Elige una ventana o pantalla. Si el medidor no se mueve, comprueba que Windows permita a las aplicaciones de escritorio usar el micrófono.

## Linux {#linux}

Abre el `.deb` con el gestor de paquetes, da permiso de ejecución a la AppImage o extrae el `.tar.gz` y ejecuta el lanzador incluido. En Wayland, comprueba que PipeWire y el portal para compartir pantalla estén activos.

### Clics del mouse en Wayland {#mouse-clicks-on-wayland}

Wayland no ofrece ningún portal para los eventos de entrada, así que OpenScreen lee las pulsaciones del botón izquierdo directamente de la interfaz evdev del kernel (`/dev/input/event*`). De forma predeterminada, esos nodos de dispositivo están restringidos a `root:input`, por lo que una grabación solo distingue un clic de un movimiento normal del cursor cuando tu usuario tiene acceso de lectura a ellos.

Sin este acceso no se rompe nada: la grabación funciona exactamente igual que antes, y cada muestra del cursor se registra simplemente como un movimiento.

El alcance es deliberadamente limitado: la captura de clics solo usa las pulsaciones del botón izquierdo (`BTN_LEFT`) e ignora cualquier otro evento, así que las pulsaciones de teclas nunca se registran. Para desactivar el lector por completo, incluso donde existe el permiso, define `OPENSCREEN_DISABLE_CLICK_CAPTURE=1` en el entorno desde el que se inicia OpenScreen.

#### Recomendado: regla de udev (mínimo privilegio) {#recommended-udev-rule-least-privilege}

En los sistemas donde systemd-logind gestiona el puesto (seat) del escritorio local, lo más seguro es dar acceso a ese puesto (`TAG+="uaccess"`) solo a los dispositivos señaladores (mouse y touchpads), excluyendo explícitamente los teclados. Esto requiere que udev admita `uaccess`, y así solo el usuario con la sesión activa en el puesto tiene acceso, sin exponer tu teclado:

1. Crea un archivo de reglas de udev en `/etc/udev/rules.d/70-openscreen-mouse.rules` (el prefijo `70-` es importante para que se ejecute antes de las reglas de puesto de systemd):

```bash
sudo tee /etc/udev/rules.d/70-openscreen-mouse.rules << 'EOF'
KERNEL=="event*", SUBSYSTEM=="input", ENV{ID_INPUT_MOUSE}=="1", ENV{ID_INPUT_KEYBOARD}!="1", TAG+="uaccess"
KERNEL=="event*", SUBSYSTEM=="input", ENV{ID_INPUT_TOUCHPAD}=="1", ENV{ID_INPUT_KEYBOARD}!="1", TAG+="uaccess"
EOF
```

2. Recarga y aplica las reglas:

```bash
sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=input
```

Puedes comprobar que tu usuario tiene acceso a los nodos evdev del mouse (por ejemplo, `user:<tu-usuario>:rw-`) con:

```bash
getfacl /dev/input/event*
```

## Diferencias entre plataformas {#platform-differences}

OpenScreen usa la captura nativa y la GPU para la vista previa y el renderizado final. El codificador depende del equipo y de los controladores.

| | macOS | Windows | Linux |
|---|---|---|---|
| Flujo de captura | ScreenCaptureKit | Windows Graphics Capture | PipeWire |
| Cursor personalizado / efectos de clic | ✅ (los clics y la forma del cursor necesitan el permiso de Accesibilidad) | ✅ | ✅ en Wayland (la captura de clics necesita acceso a los dispositivos evdev del mouse, [detalles](#mouse-clicks-on-wayland)) |
| Audio del sistema | Funciona sin configurar nada; su propio aviso de permiso en macOS 15.2+, cubierto por Grabación de pantalla en versiones anteriores | Funciona sin configurar nada | Necesita PipeWire como servidor de sonido (predeterminado en Ubuntu 22.10+, Fedora 34+) |
| Exportación MP4 | ✅ | ✅ | ✅: H.264 en la GPU mediante VAAPI cuando la pila gráfica lo permite (consulta la nota más abajo), por software en caso contrario |
| Exportación GIF | ✅ | ✅ | ✅ |

:::note Exportación MP4 en Linux
El compositor GPU que hay detrás de la vista previa en vivo y de la exportación MP4 tiene tres backends (Direct3D 11 en Windows, Metal en macOS, wgpu/WGSL en Linux) y se incluye en las tres compilaciones. En Linux, una exportación H.264 entrega cada fotograma compuesto a `h264_vaapi` sin copia en la CPU cuando el controlador de la GPU expone VAAPI *y* el dispositivo Vulkan puede entregar el fotograma como dmabuf (`VK_KHR_external_memory_fd` y `VK_EXT_external_memory_dma_buf`). Cuando falta cualquiera de esas cosas (no hay nodo de renderizado, el controlador no tiene VAAPI, el dispositivo Vulkan no tiene esas extensiones), la exportación recurre a un codificador por software y simplemente tarda más; nada más cambia.
:::

Siguiente: [Inicio rápido](./quick-start.md) te guía en tu primera grabación.
