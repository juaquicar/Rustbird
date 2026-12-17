# Rustbird

Cliente de correo para Ubuntu con núcleo en Rust y escritorio nativo Qt Widgets.
La versión 0.1.0 es experimental. Permite trabajar con correo local, recibir por
IMAP y enviar por SMTP. Todavía faltan funciones de Betterbird y pruebas con
proveedores reales. Consulta la [matriz de compatibilidad](docs/PARIDAD.md)
antes de usarlo con una cuenta habitual.

![Ventana real de Rustbird con un buzón de ejemplo](docs/rustbird.png)

## Probarlo en Ubuntu

El paquete local para Ubuntu amd64 está en la carpeta de compilación
**dist**. Desde la raíz de este repositorio puedes instalarlo con APT.

~~~sh
sudo apt install ./dist/rustbird_0.1.0_amd64.deb
rustbird --demo
~~~

Si ya tienes el ejecutable compilado y sus bibliotecas, basta con ejecutar
**./target/release/rustbird --demo**. La demo usa siete mensajes ficticios,
una base en memoria y ninguna conexión. Los cambios se pierden al salir.

Para trabajar con un perfil persistente abre **Rustbird** desde el menú de
aplicaciones o ejecuta **rustbird** sin argumentos. La ventana inicial permite
importar un archivo o configurar una cuenta. Rustbird no detecta, modifica
ni comparte perfiles de Thunderbird o Betterbird.

## Correo local

* **Ctrl+O** importa un EML o un buzón mbox. Para probar una migración usa
  una copia de la carpeta de correo, por ejemplo el archivo Inbox sin extensión.
  El archivo de índice .msf no contiene el buzón. Cada archivo se importa en una
  transacción. Los errores de lectura revierten la operación. El resumen distingue
  duplicados exactos y mensajes omitidos, incluidos los marcados como eliminados.
* **Ctrl+F** busca en la carpeta actual. Usa **Todos** para incluir los demás
  buzones salvo Papelera. Los dos filtros rápidos se pueden combinar.
* **Ctrl+N** redacta y **Ctrl+R** responde. Puedes guardar borradores sin cuenta.
  Los destinatarios se escriben como direcciones simples separadas por comas.
  Se pide confirmación antes del envío.
* Los adjuntos aparecen encima del texto. Elige uno y pulsa **Guardar**. La
  flecha de la barra superior exporta el EML completo. Elige una ruta nueva.
  Los mensajes exportados desde Borradores y Enviados pueden incluir Cco.
* Las estrellas, marcas de lectura, archivo y papelera son locales. La papelera
  permite restaurar el correo. Las horas de la lista y del lector están en UTC.

| Consulta | Resultado |
| --- | --- |
| `asunto:reunion de:clara` | Coincide con «reunión» y un remitente que empieza por «clara» |
| `texto:"costa norte"` | Frase en el cuerpo |
| `de:ines | de:pablo -asunto:enero` | Mensajes de ambos remitentes salvo los de enero en el asunto |
| `para:alex es:pendiente con:adjunto` | Destinatario, sin leer y con adjunto |
| `es:destacado sin:adjunto` | Destacados sin adjuntos |

Las palabras sin comillas buscan por prefijo. Los filtros de estado y las
exclusiones se aplican a todas las alternativas separadas por una barra vertical.

~~~sh
rustbird --import samples/demo.mbox
rustbird --search 'asunto:reunion'
rustbird --show 3
~~~

Estos comandos usan el perfil persistente. El número de mensaje aparece en la
primera columna de los resultados. Para consultar el ejemplo sin importar al
perfil real, usa **rustbird --demo --search reunion**.

## Conectar una cuenta

En **Mi cuenta** introduce el correo completo y los nombres de servidor que te
proporciona tu proveedor, sin protocolo ni puerto. Se usa el correo como usuario
en ambos servidores. La contraseña se solicita por sesión y no se guarda en
SQLite. Si tu proveedor exige OAuth2, esta versión no puede conectarse a él.

| Operación | Protocolo y alcance |
| --- | --- |
| Recibir con F5 | IMAP con TLS implícito por 993 y LOGIN. Solo INBOX, en modo de lectura |
| Reloj junto a F5 | Hasta 50 mensajes anteriores a los ya descargados |
| Enviar | SMTP con TLS implícito por 465 y AUTH PLAIN o LOGIN. Una sola cuenta |

La primera consulta pide los 50 mensajes más recientes, las siguientes hasta
50 nuevos cada vez. La descarga se reanuda por UID y UIDVALIDITY. No se
sincronizan movimientos, borrados ni cambios de estado posteriores del servidor.
Cambiar la cuenta conserva el correo local anterior en el mismo buzón.

Antes de cada intento de envío se guarda el borrador local. Cuando SMTP
confirma la aceptación, Rustbird lo mueve a Enviados. Si se corta la conexión
al final del envío, comprueba el estado antes de reintentar para evitar
duplicados. La copia de Enviados es local.

## Datos y límites

El perfil usa **$XDG_DATA_HOME/rustbird** o **~/.local/share/rustbird**.
El directorio se crea con permisos 0700. Los correos, adjuntos, índice y
configuración están en SQLite sin cifrado en reposo. Para una copia de seguridad,
cierra la aplicación y copia el directorio completo.

El lector presenta texto plano y convierte HTML a texto sin navegador. La vista
está limitada a 256.000 bytes. Puedes exportar el mensaje original. Cada correo
codificado admite hasta 32 MiB. Si un registro supera ese tamaño, la importación
local revierte el archivo. IMAP omite los mensajes demasiado grandes y los cuenta
en el resumen. El límite de adjuntos al redactar es de 24 MiB antes de codificar,
sujeto también al límite del mensaje completo.

## Compilar y comprobar

Probado en Ubuntu 26.04.1 amd64 con Rust 1.97.1, Qt 5.15.18, SQLite con FTS5
y libcamel-1.2.so.64. Usa una versión estable reciente de Rust con Cargo.
Los nombres de paquetes siguientes corresponden al entorno de prueba.

~~~sh
sudo apt install build-essential cmake pkg-config qtbase5-dev libqt5svg5 \
    libcamel-1.2-64t64 libsqlite3-0 ca-certificates python3 time dpkg-dev
cargo build --release --locked
./target/release/rustbird --demo
~~~

~~~sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
scripts/test-desktop.sh
scripts/bench.sh
scripts/package.sh
~~~

El empaquetado usa dpkg-shlibdeps para resolver bibliotecas del sistema y
genera **dist/rustbird_0.1.0_amd64.deb** en amd64. Los archivos generados
no se incluyen en Git. La prueba de escritorio usa Qt sin pantalla.

## Rendimiento medido

Una ejecución de **scripts/bench.sh** en este equipo con la compilación
optimizada y un mbox sintético de 10.000 mensajes de texto (10.197.640 bytes)
dio los siguientes resultados. El proceso de cada fila incluye el arranque.

| Operación | Tiempo | Pico de memoria residente |
| --- | ---: | ---: |
| Importación e indexación | 0,36 s | 26,2 MiB |
| Consulta por dos términos | < 0,01 s | 22,6 MiB |
| Apertura y captura PNG con Qt sin pantalla | 0,06 s | 50,2 MiB |

Ejecutable de 2.674.544 bytes, sin contar las bibliotecas compartidas del
sistema. El perfil de la prueba ocupó 27.717.632 bytes. Son mediciones puntuales
de un caso sintético. No se ha medido Betterbird en las mismas condiciones.

## Licencia y procedencia

El código original se publica bajo [MIT](LICENSE). Rustbird se ha escrito de
forma independiente tomando como referencia las funciones de
[Betterbird](https://www.betterbird.eu/). No se han aplicado sus parches.
[NOTICE.md](NOTICE.md) explica el alcance de la licencia, la atribución
y las condiciones para incorporar en el futuro archivos cubiertos por MPL 2.0.
