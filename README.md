<p align="center">
  <img src="branding/altoque.svg" alt="Logo de Al Toque: dos carpetas que se pasan archivos" width="112" />
</p>

<h1 align="center">Al Toque</h1>

<p align="center">
  <b>Pasa archivos, fotos y mensajes entre los equipos de tu red… al toque.</b><br />
  Sin nube, sin cuentas y cifrado de punta a punta. Windows · Linux · macOS · Android.
</p>

<p align="center">
  <a href="https://github.com/Krost22/Al-Toque/releases/latest"><img src="https://img.shields.io/github/v/release/Krost22/Al-Toque?label=versi%C3%B3n" alt="Última versión" /></a>
  <a href="https://github.com/Krost22/Al-Toque/actions/workflows/build.yml"><img src="https://github.com/Krost22/Al-Toque/actions/workflows/build.yml/badge.svg" alt="Compilar y probar" /></a>
  <img src="https://img.shields.io/badge/licencia-MIT-blue" alt="Licencia MIT" />
</p>

Al Toque conecta las computadoras y los teléfonos de una misma red (la casa, la oficina, el salón de clases) para que mandarse
algo sea tan rápido como pasarlo de mano en mano: **sueltas el archivo sobre la persona y ya**. Nada sube a internet: los
archivos van directo de un equipo al otro.

Hay dos versiones:

- **[Personal](#versión-personal)**, la app de cada quien.
- **[Servidor](#versión-servidor)**, opcional. Se instala una vez en la red y le da almacenes de archivos para todos, un registro
  de lo que se envía y reglas.

## Versión personal

<p align="center">
  <img src="docs/img/panel.webp" alt="El panel: las personas conectadas, alguien nuevo cerca y los almacenes de la red" width="300" />
  <img src="docs/img/chat.webp" alt="La conversación con una persona: mensajes, fotos y archivos" width="300" />
</p>

- **Suelta archivos o carpetas sobre alguien** y le llegan. También con el clic derecho del Explorador o con *Compartir* en el
  teléfono. Si se corta el Wi-Fi, el envío sigue solo desde donde quedó.
- **Conéctense una sola vez**: quien está cerca aparece solo, los dos confirman el mismo número y desde entonces se envían
  cosas sin pedir permiso.
- **Escríbanse.** Mensajes, fotos y archivos quedan juntos en la conversación, que se puede fijar en una esquina de la
  pantalla. Lo que escribes a alguien desconectado le llega cuando vuelve.
- **Envía lo que copias** con `Ctrl+Alt+C`: un texto, una captura o archivos, desde cualquier programa.
- **Envía a varios a la vez**, o a un grupo entero.
- **Ponte tu foto**, o elige uno de los 24 personajes de cómic.
- **Tú decides quién puede enviarte**: tus compañeros, cualquiera durante 10 minutos o nadie.
- **Se actualiza sola**, también si es portable.

<p align="center"><img src="docs/img/telefono.webp" alt="Al Toque en un teléfono: el inicio, una conversación y los almacenes" width="720" /></p>

## Versión servidor

Se instala en un equipo que esté siempre encendido y se maneja desde el navegador.

<p align="center"><img src="docs/img/servidor.webp" alt="El panel del servidor: los envíos de hoy, los almacenes y los equipos conectados" width="720" /></p>

- **Almacenes**: carpetas que toda la red puede ver, buscar, filtrar por tipo y descargar, desde la app o desde un navegador.
  Añadir, cambiar o eliminar, solo desde el servidor.
- **Actividad**: quién envió qué, a quién, cuándo y cuánto pesaba.
- **Reglas**: enviar solo entre equipos unidos, tipos de archivo que no se pueden enviar, tamaño máximo.
- **Actualizaciones**: descarga cada versión de Al Toque una vez y la reparte en la red.

<p align="center"><img src="docs/img/almacen.webp" alt="Un almacén visto desde la app, con los filtros por tipo de archivo" width="720" /></p>

Lo que se mandan las personas **no pasa por el servidor**: sigue yendo directo y cifrado, y el servidor no puede abrirlo. Cada
equipo decide si se une, y antes ve qué podrá saber quien lo administra. Todo está explicado en
**[docs/SERVIDOR.md](docs/SERVIDOR.md)**.

## Descargar

De [*Releases*](https://github.com/Krost22/Al-Toque/releases/latest), con las instrucciones de cada sistema en
**[docs/INSTALAR.md](docs/INSTALAR.md)**. Si ya tenías Al Toque en Windows, Linux o macOS, se actualiza solo.

| Sistema | Versión personal | Versión servidor |
|---|---|---|
| Windows 10 y 11 | `AlToque-win-x64-Setup.exe` · portable: `…-win-x64-portable.zip` | `AlToque-Servidor-win-x64.exe` |
| Linux | `AlToque-linux-x64.AppImage` · portable: `…-linux-x64-portable.tar.gz` | `AlToque-Servidor-linux-x64` |
| macOS 12 o posterior | `AlToque-osx-arm64-Setup.pkg` · app suelta: `…-osx-arm64.zip` | `AlToque-Servidor-osx-arm64` |
| Android 11 o posterior | [`AlToque-0.2.2-android.apk`](https://github.com/Krost22/Al-Toque/releases/download/v0.2.2/AlToque-0.2.2-android.apk) (por ahora) | |

Para procesadores ARM en Windows y Linux cambia `x64` por `arm64`; para un Mac con Intel, `arm64` por `x64`.

## Línea de comandos

```text
AlToque send --to "Laura" [--message "texto"] <rutas…>
AlToque send --pick <rutas…>      elegir a quién en el panel
AlToque send --code <rutas…>      conectar por código o IP
AlToque show | quit
AlToque clipboard                 enviar lo copiado, como Ctrl+Alt+C
AlToque unintegrate               quitar el menú del clic derecho y el inicio automático
```

En Wayland, donde ninguna app puede tener atajos globales, asigna `AlToque clipboard` a un atajo del sistema.

## Seguridad

- Cada equipo tiene su propia clave. Al conectarse, los dos comparan un número de 6 cifras que no se puede falsificar desde el
  medio, y desde entonces cada conexión comprueba esa clave: TLS mutuo, sin servidores ni cuentas.
- Los nombres de archivo se limpian, los programas se avisan y se guardan con la marca de «viene de otro equipo» de Windows y
  macOS, y cada archivo se comprueba con SHA-256.
- Los chats se guardan cifrados en cada equipo.
- Solo te pueden enviar tus compañeros, salvo que elijas recibir de todos por 10 minutos. En cualquier red, los equipos
  cercanos con Al Toque ven tu nombre y tu personaje: se apaga en *Ajustes → Red e identidad → Que me vean los equipos cercanos*.

El detalle está en la [especificación](docs/especificacion.md). Para reportar un fallo, abre un *Security advisory* privado en
este repositorio.

## Desarrollo

Rust, con interfaz web en Tauri y una cáscara propia en Android. Cómo compilar, probar y publicar está en
**[docs/DESARROLLO.md](docs/DESARROLLO.md)**.

## Licencia

Código abierto bajo la [licencia MIT](LICENSE).

**KrostGames • Eduardo Mogollon Salcedo 2026**
