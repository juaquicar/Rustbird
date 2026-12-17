# Seguimiento de funciones

La referencia de producto es la [tabla de funciones de Betterbird](https://www.betterbird.eu/#featuretable)
y el [repositorio de parches sobre Thunderbird](https://github.com/Betterbird/thunderbird-patches).
Esta matriz resume las diferencias conocidas. No constituye una auditoría de cada parche.

| Área | Rustbird 0.1.0 | Trabajo pendiente |
| --- | --- | --- |
| Perfil y migración | EML, mbox básico y mboxrd. Conserva marcas de lectura y estrellas de X-Mozilla-Status | Maildir, jerarquía completa de carpetas, etiquetas, preferencias, identidades y reglas |
| Presentación | Lista multilínea, tres paneles, separador ajustable, adjuntos superiores, no leídos | Conversaciones editables e invertidas, pestañas verticales, varios diseños, orden secundario |
| Búsqueda | Índice FTS5, prefijos, frases, combinación de campos, exclusiones y alternativas, tolerancia a tildes | Expresiones regulares, grupos anidados, búsquedas guardadas y reglas automáticas |
| Correo entrante | Una cuenta IMAP con descarga incremental manual y de solo lectura | Varias cuentas, sincronización bidireccional, IDLE, POP3 y Movemail |
| Redacción | Texto, adjuntos, Para, Cc, Cco, borradores, respuesta y reenvío | Editor HTML, responder a todos, firmas, diccionarios, plantillas, edición de cabeceras |
| Envío | SMTP sobre TLS implícito, confirmación y copia local | STARTTLS, OAuth2, cola persistente con estados de entrega, copia remota en Enviados |
| Contenido | MIME mediante libcamel y conversión de HTML a texto | HTML aislado, selección manual de codificación, impresión, visualización avanzada de adjuntos |
| Criptografía de mensajes | Pendiente | OpenPGP, S/MIME, gestión de claves y búsqueda cifrada |
| Organización personal | Pendiente | Libreta de direcciones, CardDAV, calendario, CalDAV, tareas e invitaciones |
| Integración | Paquete Debian, icono, lanzador, atajos y terminal | Notificaciones, bandeja de Ubuntu, mailto, RSS, NNTP, chat y extensiones |

## Qué se ha probado

* **Pruebas Rust** cubren importación, deduplicación, búsqueda, lectura,
  MIME, Cco, paginación, transacciones y diálogos de protocolo con datos simulados.
* **Prueba Qt** usa controles reales de la interfaz sin servidor gráfico para
  recorrer selección, filtros, carpetas, redacción y cuenta.
* **Prueba de carga** genera correo en un perfil temporal. Mide tiempo,
  RSS máximo y ocupación. No incluye ficheros pesados, latencia de red ni un
  escritorio interactivo.

## Antes de migrar una cuenta habitual

1. Probar envío y recepción en cuentas de laboratorio, incluidos fallos de
   certificado, reconexión, mensajes grandes y desconexión después de SMTP DATA.
2. Contrastar el recuento, las cabeceras, el contenido y los adjuntos de copias
   de buzones reales. Mantener el original intacto mientras se valida la migración.
3. Ampliar las pruebas con carpetas, etiquetas, varias cuentas y proveedores
   OAuth2. Verificar los resultados al reanudar después de cerrar la aplicación.
4. Comparar con Betterbird bajo el mismo escritorio, caché y conjunto de
   mensajes. Medir arranque, memoria en reposo, búsquedas, uso de disco y red
   antes de afirmar una ventaja de rendimiento.
