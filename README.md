# PixelSwitch 4K

Mesa de mezclas de vídeo por software, al estilo de las Roland, para un PC con Linux
(Wayland), varias salidas HDMI/DisplayPort y capturadoras de cualquier marca.

## English

PixelSwitch 4K is a live video switcher for Linux (Wayland): eight inputs, program and preview, two PiPs with chroma
key, titles, eight aux buses and audio that follows video. It takes capture devices, network cameras, NDI, videos, images
and PDFs, records in MP4 and streams over RTMP or SRT. Free and open source, GPL-3.0.

- **Download:** `.deb` for Ubuntu and `.rpm` for Fedora, in [Releases](https://github.com/jaso69/PixelSwitch-4K/releases/latest).
- **More information and screenshots:** [studioav-os.com/en/pixelswitch](https://studioav-os.com/en/pixelswitch/)
- **Language:** the interface and the manual are in English and Spanish. It follows the system language, and the
  EN/ES button at the top changes it. The rest of this README is in Spanish.

Part of [StudioAV-OS](https://studioav-os.com/en/), a Linux distribution for auditoriums and control rooms. Issues in English are welcome.

## Instalar

```sh
sudo apt install ./dist/pixelswitch_0.18.1_amd64.deb            # Ubuntu 26.04
sudo dnf install ./dist/pixelswitch-0.18.1-1.fc44.x86_64.rpm    # Fedora 44
```

Se abre desde el menú de aplicaciones: «PixelSwitch 4K». Los paquetes se hacen con
`scripts/deb.sh` (en Ubuntu, para esa versión; en otro Linux, para la 26.04, con docker o podman) y `scripts/rpm.sh`
(en cualquier Linux con docker o podman), y quedan en `dist/`.

El manual de uso está dentro del programa, en «Ayuda» o con `F1` (`crates/pixelswitch-ui/src/ayuda.md`).

En Fedora, los vídeos y cámaras H.264/H.265 pueden necesitar los códecs de
[RPM Fusion](https://rpmfusion.org/Configuration).

## Idioma

Español e inglés: el del sistema, o el que se elija con el botón EN/ES de arriba.

## Sonido

En la página «Sonido» hay un canal para cada entrada y dos más (EXT) para micros o una mesa de sonido.

- **VÍDEO:** el canal suena cuando su entrada está en el aire, y se funde con ella. **SIEMPRE** y **NO** no dependen de la imagen.
- Cada canal usa el sonido que viene con su imagen (vídeos, red, NDI) o el de un dispositivo. Las capturadoras
  dan el sonido como un dispositivo aparte: se elige abajo del todo del canal.
- El retardo (hasta 1 s) sirve para cuadrar un micro con una cámara que llega tarde.
- El fundido a negro apaga los canales que siguen al vídeo, no los demás.
- Un doble clic en un fader lo pone a 0 dB. A la salida hay un limitador.

El sonido sale por los dispositivos que se marquen, incluidos los monitores HDMI, y por las salidas NDI. De
fábrica no sale por ninguno. Si se desconecta uno, el canal se queda en silencio y vuelve solo: no se cambia a otro.

## PiP: una imagen dentro de otra

Dos recuadros por encima del programa, cada uno con la entrada que se quiera: el ponente sobre la
presentación, o los dos a medias. En la página «PiP y croma», pestaña «PiP», se elige su entrada y se colocan arrastrándolos sobre el previo, con
tamaño, recorte, borde y fundido. «Previo» los enseña solo ahí, para prepararlos sin que salgan; con su
botón entran en el aire y se quedan aunque cambie el programa.

En «Mesa», «Invertir» cambia el PiP por el programa, con un fundido que dura lo que AUTO: el ponente pasa a
pantalla completa y la presentación al recuadro. Otra vez, y vuelve como estaba. También se puede asignar a una tecla de los mandos.

El sonido de esa entrada, si sigue al vídeo, entra con ella. «Eliminar el PiP» lo deja vacío.

### Croma: quitar el fondo verde o azul

En la pestaña «Croma» de la misma página, «Quitar fondo» busca solo el color de la tela y lo quita; si no acierta, con
«Cuentagotas» se pulsa sobre él. Con «A pantalla completa», la persona queda sobre lo que haya en programa.
Una tela lisa e iluminada por igual ahorra casi todos los ajustes.

## Presets

En «Presets» se guarda la mesa como está, con un nombre: entradas, sonido, PiP, rótulos, logotipo y lo
que hay en programa. Después hay dos maneras de recuperarlo:

- **Cargar todo:** deja la mesa como estaba, de golpe. Para preparar un acto.
- **Solo escena:** cambia programa (con la transición que se guardó), PiP, logotipo y auxiliares, sin tocar entradas,
  sonido ni rótulos. Para el directo; en «Mesa», la pestaña «Presets» tiene un botón para cada uno.

Los monitores, el formato, los envíos por NDI, la grabación y la emisión son del sitio y no van en ellos.
De las imágenes, los vídeos y los PDF se guarda dónde están, no una copia. Caben 50.

## Rótulos y logotipo

En «Rótulos» se prepara la lista de nombres y cargos, a mano o pegándola de golpe (una hoja de
cálculo, un correo, el programa del acto: uno por línea). Después, un clic para cada uno, ahí o en «Mesa».
Si ya hay otro en el aire, uno se va y entra el siguiente. Lo que está en el aire no cambia al tocar la lista.

El logotipo es una imagen, mejor un PNG sin fondo, en la esquina que se elija.

## Imágenes, vídeos y PDF

En «Entradas», «Imagen, vídeo o PDF…» enseña los ficheros con su miniatura, los más recientes primero, y las
memorias USB arriba del todo. Un clic lo pone en la entrada. Son los ficheros del equipo donde corre el
motor, también cuando se maneja desde otro.

Un PDF se ve página a página, a la resolución de la mesa. Se pasan en «Mesa», en la pestaña «PDF», con `Av Pág` y
`Re Pág` (lo que envían los mandos de presentaciones), con el Stream Deck o MIDI, y por el puerto de control:
`{"cmd":"turn_page","by":1}` o `{"cmd":"set_page","input":3,"page":12}`. Sin decir la entrada, el PDF que está en
programa, en un PiP o en previo, por ese orden. Una presentación de PowerPoint vale guardada como PDF, sin animaciones.

## Grabar y emitir

En «Grabar y emitir», las dos cosas con el programa y el sonido general, y a la vez si hace falta.

- **Grabación:** MP4 (H.264 y AAC) en `~/Vídeos/PixelSwitch` o en la carpeta que se elija. Si se va la
  luz se pierden solo los últimos segundos. Con menos de 500 MB libres se cierra sola.
- **Emisión:** RTMP o RTMPS (YouTube, Twitch, Facebook…) y SRT. Si se corta, vuelve a conectar sola.
  La clave se guarda en este equipo, solo legible por su usuario, y no se enseña ni se da por el puerto de control.
- Comprime la tarjeta gráfica si puede (NVIDIA, Intel, AMD) y, si no, el procesador.
- Mientras se graba o se emite no se puede cambiar el formato de la mesa.

## Tarjetas de Blackmagic (DeckLink, UltraStudio)

Necesitan su controlador, **Desktop Video**, que se descarga gratis de la página de soporte de Blackmagic Design y no se
puede incluir aquí. Se instala, se reinicia el equipo y se comprueba con su propio programa que la tarjeta aparece y
tiene el *firmware* al día. La mesa busca las tarjetas al arrancar: después de instalar una hay que apagarla
(`pixelswitch apagar`) y volver a abrirla.

- **Entradas**: salen en «Entradas», en «Capturadora», cada conector de la tarjeta por su lado. La señal se detecta sola
  (tamaño, ritmo, entrelazado, 8 o 10 bits) y viene con su sonido. Las tarjetas antiguas que no detectan la señal solo
  reciben el formato de la mesa.
- **Salidas**: salen en «Salidas y formato», debajo de los monitores. Dan la señal elegida, con el sonido de la mezcla,
  en el formato de la mesa y siempre en progresivo. En 720p, solo a 50, 59,94 y 60.
- Un conector solo puede usarse una vez, y en algunas tarjetas no puede ser entrada y salida al mismo tiempo.

## Mandos: Stream Deck y MIDI

Se enchufan al equipo donde está abierta la interfaz, aunque la mesa sea otro, y siguen funcionando con la ventana
minimizada. Lo que hace cada tecla se ve y se cambia en «Mandos».

- **Stream Deck**: al enchufarlo ya tiene las teclas repartidas según su tamaño, con el nombre de cada entrada y el
  programa en rojo y el previo en verde. «Más» pasa a las siguientes. En el Stream Deck +, las ruedas son el volumen
  general y el de las tres primeras entradas; al pulsarlas, se silencian.
- **MIDI**: se elige lo que tiene que hacer, se pulsa «Aprender» y se toca el botón o el fader. Si tiene luces o faders
  con motor, siguen a la mesa. El Korg nanoKONTROL2 tiene un reparto preparado (sus luces solo hacen caso si en el
  programa de Korg están en modo «External»).

Un fader de volumen no actúa hasta que pasa por el nivel que hay, y la palanca hasta que toca un extremo: así nada da un
salto. Grabar y emitir piden mantener la tecla un segundo.

El permiso para abrir el Stream Deck lo pone el paquete. Si estaba enchufado al instalarlo, hay que desenchufarlo y
volver a enchufarlo. Compilando a mano: `sudo cp empaquetado/60-pixelswitch.rules /etc/udev/rules.d/`. Cualquier otro
programa que lo use tiene que estar cerrado.

## NDI®

Opcional. La librería de NDI es propietaria y no viene con PixelSwitch: cada equipo la
instala aceptando su licencia. Con el [SDK de NDI para Linux](https://ndi.video/for-developers/ndi-sdk/)
descargado y extraído:

```sh
sudo cp -P "NDI SDK for Linux/lib/x86_64-linux-gnu/"libndi.so* /usr/local/lib/ && sudo ldconfig
sudo systemctl enable --now avahi-daemon    # con él se encuentran los equipos en la red
```

También vale dejar el SDK extraído en `~/ndi`, o indicar la carpeta de la librería en
`NDI_RUNTIME_DIR_V6`. Al volver a arrancar la mesa, las fuentes de la red aparecen en
«Entradas» → «NDI®», y en «Salidas y formato» se elige qué se envía. Un cortafuegos tiene que
dejar pasar mDNS (UDP 5353) y los puertos de NDI (del 5960 en adelante).

Sin compresión HX de por medio, cada señal 1080p50 ocupa más de 100 Mb/s: red de cable y de gigabit.
Cada salida NDI lleva también el sonido general.

NDI® es una marca registrada de Vizrt NDI AB. Este proyecto no es de NDI ni está avalado por ellos.

## Compilar y arrancar

```sh
pkexec "$PWD/scripts/instalar-dependencias.sh"   # solo en un equipo nuevo
cargo build --release
./target/release/pixelswitch
```

Un solo programa: abre la interfaz y arranca el motor. La primera vez no ocupa ningún
monitor: se eligen en «Salidas y formato».

El motor va en un proceso aparte, así que un fallo de la interfaz no corta las salidas, y si
el que falla es el motor, se vuelve a arrancar solo mientras la interfaz esté abierta. Al
cerrar la ventana con algo en el aire, pregunta si se deja en marcha o se apaga todo.

| Orden | Para qué |
|---|---|
| `pixelswitch` | Lo normal: interfaz y motor. |
| `pixelswitch --conectar EQUIPO` | Manejar la mesa de otro equipo, con su contraseña. |
| `pixelswitch red abrir` / `red cerrar` | Permitirlo o no en este equipo. |
| `pixelswitch mandos` | Solo los mandos (Stream Deck y MIDI), para una mesa sin interfaz abierta. |
| `pixelswitch apagar` | Apagar la mesa aunque la interfaz esté cerrada. También con el botón derecho en el icono del menú. |
| `pixelswitch motor` | Solo el motor, para equipos dedicados. `--help` enseña sus opciones. |
| `pixelswitch motor --ventana program` | Además, una señal en una ventana, para pruebas. |

El registro del motor queda en `~/.local/state/pixelswitch/motor.log`, y el anterior, a su lado. Cada uno llega a 10 MB
como mucho, y un aviso que se repite se apunta una vez por minuto, con cuántas veces ha sido.

Una salida también se cierra desde su monitor, con `Alt`+`F4`. Si era la última y la interfaz
está cerrada, la mesa se apaga.

**Teclas:** `1`–`8` previo, `Mayús`+`1`–`8` programa, `Espacio` CUT, `Intro` AUTO, `Av Pág`/`Re Pág` páginas de un PDF.
Un clic en una entrada del multiview la pone en previo.
En los cuadros de texto, `Ctrl`+`C`/`X`/`V` o el botón derecho para copiar y pegar.

## Qué hace

- 8 entradas: capturadora o webcam (V4L2), vídeo en bucle, imagen, PDF, red (RTSP, SRT…), NDI, color, barras y movimiento.
- PGM/PVW, CUT, AUTO, palanca, fundido a negro, 5 transiciones, 8 auxiliares con botones para enviar uno u otro, y multiview.
- 2 PiP (una imagen dentro de otra) con recorte, borde, fundido y croma.
- 50 presets, enteros o solo la escena.
- Rótulos con nombre y cargo, y logotipo.
- Sonido estéreo de 10 canales que sigue al vídeo, con faders, vúmetros y retardo.
- Grabación en MP4 y emisión en directo por RTMP y SRT.
- Programa, previo, multiview y auxiliares se pueden enviar por NDI.
- Cada monitor muestra la señal que se elija. Se pueden conectar y desconectar en marcha.
- Una entrada que falla sale en negro con «SIN SEÑAL» y se reintenta sola.
- Todo se guarda en `~/.config/pixelswitch/pixelswitch.json` y vuelve igual al arrancar.

## Control desde otros sistemas

TCP, puerto 7410, una orden JSON por línea; el motor contesta con su estado (`"event":"state"`).

```sh
printf '{"cmd":"preview","input":3}\n{"cmd":"auto"}\n' | nc -q1 127.0.0.1 7410
```

Órdenes: `cut`, `auto`, `ftb`, `program`, `preview`, `transition`, `tbar`, `aux`, `send_aux`, `pip`, `pip_preview`, `swap_pip`, `set_pip`, `remove_pip`, `save_memory`, `load_memory`, `rename_memory`, `delete_memory`, `title`, `title_preview`, `set_titles`, `set_title_style`, `logo`, `logo_preview`, `set_logo`,
`set_input`, `set_page`, `turn_page`, `set_output`, `set_ndi`, `set_audio`, `master`, `set_sound_output`, `meters`, `record`, `stream`, `set_recording`, `set_stream`, `set_format`, `scan`, `browse`, `thumb`, `view`, `language` y `quit` (estas dos, solo desde el propio equipo). Sus campos están en
`crates/pixelswitch-proto/src/lib.rs`. Señales: `program`, `preview`, `multiview`, `input1`…`input8`,
`aux1`…`aux8`, `aux` (el elegido con `send_aux`), `black`.

### Desde otro equipo

De fábrica solo escucha en el propio equipo, que nunca necesita contraseña. Para manejar la mesa desde otro, en
«Salidas y formato» se pone una y se pulsa «Abrir a la red»; en un equipo sin pantalla, `pixelswitch red abrir`
(y `pixelswitch red cerrar`). Solo se cambia desde el equipo de la mesa, y al cambiarla se echa a los conectados.

Si el equipo de la mesa tiene cortafuegos (Fedora lo trae), hay que dejar pasar el puerto:
`sudo firewall-cmd --permanent --add-port=7410/tcp && sudo firewall-cmd --reload`, o `sudo ufw allow 7410/tcp`.

Un sistema de control la dice en la primera línea, y después manda sus órdenes:

```sh
printf '{"cmd":"login","password":"…"}\n{"cmd":"cut"}\n' | nc -q1 192.168.1.20 7410
```

Así la contraseña viaja a la vista. La interfaz no la envía: el motor saluda con `locked` (`salt`, `rounds`, `nonce`) y
se contesta `{"cmd":"login","proof":"…"}`, que se calcula como en `crates/pixelswitch-proto/src/lock.rs`.

La contraseña decide quién entra, pero **lo demás no va cifrado**: quien pueda espiar esa red ve el estado, que incluye
las direcciones de las señales de red con sus contraseñas. Es para la red del montaje, no para una wifi abierta.
Con `pixelswitch motor --escuchar DIRECCIÓN:PUERTO` se fija dónde escucha; desde fuera también pide la contraseña.

## Cómo está hecho

- `pixelswitch-ui`: el programa: interfaz y arranque del motor (`motor.rs`).
- `pixelswitch-ui/src/surface.rs`: los mandos, en su propio hilo. `surface/deck.rs`: Stream Deck. `surface/midi.rs`: MIDI.
  Sin aparato se prueba con `PIXELSWITCH_DECK_PRUEBA=carpeta:5x3`, que deja allí las teclas como imágenes.
- `pixelswitch-motor/src/input.rs`: un hilo por entrada con su *pipeline* de GStreamer; deja el último fotograma.
- `pdf.rs`: las páginas de un PDF, que dibujan los programas de Poppler (`pdfinfo` y `pdftoppm`), fuera del motor.
- `engine.rs`: el bucle, al ritmo exacto de la mesa. Nunca espera a una entrada, a un monitor ni a la interfaz.
- `gpu.rs`, `shader.wgsl`: con `wgpu`; cada entrada pasa al formato de la mesa y después se mezcla.
- `ndi.rs`: fuentes de la red y envío. Recibe y envía el plugin de GStreamer, que carga la librería en marcha.
- `decklink.rs`: tarjetas de Blackmagic, con el plugin de GStreamer. La salida va al ritmo de la tarjeta. `ring.rs`: imágenes que vuelven de la GPU.
- `sound.rs`: la mezcla de sonido, en bloques de 10 ms. `feed.rs`: lo que corrige la diferencia entre los relojes de cada dispositivo.
- `film.rs`: el programa como vídeo, convertido por la GPU. `take.rs`: grabaciones y emisiones, cada una con su codificador.
- `output.rs`: un hilo por monitor. `mixer.rs`: la lógica, sin imagen. `control.rs`: el puerto. `log.rs`: el registro.
- `pixelswitch-hw`: copia de la detección de RPG-Wall (0.1.33). No hay ninguna dependencia de ese proyecto.

## Licencia

[GPL-3.0 o posterior](LICENSE). Incluye los dos ficheros de `pixelswitch-hw` que vienen de RPG-Wall,
publicados aquí por su autor con esta misma licencia; el resto de RPG-Wall no forma parte de este proyecto.
