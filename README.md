# Rustbird para Ubuntu

Rustbird 0.2.1 es un cliente de correo experimental con núcleo en Rust y una
interfaz de escritorio Qt Widgets en C++. Al abrirlo se usa un perfil persistente.
Puedes importar correo local, conectar varias cuentas y trabajar con adjuntos,
contactos, calendarios, tareas y fuentes RSS o Atom.

**La paridad con Betterbird y Thunderbird sigue pendiente.** Consulta la
[matriz de funciones y límites](docs/PARIDAD.md) antes de migrar una cuenta.
La validación de los protocolos se hizo con servidores locales de prueba.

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
sudo apt install ./dist/rustbird_0.2.1_amd64.deb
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

* Introduce el correo completo y los servidores indicados por el proveedor.
  Usa el nombre del servidor o nombre y puerto, por ejemplo **imap.ejemplo.es:993**.
  Se usa la dirección como usuario en ambos servidores. La contraseña o el token
  permanecen en la sesión hasta salir o cambiar de cuenta. **XOAUTH2** requiere
  un token de acceso aportado manualmente, sin el prefijo Bearer. No hay inicio
  de sesión web ni renovación automática.
* **Añadir cuenta** crea un buzón independiente. El botón con el nombre de la
  cuenta cambia de buzón. Cada uno tiene sus propios contactos, agenda, fuentes,
  firma, filtros y búsquedas. Al abrir se recupera la última cuenta activa.
  El menú de la cuenta permite elegir el color del icono. Para elegir la carpeta
  inicial, selecciónala y usa **Menú → Carpetas → Abrir aquí al iniciar la cuenta**.
  Se recuerda la ordenación de cada carpeta. Las conversaciones se abren en
  orden cronológico hasta que elijas otro orden.
* **Recibir** descarga hasta 50 mensajes de una vez. La primera consulta trae
  los más recientes. Usa **Recibir mensajes anteriores** para retroceder.
  **Carpetas del servidor IMAP** descubre buzones. Elige uno y pulsa **F5**
  para descargarlo. En otras carpetas F5 consulta la bandeja de entrada.
* **Opciones de correo** permite revisar Recibidos cada 5, 10, 15, 30 o 60 minutos
  mientras la cuenta esté abierta e identificada. Los avisos de escritorio son
  opcionales. Un error pausa la revisión hasta el próximo intento manual.
* Las carpetas, movimientos, papelera, etiquetas y reglas son locales. El menú
  de un mensaje IMAP vinculado permite recuperar o enviar sus marcas de lectura
  y destacado con confirmación. Solo está disponible en su carpeta original.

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

* **Libreta de direcciones** importa y exporta vCard UTF-8. Cada dirección
  tiene una ficha. También puedes añadir al remitente desde el lector.
* **Calendario** y **Tareas** admiten entradas individuales e intercambio ICS.
  Se omiten series recurrentes, alarmas y eventos con duración DURATION.
* **Fuentes RSS y Atom** permite añadir una URL HTTPS, actualizarla manualmente
  y leer entradas de texto bajo Fuentes. Límite de 2 MiB, 500 entradas y
  15 segundos por solicitud. Cancelar la suscripción conserva los artículos.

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

## Compilar y comprobar

Probado en Ubuntu 26.04.1 amd64 con Rust 1.97.1, Qt 5.15.18, SQLite con FTS5
y libcamel-1.2.so.64. Se necesita Rust estable reciente con Cargo. En el entorno
de prueba se usaron estos paquetes de Ubuntu.

~~~sh
sudo apt install build-essential cmake pkg-config qtbase5-dev libqt5svg5 \
    libcamel-1.2-64t64 libsqlite3-0 ca-certificates openssl python3 time \
    dpkg-dev desktop-file-utils
cargo build --release --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
scripts/test-desktop.sh
scripts/bench.sh
scripts/package.sh
~~~

El empaquetado usa dpkg-shlibdeps y genera **dist/rustbird_0.2.1_amd64.deb**.
Los artefactos de dist quedan fuera de Git. La prueba opcional
**scripts/test-upgrade.sh** usa el paquete 0.1.0 de dist y el binario actual
para comparar los datos de un perfil temporal antes y después de migrar.

### Rendimiento medido

Una ejecución de **scripts/bench.sh** con 10.000 mensajes sintéticos de texto
en un mbox de 10.197.640 bytes dio estos resultados. Cada operación incluye
el arranque del proceso.

| Operación | Tiempo | Pico de memoria residente |
| --- | ---: | ---: |
| Importación e indexación | 0,38 s | 28,8 MiB |
| Consulta por dos términos | 0,01 s | 24,8 MiB |
| Apertura y captura PNG con Qt sin pantalla | 0,07 s | 55,3 MiB |

Ejecutable de 3.306.624 bytes, sin las bibliotecas compartidas del sistema.
La base ocupó 28.274.688 bytes. Estas mediciones no incluyen adjuntos grandes,
latencia de red ni una comparación directa con Betterbird.

## Licencia y procedencia

El código original se publica bajo [MIT](LICENSE). Rustbird se ha escrito de
forma independiente tomando como referencia las funciones de
[Betterbird](https://www.betterbird.eu/). No se han aplicado sus parches.
[NOTICE.md](NOTICE.md) explica la atribución y las condiciones para incorporar
en el futuro archivos cubiertos por MPL 2.0.
