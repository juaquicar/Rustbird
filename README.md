# Rustbird para Ubuntu

Rustbird 1.0.0 es un cliente de correo para Ubuntu con núcleo en Rust y una
interfaz de escritorio Qt Widgets en C++. Al abrirlo se usa un perfil persistente.
Puedes importar correo local, conectar varias cuentas y trabajar con adjuntos,
contactos, calendarios, tareas y fuentes RSS o Atom.

La 1.0 añade la detección automática de [carpetas IMAP](#sincronización-imap),
[Google Contacts y Google Calendar](#google-contacts-y-google-calendar),
[recuperación del editor](#redactar-y-enviar), zonas horarias y
[copias verificables de los buzones](#copias-de-seguridad). Las conexiones
con Google Contacts y Calendar son experimentales y requieren configurar un
cliente OAuth de escritorio.

**La paridad con Betterbird y Thunderbird sigue pendiente.** Consulta la
[matriz de funciones y límites](docs/PARIDAD.md) antes de migrar una cuenta.
Se probaron cuentas simuladas con TLS local y conexiones públicas a Gmail,
Outlook y Yahoo. Falta validar la autenticación y la entrega con cuentas reales.

![Rustbird con siete mensajes ficticios importados en un perfil temporal](docs/rustbird.png)

## Abrir la aplicación

Busca **Rustbird** en el menú de Ubuntu o ejecuta **rustbird** en un terminal.
Desde el repositorio, el binario optimizado se abre con el siguiente comando.

~~~sh
./target/release/rustbird
~~~

[Así se ve el primer inicio](docs/inicio.png). Para configurar tu dirección
pulsa **Configurar cuenta**. Para empezar sin conexión usa **Importar correo**
o **Importar perfil o Maildir**. La opción de pruebas **--demo** carga datos
ficticios en memoria y desactiva las conexiones.

### Instalar desde un paquete local

Elige una sola modalidad. Para instalar en todo el equipo con APT, desde la raíz
del repositorio y con el paquete ya compilado para Ubuntu amd64, ejecuta

~~~sh
sudo apt install ./dist/rustbird_1.0.0_amd64.deb
~~~

Si las bibliotecas ya están instaladas, puedes instalar solo para tu usuario
sin privilegios mediante **scripts/install-user.py**. Extrae el paquete a
**~/.local/share/rustbird-app/**, enlaza el ejecutable en **~/.local/bin/**
y el lanzador en **~/.local/share/applications/**. Respeta XDG_DATA_HOME.
El lanzador de usuario tiene prioridad sobre el del sistema. Para volver a
la instalación de APT, actualízala primero a una versión compatible con el
perfil y retira los dos enlaces creados por el script. Rustbird se registra
como opción para enlaces mailto sin cambiar el cliente predeterminado.

## Correo y cuentas

### Conectar una cuenta

1. En **Configurar cuenta**, escribe el correo completo y pulsa **Detectar**.
   Gmail, Outlook, Yahoo, GMX, AOL y Zoho tienen ajustes locales para los
   dominios habituales. Para otros dominios puedes autorizar una consulta
   HTTPS al directorio de Thunderbird. Solo se envía el dominio. Revisa
   los servidores sugeridos antes de identificarte. También puedes escribir
   los servidores y puertos a mano. Se usa tu dirección completa como usuario.
2. Elige el método de acceso. Para iniciar sesión en el navegador sigue la
   [guía de OAuth2](#autorizar-el-correo-de-google-y-microsoft). Yahoo usa una contraseña
   de aplicación. En Gmail también puedes usarla si tu cuenta
   [permite generarla](https://support.google.com/accounts/answer/185833?hl=es).
   El modo manual XOAUTH2 admite un token sin el prefijo Bearer durante la sesión.
3. **Recordar en el llavero de Ubuntu** es opcional. Con esta opción Rustbird
   recupera la contraseña o el token de renovación al abrir la cuenta. El secreto
   del cliente Google, si lo hay, se guarda junto al token de renovación.
   El llavero requiere un servicio compatible con Secret Service. Sin él puedes
   identificarte para la sesión. Las credenciales temporales se descartan al
   salir o cambiar de cuenta. **Menú → Olvidar credenciales** elimina la entrada
   local y cierra la sesión. Para revocar el permiso web usa el panel del proveedor.
4. Con una sesión IMAP activa, Rustbird busca las carpetas al guardar la
   cuenta. Aparecen en **Carpetas → IMAP**. Pulsa **F5** en Recibidos para
   descargar el correo de entrada.

### Autorizar el correo de Google y Microsoft

Esta compilación no incluye identificadores de cliente registrados. Crea un
registro de escritorio para tu instalación o usa el que facilite el responsable
de tu organización. Los identificadores públicos se guardan en la configuración
de cada buzón. Rustbird usa el navegador predeterminado, PKCE y un puerto local
temporal. La renovación automática requiere que el proveedor entregue un token
de renovación.

* [Google](https://developers.google.com/identity/protocols/oauth2/native-app).
  Configura el consentimiento, crea un cliente de tipo escritorio e introduce
  su ID y el secreto que figure en las credenciales. Si la aplicación está en
  pruebas, incluye la dirección autorizada entre los usuarios de prueba.
  El permiso de correo es `https://mail.google.com/`. Usa
  `imap.gmail.com:993` y `smtp.gmail.com:465` o `smtp.gmail.com:587`.
* [Microsoft Entra](https://learn.microsoft.com/en-us/exchange/client-developer/legacy-protocols/how-to-authenticate-an-imap-pop-smtp-application-by-using-oauth).
  Registra un cliente público para escritorio con redirección
  `http://localhost/` y tipos de cuentas compatibles con el acceso común.
  Rustbird solicita `offline_access` y los permisos delegados de Exchange
  Online `IMAP.AccessAsUser.All` y `SMTP.Send`. Usa
  `outlook.office365.com:993` y `smtp-mail.outlook.com:587` para Outlook.com
  o `smtp.office365.com:587` para Microsoft 365. Comprueba que el buzón permita
  IMAP y SMTP autenticado.

### Trabajar con varias cuentas

* **Añadir cuenta** crea un buzón independiente. El botón con el nombre de la
  cuenta cambia de buzón. Cada uno tiene sus propios contactos, agenda, fuentes,
  firma, filtros y búsquedas. Al abrir se recupera la última cuenta activa.
  El menú de la cuenta permite elegir el color del icono. Para elegir la carpeta
  inicial, selecciónala y usa **Menú → Carpetas → Abrir aquí al iniciar la cuenta**.
  Se recuerda la ordenación de cada carpeta. Las conversaciones se abren en
  orden cronológico hasta que elijas otro orden.
* **Recibir** descarga hasta 50 mensajes de una vez. La primera consulta trae
  los más recientes. Usa **Recibir mensajes anteriores** para retroceder.
  En una carpeta del servidor **F5** actualiza esa carpeta. En una carpeta
  local consulta la bandeja de entrada.
* **Bandeja unificada** reúne los mensajes de Recibidos ya descargados de
  todas las cuentas. Permite buscar por contenido, usar filtros, avanzar por
  páginas y abrir el mensaje en su cuenta. **Recibir de todas** consulta la
  sesión activa y las demás cuentas que tengan credenciales en el llavero.
  Cada buzón conserva su propia base de datos.

### Sincronización IMAP

* **Carpetas → IMAP** agrupa las carpetas del servidor. La bandeja de
  entrada aparece arriba en **Recibidos**. Si ya tenías una cuenta guardada
  sin carpetas, al volver a abrirla Rustbird usa la sesión del llavero para
  pedir la lista. Esta consulta funciona con la recepción manual y solo
  solicita los nombres. Al abrir una carpeta IMAP sin mensajes locales se
  descarga la primera página en modo de lectura.
* Si falta el panel, pulsa **F9**. Si falta la lista, pulsa **Cargar carpetas
  IMAP** e identifícate si se solicita. Para actualizar una lista existente
  usa el icono de recarga junto a **Carpetas** o **Menú → Carpetas del
  servidor IMAP**. Las carpetas locales se conservan aunque el servidor
  deje de anunciarlas.

![Carpetas IMAP y subcarpetas en una cuenta ficticia](docs/carpetas-imap.png)

* En **Menú → Opciones de correo**, activa **Recibir al instante con IMAP IDLE**
  para comprobar Recibidos mientras Rustbird está abierto.
  Si el servidor carece de IDLE se usa el intervalo elegido o cinco minutos.
  La comprobación periódica también funciona de forma independiente. Los
  reintentos tras desconexión esperan entre 5 segundos y 5 minutos. Un rechazo
  de credenciales detiene la recepción. Los avisos de escritorio son opcionales.
* Para recibir desde varias cuentas a la vez, guarda las credenciales de cada
  cuenta en el llavero y activa **Seguir recibiendo al cambiar de cuenta**
  junto con IDLE o un intervalo. Se conserva una conexión IDLE por cuenta y
  se limitan las descargas a cuatro buzones simultáneos. Usa **Menú → Estado
  de sincronización** para consultar cada sesión o abrir su cuenta. Al redactar
  o mantener un diálogo abierto, los avisos se acumulan hasta cerrarlo.
* **Revisar también las demás carpetas IMAP periódicamente** descubre y recorre
  las carpetas del servidor en segundo plano. Con solo IDLE se comprueban cada
  cinco minutos. Si llega una ráfaga de correo se continúan las páginas
  pendientes. La primera descarga normal trae los 50 mensajes más recientes.
* **Sincronizar lectura y destacados en ambos sentidos** se activa por cuenta.
  Se aplica al recibir la carpeta y solo a mensajes con vínculo IMAP válido.
  Si hay cambios incompatibles o cambia UIDVALIDITY, el informe indica los
  conflictos. Para un mensaje concreto puedes elegir qué marcas enviar o
  recuperar en el menú del lector. Si el servidor confirma la desaparición
  de un mensaje, su copia pasa a **Recuperados de IMAP**.
* **Menú → Acciones en el servidor IMAP** permite consultar todas las carpetas
  en serie, sincronizar marcas bajo demanda, crear carpetas o subcarpetas de
  un padre existente con una ruta como **Proyectos/Equipo** y renombrar
  carpetas sin hijos dentro del mismo nivel. Cada consulta trae hasta 50 mensajes
  por carpeta. La cancelación de un lote se aplica tras la carpeta en curso.
* Si el servidor cambia UIDVALIDITY, Rustbird revisa el nuevo conjunto de UID.
  Solo recupera el vínculo de mensajes con una coincidencia exacta y única
  del original MIME. Las copias ambiguas permanecen locales, sin enviar sus
  marcas al servidor.
* **Descargar historial de esta carpeta** recupera los mensajes pendientes
  en una sola conexión de lectura. Puedes detener la descarga al terminar
  un mensaje y reanudarla desde el mismo menú. La consulta de identificadores
  admite hasta un millón de UID y dos millones de bytes por línea de respuesta.
  Los mensajes mayores de 32 MiB se omiten.
* Los botones de archivar y borrar de la barra del lector actúan localmente.
  Usa el clic derecho en la lista para **Mover en el servidor IMAP** o
  **Mover a la papelera IMAP**. Elige la carpeta de destino y confirma.
  Rustbird recuerda la papelera para la siguiente confirmación. El servidor
  debe admitir MOVE. Si no devuelve una correspondencia fiable de UID, se
  conserva una copia local de recuperación. Rustbird no ejecuta EXPUNGE ni
  borra carpetas del servidor. Las etiquetas y las reglas permanecen locales.

| Operación | TLS implícito | Actualización obligatoria a TLS |
| --- | --- | --- |
| IMAP | 993 | 143 con STARTTLS |
| POP3 | 995 | 110 con STLS |
| SMTP | 465 | 587 con STARTTLS |

El puerto entrante selecciona POP3 en 995 y 110. En los demás se usa IMAP.
Los puertos personalizados usan TLS implícito. Se comprueba el certificado con
las raíces del sistema. POP3 requiere UIDL y deja el correo en el servidor.

### Redactar y enviar

1. Pulsa **Redactar**. Escribe direcciones simples separadas por comas. La
   libreta ofrece sugerencias para Para, Cc y Cco. Puedes usar una firma por
   cuenta y activar **Con formato** para negrita, cursiva, subrayado y listas.
2. **Guardar borrador** conserva el trabajo. **Guardar en Salida** deja un
   mensaje pendiente hasta que lo abras, edites y confirmes el envío. El botón
   Enviar requiere SMTP configurado. Los enlaces mailto solo rellenan el editor.
3. Tras confirmar, Rustbird guarda el mensaje antes de contactar con SMTP. La
   aceptación mueve la copia local a Enviados. Si la entrega queda sin confirmar,
   revisa el servidor y usa **Salida → Revisar envío**. Puedes marcarlo como
   enviado o devolverlo a Borradores. No hay reintento automático.
4. Si el proveedor no guarda copia, selecciona una carpeta IMAP en **Opciones
   de correo**. Un fallo de la copia IMAP después de la aceptación SMTP no
   requiere volver a enviar. Cco solo se conserva en la copia local y puede
   aparecer si exportas su EML.

El editor guarda una copia local de recuperación cada cinco segundos si hay
cambios. Si se cierra de forma inesperada, al volver a abrir la cuenta puedes
revisar, aplazar o descartar la copia. La revisión permite guardar el mensaje
como borrador. Para enviarlo, vuelve a abrirlo y confírmalo. Los adjuntos que
ya formaban parte del borrador se recuperan si sigue disponible el original.
Vuelve a añadir los adjuntos nuevos o reenviados. Las rutas de los archivos
externos quedan fuera de la copia.

## Uso diario

| Acción | Control |
| --- | --- |
| Buscar en la carpeta | Ctrl+K o Ctrl+F |
| Buscar en toda la cuenta salvo Papelera | Todos los buzones |
| Guardar, editar o abrir una consulta | Estrella del buscador |
| Redactar, responder o responder a todos | Ctrl+N, Ctrl+R o Ctrl+Mayús+R |
| Imprimir el mensaje en texto | Ctrl+P |
| Código fuente del mensaje, hasta 1 MiB | Ctrl+U |
| Desplegar o contraer todas las carpetas | Menú → Carpetas |
| Marcar leídas una carpeta y sus subcarpetas | Clic derecho en el árbol de carpetas |
| Recibir o importar un archivo | F5 o Ctrl+O |
| Ocultar o mostrar las carpetas | F9 |
| Ampliar, reducir o restablecer | Ctrl++, Ctrl+- o Ctrl+0 |
| Vista vertical o clásica | Botón de disposición junto al filtro rápido |
| Etiquetar, mover o marcar varios | Ctrl o Mayús y clic derecho en la lista |
| Conversación, HTML pasivo o exportación EML | Menú de acciones del mensaje |

La barra inferior indica el total y los mensajes sin leer de la carpeta sin
filtros. Al seleccionar varios muestra el tamaño de la selección. Cuando Qt
detecta una bandeja del sistema, el menú permite activar un icono para restaurar
la ventana, redactar, recibir y salir.

La vista previa muestra texto. **Ver con formato HTML** admite formato básico y
descarta imágenes, enlaces activos y contenido externo. El límite de HTML es
1 MiB y el de la vista previa es 256.000 bytes. Puedes guardar adjuntos o el
EML completo en una ruta nueva. Las fechas del correo se muestran en hora local.

### Buscar y organizar

| Consulta | Resultado |
| --- | --- |
| `asunto:reunion de:clara` | Coincide con «reunión» y un remitente que contiene un término que empieza por «clara» |
| `texto:"costa norte"` | Frase en el cuerpo |
| `de:ines \| de:pablo -asunto:enero` | Cualquiera de los remitentes salvo asuntos con enero |
| `para:alex es:pendiente con:adjunto` | Destinatario, sin leer y con adjunto |
| `sin:etiqueta` o `con:etiqueta` | Mensajes sin etiquetas o con alguna etiqueta |
| `es:destacado sin:adjunto` | Destacados sin adjuntos |
| `etiqueta:trabajo -etiqueta:"por hacer"` | Trabajo sin la etiqueta Por hacer |

Se buscan prefijos salvo entre comillas. Los filtros y exclusiones se aplican
a todas las alternativas. **Filtros de mensajes** permite aplicar reglas al
correo nuevo que llega a Recibidos. Compara remitente, Para o Cc, asunto o
cuerpo con un texto literal. Se combinan las marcas y gana el primer destino.

### Migrar datos

Trabaja con una copia del perfil y conserva el original. El importador admite
mbox, subcarpetas .sbd, EML y Maildir. En una copia de perfil busca Mail e
ImapMail. Solo recupera el correo descargado en disco. No migra contraseñas,
cuentas, filtros ni preferencias. Omite enlaces y metadatos de perfil. Repetir
la operación deduplica mensajes idénticos dentro de la misma carpeta de origen.
Un error de lectura revierte el archivo afectado. Los anteriores se conservan.

Cada mensaje codificado admite hasta 32 MiB. Un mensaje demasiado grande
revierte su archivo durante la importación. La descarga de correo cuenta los
omitidos. El límite de adjuntos al redactar es de 24 MiB antes de codificar,
sujeto también al límite del mensaje completo.

* **Libreta de direcciones** admite varias direcciones por ficha y contactos
  con solo teléfono. Puedes elegir con qué dirección redactar y añadir al
  remitente desde el lector. La exportación vCard conserva las direcciones
  de cada ficha juntas. La importación manual de archivos conserva el
  comportamiento anterior y crea una ficha por dirección.
* **Calendario** y **Tareas** permiten importar y exportar archivos ICS. En
  el calendario puedes crear series diarias, semanales, mensuales y anuales,
  con intervalo, número de repeticiones o fecha límite. Para que la hora local
  siga siendo la misma al cambiar al horario de verano, elige una zona como
  **Europe/Madrid**. Al editar o borrar
  una serie cambian todas sus apariciones. Los avisos de eventos se pueden
  programar hasta una semana antes y requieren que Rustbird siga abierto con
  la cuenta activa. Las tareas son individuales y carecen de avisos.
* **Fuentes RSS y Atom** permite añadir una URL HTTPS, actualizarla manualmente
  y leer entradas de texto bajo Fuentes. Límite de 2 MiB, 500 entradas y
  15 segundos por solicitud. Cancelar la suscripción conserva los artículos.

### Google Contacts y Google Calendar

La sincronización es manual. Empieza con un perfil y una cuenta de prueba.
En cada revisión se consulta la lista completa del servicio elegido. Se admite
un máximo de 10.000 elementos y 64 MiB por listado, con páginas de hasta 8 MiB.

1. En un proyecto de Google Cloud habilita la API de People para los contactos
   o la API de Google Calendar para los calendarios. Configura el consentimiento,
   da de alta los usuarios de prueba que correspondan y crea las
   [credenciales OAuth de aplicación de escritorio](https://developers.google.com/identity/protocols/oauth2/native-app).
   El paquete no incluye credenciales de Google.
2. En la cuenta local de destino abre **Menú → Google → Google Contacts** o
   **Google Calendar**. Introduce el ID y el secreto del cliente de escritorio
   si figura en las credenciales. Inicia sesión en el navegador. Cada servicio
   pide permisos por separado. Acceder a Gmail no activa la sincronización.
3. Comprueba el correo de la cuenta vinculada. En Google Calendar elige un
   calendario. Los de solo lectura admiten descarga. Los elementos de otras
   colecciones se excluyen de las altas locales. Revisa los cambios antes de
   aplicarlos. Las fichas y los eventos descargados se ven en la libreta y la
   agenda de la cuenta local.
4. Si marcas **Guardar autorización en el llavero de Ubuntu**, Rustbird
   usará el permiso de renovación en la siguiente sincronización. Para cambiar
   de cuenta, desmarca la autorización anterior. **Desvincular** quita el acceso
   guardado localmente y conserva los datos y vínculos. Puedes retirar el
   permiso en la configuración de tu cuenta de Google.

**Alcance de los conectores**

* Google Contacts usa la [API de People](https://developers.google.com/people/api/rest/v1/people.connections/list)
  para leer fichas, crear contactos y enviar los campos modificados con
  [control de versión](https://developers.google.com/people/api/rest/v1/people/updateContact).
  Los borrados locales no se propagan a Google Contacts. El editor maneja un
  nombre completo, los correos, un teléfono, una empresa y notas. Cambiar el
  nombre en Rustbird lo envía como un único nombre sin separar apellidos.
* Google Calendar consulta la [lista de calendarios](https://developers.google.com/workspace/calendar/api/v3/reference/calendarList/list)
  y usa [escrituras condicionales](https://developers.google.com/workspace/calendar/api/guides/version-resources)
  para modificar y borrar eventos. Se admiten eventos básicos, series simples,
  zonas IANA y un aviso emergente. Se omiten invitaciones con asistentes,
  series con excepciones y eventos especiales o bloqueados. Los avisos que
  dependen de la configuración predeterminada del servidor siguen allí.
  Los eventos con hora necesitan una zona o UTC para enviarse. Las tareas
  quedan fuera de este conector.

### Sincronizar la libreta y el calendario del proveedor de correo

Cada cuenta admite una libreta CardDAV y una colección CalDAV configuradas
a la vez. La sincronización es manual y requiere un servicio DAV habilitado
por el proveedor. Antes de empezar, conserva una copia de tus datos.

1. Elige la cuenta y abre **Menú → Contactos CardDAV** o **Menú → Calendario
   CalDAV**. Introduce la URL HTTPS final, el usuario y la contraseña de
   aplicación que indique tu proveedor. Si conoces la URL base del servicio,
   usa **Buscar libretas** o **Buscar calendarios**. La búsqueda sigue enlaces
   del mismo origen y rechaza redirecciones. Se admite autenticación HTTP Basic
   sobre TLS. Puedes guardar la contraseña en el llavero de Ubuntu.
2. Pulsa **Revisar cambios**. Rustbird compara las versiones del servidor con
   las de la última sincronización. Selecciona una fila para comparar sus
   campos y elegir la acción que se aplicará. Inicialmente solo se seleccionan
   las altas del servidor. **Omitir todo** desmarca todas las acciones.
3. Pulsa **Aplicar cambios**. Enviar, reemplazar o borrar datos requiere una
   segunda confirmación. Si una operación falla se interrumpe el proceso y
   se conservan las anteriores. Vuelve a revisar la colección para continuar.
4. Para quitar la configuración y las credenciales guardadas usa **Desvincular**.
   Se conservan las fichas, los eventos y su historial de sincronización.
   Los elementos asociados a otra colección se excluyen del envío de altas.

**Límites de compatibilidad**

* El servidor debe proporcionar identificadores estables y etiquetas de versión
  fuertes (ETag). Se admiten hasta 10.000 recursos, 8 MiB de listado, 4 MiB por
  recurso y 64 MiB de cambios descargados durante la revisión.
* CardDAV admite una vCard 3 o 4 con UID y correos o teléfono por recurso. Las altas
  con una dirección ya existente y otro UID se omiten. Al modificar una ficha
  se conservan propiedades remotas como fotos y teléfonos secundarios.
* CalDAV admite un evento o tarea compatible por recurso. Se admiten fechas
  de día completo, horas UTC, horas locales y zonas IANA (TZID). Inicio y fin
  deben usar la misma zona. Las definiciones VTIMEZONE incrustadas solo se
  admiten si coinciden con el subconjunto descrito en la [matriz de compatibilidad](docs/PARIDAD.md).
  Se omiten DURATION, asistentes, excepciones de serie y propiedades que no se
  puedan conservar. El recuento final indica los incompatibles.

### Terminal y datos

~~~sh
rustbird --version
rustbird --import /ruta/al/buzon.mbox
rustbird --import-tree /ruta/a/la/copia/del/perfil
rustbird --search 'asunto:reunion'
rustbird --show 3
~~~

Los comandos trabajan sobre la cuenta activa. El identificador es la primera
columna de la búsqueda. El perfil está en **$XDG_DATA_HOME/rustbird** o
**~/.local/share/rustbird**. El directorio se crea con permisos 0700. Los
mensajes, adjuntos, índices y configuración de cuenta se almacenan en SQLite
sin cifrado en reposo. El diseño y zoom se guardan en la configuración de Qt.

Al abrir por primera vez una base de la versión 0.1.0, se conserva una copia
**mail.pre-v3-*.sqlite3** antes de actualizarla. El ejecutable antiguo no puede
abrir el esquema actualizado. Para hacer una copia completa, cierra Rustbird
y guarda todo el directorio. Mantén las copias con el mismo cuidado que el correo.

### Copias de seguridad

**Menú → Crear copia de seguridad** crea una carpeta nueva con todos los
buzones, la agenda, los contactos, los borradores y los ajustes de cuenta.
La copia contiene datos privados sin cifrar. Guárdala en un disco protegido.
Cada buzón se copia de forma independiente, incluidos los cambios confirmados
en SQLite. El llavero y la configuración visual de Qt quedan fuera. Al restaurar
deberás volver a autorizar las conexiones y activar la recepción automática.

También puedes usar estos comandos. La carpeta de la copia debe ser nueva.

~~~sh
rustbird --backup "$HOME/Rustbird-copia"
rustbird --verify-backup "$HOME/Rustbird-copia"
~~~

**Restauración de prueba**. Cierra Rustbird y elige una carpeta de datos
nueva. El comando rechaza cualquier perfil existente. En este ejemplo el
perfil habitual queda intacto.

~~~sh
XDG_DATA_HOME="$HOME/Rustbird-prueba" rustbird --restore-backup "$HOME/Rustbird-copia"
XDG_DATA_HOME="$HOME/Rustbird-prueba" rustbird
~~~

Restaura únicamente copias propias de confianza. Las sumas BLAKE3 permiten detectar
corrupción accidental. Para identificar el origen de una copia necesitarías
una firma externa.

## Compilar y comprobar

Probado en Ubuntu 26.04.1 amd64 con Rust 1.97.1, Qt 5.15.18, SQLite con FTS5
y libcamel-1.2.so.64. Se necesita Rust estable reciente con Cargo. En el entorno
de prueba se usaron estos paquetes de Ubuntu.

~~~sh
sudo apt install build-essential cmake pkg-config qtbase5-dev libqt5svg5 \
    libcamel-1.2-64t64 libsqlite3-0 ca-certificates openssl python3 time \
    dpkg-dev desktop-file-utils libsecret-1-0 gnome-keyring dbus-daemon
cargo build --release --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
scripts/test-desktop.sh
scripts/test-keyring.sh
scripts/bench.sh
scripts/package.sh
~~~

El empaquetado usa dpkg-shlibdeps y genera **dist/rustbird_1.0.0_amd64.deb**.
Los artefactos de dist quedan fuera de Git. La prueba opcional
**scripts/test-upgrade.sh** usa el paquete 0.1.0 de dist y el binario actual
para comparar los datos de un perfil temporal antes y después de migrar.
También admite **scripts/test-upgrade.sh dist/rustbird_0.2.1_amd64.deb**.
La prueba del llavero crea su propia sesión D-Bus y ejecuta la interfaz
contra un servidor TLS local. Comprueba dos buzones simultáneos y verifica
que un tercer perfil sin recepción en segundo plano permanece desconectado.
También prueba CardDAV y CalDAV sobre HTTPS local, con un certificado efímero,
credenciales separadas y comprobaciones de versión en las escrituras.

**scripts/check-release.sh** reúne las comprobaciones locales y verifica las
actualizaciones para los paquetes anteriores disponibles en dist. Para probar
también un servidor independiente se puede instalar Radicale solo en target.

~~~sh
python3 -m pip install --target "$PWD/target/dav-server" "radicale==3.9.3"
RUSTBIRD_RADICALE_PATH="$PWD/target/dav-server" scripts/test-keyring.sh
~~~

Estas dos pruebas opcionales acceden a servidores públicos. La primera comprueba
el saludo y TLS de Gmail, Outlook y Yahoo sin iniciar sesión. La segunda consulta
el directorio de Thunderbird para el dominio gmail.com.

~~~sh
cargo test --locked --lib public_mail_tls -- --ignored --nocapture
RUSTBIRD_TEST_ISPDB=1 scripts/test-desktop.sh
~~~

### Rendimiento medido

Una ejecución de **scripts/bench.sh** con 10.000 mensajes sintéticos de texto
en un mbox de 10.197.640 bytes dio estos resultados. Cada operación incluye
el arranque del proceso.

| Operación | Tiempo | Pico de memoria residente |
| --- | ---: | ---: |
| Importación e indexación | 0,39 s | 28,8 MiB |
| Consulta por dos términos | < 0,01 s | 25,4 MiB |
| Apertura y captura PNG con Qt sin pantalla | 0,07 s | 56,7 MiB |

Ejecutable de 4.112.576 bytes, sin las bibliotecas compartidas del sistema.
La base ocupó 28.274.688 bytes. Estas mediciones no incluyen adjuntos grandes,
latencia de red ni una comparación directa con Betterbird.

## Licencia y procedencia

El código original se publica bajo [MIT](LICENSE). Rustbird se ha escrito de
forma independiente tomando como referencia las funciones de
[Betterbird](https://www.betterbird.eu/). No se han aplicado sus parches.
[NOTICE.md](NOTICE.md) explica la atribución y las condiciones para incorporar
en el futuro archivos cubiertos por MPL 2.0.
