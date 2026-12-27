# Cómo instalar Al Toque

Al Toque funciona en **Windows**, **Linux**, **macOS** y **Android**, y todos se envían cosas entre sí. Instálalo **en cada
equipo** que vaya a enviar o recibir. Todos deben estar en la misma red (el mismo Wi-Fi o cable).

Esta guía es para la versión personal, la de cada quien. La que se instala una sola vez para toda la red tiene la suya:
[versión servidor](SERVIDOR.md).

- [¿Ya lo tenías?](#ya-lo-tenías) · [Windows](#windows) · [Linux](#linux) · [macOS](#macos) · [Android](#android)
- [Conectarse](#conectarse-una-sola-vez-con-cada-persona) · [Enviar](#enviar) · [Si no se encuentran](#si-no-se-encuentran) ·
  [Si no se conectan](#si-se-ven-pero-no-se-conectan) ·
  [Actualizaciones](#actualizaciones) · [Desinstalar](#desinstalar)

Todo se descarga de [*Releases*](https://github.com/Krost22/Al-Toque/releases/latest).

## ¿Ya lo tenías?

En **Windows, Linux y macOS** no tienes que hacer nada: la 0.2 se actualiza sola, y tus compañeros, chats y ajustes se
quedan como están. En Linux puede faltar un componente del sistema; si es así, Al Toque lo dice al abrirse y ofrece
instalarlo.

En **Android** sigue por ahora con la 0.2.2, que se entiende con las demás. Si el teléfono avisa de una versión nueva, cierra el
aviso: la suya todavía no está.

## Windows

Windows 10 y 11. Casi todas las PC usan los archivos `win-x64`; las que tienen procesador ARM (Snapdragon), los `win-arm64`.

**Instalado (recomendado).** Descarga `AlToque-win-x64-Setup.exe` y ábrelo. Como todavía no está firmado, Windows puede
mostrar «Windows protegió tu PC»: **Más información → Ejecutar de todas formas**. Se instala solo para ti, sin permiso de
administrador, y se abre.

**Portable.** Descomprime `AlToque-…-win-x64-portable.zip` en una carpeta propia o en una memoria USB y abre `AlToque.exe`.
Todo lo suyo se guarda ahí mismo, en `AlToque.data`.

La primera vez que haga falta, Windows pregunta por el **firewall**: marca **Redes privadas** y acepta. Si no preguntó o
elegiste mal, está en *Ajustes → Red e identidad → Firewall de Windows → Permitir*.

## Linux

Distribuciones de 64 bits con escritorio, desde Ubuntu 22.04, Debian 12 o Fedora 39, en x64 y ARM64.

**AppImage (recomendado).** Descarga `AlToque-linux-x64.AppImage`, dale permiso para ejecutarse (*Propiedades → Permitir
ejecutar*, o `chmod +x AlToque-linux-x64.AppImage`) y ábrelo.

**Portable.** Descomprime `AlToque-…-linux-x64-portable.tar.gz` y abre `AlToque/AlToque`.

Al Toque usa **WebKitGTK 4.1**, que muchos escritorios ya traen. Si falta, ofrece instalarlo con un botón. A mano:

| Sistema | Orden |
|---|---|
| Ubuntu, Debian, Mint | `sudo apt install libwebkit2gtk-4.1-0` |
| Fedora | `sudo dnf install webkit2gtk4.1` |
| Arch | `sudo pacman -S webkit2gtk-4.1` |
| openSUSE | `sudo zypper install libwebkit2gtk-4_1-0` |

Si el AppImage no abre porque falta FUSE, instala el paquete `fuse3` o usa el portable. Con un firewall activo (`ufw`,
`firewalld`), permite el TCP 45831 y el UDP 45832. En GNOME, el ícono junto al reloj necesita la extensión *AppIndicator*;
sin ella la app funciona igual y se abre desde su acceso directo.

## macOS

macOS 12 o posterior. Mac con Apple Silicon (M1 en adelante): archivos `osx-arm64`. Con Intel: `osx-x64`.

**Instalador (recomendado).** Abre `AlToque-osx-arm64-Setup.pkg` y sigue los pasos.
**App suelta.** Descomprime `AlToque-…-osx-arm64.zip` y arrastra **Al Toque** a *Aplicaciones*.

Todavía no está firmada por Apple, así que la primera vez macOS no la abre: ve a *Ajustes del Sistema → Privacidad y
seguridad* y pulsa **Abrir igualmente**. Si dice que «está dañada», ejecuta en Terminal
`xattr -cr "/Applications/Al Toque.app"`. Cuando pregunte si puede buscar dispositivos en tu red local, pulsa **Permitir**.

## Android

Android 11 o posterior.

1. En el teléfono, descarga
   [`AlToque-0.2.2-android.apk`](https://github.com/Krost22/Al-Toque/releases/download/v0.2.2/AlToque-0.2.2-android.apk) y ábrelo.
   Es la última para Android; se entiende con las versiones nuevas de los demás sistemas.
2. Android pide permiso para instalar apps desde el navegador: actívalo, vuelve y pulsa **Instalar**.
3. Al abrirla, permite las **notificaciones**: con ellas ves lo que llega y los envíos siguen aunque cambies de app.

Para recibir con la app cerrada, enciende *Ajustes → Mantener conectado*.

## Conectarse (una sola vez con cada persona)

1. Abre Al Toque en los dos equipos. En el panel, la otra persona aparece en **Cerca de ti**: toca **Conectar**.
2. A los dos les sale el mismo número. Si coincide, cada uno pulsa **Sí, es el mismo**.

Desde entonces se envían archivos y mensajes sin pedir permiso cada vez.

## Enviar

- **Suelta archivos sobre alguien** en el panel, o toca **Enviar archivos** y elige a quién.
- En Windows, **clic derecho** en cualquier archivo o carpeta → **Enviar con Al Toque** → la persona. En Windows 11 está en
  *Mostrar más opciones* (o Mayús + F10).
- **Lo que copias**: *Ajustes → Copiar y enviar*. Copia un texto, una imagen o archivos en cualquier programa y pulsa
  `Ctrl+Alt+C`.
- **En el teléfono**: desde la galería o cualquier app, **Compartir → Al Toque**.

Lo recibido queda en *Descargas › Al Toque*.

## Si no se encuentran

1. **¿Los dos tienen Al Toque abierto y están en la misma red?** Un teléfono con datos móviles no está en tu Wi-Fi, y con la
   app cerrada no recibe, salvo que tenga encendido *Mantener conectado*.
2. **¿La red es pública?** Es lo más común en Windows. En redes públicas Al Toque no recibe nada, y el panel lo avisa. Si es
   tu casa u oficina, márcala como privada: *Configuración → Red e Internet → tu red → Red privada*. Si solo confías en ella
   por ahora, pulsa **Confío en esta red** en el aviso.
3. **¿El firewall?** *Ajustes → Red e identidad → Firewall de Windows → Permitir*. Pide un administrador, pero basta con hacerlo en
   **uno de los dos** equipos si ambos tienen la 0.4.1 o una posterior. Con otro antivirus, permite `AlToque.exe` en él.
4. **Conéctense con un código.** Pulsa **Con un código** (o **Conectar**, si ya tienes compañeros) y escribe el código corto que
   ve la otra persona en esa misma pantalla, o su dirección IP.
5. **Wi-Fi de cafés, hoteles o invitados.** Muchos aíslan los equipos entre sí y ahí ninguna app de red local funciona. Usen
   el punto de acceso de un teléfono u otra red.

## Si se ven, pero no se conectan

1. **Actualicen los dos.** Antes de la 0.3.1 fallaba si ambos pulsaban **Conectar** a la vez, o si se insistía con quien no había
   respondido.
2. **Que lo pida la otra persona.** Un firewall puede dejar pasar en un solo sentido: que toque **Conectar** junto a tu nombre.
   Desde la 0.4.1 eso se resuelve solo si uno de los dos deja entrar a Al Toque; con una versión anterior, en el equipo al que no se
   llegaba hay que pulsar *Ajustes → Red e identidad → Firewall de Windows → Permitir*, o no le llegarán los archivos.
3. **¿Ya eran compañeros?** Si alguien reinstaló su equipo o quitó al otro, clic derecho en la persona → **Volver a conectar**.
4. **¿Sigue igual?** El archivo `altoque.log` del equipo que no responde dice qué pasó. Está en `AlToque.data\logs` junto al
   programa en la versión portable, y en `%APPDATA%\AlToque\logs` en la instalada.

## «No se pudo abrir lo que tenías»

Windows guarda las claves de Al Toque para tu cuenta en ese equipo. Si llevas la carpeta portable a otra computadora, o un
administrador te restablece la contraseña, no las deja abrir. Al Toque no borra nada: empieza aparte y lo avisa.

- **Es tu equipo de siempre:** reinícialo y abre Al Toque otra vez. Si vuelve a dejarse abrir, todo está como antes.
- **Es otro equipo:** conéctate de nuevo con tu gente. Lo anterior sigue en su sitio, por si vuelves al primero.

## Actualizaciones

Al Toque busca versiones nuevas al poco de abrirse y luego cada 6 horas, las descarga sin molestar y avisa en el panel. Se
instalan al pulsar **Reiniciar** o, si no, la próxima vez que lo cierres. Vale para las copias instaladas y las portables. Se
apaga en *Ajustes → Actualizar solo*.

En Android, desde la 0.3.0, también se descarga sola; al pulsar **Instalar**, el teléfono pide confirmarlo.

Si en tu red hay un [servidor de Al Toque](SERVIDOR.md), la descarga sale de él en lugar de internet.

## Desinstalar

| | Cómo | Dónde quedan tus datos |
|---|---|---|
| Windows, instalado | *Configuración → Aplicaciones → Al Toque → Desinstalar* | `%APPDATA%\AlToque` |
| Windows, portable | `AlToque.exe unintegrate` en una terminal y borra la carpeta | se van con la carpeta |
| Linux | `AlToque unintegrate` y borra el AppImage o la carpeta | `~/.config/altoque` |
| macOS | Arrastra **Al Toque** a la papelera | `~/Library/Application Support/AlToque` |
| Android | Mantén pulsado el ícono → *Desinstalar* | se borran con la app |

`unintegrate` quita el menú del clic derecho y el inicio automático. En macOS, apaga antes *Ajustes → Abrir al iniciar la
sesión*. Los archivos que recibiste siguen en Descargas en todos los casos.
