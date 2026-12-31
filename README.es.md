<p align="center"><img src="assets/logo.png" width="112" alt=""></p>
<h1 align="center">Zack</h1>
<p align="center">Encuentra cualquier archivo antes de que termines de escribir y le da a Windows una barra de tareas más tranquila.<br>Un programa de 1,1 MB, sin permisos de administrador ni servicios en segundo plano.</p>
<p align="center"><a href="README.md">English</a> · <a href="README.de.md">Deutsch</a> · Español · <a href="README.fr.md">Français</a></p>

<p align="center"><img src="assets/bar.png" width="900" alt="La barra de tareas de Zack: tres islas de cristal con aplicaciones, música y reloj de puntos"></p>

## Qué hace

**Buscar** (`Alt` + `Espacio`): archivos, carpetas y aplicaciones en todas las unidades. Escribe partes del nombre en cualquier orden; también cuentan las carpetas, así que `room mood` encuentra `Imágenes\Room\moodboard.jpg`. `Intro` abre, `Ctrl` + `Intro` muestra la carpeta, `Ctrl` + `C` copia la ruta y `Tab` cambia el filtro.

<p align="center"><img src="assets/search.png" width="560" alt="Ventana de búsqueda con resultados para la palabra mood"></p>

**Ajustes rápidos** (`Alt` + `Mayús` + `Espacio`): volumen, dispositivo de salida, micrófono, brillo, Wi-Fi, Bluetooth, modo oscuro, no dormir, reproductor, bloquear y apagar.

**Una barra de tareas propia** (opcional): sustituye la de Windows en todos los monitores.

- Abajo o arriba.
- Con espacio propio, flotando sobre las ventanas u oculta hasta que el ratón toque el borde de la pantalla.
- Conserva tus aplicaciones ancladas. Un clic cambia o minimiza, el botón central abre otra ventana y el derecho muestra más.
- La tuya vuelve en cuanto la desactivas o cierras Zack, incluso si Zack termina de golpe.

**La tecla Windows** (opcional) abre Zack en lugar del menú Inicio. `Win` + `E` y los demás atajos siguen funcionando.

**El hub**: música con portada y posición, y un temporizador. Se abre desde la barra o tocando el centro del borde superior. Desde ahí, o escribiendo su nombre en la búsqueda, llegas a:

<p align="center"><img src="assets/music.png" width="420" alt=""> <img src="assets/timer.png" width="420" alt=""></p>

| | |
|---|---|
| **Plan semanal** | Tarjetas para cada día. Muévelas, suelta una imagen encima y marca el progreso en cuatro pasos. |
| **Descargas** | Pega un enlace y elige la calidad o solo el sonido. *Para editar* prefiere formatos que abre cualquier editor de vídeo. |
| **Pizarra** | Dibuja, escribe notas y añade imágenes. |

<p align="center"><img src="assets/planner.png" width="420" alt=""> <img src="assets/downloader.png" width="300" alt=""></p>
<p align="center"><img src="assets/board.png" width="640" alt=""></p>

## Instalar

1. Descarga `ZackSetup.exe` de la [última versión](../../releases/latest).
2. Ejecútalo y elige idioma, atajos y si Zack debe sustituir la barra de tareas. Todo se puede cambiar después.

El programa aún no está firmado, así que Windows SmartScreen puede avisar: *Más información* y luego *Ejecutar de todas formas*. Cada versión incluye sumas de comprobación.

**Actualizaciones.** Cuando sale una versión nueva, una pequeña ventana la ofrece. Un clic en *Actualizar ahora* la descarga, comprueba su suma y reinicia Zack con tus ajustes. Se puede desactivar en los ajustes.

**Desinstalar.** Usa el botón en los ajustes de Zack o quítalo como cualquier aplicación desde la configuración de Windows; tu plan semanal y tu pizarra se quedan en `%APPDATA%\Zack`.

¿Sin instalar nada? `zack-portable.exe` funciona desde cualquier carpeta. Requiere Windows 10 u 11 de 64 bits. Idiomas: inglés, alemán, español y francés.

<p align="center"><img src="assets/settings.png" width="400" alt="Ajustes con idioma, atajos y barra de tareas"> <img src="assets/panel.png" width="300" alt="Ajustes rápidos con reloj, botones, controles y reproductor"></p>

## Conviene saber

- **Privacidad.** Sin telemetría. Zack solo se conecta cuando buscas en la web, usas las descargas o dejas que busque actualizaciones: una vez al día pregunta a GitHub el número de la última versión, sin enviar nada sobre ti ni tu PC. La opción de la tecla Windows comprueba una sola cosa: si se pulsó sola. No se guarda nada; mira [`winkey.rs`](src/sys/winkey.rs).
- **La tecla Windows** sigue abriendo el menú Inicio mientras haya delante un programa ejecutado como administrador.
- **Los iconos de otros programas** (junto al reloj de Windows) se quedan en la barra de Windows. La flecha pequeña de Zack la muestra un momento.
- **Las descargas** necesitan [yt-dlp](https://github.com/yt-dlp/yt-dlp), que no está incluido; un botón lo instala con winget. Descarga solo lo que tengas permitido.
- La búsqueda mira los nombres, no el contenido. Las unidades de red y USB no se indexan.
- Las ventanas aún no funcionan con lectores de pantalla. Se agradece la ayuda.

Mediciones, detalles técnicos y compilación: en la [versión inglesa](README.md). Licencia: [MIT](LICENSE)
