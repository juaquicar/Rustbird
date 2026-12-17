// One authenticated request per call. The HTTP manager (including any cookies
// or cached credentials) is private to this operation.
namespace dav {
constexpr int maxResource = 4 * 1024 * 1024;
constexpr int maxListing = 8 * 1024 * 1024;
constexpr int maxEntries = 10000;

static Obj failure(const QString &message, int status = 0) {
    return {{"error", message}, {"status", status}};
}

// Check the original path before QUrl::resolved can remove dot segments.
// Refuse encoded separators, controls and double escaping as well.
static bool safeUrl(const QUrl &url) {
    static const QRegularExpression unsafe(R"((^|/)\.{1,2}(/|$)|//|%([01][0-9a-f]|25|2f|5c|7f))",
                                           QRegularExpression::CaseInsensitiveOption);
    return url.isValid() && url.port() != 0 && !url.authority().contains('@') &&
           !url.hasFragment() && !url.hasQuery() &&
           !unsafe.match(url.path(QUrl::FullyEncoded)).hasMatch();
}

static QUrl collection(const QString &text) {
    QUrl base(text, QUrl::StrictMode);
    if (text.size() > 4096 || base.scheme() != "https" || base.host().isEmpty() || !safeUrl(base))
        return {};
    auto path = base.path(QUrl::FullyEncoded);
    if (!path.endsWith('/'))
        base.setPath(path + '/', QUrl::StrictMode);
    return base;
}

// Depth 1 means the collection itself or one direct child. Return canonical
// URLs so an absolute href and a path referring to the same entry compare equal.
static QUrl member(const QUrl &base, const QString &href) {
    if (href.isEmpty() || href.size() > 4096 || href.startsWith("//"))
        return {};
    QUrl link(href, QUrl::StrictMode);
    if (!safeUrl(link))
        return {};
    auto url = base.resolved(link);
    if (url.scheme() != base.scheme() || url.host() != base.host() ||
        url.port(443) != base.port(443))
        return {};
    url.setPort(base.port());
    auto root = base.path(QUrl::FullyEncoded), path = url.path(QUrl::FullyEncoded);
    if (path == root || path + '/' == root)
        return base;
    if (!path.startsWith(root) || path.mid(root.size()).contains('/'))
        return {};
    return url;
}

// Only strong, quoted ETags support If-Match. Never interpolate unchecked
// server text into a header or turn an update into an unconditional write.
static bool strongTag(const QString &value) {
    if (value.size() < 2 || value.size() > 1024 || !value.startsWith('"') || !value.endsWith('"'))
        return false;
    for (int i = 1; i < value.size() - 1; ++i) {
        const auto c = value[i].unicode();
        if (c < 33 || c == '"' || c > 126)
            return false;
    }
    return true;
}

static bool element(const QXmlStreamReader &xml, const char *name) {
    return xml.namespaceUri() == "DAV:" && xml.name() == name;
}

// readNextStartElement skips unexpected text and DTDs. A partial list
// could be interpreted as remote deletions, so reject both explicitly.
static bool nextChild(QXmlStreamReader &xml) {
    while (!xml.atEnd()) {
        const auto token = xml.readNext();
        if (xml.isStartElement())
            return true;
        if (xml.isEndElement())
            return false;
        if (token == QXmlStreamReader::DTD || token == QXmlStreamReader::EntityReference ||
            (xml.isCharacters() && !xml.isWhitespace())) {
            xml.raiseError();
            return false;
        }
    }
    return false;
}

struct Properties {
    QString tag;
    bool hasTag = false;
    bool hasType = false;
    bool collection = false;
    bool expectedKind = false;
};

static bool readType(QXmlStreamReader &xml, bool contacts, Properties &result) {
    const auto ns = contacts ? "urn:ietf:params:xml:ns:carddav" : "urn:ietf:params:xml:ns:caldav";
    const auto kind = contacts ? "addressbook" : "calendar";
    while (nextChild(xml)) {
        if (element(xml, "collection"))
            result.collection = true;
        if (xml.namespaceUri() == ns && xml.name() == kind)
            result.expectedKind = true;
        if (!xml.readElementText().trimmed().isEmpty())
            return false;
    }
    return !xml.hasError();
}

static bool readProperties(QXmlStreamReader &xml, bool contacts, Properties &result) {
    QString status;
    bool type = false, tag = false, prop = false;
    while (nextChild(xml)) {
        if (element(xml, "status") && status.isNull()) {
            status = xml.readElementText().trimmed();
            if (status.isEmpty())
                return false;
        } else if (element(xml, "prop") && !prop) {
            prop = true;
            while (nextChild(xml)) {
                if (element(xml, "getetag") && !result.hasTag) {
                    result.hasTag = tag = true;
                    result.tag = xml.readElementText().trimmed();
                } else if (element(xml, "resourcetype") && !result.hasType) {
                    result.hasType = type = true;
                    if (!readType(xml, contacts, result))
                        return false;
                } else {
                    return false;
                }
            }
        } else {
            return false;
        }
    }
    // A collection can return its missing getetag in a separate 404 propstat.
    // Every child still needs a strong tag before the listing is usable.
    static const QRegularExpression line(R"(^HTTP/[0-9](?:\.[0-9])? (200|404)(?: [^\r\n]*)?$)");
    const auto match = line.match(status);
    if (!match.hasMatch() || !(tag || type))
        return false;
    return match.captured(1) == "200" || (!type && result.tag.isEmpty());
}

static Obj listing(const QUrl &base, bool contacts, const QByteArray &data) {
    const auto invalid = failure("El listado DAV está incompleto o no es válido.", 207);
    QXmlStreamReader xml(data);
    if (!nextChild(xml) || !element(xml, "multistatus"))
        return invalid;
    bool self = false;
    QJsonArray entries;
    QSet<QUrl> seen;
    while (nextChild(xml)) {
        if (element(xml, "responsedescription") || element(xml, "sync-token")) {
            xml.readElementText();
            continue;
        }
        if (!element(xml, "response"))
            return invalid;
        QString href;
        Properties props;
        while (nextChild(xml)) {
            if (element(xml, "href") && href.isNull()) {
                href = xml.readElementText().trimmed();
                if (href.isEmpty())
                    return invalid;
            } else if (element(xml, "propstat")) {
                if (!readProperties(xml, contacts, props))
                    return invalid;
            } else if (element(xml, "responsedescription"))
                xml.readElementText();
            else
                return invalid;
        }
        const auto url = member(base, href);
        if (url.isEmpty() || seen.contains(url))
            return invalid;
        seen.insert(url);
        if (url == base) {
            if (!props.collection || !props.expectedKind)
                return failure(contacts ? "La URL no corresponde a una libreta CardDAV."
                                        : "La URL no corresponde a un calendario CalDAV.",
                               207);
            self = true;
        } else {
            if (props.collection || !strongTag(props.tag) || entries.size() >= maxEntries)
                return invalid;
            entries.append(Obj{{"href", url.toString(QUrl::FullyEncoded)}, {"etag", props.tag}});
        }
    }
    while (!xml.atEnd())
        xml.readNext();
    if (xml.hasError() || !self)
        return invalid;
    return {{"entries", entries}};
}

#include "dav_discovery.inc"

static Obj request(QWidget *parent, const Obj &o, const QUrl &base, int timeoutMs = 30000) {
    const auto kind = o["kind"].toString(), method = o["method"].toString();
    const auto user = o["user"].toString(), password = o["password"].toString();
    const auto tag = o["etag"].toString();
    const bool contacts = kind == "contacts", probe = method == "discover",
               list = method == "list" || probe, get = method == "get", put = method == "put",
               remove = method == "delete";
    if ((!contacts && kind != "calendar") || (!list && !get && !put && !remove))
        return failure("Operación DAV no válida.");
    if (user.isEmpty() || user.contains(':') || password.isEmpty())
        return failure("Comprueba el usuario y la contraseña de DAV.");
    const auto url = list ? base : member(base, o["href"].toString());
    if (url.isEmpty() || (!list && url == base))
        return failure("El recurso no pertenece a la colección DAV.");
    if ((!tag.isEmpty() || remove) && !strongTag(tag))
        return failure("Falta una etiqueta de versión válida para el recurso DAV.");

    QNetworkRequest req(url);
    req.setAttribute(QNetworkRequest::RedirectPolicyAttribute,
                     QNetworkRequest::ManualRedirectPolicy);
    req.setRawHeader("Authorization", "Basic " + (user + ":" + password).toUtf8().toBase64());
    req.setRawHeader("Accept-Encoding", "identity");
    if (put && tag.isEmpty())
        req.setRawHeader("If-None-Match", "*");
    else if (!list && !tag.isEmpty())
        req.setRawHeader("If-Match", tag.toLatin1());

    QNetworkAccessManager network;
    network.setProxy(QNetworkProxy::NoProxy);
    QNetworkReply *reply;
    if (list) {
        req.setRawHeader("Depth", "1");
        req.setRawHeader("Content-Type", "application/xml; charset=utf-8");
        reply = network.sendCustomRequest(req, "PROPFIND",
                                          probe ? discoveryQuery(contacts)
                                                : QByteArray("<d:propfind xmlns:d=\"DAV:\"><d:prop>"
                                                             "<d:resourcetype/><d:getetag/>"
                                                             "</d:prop></d:propfind>"));
    } else if (put) {
        const auto body = o["body"].toString().toUtf8();
        if (body.isEmpty() || body.size() > maxResource)
            return failure("El recurso DAV está vacío o supera los 4 MiB.");
        req.setRawHeader("Content-Type",
                         contacts ? "text/vcard; charset=utf-8" : "text/calendar; charset=utf-8");
        reply = network.put(req, body);
    } else {
        reply = get ? network.get(req) : network.deleteResource(req);
    }

    const auto title = contacts ? "Sincronizando contactos…" : "Sincronizando calendario…";
    QProgressDialog progress(title, "Cancelar", 0, 0, parent);
    progress.setWindowTitle("Rustbird");
    progress.setWindowModality(Qt::ApplicationModal);
    QEventLoop loop;
    bool timedOut = false;
    const int limit = list ? maxListing : maxResource;
    reply->setReadBufferSize(limit + 1);
    QObject::connect(reply, &QNetworkReply::readyRead, &loop, [=] {
        if (reply->bytesAvailable() > limit)
            reply->abort();
    });
    QObject::connect(&progress, &QProgressDialog::canceled, reply, &QNetworkReply::abort);
    QObject::connect(reply, &QNetworkReply::finished, &loop, &QEventLoop::quit);
    QTimer::singleShot(350, &progress, &QWidget::show);
    QTimer::singleShot(timeoutMs, &loop, [&] {
        timedOut = true;
        reply->abort();
    });
    if (!reply->isFinished())
        loop.exec();
    int status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
    if (progress.wasCanceled())
        return {{"cancelled", true}};
    if (timedOut)
        return failure("Se agotó el tiempo de espera del servidor DAV.", status);
    if (status >= 300 && status < 400)
        return failure("El servidor redirige la petición. Usa la URL final de la colección.",
                       status);
    if (status == 401 || status == 403)
        return failure("Acceso DAV denegado. Comprueba las credenciales y los permisos.", status);
    if (status == 409 || status == 412)
        return failure("El recurso DAV ha cambiado. Vuelve a sincronizar.", status);
    if (!reply->isOpen() || reply->bytesAvailable() > limit)
        return failure("La respuesta DAV está incompleta o es demasiado grande.", status);
    if (reply->error() != QNetworkReply::NoError || status == 0)
        return failure(status ? QString("Error del servidor DAV (HTTP %1).").arg(status)
                              : QString("No se pudo conectar de forma segura al servidor DAV."),
                       status);
    const bool success = list  ? status == 207
                         : get ? status == 200
                               : status == 200 || status == 204 || (put && status == 201);
    if (!success)
        return failure("Respuesta inesperada del servidor DAV.", status);
    if (probe)
        return discovery(base, contacts, reply->readAll());
    if (list)
        return listing(base, contacts, reply->readAll());

    const auto version = QString::fromLatin1(reply->rawHeader("ETag"));
    Obj result{{"href", url.toString(QUrl::FullyEncoded)},
               {"etag", strongTag(version) ? version : QString()}};
    if (get) {
        if (!strongTag(version) || (!tag.isEmpty() && tag != version))
            return failure("La versión del recurso DAV no coincide. Vuelve a sincronizar.", 412);
        auto bytes = reply->readAll();
        if (bytes.startsWith("\xef\xbb\xbf"))
            bytes.remove(0, 3);
        const auto text = QString::fromUtf8(bytes);
        if (text.isEmpty() || text.contains(QChar::Null) || text.toUtf8() != bytes)
            return failure("El recurso DAV no contiene texto UTF-8 válido.", status);
        result["body"] = text;
    }
    return result;
}
} // namespace dav

static Obj davRequest(QWidget *parent, const Obj &o) {
    const auto base = dav::collection(o["url"].toString());
    if (base.isEmpty())
        return dav::failure("Introduce la URL HTTPS de la colección DAV, sin credenciales.");
    return dav::request(parent, o, base);
}
