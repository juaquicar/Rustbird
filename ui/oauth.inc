// Browser authorization for public desktop clients. Server settings never
// select an OAuth endpoint or contribute parameters to a token request.
namespace oauth {
struct Provider {
    QUrl authorize;
    QUrl token;
    QString scope;
};

static Provider provider(const QString &name) {
    if (name == "google-contacts" || name == "google-calendar") {
        auto google = provider("google");
        google.scope = "openid https://www.googleapis.com/auth/userinfo.email ";
        google.scope += name == "google-contacts"
                            ? "https://www.googleapis.com/auth/contacts"
                            : "https://www.googleapis.com/auth/calendar.calendarlist.readonly "
                              "https://www.googleapis.com/auth/calendar.events";
        return google;
    }
    if (name == "google")
        return {QUrl("https://accounts.google.com/o/oauth2/v2/auth"),
                QUrl("https://oauth2.googleapis.com/token"), "https://mail.google.com/"};
    if (name == "microsoft")
        return {QUrl("https://login.microsoftonline.com/common/oauth2/v2.0/authorize"),
                QUrl("https://login.microsoftonline.com/common/oauth2/v2.0/token"),
                "offline_access https://outlook.office.com/IMAP.AccessAsUser.All "
                "https://outlook.office.com/SMTP.Send"};
    return {};
}

using Form = QMap<QString, QString>;
static QByteArray encode(const Form &form) {
    // QUrlQuery leaves literal '+' unescaped in form fields.
    QByteArray result;
    for (auto it = form.cbegin(); it != form.cend(); ++it) {
        if (!result.isEmpty())
            result += '&';
        result += it.key().toLatin1() + '=' + QUrl::toPercentEncoding(it.value());
    }
    return result;
}

static QString base64Url(const QByteArray &bytes) {
    return QString::fromLatin1(
        bytes.toBase64(QByteArray::Base64UrlEncoding | QByteArray::OmitTrailingEquals));
}

static QString nonce() {
    quint32 words[8];
    QRandomGenerator::system()->fillRange(words);
    return base64Url(QByteArray(reinterpret_cast<const char *>(words), sizeof(words)));
}

static bool validToken(const QString &value) {
    return !value.isEmpty() && std::all_of(value.cbegin(), value.cend(), [](QChar c) {
        return c.unicode() >= 33 && c.unicode() <= 126;
    });
}

// Only a single matching response can complete this attempt. Ignore unrelated
// requests (including speculative connections and browser favicon requests).
static bool callback(const QByteArray &request, const QByteArray &host, const QString &state,
                     QString &code) {
    auto headers = request.split('\n');
    const auto line = headers.takeFirst().trimmed().split(' ');
    if (line.size() != 3 || line[0] != "GET" || !line[1].startsWith("/?") ||
        (line[2] != "HTTP/1.1" && line[2] != "HTTP/1.0"))
        return false;
    int hosts = 0;
    for (const auto &header : headers)
        if (header.left(5).toLower() == "host:") {
            if (header.mid(5).trimmed().toLower() != host)
                return false;
            ++hosts;
        }
    auto target = QUrl::fromEncoded(line[1], QUrl::StrictMode);
    if (hosts != 1 || !target.isValid() || target.hasFragment())
        return false;
    QUrlQuery query(target);
    auto codes = query.allQueryItemValues("code", QUrl::FullyDecoded);
    auto errors = query.allQueryItemValues("error", QUrl::FullyDecoded);
    if (query.allQueryItemValues("state", QUrl::FullyDecoded) != QStringList{state} ||
        codes.size() + errors.size() != 1)
        return false;
    code = codes.value(0);
    return !errors.isEmpty() || validToken(code);
}

using Browser = std::function<bool(const QUrl &)>;
static Obj authorize(QWidget *parent, QUrl url, Form params, bool google, const Browser &open) {
    QTcpServer server;
    server.setProxy(QNetworkProxy::NoProxy);
    if (!server.listen(QHostAddress::LocalHost, 0))
        return {{"error", "No se pudo abrir el puerto local para iniciar sesión."}};
    // Entra ignores the dynamic port on a registered http://localhost URI.
    const auto host =
        QByteArray(google ? "127.0.0.1:" : "localhost:") + QByteArray::number(server.serverPort());
    const QString redirect = "http://" + QString::fromLatin1(host) + "/";
    const auto state = nonce(), verifier = nonce();
    params["redirect_uri"] = redirect;
    params["response_type"] = "code";
    params["state"] = state;
    params["code_challenge_method"] = "S256";
    params["code_challenge"] =
        base64Url(QCryptographicHash::hash(verifier.toLatin1(), QCryptographicHash::Sha256));
    url.setQuery(QString::fromLatin1(encode(params)), QUrl::StrictMode);

    QProgressDialog dialog("Completa el inicio de sesión en el navegador y vuelve a Rustbird.",
                           "Cancelar", 0, 0, parent);
    dialog.setWindowTitle("Iniciar sesión · Rustbird");
    QString code;
    QObject::connect(&server, &QTcpServer::newConnection, &dialog, [&] {
        auto socket = server.nextPendingConnection();
        QObject::connect(socket, &QTcpSocket::disconnected, socket, &QObject::deleteLater);
        if (!socket->peerAddress().isLoopback() || server.findChildren<QTcpSocket *>().size() > 8) {
            socket->abort();
            return;
        }
        constexpr int limit = 16 * 1024;
        socket->setReadBufferSize(limit);
        QTimer::singleShot(5000, socket, &QTcpSocket::abort);
        QObject::connect(socket, &QTcpSocket::readyRead, &dialog, [&, socket] {
            const auto buffer = socket->peek(limit);
            int end = buffer.indexOf("\r\n\r\n");
            if (end < 0 && buffer.size() < limit)
                return;
            socket->skip(buffer.size());
            const bool valid =
                server.isListening() && end >= 0 && callback(buffer.left(end), host, state, code);
            const QByteArray body =
                valid ? "Puedes cerrar esta pestaña y volver a Rustbird." : "Solicitud no válida.";
            socket->write(QByteArray("HTTP/1.1 ") + (valid ? "200 OK" : "400 Bad Request") +
                          "\r\nContent-Type: text/plain; charset=UTF-8\r\nCache-Control: no-store"
                          "\r\nReferrer-Policy: no-referrer\r\nConnection: close"
                          "\r\nContent-Length: " +
                          QByteArray::number(body.size()) + "\r\n\r\n" + body);
            socket->flush();
            socket->disconnectFromHost();
            if (valid) {
                server.close();
                dialog.accept();
            }
        });
    });
    Obj failure;
    QTimer::singleShot(0, &dialog, [&] {
        if (!open(url)) {
            failure["error"] = "No se pudo abrir el navegador predeterminado.";
            dialog.reject();
        }
    });
    QTimer::singleShot(300000, &dialog, [&] {
        failure["error"] = "Se agotó el tiempo para iniciar sesión. Inténtalo de nuevo.";
        dialog.reject();
    });
    if (dialog.exec() == QDialog::Rejected)
        return failure;
    if (code.isEmpty())
        return {{"error", "El proveedor no autorizó el acceso."}};
    return {{"code", code}, {"redirect_uri", redirect}, {"code_verifier", verifier}};
}

static bool mailScopes(const QStringList &granted, const QString &requested) {
    for (const auto &scope : requested.split(' ')) {
        if (scope == "offline_access" || granted.contains(scope) ||
            (scope == "https://www.googleapis.com/auth/userinfo.email" &&
             granted.contains("email")))
            continue;
        if (!scope.startsWith("https://outlook.office.com/"))
            return false;
        // Entra can report the delegated permission with a different
        // Exchange resource alias, or without the resource URI.
        const auto permission = scope.section('/', -1);
        if (!permission.isEmpty() &&
            (granted.contains(permission) ||
             granted.contains("https://outlook.office365.com/" + permission)))
            continue;
        return false;
    }
    return true;
}

static Obj exchange(const Provider &service, const Form &form) {
    QNetworkAccessManager network;
    network.setProxy(QNetworkProxy::NoProxy);
    QNetworkRequest request(service.token);
    request.setHeader(QNetworkRequest::ContentTypeHeader, "application/x-www-form-urlencoded");
    request.setRawHeader("Accept", "application/json");
    request.setRawHeader("Accept-Encoding", "identity");
    request.setAttribute(QNetworkRequest::RedirectPolicyAttribute,
                         QNetworkRequest::ManualRedirectPolicy);
    QEventLoop loop;
    auto reply = network.post(request, encode(form));
    constexpr int limit = 64 * 1024;
    reply->setReadBufferSize(limit + 1);
    QObject::connect(reply, &QNetworkReply::readyRead, &loop, [reply] {
        if (reply->bytesAvailable() > limit)
            reply->abort();
    });
    QObject::connect(reply, &QNetworkReply::finished, &loop, &QEventLoop::quit);
    QTimer::singleShot(15000, reply, &QNetworkReply::abort);
    if (!reply->isFinished())
        loop.exec();
    const int status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
    if (!reply->isOpen() || reply->bytesAvailable() > limit || status == 0)
        return {{"error", "No se pudo conectar al servicio de autorización."}, {"retry", true}};
    const auto data = QJsonDocument::fromJson(reply->readAll()).object();
    // Never return server-supplied descriptions, request bodies or URLs.
    if (status != 200 || reply->error() != QNetworkReply::NoError || data.contains("error")) {
        if (status >= 500 || status == 429)
            return {{"error", "Servicio temporalmente no disponible."}, {"retry", true}};
        if (data["error"] == "invalid_client")
            return {{"error", "Comprueba las credenciales de la aplicación de escritorio."}};
        if (data["error"] == "invalid_grant")
            return {{"error", "La autorización ya no es válida. Vuelve a iniciar sesión."}};
        return {{"error", "El proveedor no pudo completar la autorización."}};
    }
    const auto access = data["access_token"].toString();
    const auto refresh = data["refresh_token"].toString(form.value("refresh_token"));
    const int seconds = data["expires_in"].toInt();
    if (!validToken(access) || (!refresh.isEmpty() && !validToken(refresh)) || seconds <= 0 ||
        data["token_type"].toString().compare("Bearer", Qt::CaseInsensitive) != 0)
        return {{"error", "La respuesta del servicio de autorización no es válida."}};
    if (data.contains("scope") && !mailScopes(data["scope"].toString().split(' '), service.scope))
        return {{"error", "Faltan permisos para este servicio. Vuelve a iniciar sesión."}};
    return {{"access", access}, {"refresh", refresh}, {"expires_in", seconds}};
}

static Obj run(QWidget *parent, const Obj &o, const Provider &service, const Browser &open) {
    if (service.authorize.isEmpty())
        return {{"error", "Este proveedor no admite el inicio de sesión desde Rustbird."}};
    const auto client = o["client_id"].toString().trimmed();
    if (!validToken(client))
        return {{"error", "Introduce el ID de cliente de la aplicación de escritorio."}};
    const bool google = service.authorize.host() == "accounts.google.com";
    Form form{{"client_id", client}};
    if (google && !o["client_secret"].toString().isEmpty())
        form["client_secret"] = o["client_secret"].toString();
    if (!google)
        form["scope"] = service.scope;
    const auto refresh = o["refresh"].toString();
    if (!refresh.isEmpty()) {
        form["grant_type"] = "refresh_token";
        form["refresh_token"] = refresh;
    } else {
        Form params{{"client_id", client}, {"scope", service.scope}};
        if (!o["email"].toString().isEmpty())
            params["login_hint"] = o["email"].toString();
        if (google) {
            params["access_type"] = "offline";
            params["prompt"] = "consent";
        }
        auto grant = authorize(parent, service.authorize, params, google, open);
        if (!grant.contains("code"))
            return grant;
        form["grant_type"] = "authorization_code";
        for (auto it = grant.constBegin(); it != grant.constEnd(); ++it)
            form[it.key()] = it.value().toString();
    }
    return exchange(service, form);
}
} // namespace oauth

inline Obj oauthDialog(QWidget *parent, const Obj &o) {
    return oauth::run(parent, o, oauth::provider(o["provider"].toString()),
                      QDesktopServices::openUrl);
}
