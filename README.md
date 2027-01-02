# DaiBot para Kick y Twitch

Bot para varios canales de Kick y de Twitch, con comandos de chat, cola de YouTube/video, TTS, sorteos, bingo y overlay para OBS. Cada canal vive en una sola plataforma: un canal de Twitch tiene su propio overlay, cola, voces, bingo y comandos, separado de cualquier canal de Kick aunque se llame igual. Ver [Twitch](#twitch).

La mascota original es **DaiBot**, un ninja veloz electrónico y programador con identidad gamer. Su imagen compartida en `overlay/daibot.svg` se usa en la conexión del canal, el bingo, los comandos, los iconos de la aplicación y el logo de la barra superior del overlay. Este logo local no depende de la URL de una foto de perfil externa.

## Funcionamiento

```text
Kick   -> webhook firmado (RSA)         -┐
Twitch -> EventSub firmado (HMAC-SHA256) -┴-> inbox PostgreSQL -> comandos del canal
                                                              -> Socket.IO -> overlay OBS
OAuth Kick / Twitch -> PostgreSQL -> estado y tareas del canal
```

Kick y Twitch comparten el mismo núcleo (`platform.rs`, `chat.rs`): cada plataforma convierte sus eventos a un `ChatMessage` común y recibe las respuestas por `chat::send`, que publica en la plataforma del canal. Los canales se identifican por plataforma + nombre (`channels` tiene clave `(platform, slug)`); en memoria y en Socket.IO la clave de un canal de Kick es su slug, y la de uno de Twitch, `twitch:<login>`.

Cada canal es independiente: su cola, voces, bingo, sorteo, baneos y overlay solo reaccionan a su propio chat. Los eventos de un canal se procesan en orden, y los de canales distintos en paralelo (hasta 3 a la vez), así que un canal lento no frena a los demás. Las búsquedas de `!play nombre` corren aparte, una por canal.

El backend usa Rust, Axum, socketioxide y sqlx. `pixel.html` carga `app.js` y `style.css`; esos son los archivos que debes editar para cambiar el overlay. El reproductor utiliza la [API oficial de YouTube](https://developers.google.com/youtube/iframe_api_reference).

EventSub es la única entrada de chat y alertas. En Kick se verifica la [firma RSA](https://github.com/KickEngineering/KickDevDocs/blob/main/events/webhook-security.md), el timestamp y el ID de entrega; en Twitch, la [firma HMAC-SHA256](https://dev.twitch.tv/docs/eventsub/handling-webhook-events/) con `TWITCH_EVENTSUB_SECRET` y una antigüedad máxima de 10 minutos. Pusher ya no forma parte del servidor activo.

## Conectar un canal y OBS

1. Abre la raíz del servicio y pulsa **Conectar con Kick**.
2. Autoriza la app y copia la URL completa de la pantalla de éxito, incluido `#token=...`.
3. En OBS agrega una Browser Source de 1920×1080 y activa **Controlar audio vía OBS**. Déjalo siempre activado: cambiarlo recarga la fuente y reinicia la canción.
4. Para escuchar tú también la música y las voces, abre **Propiedades avanzadas de audio** en el mezclador y pon la fuente en **Monitorización y salida**. El dispositivo se elige en **Ajustes → Audio → Avanzado**. Si se oye doble en el stream, el audio del escritorio también está capturando la monitorización: siléncialo o monitoriza en otro dispositivo.

La URL privada tiene este formato:

```text
https://tu-servicio/pixel.html?ch=tu_canal#token=TOKEN_GENERADO
```

Conserva esa URL en OBS. El token autoriza solo reproducción, no comandos de panel, y se envía en el handshake de Socket.IO. Un único socket autorizado controla video y TTS por canal. Una segunda fuente espera a que la primera se desconecte.

La URL sin token muestra chat y estadísticas, pero no reproduce audio/video ni puede avanzar la cola. Los canales registrados antes de esta actualización deben volver a conectarse por OAuth para obtener su URL privada. `index.html` conserva canal y token al redirigir.

Si el navegador bloquea autoplay, interactúa con la fuente de OBS. La pantalla muestra el estado de conexión y errores de reproducción. Los videos se reproducen completos, sin límite de duración. Si OBS recarga la fuente, el video actual se retoma unos segundos antes de donde iba: la posición se guarda cada 2 s en el almacenamiento local del navegador de la fuente y se borra cuando el video termina.

### Nitidez y resolución del overlay

La composición conserva su lienzo lógico 16:9 de 1920×1080, pero se renderiza al tamaño de la ventana mediante `zoom` nativo cuando el navegador lo admite, evitando ampliar todo el overlay como una única capa transformada. Texto, controles e ilustraciones SVG se ajustan a la resolución de salida, desde 1280×720 hasta 7680×4320 (8K), sin limitar el escalado a 1080p. En navegadores sin soporte se mantiene el ajuste mediante transformación. En pantallas verticales, 16:10 o ultrapanorámicas se centra el lienzo completo, sin estirarlo ni recortarlo, dejando transparente el espacio sobrante; no se reorganizan los paneles.

Para obtener la mejor calidad en OBS, configura el **ancho y alto de la fuente de navegador con la resolución del lienzo de salida**: 1920×1080 para Full HD, 2560×1440 para QHD, 3840×2160 para 4K o 7680×4320 para 8K. Evita ampliar una fuente capturada a 1080p para cubrir una salida 4K/8K: OBS ampliaría sus píxeles ya capturados. Mantén la aceleración por hardware del navegador si tu equipo la admite. El coste de GPU aumenta con la resolución; 8K requiere hardware adecuado. Los avatares externos, emotes y videos siguen limitados por la resolución original disponible; YouTube selecciona su calidad automáticamente.

El overlay principal usa un diseño original de «golpe de viñeta»: azul eléctrico, amarillo, magenta y turquesa planos (sin degradados), bordes de tinta completos, sombras desplazadas y movimiento con curvas cúbicas personalizadas. Combina Bangers en la marca, títulos, alertas y rótulos con Manrope en mensajes, controles y datos; esta combinación es una excepción solicitada a la regla de una sola tipografía de la skill. Ambas fuentes se cargan de Google Fonts con `display=swap` y alternativas locales. El chat se muestra como bocadillos de cómic de hasta dos líneas con etiqueta de nombre; el bingo usa la última bola sobre un estallido y casillas de alto contraste. El centro del lienzo 1920×1080 permanece transparente para el juego, sin marco de cámara. La topbar queda a 16 px del borde superior y muestra el nombre del canal. El panel `music` entra desde la derecha cuando el reproductor autorizado tiene contenido visible y se oculta al vaciar la cola, ocultarlo o desconectarse.

Todos los paneles comparten una sola inclinación (`--tilt`, −4°), sin rotaciones sueltas: la barra superior y el reproductor se alinean al mismo borde superior (`--edge-top`) y el chat y los consejos al mismo borde inferior (`--edge-bottom`). Las etiquetas pequeñas (En vivo, Pedido por, Ahora suena, En cola) usan al menos 14 px para leerse en la captura de OBS. El avatar del canal (`overlay/daibot.svg` por defecto, o cualquier avatar configurado mediante `?avatar=...` o `avatar_url`) se muestra con mejoras brutalistas (placa blindada, borde de tinta y doble sombra sólida) tanto en la barra superior como en el cabezal del chat y las alertas. Este arte es decorativo y no intercepta clics.

El chat usa viñetas oscuras con acentos alternados, las alertas un panel de impacto y el bingo una bola amarilla con ráfagas radiales y las 75 casillas. Al ganar, el cartón verificado sustituye el tablero y el historial para no tapar el chat. Las animaciones y transiciones se desactivan con movimiento reducido; en ese modo se muestra solo el primer consejo, sin superponer los consejos rotativos.

### Tema alternativo «V-Saturn»

`vsaturn.html` es el mismo overlay con otra piel. En Kick se elige en la pantalla de conexión o cambiando solo la página de la URL privada (`https://tu-servicio/vsaturn.html?ch=tu_canal#token=...`); en Twitch es la única. Comparte `app.js`, así que conserva toda la funcionalidad; sus estilos están en `vsaturn.css`.

Es una gráfica de transmisión deportiva: bloques sólidos en grafito, como los de un marcador, y una sola familia tipográfica (Archivo), ancha y pesada en los nombres. El color de la plataforma (verde de Kick, violeta en Twitch) se reserva para lo que informa: «En vivo», seguidores, comandos y la última bola del bingo. Un anillo rodea el avatar en la barra y en las alertas, y también la bola del bingo. No hay escenario: todo lo que no es una pieza queda transparente.

Está hecha para leerse en el stream comprimido y en un móvil. Ningún texto baja de 18 px y todo va sobre una placa (texto 16,8:1, texto apagado 9,6:1 sobre la placa y 8,1:1 sobre los bloques). La barra, el chat y los consejos respetan una zona segura de 96 px a los lados y 48 px arriba y abajo; el reproductor va a 32 px de la esquina superior derecha para liberar el juego. Las animaciones solo usan `transform` y `opacity`, y no usa `backdrop-filter`, `color-mix()` ni las propiedades sueltas `translate`/`rotate`, que no entienden las versiones antiguas de OBS.

- **Alertas:** un bloque de color entra desde la izquierda con el avatar y su anillo se expande (dos veces con suscripciones regaladas). Verde o violeta para seguidores, blanco para suscripciones y ámbar para regalos; el tipo también se lee en la etiqueta.
- **Chat:** cada mensaje ocupa solo el ancho de su texto y cada usuario conserva el color de su nombre.
- **Reproductor:** los botones aparecen al pasar el mouse (con **Interactuar** en OBS) y no se ven en el stream. En cada canción, el ecualizador se mueve 8 s y descansa.
- **Bingo:** las bolas cantadas quedan en blanco y la última, en el color de la plataforma.

No tiene animaciones de ambiente, así que `lite=0` no cambia nada en esta piel.

Parámetros: `chat=1`, `avatar=...`, `commands=1`, `motion=reduced` (quita todo el movimiento, porque OBS no informa la preferencia del sistema) y `preview=1` (simula un juego detrás para revisar la legibilidad; no lo uses en OBS). Para diseñar sin servidor: `vsaturn.html?demo=1&preview=1&chat=1`.

En todas las pieles, las alertas hacen cola y se muestran de una en una, así que una ráfaga de follows ya no se pisa. Los comandos del chat (`!play`, `!s`, …) no aparecen en el overlay salvo con `commands=1`, y los avisos de conexión o de error se retiran solos a los 8 s para no quedarse en el stream; solo el aviso de canal faltante permanece.

El modo ligero está activo por defecto; para ver las animaciones completas añade `&lite=0` a la URL de OBS. El modo ligero quita todo el movimiento continuo: pulso de «En vivo», vinilo, barras, tambor del bingo y desplazamiento del título. Conserva las entradas de chat, alertas y paneles. Los consejos siguen rotando cada 9 s, pero sin animación, así que la página queda quieta entre eventos y no compite con el juego por la GPU. Para reducir aún más el consumo, en la fuente de navegador activa **Usar velocidad de fotogramas personalizada** a 30 fps y **Apagar la fuente cuando no sea visible**.

El chat conserva emojis Unicode y convierte los emotes de Kick (`[emote:ID:NOMBRE]`) en imágenes del CDN oficial, incluidos emotes animados. Si una imagen falla, muestra su nombre y un aviso. El resto del mensaje se renderiza como texto, nunca como HTML.

Para usar el mouse, haz clic derecho en la fuente de navegador de OBS y selecciona **Interactuar**. Los botones de la topbar permiten mostrar/ocultar el reproductor sin parar el audio, mostrar el chat (oculto por defecto; también con `?chat=1`), consultar la cola y ajustar por separado el volumen de la música (empieza al 85 %) y el de las voces TTS (empieza al 100 %). Escape cierra los menús. En Kick, los volúmenes se guardan en el canal y se conservan al recargar; en Twitch, y el resto de preferencias en ambas, son locales a esa fuente y se restablecen al recargar. No otorgan permisos de panel. La imagen compuesta de OBS no es una ventana interactiva encima del juego: los clics del juego no llegan al overlay.

La fuente autorizada también puede reiniciar la canción actual, pausar/reanudar y pasar a la siguiente mediante el avance validado por ID y versión. El vinilo y las barras de la topbar se animan durante la reproducción (son decorativos, no un analizador de audio). Reiniciar conserva la pausa. Una vista pública no puede usar estos controles.

### Paneles de OBS: chat, stream y música

La pantalla de conexión muestra las URLs privadas de los paneles (el de música, solo en Kick), pensadas para **Docks → Docks de navegador personalizados** de OBS:

- `dock-chat.html?ch=tu_canal#token=PANEL`: chat completo en vivo (comandos, respuestas de DaiBot, insignias, colores y emotes), con filtros locales y un campo para escribir en el chat **como el canal**.
- `dock-stream.html?ch=tu_canal#token=PANEL`: estado del directo y espectadores, edición del título (1–140 caracteres) y búsqueda/cambio de categoría. Los cambios se guardan en Kick con `PATCH /public/v1/channels`.
- `dock-music.html?ch=tu_canal#token=PANEL` (solo Kick): canción actual con pausa, anterior y siguiente; volumen y silencio separados para la música y para las voces y alertas; y la cola, con opción de quitar canciones. Nada de esto recarga el overlay ni reinicia el video.

Con **Bajar la música cuando suena una voz** (activado por defecto), la música baja al 25 % de su volumen mientras suena una voz o una alerta y luego vuelve sola. Los volúmenes se guardan en `channels.audio_state`. El dock de música habla por Socket.IO (`panelCommand`, con el token en cada orden), y el overlay activo le informa si está sonando, en pausa o cerrado.

Los de chat y stream usan el `panel_token` del canal, que viaja en el fragmento y se envía como `Authorization: Bearer` a `/api/dock/:clave/{stream,categories,chat}` (la clave es el slug en Kick o `twitch:<login>` en Twitch). Son respuestas `no-store` y `no-referrer`. Cambiar el stream requiere el scope `channel:write`: **los canales conectados antes de esta versión deben volver a conectarse** con Kick. El token de panel se conserva al reconectar, así que las URLs de los docks no cambian.

## Twitch

### Conectar un canal de Twitch

1. Abre la raíz del servicio y pulsa **Conectar con Twitch** (`/auth/twitch`). Twitch siempre muestra su pantalla para elegir la cuenta.
2. La pantalla de éxito muestra tres URLs privadas, igual que en Kick. El overlay usa V-Saturn (Mecha Bay es solo de Kick):
   - `vsaturn.html?tw=tu_login#token=…`: overlay para OBS (1920×1080). Cualquier otra página del overlay abierta con `?tw=` redirige a V-Saturn.
   - `dock-chat.html?tw=tu_login#token=…` y `dock-stream.html?tw=tu_login#token=…`: docks de OBS.
3. Si pierdes las URLs o cambias tu nombre en Twitch, vuelve a conectar: el canal se renombra solo y conserva tokens, ajustes, cola y baneos. Las URLs cambian porque llevan tu login, pero sus tokens son los mismos.

El streamer autoriza `channel:bot` (que la cuenta bot lea y escriba en su chat), `moderator:read:followers` (alertas y total de seguidores), `channel:read:subscriptions` (alertas de suscripciones) y `channel:manage:broadcast` (título y categoría desde el dock).

### Cuenta bot DaiBotsito

Las respuestas en Twitch las escribe la cuenta **`daibotsito`** (ID 1609918794), con la insignia de bot de chat. Se autoriza **una sola vez** abriendo `/auth/twitch/bot` con la sesión de `daibotsito` iniciada en Twitch; cualquier otra cuenta se rechaza. Su token se guarda en la tabla `bot_accounts`, se valida cada hora y se renueva solo. Pide `user:read:chat`, `user:write:chat` y `user:bot`.

Los mensajes del bot se envían con `POST /helix/chat/messages` y el token de app, uno a la vez por canal y con al menos 1,5 s entre ellos (el límite de Twitch para una cuenta que no es moderadora, 20 cada 30 s). Se cortan en 500 caracteres. El dock de chat de un canal de Twitch también escribe como DaiBotsito, porque el canal no autoriza escribir como él.

### Eventos

Cada canal de Twitch se suscribe por webhook (`/twitch_webhook`, token de app) a `channel.chat.message` (como DaiBotsito), `channel.follow` v2, `channel.subscribe`, `channel.subscription.message`, `channel.subscription.gift`, `stream.online` y `stream.offline`. Las notificaciones entran al mismo inbox que Kick, con `platform='twitch'`. Si la cuenta bot no está autorizada, se crean las demás suscripciones y la del chat se reintenta hasta que lo esté.

En un chat compartido (Shared Chat), Twitch entrega a cada canal una copia de los mensajes de los demás. DaiBot las descarta por `source_broadcaster_user_id`: un `!play` solo suena en el overlay del canal donde se escribió, y los mensajes de los otros canales no aparecen en el overlay ni en el dock.

Además, cada 60 s se consultan el estado del directo y el total de seguidores (`/helix/streams`, `/helix/channels/followers`), o cada 5 minutos si el canal no tiene ningún overlay ni dock abierto; y al arrancar, el nombre visible y la foto del canal para el overlay. Los tokens de los canales se validan cada hora con `/oauth2/validate`, como exige Twitch.

### Permisos y diferencias con Kick

- El streamer (por ID) y los moderadores (insignia `moderator`) tienen permisos de dueño, igual que en Kick.
- **`sr_dai_twitch`** (ID 701010126) tiene acceso total en todos los canales de Twitch, el equivalente a `seniordai` en Kick. Se comprueba por ID, porque en Twitch el nombre se puede cambiar.
- Los mensajes de DaiBotsito se ignoran (por ID) para que no se responda a sí mismo.
- Los emotes de Twitch llegan separados del texto; el overlay arma la imagen desde `static-cdn.jtvnw.net` a partir del ID, que solo puede tener letras, números y `_`.
- El nombre que se muestra es el visible si solo cambia mayúsculas respecto al login; si no (otros alfabetos), el login, para que `!ban` funcione.
- Bingo: el enlace de `!carton` lleva `ch=twitch:<login>` y el espectador inicia sesión con Twitch (`/auth/bingo/twitch/callback`, sin permisos; el token se revoca al leer el login). La sesión recuerda la plataforma: una cuenta de Kick con el mismo nombre no abre un cartón de Twitch.

Si faltan las variables `TWITCH_*`, Twitch queda desactivado (con un aviso en el log) y Kick funciona igual.

## Comandos

| Comando | Función |
|---|---|
| `!play URL` / `!play nombre y artista` | Agregar un video de YouTube o un enlace directo MP4/WebM, o buscar una canción en YouTube; 30 s por usuario |
| `!cola` | Ver próximos videos; 30 s global |
| `!quitarme` | Quitar tu primer video |
| `!misongs` | Ver tus videos; 15 s por usuario |
| `!voces` | Listar las voces y cómo usarlas; 20 s global. Incluye `!jacinta` y `!chichero` si Fish Audio tiene clave configurada |
| `!s TEXTO` | Voz masculina al azar (Jorge o Alex); cooldown compartido de 15 s |
| `!camila TEXTO`, `!dalia TEXTO`, `!jorge TEXTO`, `!alex TEXTO` | Voces TTS oficiales; cooldown compartido de 15 s |
| `!narrador TEXTO`, `!epico TEXTO`, `!comedia TEXTO` | Voces TTS oficiales con prosodia genérica; «usuario dice: texto» |
| `!jacinta TEXTO` | Voz autorizada de Fish Audio; requiere `FISH_AUDIO_API_KEY` |
| `!chichero TEXTO` | Locutor chichero peruano, voz pública de Fish Audio; requiere `FISH_AUDIO_API_KEY` |
| `!dado`, `!8ball PREGUNTA` | Entretenimiento |
| `!ruleta` / `!bingo abrir` | Dueño: abrir un bingo de 75 bolas e inscripciones |
| `!carton` | Registrar un cartón 5×5 y recibir el enlace personal para verlo y marcarlo; repetir devuelve el mismo enlace |
| `!bingo iniciar` / `!bingo cancelar` | Dueño: cerrar inscripciones e iniciar bolas cada 10 s, o cancelar |
| `!bingo` | Reclamar victoria: el servidor comprueba fila, columna o diagonal del cartón registrado |
| `!participar` / `!sorteo` | Entrar al sorteo abierto |
| `!uptime` | Tiempo desde el inicio real del stream, si está disponible |
| `!seguidores` | Total y meta, si Kick proporciona ese dato |
| `!discord`, `!redes`, `!pc`, `!horario`, `!comandos` | Información |
| `!disco` / `!disco on` / `!disco off` | Dueño: alternar, encender o apagar las luces de fiesta sobre todo el overlay |
| `!ban usuario` / `!unban usuario` / `!baneados` | Dueño: bloquear a un usuario de todas las funciones del bot y del overlay, desbloquearlo o listar los baneados |

Solo la identidad del broadcaster, verificada por su ID en el webhook firmado, puede usar `!von`, `!voff`, `!vstop`, `!skip` / `!next` y `!sorteo abrir|cerrar|ganador`. El skip modifica la cola en el backend incluso sin overlay conectado.

### Luces de fiesta

`!disco on` enciende y `!disco off` apaga (`!disco` solo alterna) sobre **todo el overlay** un show de luces de fiesta vernácula peruana con paleta chicha fosforescente (fucsia, amarillo, naranja, verde, cian y violeta): seis cabezas móviles que barren desde arriba, manchas de color que recorren el escenario, cuatro láseres desde las esquinas inferiores, guirnaldas de focos arriba y abajo que se encienden en cadena, un pulso suave a 128 BPM (por debajo de tres destellos por segundo, sin estrobo de pantalla completa) y el marco del video brillando con los mismos colores. Es una capa decorativa (`overlay/lights.css`) por encima del chat, el reproductor y la barra, pero por debajo de las alertas; no intercepta clics, no cambia el audio y funciona en `pixel.html` y `vsaturn.html`. Solo anima `transform` y `opacity` para que la GPU la componga barata. Se anima también en modo ligero porque la pidió el streamer; con movimiento reducido se queda quieta. El estado vive en memoria del servidor: los overlays que se conectan lo reciben al instante, y al reiniciar el backend vuelve a apagado.

### Baneos del chat

`!ban usuario` (con o sin `@`) bloquea a esa persona en el canal: sus mensajes siguen apareciendo en el chat del overlay, pero solo como texto apagado y sin emotes, y el bot ignora todos sus comandos (`!play`, voces TTS, sorteo, bingo, `!carton`, etc.). Al banear se retiran sus canciones de la cola (incluida la que suene) y su inscripción del sorteo abierto, y sus follows dejan de disparar alertas y voces. Las suscripciones y regalos sí se siguen anunciando. El baneo también aplica a moderadores; el broadcaster, `seniordai` (Kick) y `sr_dai_twitch` (Twitch) no se pueden banear. `!unban usuario` lo revierte y `!baneados` lista los bloqueados. Se guarda en PostgreSQL (tabla `chat_bans`) y sobrevive a reinicios y reconexiones del canal. No banea a nadie en Kick ni en Twitch: solo en DaiBot. Los baneos son de cada canal y plataforma.

Los moderadores del canal tienen exactamente los mismos permisos que el broadcaster: todos los comandos (incluidos `!set` y el control del bingo) y sin cooldowns. Se reconocen por la insignia `moderator` que Kick envía con cada mensaje en el webhook firmado, así que no se puede suplantar y quitar el rol de moderador en Kick revoca el acceso desde su siguiente mensaje.

Excepción: el usuario de Kick `seniordai` tiene los mismos permisos que el broadcaster en **todos** los canales y no está sujeto a cooldowns. Puede usar todos los comandos, incluidos `!set` y el control del bingo. El nombre llega en el webhook firmado de Kick, así que no se puede suplantar.

### Bingo Aero

El dueño abre con `!bingo abrir` (o `!ruleta`). Los participantes escriben `!carton` antes del inicio: el bot responde con un enlace personal a una página Aero con su cartón 5×5. El chat no abre pestañas automáticamente; cada participante pulsa su enlace. La página permite marcar/desmarcar números, guarda las marcas en ese navegador si el almacenamiento está disponible y señala las bolas sorteadas consultando el servidor cada 3 segundos. `LIBRE` ya cuenta. Repetir `!carton` devuelve el mismo enlace incluso durante la partida.

El cartón incluye luces ambientales, una mascota flotante y efectos originales de impacto con estética de cómic: azul eléctrico, amarillo y magenta, entradas diagonales, rebote al marcar números y una ráfaga radial para cada nueva última bola (sin repetirla en consultas sin cambios). Los efectos se generan con CSS y la API de animaciones del navegador, sin cargar videos, imágenes externas ni audio. Una línea lista para reclamar se destaca en verde. Las animaciones y transiciones se desactivan si el sistema o navegador tiene activada la preferencia de movimiento reducido.

El enlace se publica en el chat, pero **solo su dueño puede ver el cartón tras iniciar sesión con Kick**. El backend verifica el nombre de la cuenta autorizada mediante `/users` de Kick y lo compara con quien registró el cartón; un enlace copiado no basta. Este OAuth de espectadores solo solicita `user:read`: no registra canales, no cambia el stream ni conserva tokens de acceso de Kick. La sesión usa una cookie HttpOnly, SameSite=Lax y Secure con HTTPS, dura 8 horas y se pierde al reiniciar el backend. El estado OAuth es de un solo uso, está ligado al navegador, utiliza PKCE y caduca a los 10 minutos.

**Configuración de Kick:** añade `https://TU-DOMINIO/auth/bingo/callback` a las URLs de retorno autorizadas de la misma aplicación (además de `/auth/callback`, usado para conectar el canal). Configura `BASE_URL` con la URL pública HTTPS del backend para que los espectadores puedan abrir sus enlaces; `localhost` solo sirve en tu computadora. El token aleatorio del cartón queda invalidado al cancelar, abrir otra partida, reiniciar el backend o reconectar el canal. Se envía en el fragmento del enlace y en un encabezado al consultar `/api/bingo/:slug`, no en parámetros de la URL de la API. Las marcas siguen siendo locales al navegador, no se sincronizan entre dispositivos.

Las marcas manuales son una ayuda visual y no modifican el cartón ni las bolas sorteadas. La página indica si las bolas reales completan una línea, pero el participante debe escribir `!bingo` en el chat para reclamar y el servidor vuelve a verificarlo. Las columnas usan los rangos 1–15, 16–30, 31–45, 46–60 y 61–75. Hay un único cartón por usuario, hasta 1000 participantes, y un cooldown compartido de 5 s para sus comandos de bingo.

`!bingo iniciar` cierra inscripciones y saca una bola cada 10 segundos sin repetir, incluso sin OBS conectado. El overlay muestra la última bola sobre una ráfaga radial, cinco resultados recientes y las 75 casillas resaltadas; el botón `bingo` de la topbar permite ocultarlo localmente. Al reconectar recibe el estado completo.

Para ganar se escribe **`!bingo`**, sin números ni nombre ajeno. El servidor verifica el cartón del autor contra las bolas realmente sorteadas y acepta únicamente la primera reclamación válida de fila, columna o diagonal. Detiene el sorteo, anuncia al ganador en chat y muestra su cartón con la línea ganadora resaltada. Una reclamación falsa explica el rechazo y no cambia la partida. Tras las 75 bolas aún se puede reclamar.

`!bingo cancelar` limpia la partida; tras una victoria se puede abrir otra. Las partidas son temporales y por canal: **reiniciar el backend o reconectar la cuenta de Kick cancela la partida y sus cartones**. No se guardan en PostgreSQL ni otorgan premios o sanciones automáticamente.

Las respuestas y la meta son campos por canal en PostgreSQL: `cmd_discord`, `cmd_redes`, `cmd_pc`, `cmd_horario`, `follow_goal`. Una reautorización conserva esos valores. No se leen de variables `CMD_*`.

Se aceptan videos directos MP4/WebM/MOV/M4V por HTTPS, con validación de URL y rechazo de direcciones locales literales. Un host DNS externo puede resolver o redirigir a otra dirección; usa enlaces de proveedores de confianza. La cola admite 100 elementos. TTS admite 500 caracteres (el máximo de un mensaje de Kick), 32 pendientes por canal y dos síntesis simultáneas en el proceso. La síntesis tiene timeout de 30 s; la caché conserva hasta aproximadamente 256 archivos durante 24 h y puede regenerarse.

Todos los comandos de voz del chat (incluidos `!s` y `!camila`) anuncian al autor con «usuario dice: mensaje» en la voz elegida. `!narrador`, `!epico` y `!comedia` son perfiles genéricos originales que ajustan voces oficiales de Edge TTS. `!jacinta` usa el modelo autorizado de Fish Audio configurado para esta voz y requiere la variable secreta `FISH_AUDIO_API_KEY`; el ID del modelo se incluye en el backend y la clave nunca debe guardarse en el repositorio. `!chichero` usa la misma clave y una voz pública del catálogo de Fish Audio ([«Locutor Peruano chichero»](https://fish.audio/m/ceb5af672bfa469db574a19b056217c2/)), subida por un usuario y sin licencia marcada: si su autor la retira, el comando deja de sonar. Las voces de Fish Audio se registran en `VOICES` de `backend/src/tts/fish_audio.rs`. Para pronunciar el nombre, se utilizan hasta 40 caracteres y se sustituyen separadores y símbolos por espacios. El prefijo no consume los 500 caracteres del mensaje. Las alertas automáticas y el TTS del panel conservan su texto original.

Fish Audio utiliza `s2.1-pro-free` con `latency: "low"` para priorizar una menor demora de generación (puede reducir la calidad), sin acelerar la voz: velocidad `1.0`, volumen sin aumento y normalización de volumen activada. Los ajustes del sitio web de Fish Audio no se aplican automáticamente a las solicitudes del bot. El overlay espera el MP3 completo; todavía puede haber demora por generación, red y mensajes pendientes. La caché de Fish Audio incluye el modelo y los parámetros de síntesis para no reutilizar audios de configuraciones anteriores.

## Desarrollo local

Requisitos: Rust 1.88.0, PostgreSQL, `edge-tts==7.3.1` y `yt-dlp==2026.8.19` en el PATH. Node 22 o posterior se usa para las pruebas del overlay.

`!play cervecita flor pileña` busca los primeros cinco resultados de YouTube mediante `yt-dlp`, sin clave API ni descargar audio. Selecciona el primero en el orden de relevancia de YouTube que tenga duración conocida y no sea un directo o estreno pendiente. La reproducción sigue usando el reproductor de YouTube y la cola habitual. No garantiza versiones exactas ni disponibilidad para incrustar: añade el artista o usa el enlace exacto. Hay dos búsquedas simultáneas como máximo y timeout de 25 s; los errores y bloqueos de YouTube se avisan en chat.

En Windows puedes usar el ejecutable oficial `yt-dlp.exe`; se detecta también en `%LOCALAPPDATA%\DaiBot\tools\yt-dlp.exe`. Configura `YT_DLP_PATH` con su ruta absoluta para otra ubicación si no está en el PATH. En servidores con Python se puede instalar `yt-dlp==2026.8.19` en el entorno del backend. La imagen de despliegue ya incluye esa dependencia.

Desde la raíz del repositorio, copia `.env.example` a `.env` y configura:

| Variable | Uso |
|---|---|
| `KICK_CLIENT_ID`, `KICK_CLIENT_SECRET` | Credenciales de la app OAuth de Kick |
| `TWITCH_CLIENT_ID`, `TWITCH_CLIENT_SECRET` | Credenciales de la app de Twitch (tipo **Confidential**); sin ellas Twitch queda desactivado |
| `TWITCH_EVENTSUB_SECRET` | Texto aleatorio de 10 a 100 caracteres con el que Twitch firma los webhooks (por ejemplo `openssl rand -hex 32`); no se configura en la consola de Twitch |
| `TWITCH_FULL_ACCESS_LOGIN` | Documenta la cuenta con acceso total en Twitch (`sr_dai_twitch`); el código la comprueba por su ID |
| `DATABASE_URL` | PostgreSQL; desarrollo y producción deben usar bases diferentes |
| `BASE_URL` | Origen público del servidor; si se omite usa `RENDER_EXTERNAL_URL` o localhost |
| `PORT` | Puerto HTTP/Socket.IO; por defecto 3000 |
| `OVERLAY_DIR` | Ruta de archivos del overlay; por defecto `../overlay` |
| `TTS_CACHE_DIR` | Directorio temporal de caché; opcional |
| `YOUTUBE_API_KEY` | Opcional, para el primer elemento de playlists; no hace falta para un video individual |
| `RUST_LOG` | Nivel de logs; por defecto info |

No hay claves de YouTube incluidas en el código. Si utilizabas la clave de la versión anterior, revisa restricciones y rotación en Google Cloud antes de habilitar playlists.

```powershell
cd backend
cargo run --locked
```

Registra en la app de Kick `BASE_URL/auth/callback` como redirect y `BASE_URL/kick_webhook` como webhook. En la app de Twitch (dev.twitch.tv/console, categoría *Chat Bot*, tipo *Confidential*) registra los redirects `BASE_URL/auth/twitch/callback`, `BASE_URL/auth/twitch/bot/callback` y `BASE_URL/auth/bingo/twitch/callback`; el webhook `BASE_URL/twitch_webhook` lo registra el propio servidor al suscribirse. Para recibir webhooks locales necesitas una URL HTTPS pública mediante un túnel. El flujo de registro es `/auth/kick`; el modo antiguo `--login` solo guarda tokens en `.env` y no registra canales del servidor actual.

Las migraciones versionadas se ejecutan al arrancar. Si falla una migración o la carga de canales, el servidor termina con error. Las tablas de una instalación anterior creadas sin sqlx se conservan mediante `CREATE TABLE IF NOT EXISTS`; respalda la base antes de actualizar.

## Verificación

```powershell
cargo +1.88.0 fmt --manifest-path backend/Cargo.toml --all -- --check
cargo +1.88.0 clippy --manifest-path backend/Cargo.toml --locked --all-targets -- -D warnings
cargo +1.88.0 test --manifest-path backend/Cargo.toml --locked
node --test tests/overlay.test.cjs
```

Las pruebas de integración marcadas con `#[ignore]` requieren PostgreSQL de pruebas y permiso para crear/eliminar schemas aislados. Incluyen OAuth de Kick y de Twitch simulados por HTTP, webhooks firmados de ambas plataformas, conexiones Socket.IO reales, aislamiento, renovación concurrente, fallos de DB y recuperación del inbox. Nunca las apuntes a producción:

```powershell
$env:TEST_DATABASE_URL = 'postgresql://postgres:postgres@localhost:5432/daibot_test'
cargo +1.88.0 test --manifest-path backend/Cargo.toml --locked -- --ignored
```

Para comprobar backup/restauración, instala `psql`, `pg_dump`, `pg_restore` y Python 3, configura `TEST_DATABASE_URL` y ejecuta `bash tests/backup_restore.sh`. Crea fixtures en un schema y una base desechables, comprueba configuración, tokens, cola e inbox restaurados y limpia sus datos. Requiere permiso para crear/eliminar bases; no prueba un backup de producción ni un rollback de imagen.

Antes de desplegar, valida en local desde `backend/`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` y, con `TEST_DATABASE_URL` apuntando a una base de pruebas, `cargo test -- --ignored`. Los tests del overlay se ejecutan con `node --test tests/overlay.test.cjs`. `tests/runtime.test.cjs` comprueba un backend ya iniciado (configura `DAIBOT_BASE_URL`); espera `/comandos.html`, que el Dockerfile copia al directorio del overlay.

La validación local del 3 de octubre de 2026 pasó con Rust 1.88.0 y Node 22.16.0 en Linux: 43 tests aislados, ocho integraciones con PostgreSQL 18.6, doce tests del overlay, cuatro del backend en ejecución, formato, Clippy y build release. Pasó el backup/restauración de fixtures y `/readyz` pasó de 200 a 503 al detener la DB y volvió a 200 al reiniciarla. CI usa PostgreSQL 16; su ejecución y la imagen Docker siguen pendientes porque esta sesión no tiene acceso al servicio Docker.

La validación del 15 de noviembre de 2026, tras integrar Twitch, pasó con Rust 1.88.0 (imagen del Dockerfile) y PostgreSQL 16: formato, Clippy, 107 tests aislados, 14 integraciones (incluidas las de Twitch contra un servicio simulado: conexión de canales y bot, EventSub firmado, respuestas espaciadas, docks, estadísticas y login del bingo), 53 tests del overlay y del cartón, y 4 del backend en ejecución. La prueba en vivo con el canal `sr_dai_twitch` confirmó las 7 suscripciones verificadas por Twitch y las respuestas de DaiBotsito en el chat.

Las pruebas del overlay simulan DOM y media: no sustituyen una sesión real de OBS/YouTube. Consulta [el plan de pruebas](PLAN_PRUEBAS_DESPLIEGUE.md) para la validación real y de carga.

## Despliegue

`Dockerfile` compila con Rust 1.88.0 y `--locked`, instala TTS en un entorno Python y ejecuta el servicio sin privilegios. `.dockerignore` excluye credenciales y builds locales.

### Railway (producción)

`railway.json` construye con el `Dockerfile`, comprueba `/readyz` y reinicia el servicio si falla. En el proyecto de Railway:

1. *New Project → Deploy from GitHub repo* con este repositorio.
2. *+ New → Database → PostgreSQL* en el mismo proyecto.
3. Variables del servicio del bot: `DATABASE_URL=${{Postgres.DATABASE_URL}}`, `KICK_CLIENT_ID`, `KICK_CLIENT_SECRET`, `TWITCH_CLIENT_ID`, `TWITCH_CLIENT_SECRET`, `TWITCH_EVENTSUB_SECRET` y `BASE_URL` con el dominio público (sin `/` final). `PORT` lo asigna Railway.
4. *Settings → Networking → Custom Domain*: añade el dominio y crea en tu DNS el CNAME que indique Railway (en Cloudflare, con el proxy desactivado hasta que Railway emita el certificado).
5. En la app de Kick: Redirect URL `<BASE_URL>/auth/callback` y webhook `<BASE_URL>/kick_webhook`.
6. En la app de Twitch: los tres redirects de [Desarrollo local](#desarrollo-local). Tras el primer despliegue, abre `<BASE_URL>/auth/twitch/bot` con la cuenta `daibotsito` para autorizar el bot.

Mantén una sola réplica.

### Render

`render.yaml` usa una instancia de web service pago y recibe `DATABASE_URL` como secreto para una base persistente, por ejemplo Supabase o PostgreSQL administrado pago. Ya no crea una base gratuita. Los servicios gratuitos y la base Free tienen límites que debes revisar en la [documentación de Render](https://render.com/docs/free).

Configura credenciales, base y `BASE_URL` en Render; registra ese origen en Kick y lanza staging primero. Los despliegues automáticos esperan a los checks de CI mediante [`autoDeployTrigger: checksPass`](https://render.com/docs/blueprint-spec). No se ha publicado ninguna versión desde esta revisión.

- `/healthz`: proceso HTTP activo.
- `/readyz`: proceso disponible y PostgreSQL responde; devuelve 503 si falla.
- `/metrics`: conteos de canales, sockets, TTS pendientes y webhooks recibidos/rechazados/duplicados/procesados. Los contadores se reinician al reiniciar el proceso.

Mantén una sola instancia. Durante un despliegue Render puede solapar instancias brevemente: las filas del inbox se bloquean con `FOR UPDATE SKIP LOCKED` y las escrituras de cola comprueban el estado anterior, pero Socket.IO y elección de reproductor siguen siendo locales. No hay soporte completo para varias réplicas. Para un stream crítico, actualiza en una ventana de mantenimiento hasta contar con coordinación y distribución de eventos entre procesos.

## Persistencia y recuperación

La cola, su versión, los IDs de elementos, visibilidad del video, configuración y tokens se guardan en PostgreSQL. Un reinicio recupera el primer video desde el comienzo; no guarda el segundo exacto de reproducción. Sorteos, cooldowns y TTS pendientes se reinician.

El webhook responde después de guardar el evento en un inbox. Reentregas con el mismo ID no insertan otro evento. La ejecución tiene semántica de **al menos una vez**: un crash después de enviar audio/chat y antes de confirmar la fila puede repetir un efecto. No se garantiza ejecución exactamente una vez de servicios externos. Los eventos procesados se limpian después de 24 h; los pendientes permanecen para recuperación. El worker se activa al recibir un evento y, como respaldo, revisa el inbox cada 5 s. Una búsqueda de `!play nombre` que esté en curso se pierde si el proceso se reinicia: hay que repetir el comando.

Reautorizar cancela las tareas del estado anterior, preserva configuración y cola, y reconecta sockets. El apagado atiende Ctrl+C/SIGTERM y cancela tareas; los subprocess TTS se terminan al cancelar. Las respuestas 401 concurrentes del token anterior comparten una renovación. Si falla PostgreSQL justo después de que Kick rota un refresh token, el proceso conserva el token nuevo en memoria y recuerda el último valor persistido para recuperar la escritura en la siguiente renovación. Un reinicio antes de persistirlo todavía puede requerir reconectar el canal.

Para rollback, conserva la imagen/commit anterior y un backup probado. Volver a una imagen no revierte migraciones ni efectos externos. Esta versión cambia el protocolo de cola (`items`, `version`, ID único) y autorización del overlay: despliega backend y overlay juntos, y actualiza la URL de OBS al migrar.
