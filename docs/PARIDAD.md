# Estado de compatibilidad de Rustbird 1.0.0

El objetivo es cubrir los flujos de trabajo de Thunderbird y Betterbird en
Ubuntu. Las referencias son la [tabla de funciones de Betterbird](https://www.betterbird.eu/#featuretable),
el [repositorio de parches](https://github.com/Betterbird/thunderbird-patches)
y la [ventana principal de Thunderbird](https://support.mozilla.org/en-US/kb/getting-started-thunderbird-main-window-supernova).
La aplicación se ha escrito de forma independiente. La tabla resume diferencias
conocidas, sin asignar un porcentaje de paridad ni asumir que cada parche ha
sido revisado.

| Área | Funciones disponibles | Trabajo pendiente |
| --- | --- | --- |
| Perfiles | Configuración por dominio o consulta opcional al directorio de Thunderbird, bandeja unificada, recepción simultánea y por lotes, buzones separados, color e inicio por cuenta, copias verificables y restauración en un perfil nuevo | Identidades múltiples, cambio de dirección, otras carpetas unificadas |
| Migración | Copias de Mail e ImapMail, mbox, .sbd, EML, Maildir, marcas de lectura y destacado | Preferencias, identidades, etiquetas, filtros y otros datos del perfil |
| Presentación | Tarjetas verticales y filas clásicas, tres paneles, zoom, escala de pantalla, atajos, orden por carpeta, totales, selección múltiple y contraer o desplegar el árbol | Pestañas, temas, disposición ancha, diseño personalizable, orden secundario |
| Conversaciones | Vista entre carpetas por Message-ID, In-Reply-To y último References | Hilos editables, invertidos y plegables en la lista, indicadores de profundidad |
| Búsqueda | FTS5, prefijos, frases, campos, exclusiones, alternativas, etiquetas y consultas guardadas | Expresiones regulares, grupos anidados, consultas entre cuentas fuera de Recibidos, índice de adjuntos |
| Reglas | Entrada local por orden de prioridad con coincidencia literal, mover, leer y destacar | Condiciones compuestas, ejecución sobre históricos y salientes, antispam adaptativo |
| IMAP | TLS o STARTTLS, LIST, UIDVALIDITY, descarga por lotes e historial reanudable por carpeta, marcas en ambos sentidos, MOVE, papelera remota con confirmación, alta de subcarpetas, cambio de nombre de carpetas sin hijos, recuperación ante bajas remotas y copia opcional en Enviados | Borrado de carpetas, renombrar ramas enteras, cambios de nombre desde otros clientes, sincronización de etiquetas, resolución asistida de conflictos y operaciones sin conexión |
| Recepción | Detección automática de carpetas IMAP, primera descarga al abrir una carpeta, IDLE en varias cuentas, recepción periódica de subcarpetas y recuperación de vínculos tras cambios de UIDVALIDITY, reconexión con espera progresiva, respaldo periódico y notificaciones | Escucha instantánea de subcarpetas, optimizaciones CONDSTORE y QRESYNC |
| POP3 | TLS o STLS, descarga por UIDL y conservación del original | Políticas de borrado y retención, servidores sin UIDL |
| Autenticación | Contraseña, XOAUTH2 manual, Google y Microsoft en navegador con PKCE y renovación, llavero opcional de Ubuntu | Registro y distribución de clientes OAuth2, OAuth de Yahoo, validación autenticada con proveedores externos |
| Redacción | Texto, formato básico, listas, firma, adjuntos, Para, Cc, Cco, contactos, borrador, autoguardado, recuperación tras un cierre, responder a todos y reenviar | Recuperación de adjuntos nuevos, plantillas, diccionarios, edición avanzada de cabeceras e imágenes |
| Envío | SMTP con TLS o STARTTLS, confirmación, Salida manual, recuperación de intentos interrumpidos y copia local | Envío programado, procesamiento por lotes y gestión de acuses |
| Lectura | MIME, fuente del mensaje, texto, HTML pasivo bajo petición, impresión de texto, guardar adjuntos o EML | Formato HTML avanzado, imágenes incrustadas, codificación manual y previsualización de adjuntos |
| Privacidad | TLS verificado, credenciales en sesión o llavero, bloqueo de recursos en el visor | Cifrado en reposo, OpenPGP, S/MIME, gestión de certificados y claves |
| Contactos | Libreta local, varias direcciones por ficha, fichas telefónicas, vCard, alta desde el lector, autocompletado, CardDAV y Google Contacts manuales | LDAP, grupos, sincronización periódica, fotos locales y más propiedades |
| Agenda | Eventos, tareas, ICS, series simples, avisos, zonas IANA, búsqueda de colecciones CalDAV y selección de calendario de Google | Excepciones, disponibilidad, invitaciones, gestión visual por calendario y actualización periódica |
| Fuentes | Suscripciones RSS y Atom por HTTPS, descarga manual y búsqueda local | Actualización periódica, importación y exportación OPML y detección de fuentes |
| Ubuntu | Paquete Debian, instalación por usuario, menú, mailto, impresión, revisión periódica, avisos e icono opcional de bandeja si el entorno lo ofrece | Minimización a bandeja, integración completa con el escritorio y accesibilidad verificada con lector de pantalla |
| Otros servicios | Sin implementar | NNTP, chat, Movemail, Exchange y compatibilidad con extensiones de Thunderbird |

## Prioridades de sincronización

1. **Google Contacts** se conecta a la API de People. La revisión separa
   los cambios por cuenta y servicio. Las altas con una dirección existente
   y otro identificador se omiten. Falta validar el flujo con una cuenta
   real, resolver duplicados de teléfono y admitir grupos.
2. **Google Calendar** permite elegir el calendario de destino en cada
   sincronización y consultar calendarios de solo lectura. El editor guarda
   la zona de las series. Las definiciones VTIMEZONE incrustadas admitidas
   se limitan a dos reglas anuales de domingo con origen en 1970, comprobadas
   contra las transiciones de Qt entre 2008 y 2036, para eventos desde 2008.
   El resto de zonas IANA sin definición incrustada utiliza las reglas del
   sistema. Faltan invitaciones y excepciones de serie.
3. **Calendario del proveedor de correo** se puede vincular si el proveedor
   ofrece CalDAV con autenticación Basic sobre HTTPS. La búsqueda parte de
   la URL indicada por el usuario. No se presupone que IMAP dé acceso al
   calendario. Los servicios exclusivos de Exchange requieren otro conector.

Google Contacts y Google Calendar son experimentales. Los permisos de estos
servicios se piden por separado de Gmail. Las [instrucciones de configuración](../README.md#google-contacts-y-google-calendar)
incluyen los requisitos y límites de ambos.

## Comparación con la serie 153

El [listado de referencia de Betterbird Project](https://github.com/Betterbird/thunderbird-patches/blob/cc4386c89dc4740c535e52e221e044ca31af5fc7/153/series)
se fija a la revisión **cc4386c**. El script **scripts/patch-index.py** comprueba
el SHA-256 del listado y excluye líneas vacías y comentadas. Produce 380 filas
de seguimiento, con 97 de funciones, 76 de correcciones, 158 de cambios tomados
de otras revisiones, 20 de marca y 29 diversas. Varias filas pueden pertenecer a
una misma función o a plataformas distintas de Ubuntu. Estas cifras no miden
la cobertura de Thunderbird ni la de Betterbird.

~~~sh
mkdir -p dist
scripts/patch-index.py > dist/Betterbird-153.tsv
~~~

El inventario enlaza cada fila a su referencia y comprueba la existencia de
pruebas relacionadas con ocho entradas. Toda equivalencia completa queda
pendiente de validación explícita. Para trabajar sin red se puede pasar al script
una copia local del listado como único argumento.

## Verificación realizada

* **Rust** cuenta con 165 pruebas ordinarias en esta revisión y cinco
  comprobaciones que se ejecutan por separado. Cubren MIME, Cco, vCard,
  agenda, importación de perfiles, deduplicación, búsqueda, reglas, etiquetas,
  conversaciones, cuentas, Salida y protocolos. Se prueban ciclos entre
  mensajes, cambios de UIDVALIDITY, errores de certificado y cortes de red.
* **Red local** usa servidores de laboratorio, sockets TCP y certificados
  efímeros para probar los tres protocolos de correo. La batería también
  incluye respuestas de protocolo controladas. La prueba de escritorio
  arranca el binario en una sesión D-Bus aislada, recupera dos contraseñas
  ficticias del llavero, comprueba la simultaneidad de IDLE y de las descargas
  y combina marcas locales y remotas sin consultar una tercera cuenta.
  Con la recepción automática desactivada verifica que se pidan las carpetas
  sin descargar mensajes, que se reconozcan jerarquías y nombres en UTF-7
  modificado y que la primera apertura use EXAMINE en la carpeta elegida.
  Otro servidor HTTPS local verifica descargas, escrituras condicionales,
  borrado y reutilización del llavero con CardDAV y CalDAV. También se prueban
  conflictos, datos no compatibles y cambios de proveedor. Se han repetido
  las operaciones con Radicale 3.9.3 sobre HTTPS local.
* **Servicios públicos** verifica el saludo y TLS de IMAP y SMTP de Gmail,
  Outlook y Yahoo y una consulta al directorio de Thunderbird. Las pruebas
  de OAuth2 usan un navegador simulado y un servidor local. Los adaptadores
  de Google se prueban con respuestas simuladas, paginación, renovación en
  un llavero temporal, permisos de solo lectura y versiones en conflicto. Queda pendiente
  el acceso con cuentas reales y la comprobación de entrega.
* **Escritorio** ejecuta los controles y diálogos Qt sin pantalla. Incluye
  selección, carpetas, zoom, diseño, edición HTML, bloqueo de recursos,
  bandeja unificada, detección de servidores, opciones de correo, cancelación
  de cambios, búsquedas, contactos, agenda, tareas y fuentes. La prueba no imprime en una impresora física.
* **Actualización** importa siete mensajes con los paquetes 0.1.0, 0.2.0, 0.2.1, 0.3.0, 0.4.0 y 0.5.0 y compara
  las tablas, las marcas, los adjuntos, la copia privada y el índice tras
  abrir la base con el ejecutable nuevo. Repetir la importación no añade copias.
* **Carga** mide tiempo y memoria con 10.000 mensajes sintéticos. Los números
  y el procedimiento figuran en la [guía del proyecto](../README.md).

## Criterios para ampliar la validación

1. Contrastar importaciones con copias de buzones grandes de varios proveedores,
   incluyendo MIME malformado, archivos parciales y adjuntos pesados. Verificar
   recuentos, cabeceras y bytes antes de retirar un cliente anterior.
2. Probar cuentas de laboratorio en proveedores reales con autorización explícita.
   Verificar la entrega en destino, ausencia de Cco, copias en Enviados,
   reconexión, cuotas, carpetas internacionales y errores de renovación.
3. Probar las operaciones de dos clientes concurrentes con el mismo servidor y
   resolver conflictos sin propagar borrados inesperados.
4. Vincular cada función y cada parche relevante de una versión concreta de
   referencia a una prueba repetible y documentar las diferencias restantes.
5. Medir ambos clientes bajo el mismo escritorio, caché y conjunto de mensajes,
   con arranque en frío, memoria en reposo, búsquedas y actividad de red.
