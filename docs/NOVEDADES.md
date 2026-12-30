# Novedades

## 0.4.2

- Los textos de la app usan los términos habituales. **Compañeros** ahora se llama **Contactos**, y también cambian, entre otros,
  *Recientes*, *Equipos cercanos*, *Ocultar*, *Minimizar*, *Favoritos* y *Mostrar en la carpeta*. Todo funciona igual que antes.

## 0.4.1

Una versión para que nada se pierda por el camino: ni archivos, ni chats, ni contactos.

**Enviar**

- **Enviar con Al Toque** sobre muchos archivos los manda todos. Antes Windows los entregaba de a poco y solo salían los últimos.
- A una misma persona se le puede mandar todo lo que haga falta de una vez: lo que no cabe espera en su fila y va saliendo. Antes, del
  cuarto envío en adelante fallaban.
- Recibir varios envíos a la vez no hace fallar a ninguno. Antes, al empezar uno se podía borrar lo que acababa de llegar de otro.
- Si la red se corta justo después de aceptar un envío, también sigue solo al volver. Antes fallaba.
- Un envío admite carpetas de hasta 100 000 archivos. Antes fallaba alrededor de los 16 000.
- Un nombre que el otro sistema no acepta («Captura 10:30.png» en Windows) se guarda con uno parecido. Antes no llegaba nada.
- Si algún archivo no se puede leer, llegan los demás y a los dos les sale cuáles faltan, para reintentarlos. Antes salía todo como
  recibido.

**Conectarse**

- **Se acabó el aviso de «Confío en esta red».** Al Toque recibe y se deja ver en cualquier red desde que se abre. Antes, donde Windows
  marca la red como pública, nadie aparecía hasta pulsarlo, y había que repetirlo cada vez que se encendía el equipo.
- *Permitir* en el firewall vale para todas las redes, y también si antes se le había dicho que no a Windows.
- **Sin permiso de administrador.** Si el firewall de Windows no deja entrar a Al Toque en un equipo, basta con que en el otro sí:
  se encuentran, se conectan y se envían en los dos sentidos. Hace falta que ambos tengan esta versión.
- Si no aparece nadie, la app dice qué puede ser y ofrece permitirse en el firewall.
- Al volver la red se recibe en el acto. Antes, los primeros segundos, a los demás les salía que ese equipo no acepta envíos.

**Tus datos**

- Tus contactos, tus chats y tus ajustes tienen ahora una copia, que vuelve sola si el archivo se daña.
- Si al abrir no se pueden leer, no se borran: Al Toque empieza aparte, lo avisa, y vuelve a lo de siempre en cuanto se pueda.
- Una actualización que deja de avanzar se corta y se puede repetir. Antes se quedaba en «Descargando».
- Si la carpeta de lo recibido está en otro equipo que no responde, la ventana se abre igual de rápido.

**Servidor**

- Descargar varios archivos en un `.zip`: van todos, también los que se llaman igual, y si alguno no se pudo leer, dentro va una nota
  que dice cuál.
- Subir desde el panel aguanta los cortes: espera a que vuelva la conexión y sigue solo. Lo que no se pudo añadir queda en una lista,
  con su motivo, para reintentarlo.
- Si un archivo cambia mientras alguien lo descarga, la descarga empieza de nuevo en vez de mezclar los dos.
- El servidor ya no se actualiza mientras haya algo subiendo o bajando.
- Su identidad, sus ajustes y los equipos unidos tienen copia. Si aun así no puede abrirlos, lo explica en el panel en lugar de empezar
  como si fuera otro.
- En Windows se puede instalar otra vez, encima o después de quitarlo. Antes podía quedar apagado, o borrarse solo al reiniciar el
  equipo.

Se sigue entendiendo con las versiones anteriores, desde la 0.2.2.

## 0.4.0

**Tu foto de perfil**

- Toca tu avatar en **Ajustes** y elige **Subir una foto**. La mueves y la acercas hasta que quede como quieres, y tus contactos
  la ven en unos segundos. Para volver a tu personaje, **Quitar**.
- Solo la ven tus contactos. Quien está cerca y no lo es, quien tenga una versión anterior y el servidor de la red ven tu personaje.
- Solo viaja el recorte: ni el resto de la imagen, ni dónde ni con qué cámara se tomó.
- Sirven JPG, PNG, WebP, GIF y BMP.

**Personajes e íconos nuevos**

- Los 24 personajes están dibujados desde cero, en estilo cómic y sobre una ficha con tu color. Parpadean, se alegran, se duermen
  cuando alguien se desconecta y celebran cuando llega un envío.
- Todos los botones estrenan íconos propios, en dos tonos, que se distinguen mejor en pequeño.
- Cada quien conserva el personaje que ya tenía.

## 0.3.1

**Conectarse con alguien, a la primera**

- Si las dos personas pulsan **Conectar** casi a la vez, ahora es una sola conexión y a las dos les sale el mismo número. Antes se
  cruzaban dos y a una de ellas le fallaba.
- Si nadie respondió a tiempo se puede volver a pedir enseguida. Antes el otro equipo dejaba de atender durante diez minutos, y al
  reintentar salía «Ese equipo no acepta solicitudes ahora».
- Cerrar la ventana y volver a pedirlo ya no le borra el aviso a la otra persona.
- Varias personas pueden pedirte conectar al mismo tiempo.
- Cuando no se puede, la app dice por qué y qué hacer.
- **Volver a conectar**, en el menú de cada contacto, por si a uno de los dos se le borró el otro. La conversación se conserva.
- En Windows, tras un corte de la red o después de pausar la recepción, la app podía quedar en un puerto que el firewall no deja
  pasar: los demás la veían, pero no conseguían conectarse ni enviarle nada.
- Ya no aparece quien solo se ve por una VPN, con quien no habría forma de conectarse. Y si tu PC comparte su Wi-Fi, quien se une a
  ella ya puede conectarse contigo.
- **Con un código**, junto a los equipos cercanos, para llegar a quien no sale en esa lista. Ahí también puedes escribir la dirección de un
  servidor de Al Toque: antes no lo encontraba.

Para notarlo todo conviene que los dos equipos tengan esta versión, aunque se sigue entendiendo con la 0.3.0 y con la 0.2.2.

## 0.3.0

Al Toque está hecho de nuevo por dentro y por fuera. Si ya lo tenías en Windows, Linux o macOS se actualiza solo, y tus
contactos, chats y ajustes se quedan como están.

**Lo nuevo en la app**

- Un solo panel, con menos botones: tus contactos arriba, lo que está pasando debajo. Suelta un archivo sobre alguien y listo.
- La conversación se puede fijar en una esquina de la pantalla, y ahí mismo ves las fotos y respondes.
- Claro u oscuro según tu sistema, o como prefieras.
- Al esconderla deja libre la barra de tareas: queda en su ícono, junto al reloj, y sigue recibiendo.
- Ligera: escondida se queda en unos pocos megas de memoria, y al abrirla sigue donde estaba.

**Versión servidor**

Si tienes un equipo siempre encendido, ahora puede dar servicio a toda la red:

- Almacenes de archivos que todos pueden ver, filtrar y descargar, y que solo se cambian desde el servidor.
- Un registro de lo que se envía: quién, a quién, cuándo y cuánto pesaba. Nunca el contenido.
- Reglas sobre qué se puede enviar y entre quiénes.
- Las actualizaciones de Al Toque se descargan una vez y se reparten en la red.

Cada equipo decide si se une. Los archivos entre personas siguen yendo directo y cifrados. Cómo instalarla:
[guía del servidor](https://github.com/Krost22/Al-Toque/blob/v0.3.0/docs/SERVIDOR.md).

**Antes de actualizar**

- **Android**: el teléfono sigue por ahora con la 0.2.2, que se entiende con esta. Si te avisa de una versión nueva, ciérralo: la
  suya llegará más adelante.
- **Linux**: ahora usa WebKitGTK 4.1. Si a tu sistema le falta, Al Toque lo dice al abrirse y ofrece instalarlo.
- Se entiende con la 0.2.2, así que no hace falta que todos actualicen a la vez.
