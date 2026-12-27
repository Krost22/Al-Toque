# Desarrollo

- [Compilar](#compilar) · [Probar](#probar) · [Cómo está hecho](#cómo-está-hecho) · [Publicar una versión](#publicar-una-versión) ·
  [Firma del APK](#firma-del-apk) · [Decisiones](#decisiones)

## Compilar

Hace falta [Rust](https://rustup.rs) 1.100 o posterior y, según el sistema:

| Sistema | Además |
|---|---|
| Windows | Herramientas de C++ de Visual Studio (*Desktop development with C++*) |
| Linux | `sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev` |
| macOS | `xcode-select --install` |

```bash
cargo run -p altoque-app        # la versión personal
cargo run -p altoque-server     # la versión servidor, en esta ventana
```

Las páginas de las dos están en `ui/`: HTML, CSS y JavaScript sin compilar. Quedan dentro del programa, pero al desarrollar se
pueden leer del disco para ver un cambio con solo recargar: `ALTOQUE_UI="$PWD/ui" cargo run -p altoque-app`.

Dos copias en el mismo equipo, cada una con sus datos y sin tocar los tuyos ni el menú del clic derecho:

```bash
ALTOQUE_HOME=/tmp/a cargo run -p altoque-app
ALTOQUE_HOME=/tmp/b cargo run -p altoque-app
```

| Variable | Para qué |
|---|---|
| `ALTOQUE_HOME` | Carpeta de datos de esa copia. Con ella no se integra con el sistema |
| `ALTOQUE_SOLO_AQUI=1` | Escuchar solo en este equipo: el firewall no pregunta nada |
| `ALTOQUE_UI` | Leer las páginas de esa carpeta (solo sin optimizar) |
| `ALTOQUE_VERSIONES` | Dónde buscar versiones nuevas en lugar de GitHub (solo sin optimizar) |
| `ALTOQUE_ENSAYO=<puerto>` | La app de verdad con sus ventanas fuera de la pantalla y sin sonidos, para probarla desde un guion (solo sin optimizar, ver `rehearsal.rs`) |
| `ALTOQUE_VERSION` | Al compilar, la versión que dirá tener |

### Android

Hacen falta el SDK de Android (`platforms;android-36` y `build-tools;36.0.0`), el NDK, un JDK 17 o posterior y los destinos de
Rust. No usa Gradle:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
export ANDROID_HOME=… ANDROID_NDK_HOME=… JAVA_HOME=…
ALTOQUE_DEV=1 android/build.sh 0.3.0 1 altoque.apk x86_64     # rápido, para el emulador
android/build.sh 0.3.0 1 altoque.apk                          # como se publica
adb install -r altoque.apk
```

## Probar

```bash
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --check
```

Las pruebas levantan agentes reales que se hablan por TLS en el mismo equipo. En Windows, la primera vez el firewall puede
preguntar por cada programa de prueba; con `ALTOQUE_SOLO_AQUI=1` no pregunta.

**Entenderse con la 0.2.2**, la última escrita en C#. En una red siempre habrá alguien sin actualizar, así que se prueba contra
su código original (hace falta .NET 10):

```bash
git worktree add ../altoque-0.2.2 v0.2.2
dotnet build tests/legado -c Release -p:Origen=../../../altoque-0.2.2 -o legado
ALTOQUE_LEGADO="$PWD/legado/legado" cargo test -p altoque-core --test it -- --ignored legado::
```

**Actualizarse**, de punta a punta: `.github/scripts/ensayar-actualizacion.sh` compila dos versiones, las empaqueta como al
publicar y comprueba que una copia pase sola de la primera a la segunda sin cambiar de identidad.

**Venir de la 0.2.2**, en Windows: `.github/scripts/desde-csharp.ps1` abre la que se publicó, pulsa «Buscar actualizaciones» y
«Reiniciar y actualizar» y comprueba que queda en la nueva con la misma identidad. Es para una máquina de usar y tirar.

**Dependencias.** El flujo las compara con la [lista de fallos conocidos](https://rustsec.org) y avisa si aparece alguno. En tu
equipo: `cargo install cargo-audit && cargo audit`. Los que no llegan a Al Toque están en `.cargo/audit.toml`, con el porqué.

**Humo y servicio.** `.github/scripts/humo.*` abren la app ya compilada, esperan a que dibuje su panel, le sacan una foto y la
cierran. En Windows, además, la esconden para comprobar que sale de la barra de tareas y suelta la memoria: el registro dice
cuánto ocupa abierta y escondida. `servicio.*` instalan el servidor como servicio, lo tumban para ver que se levante y lo
quitan. En Windows tocan el registro y los servicios del equipo: están pensados para una máquina de prueba.

## Cómo está hecho

```text
crates/altoque-core      Núcleo sin interfaz, común a todo
  security/              Identidad, protección de claves (DPAPI), sellado de la configuración
  discovery/             Anuncios UDP, quién está en la red, código de conexión
  protocol/              Tramas, mensajes y TLS mutuo con claves fijadas
  transfer/              Enviar y recibir: plan, saneamiento de nombres, escritura segura, reanudar
  chat/                  Conversaciones cifradas y el enlace permanente con cada compañero
  hub/                   El servidor de la red visto desde un equipo: unirse, reglas, almacenes
  calls.rs               Llegar a quien tiene el firewall cerrado: pedirle que llame él
  profile.rs             Los secretos de este equipo, y qué hacer si no se dejan abrir
  releases.rs            Versiones publicadas en GitHub
  agent.rs               Une todo lo anterior
crates/altoque-session   Lo que la app sabe y puede hacer, sin saber quién la dibuja
crates/altoque-app       Escritorio: ventanas con Tauri, bandeja, clic derecho, portapapeles, instalar versiones
crates/altoque-launcher  Linux: abre la app, o explica qué le falta al sistema para poder abrirla
crates/altoque-android   Teléfono: avisos, archivos que prestan otras apps, autoprueba
crates/altoque-server    Servidor: almacenes, actividad, reglas, panel web, servicio del sistema
android/                 Lo que en Android solo puede hacer Java, y el guion que arma el APK
ui/comun                 Piezas compartidas: colores, íconos, avatares, Chasqui, el explorador de almacenes
ui/app                   Páginas de la versión personal (escritorio y teléfono)
ui/servidor              Panel del servidor y almacenes en el navegador
dibujo/                  Los modelos de los personajes y los guiones que los convierten en ui/comun/personajes
tests/legado             La 0.2.2 en C# como contraparte de pruebas
```

Los datos de la versión personal están en `%APPDATA%\AlToque`, `~/.config/altoque`, `~/Library/Application Support/AlToque`, la
carpeta privada de la app en Android, o `AlToque.data` junto al programa si existe `portable.flag`. Son los mismos archivos que
usaba la 0.2: por eso quien se actualiza no pierde nada.

De los que no se pueden perder (`secure_file::save`) hay copia en `backup`. Al abrir, uno dañado se aparta como `.damaged` y vuelve su
copia; uno que no se deja leer detiene el arranque o se deja como está, pero nunca se toma por vacío. Si lo que no se abre son los
secretos, `profile.rs` empieza en `profile-2` (o el siguiente número) y vuelve a la carpeta de siempre en cuanto se puede.

El protocolo entre equipos está en la [especificación, sección 8](especificacion.md#8-protocolo-de-red), y el del servidor en la
[8.10](especificacion.md#810-servidor-de-la-red).

## Los personajes

Cada uno es un modelo hecho con fórmulas (`dibujo/personajes.py`) que se fotografía por capas con Blender y se entinta como un
cómic. Los ojos y la boca no van en la imagen: los dibuja `ui/comun/avatars.js` encima, para que tengan gestos. Tras cambiar un
modelo, `dibujo/todo.sh gato` rehace el suyo; no hace falta nada de esto para compilar la app. Los ids viajan por la red
(`crates/altoque-core/src/security/visuals.rs`): ni se cambian ni se reordenan.

## Publicar una versión

Las copias instaladas miran *Releases* y se actualizan solas. **Publicar es actualizar a todo el mundo.**

1. Pon la versión en `Cargo.toml` y escribe lo nuevo en [`NOVEDADES.md`](NOVEDADES.md), bajo `## 0.3.1`. La app enlaza ahí con «Ver
   novedades».
2. Súbelo a `main` y espera a que **Compilar y probar** quede en verde: compila y prueba en todos los sistemas.
3. **Actions → Publicar → Run workflow.** Crea la versión con todos sus archivos de una vez. Son los mismos programas que se
   probaron: no se vuelve a compilar nada. Si `main` tiene algo que todavía no pasó las pruebas, lo dice y no publica.

Si GitHub no tiene una máquina libre (*The job was not acquired by Runner*, casi siempre en macOS), `reintentar.yml` vuelve a pedir
lo que faltó, hasta tres veces. A mano es **Re-run failed jobs**, en la página de esa ejecución. Si lo que falla es una prueba no se
repite sola, aunque a la segunda pase: suele ser un fallo de verdad que solo se ve a veces.

Cada versión debe ser mayor que la anterior, y la misma no se publica dos veces. **Compilar y probar** deja los programas como
artefactos, para probarlos antes de publicar.

Los nombres de los archivos publicados **no se pueden cambiar**: son los que buscan las copias ya instaladas.

| Archivo | Lo usa |
|---|---|
| `releases.<rid>.json` y `AlToque-<v>-<rid>-full.nupkg` | Copias instaladas (Velopack), un canal por sistema y procesador |
| `AlToque-<v>-<rid>-portable.zip`, `.tar.gz` y `AlToque-<v>-osx-*.zip` | Copias portables |
| `AlToque-<v>-android.apk` | Teléfonos |
| `AlToque-Servidor-<rid>` | Servidores, y las instrucciones de instalación |

## Firma del APK

Android solo instala una versión encima de otra si las dos llevan la **misma firma**. Crea la llave una sola vez, guarda una
copia en un lugar seguro (si se pierde, nadie podrá actualizar) y ponla en los secretos del repositorio:

```bash
keytool -genkeypair -v -keystore altoque.keystore -alias altoque -keyalg RSA -keysize 4096 -validity 10000
base64 -w0 altoque.keystore      # → secreto ANDROID_KEYSTORE_BASE64
```

Los otros dos son `ANDROID_KEYSTORE_PASSWORD` y `ANDROID_KEY_ALIAS` (`altoque`). Sin la llave el APK se compila y se prueba, pero
**no se publica**: saldría firmado con una de desarrollo, y a quien ya tiene la app le aparecería un aviso de actualizar que siempre
falla. Queda como artefacto (`android-sin-firma`).

La primera versión que se publique con la llave no se instala encima de la 0.2.2, que iba firmada de otra manera: hay que
desinstalarla antes. Dilo en `NOVEDADES.md`, y en `INSTALAR.md` y el `README.md` cambia el enlace a la 0.2.2.

## Decisiones

- **Rust y Tauri.** Un solo lenguaje para el núcleo, el escritorio, el teléfono y el servidor. Las ventanas las dibuja el
  visor web del sistema (WebView2, WebKitGTK, WKWebView), así que el programa pesa poco y la interfaz es la misma en todas
  partes.
- **Los archivos nunca pasan por el servidor.** Las reglas y la actividad las cumplen y las cuentan los propios equipos, en los
  dos extremos de cada envío. El precio es que alguien decidido puede salirse; a cambio, el servidor no puede leer nada.
- **Compatible hacia atrás.** La 0.2 rechaza campos desconocidos en los mensajes, pero ignora capacidades desconocidas en
  `HELLO`: todo lo nuevo se anuncia por ahí.
- **En Linux, la app va en una biblioteca** (`libaltoque_app.so`) y `AlToque` solo la abre. Si al sistema le falta WebKitGTK,
  puede decirlo y ofrecer instalarlo; de otro modo, quien venía de la 0.2 (que no lo necesitaba) vería que no abre y ya.
- **Una carpeta portable se actualiza a sí misma** renombrando sus archivos al cerrarse. Las instaladas usan Velopack.
- **Puertos**: TCP 45831 (si está ocupado, otro libre que se anuncia), UDP 45832 y, el servidor, TCP 45833.
