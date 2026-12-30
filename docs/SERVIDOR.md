# Al Toque, versión servidor

La versión servidor se instala **una sola vez en la red**, en un equipo que esté siempre encendido. Le da a esa red tres
cosas que las apps personales no tienen por su cuenta:

- **Almacenes**: carpetas que toda la red puede ver y descargar. Añadir, cambiar o eliminar, solo desde el servidor.
- **Actividad**: qué se envió, quién a quién, cuándo y cuánto pesaba.
- **Reglas**: qué se puede enviar y entre quiénes.

Los archivos que se mandan las personas **no pasan por el servidor**. Siguen yendo directo de un equipo al otro, cifrados,
y el servidor no puede abrirlos ni leer los chats. Si el servidor se apaga, todos siguen enviándose cosas como siempre.

- [Instalarlo](#instalarlo) · [Ponerlo en marcha](#ponerlo-en-marcha) · [Almacenes](#almacenes) ·
  [Equipos](#equipos) · [Actividad](#actividad) · [Reglas](#reglas) · [Actualizaciones](#actualizaciones) ·
  [Datos y copias de seguridad](#datos-y-copias-de-seguridad) · [Si algo no va](#si-algo-no-va) ·
  [Quitarlo](#quitarlo)

## Instalarlo

Descárgalo de [*Releases*](https://github.com/Krost22/Al-Toque/releases/latest). Es un solo archivo y no necesita nada más.
Puede ser el equipo de alguien que también usa la app: conviven sin estorbarse.

### Windows

Windows 10, 11 o Windows Server 2019 y posteriores.

1. Descarga `AlToque-Servidor-win-x64.exe` (o `win-arm64`) y ábrelo con doble clic. Como todavía no está firmado, Windows
   puede mostrar «Windows protegió tu PC»: **Más información → Ejecutar de todas formas**.
2. Pulsa **Enter** para instalarlo y acepta el permiso de administrador.
3. Se abre el panel en el navegador. Más adelante lo encuentras en el menú Inicio como **Al Toque Servidor**.

Queda como servicio de Windows: arranca con el equipo, aunque nadie inicie sesión. Con **P** en lugar de Enter lo pruebas en
esa ventana, sin instalar nada.

### Linux

Cualquier distribución con systemd, en x64 o ARM64 (también una Raspberry Pi de 64 bits).

```bash
curl -fLo altoque-servidor https://github.com/Krost22/Al-Toque/releases/latest/download/AlToque-Servidor-linux-x64
chmod +x altoque-servidor
sudo ./altoque-servidor instalar
```

Al terminar muestra la dirección del panel y el **código** para configurarlo desde otro equipo. Corre con su propia cuenta
(`altoque`), sin permisos de más, y abre su puerto en `ufw` o `firewalld` si están activos.

### macOS

Corre en una ventana de Terminal, no como servicio. En un Mac con Intel, cambia `osx-arm64` por `osx-x64`:

```bash
curl -fLo altoque-servidor https://github.com/Krost22/Al-Toque/releases/latest/download/AlToque-Servidor-osx-arm64
chmod +x altoque-servidor
./altoque-servidor
```

## Ponerlo en marcha

1. Abre el panel: `http://localhost:45833/admin` en el propio servidor, o `http://<su dirección>:45833/admin` desde otro
   equipo de la red. Desde otro equipo pide además el **código inicial**, que sale en la ventana del servidor y en el archivo
   `codigo-inicial.txt` de su carpeta de datos: así nadie se adelanta a configurarlo.
2. Ponle un nombre («Oficina», «Casa») y una contraseña para administrarlo.
3. En cada equipo con Al Toque, el servidor aparece solo en el panel, en **Almacenes**. Toca su nombre y **Unirme**. A ti te
   llega la solicitud con un código: si es el mismo que ve esa persona en su pantalla, acéptala.

> **El aviso del navegador.** Desde otro equipo, el panel usa una conexión cifrada con un certificado hecho por el propio
> servidor, y el navegador avisa de que no lo conoce. Es lo normal en una red local: *Configuración avanzada → Continuar*.

Sin unirse también se pueden ver los almacenes abiertos a toda la red, desde la app o desde cualquier navegador en
`http://<su dirección>:45833`. Quien no tiene la app no necesita instalar nada.

## Almacenes

Un almacén es una carpeta del servidor. **Los demás la ven, buscan y descargan, pero no pueden cambiarla**: ni desde la app,
ni desde el navegador, ni por ningún otro camino.

- **Añadir** arrastrando archivos o carpetas enteras al panel, o desde **Añadir**. Aparecen al momento en todos los equipos. Si se
  corta la red, espera y sigue solo cuando vuelve; no cierres esa pestaña hasta que termine.
- **Usar una carpeta que ya existe** en el servidor (una de documentos, un disco externo): *Nuevo almacén → Más opciones →
  Compartir una carpeta que ya existe*. Lo que cambie ahí se ve solo; no hace falta pasar por el panel. Una unidad entera, las
  carpetas del sistema y las del propio programa no se pueden compartir.
- **Aceptar solo algunos tipos**: *Más opciones → Aceptar solo estos tipos*, por ejemplo solo PDF e imágenes.
- **Solo para equipos unidos**: el resto de la red ni siquiera sabe que existe.
- **Fijar arriba** lo más importante, mover, cambiar nombre, y **copiar el enlace** a un archivo o carpeta para pasarlo.
- **Papelera**: lo que eliminas se guarda 30 días y se puede restaurar.

Quien consulta puede filtrar por tipo (imágenes, videos, documentos…), buscar en todas las carpetas a la vez, ordenar por
nombre, fecha, tamaño o tipo, ver fotos, videos, audio, PDF y textos sin descargarlos, y bajar varios juntos en un `.zip`. Si
alguno no se pudo leer, dentro del `.zip` hay una nota que dice cuál.
Lo añadido hace poco sale marcado como nuevo.

## Equipos

Aquí están los equipos unidos, cuáles están conectados y las solicitudes pendientes. En el menú de cada uno puedes:

- **Cambiar nombre**: «PC-0231» pasa a ser «Laura, contabilidad», solo para ti.
- **Dejar que administre**: esa persona podrá abrir este panel desde su app, sin contraseña.
- **Quitar del servidor**.

Para sumar muchos equipos de una vez, enciende un rato *Ajustes → Aceptar equipos sin preguntar*.

## Actividad

Cada envío entre equipos unidos queda anotado: quién, a quién, qué archivos, cuánto pesaban, cuándo y cómo terminó. También
las descargas de los almacenes. Se puede buscar, filtrar por equipo, tipo de archivo, resultado y fecha, guardar como hoja de
cálculo y borrar. Mientras un envío está en curso, en **Inicio** se ve cuánto lleva y se puede **detener**.

Lo que **no** queda anotado: el contenido de los archivos, los mensajes de los chats y lo que envían los equipos que no se
unieron. Antes de unirse, cada persona ve en su pantalla esto mismo, con estas palabras.

El registro se guarda 90 días; se cambia en *Ajustes → Guardarla durante*.

## Reglas

En *Ajustes → Reglas*. Las cumplen todos los equipos unidos, al enviar y al recibir:

| Regla | Qué hace |
|---|---|
| Enviar solo entre equipos unidos | Nadie de fuera del servidor puede enviarles ni recibir de ellos |
| Pedir permiso siempre a los desconocidos | Nadie puede dejar su equipo abierto para recibir de cualquiera |
| No dejar enviar | Programas, videos u otras familias, y las extensiones que escribas |
| Tamaño máximo de un envío | Lo que lo supere no sale |

Son normas de convivencia para una casa, una oficina o un salón, no una barrera de seguridad: las aplica la propia app, y
quien quiera saltárselas puede salir del servidor. Si alguien sale, deja de aparecer en **Equipos**.

## Actualizaciones

- **El servidor** se actualiza solo, de madrugada o cuando no hay nadie conectado, y nunca con algo subiendo o bajando. Se puede
  apagar en *Ajustes*.
- **Los equipos**: con *Distribuir las actualizaciones de Al Toque*, cada versión se descarga una sola vez de internet y los
  equipos unidos la toman del servidor. Cada uno comprueba por su cuenta en GitHub que sea la auténtica, así que siguen
  necesitando internet para eso, aunque la descarga no salga de la red.

## Datos y copias de seguridad

| Sistema | Carpeta de datos |
|---|---|
| Windows | `C:\ProgramData\Al Toque Servidor` |
| Linux | `/var/lib/altoque-servidor` |
| Sin instalar | `%LOCALAPPDATA%\AlToqueServidor`, `~/.local/share/AlToqueServidor` o `~/Library/Application Support/AlToqueServidor` |

Ahí están los almacenes creados desde el panel, como carpetas normales, junto con la configuración, los equipos y la
actividad. Para una copia de seguridad, detén el servicio y copia la carpeta entera. Incluye la clave del servidor: si la
restauras en otro equipo, los demás lo reconocen sin tener que unirse otra vez. En Windows esa clave solo se abre en el
equipo donde se creó: en otro, el servidor no abre hasta que le digas que empiece con una nueva (`altoque-servidor identidad`), y hay
que volver a unir los equipos. Los almacenes, los ajustes y la actividad se conservan.

De la clave, los ajustes y la lista de equipos hay además una copia en la subcarpeta `backup`. Si uno de esos archivos se daña, el
servidor la usa solo y guarda el dañado al lado, terminado en `.damaged`.

## Si algo no va

- **No aparece en la app.** Comprueba que estén en la misma red. Si la red bloquea los anuncios (Wi-Fi de invitados, redes
  separadas), escribe en *Conectar con alguien* el código que sale en *Ajustes → Código para la app*, o la dirección del
  servidor.
- **Olvidé la contraseña.** En el servidor, desde una terminal de administrador: `altoque-servidor clave` (en Linux,
  `sudo /opt/altoque-servidor/altoque-servidor clave`). Vuelve a abrir el panel y pon otra. No se pierde nada más.
- **«El servidor de Al Toque no pudo abrirse».** El panel dice qué archivo no se deja abrir y vuelve a intentarlo solo cada pocos
  segundos. Recupera ese archivo de tu copia de seguridad. Si es la identidad y no tienes copia, `altoque-servidor identidad` (con
  `sudo` en Linux) empieza con otra: hay que volver a unir los equipos, pero no se pierde nada más.
- **El puerto 45833 está ocupado.** `altoque-servidor instalar --puerto 45900`.
- **Quiero ver qué pasa.** *Ajustes → Ver el registro*, o la carpeta `logs` de los datos.

```text
altoque-servidor               correr en esta ventana
altoque-servidor instalar      dejarlo siempre encendido, como servicio del sistema
altoque-servidor desinstalar   quitar el servicio (los datos quedan)
altoque-servidor clave         olvidar la contraseña del panel para poner otra
altoque-servidor identidad     empezar con otra identidad si se perdió la suya

  --datos CARPETA   dónde guarda sus datos y los almacenes
  --puerto N        puerto en que atiende (45833)
  --solo-aqui       atender solo a este mismo equipo
```

Con `--solo-aqui` la primera configuración pide siempre el código, también en el propio servidor: si otro programa lo publica
en la red, no hay forma de saber quién está llamando.

## Quitarlo

En Windows, *Configuración → Aplicaciones → Al Toque Servidor → Desinstalar*. En Linux,
`sudo /opt/altoque-servidor/altoque-servidor desinstalar`. La carpeta de datos se queda: bórrala a mano si ya no la quieres.
