// Google resources use their own OAuth permissions. Never accept a server URL
// from the account dialog or forward a bearer token on a redirect.
namespace google {
static bool allowed(const QUrl &url, const QString &method) {
    if (!url.isValid() || url.scheme() != "https" || url.hasFragment() ||
        url.authority() != url.host() || url.path().contains("/../") || url.path().contains("/./"))
        return false;
    if (url.host() == "openidconnect.googleapis.com")
        return method == "GET" && url.path() == "/v1/userinfo" && !url.hasQuery();
    if (url.host() == "people.googleapis.com")
        return method != "DELETE" &&
               (url.path().startsWith("/v1/people/") || url.path() == "/v1/people:createContact");
    return url.host() == "www.googleapis.com" && url.path().startsWith("/calendar/v3/");
}

static Obj send(QWidget *parent, QNetworkRequest request, const QByteArray &method,
                const QByteArray &body) {
    request.setAttribute(QNetworkRequest::RedirectPolicyAttribute,
                         QNetworkRequest::ManualRedirectPolicy);
    request.setRawHeader("Accept-Encoding", "identity");
    request.setRawHeader("Accept", "application/json");
    if (!body.isEmpty())
        request.setHeader(QNetworkRequest::ContentTypeHeader, "application/json; charset=utf-8");
    QNetworkAccessManager network;
    network.setProxy(QNetworkProxy::NoProxy);
    QEventLoop loop;
    auto reply = network.sendCustomRequest(request, method, body);
    constexpr int limit = 8 * 1024 * 1024;
    reply->setReadBufferSize(limit + 1);
    QObject::connect(reply, &QNetworkReply::readyRead, &loop, [reply] {
        if (reply->bytesAvailable() > limit)
            reply->abort();
    });
    QObject::connect(reply, &QNetworkReply::finished, &loop, &QEventLoop::quit);
    QProgressDialog wait("Consultando Google…", "Cancelar", 0, 0, parent);
    wait.setWindowTitle("Rustbird");
    wait.setWindowModality(Qt::ApplicationModal);
    QObject::connect(&wait, &QProgressDialog::canceled, reply, &QNetworkReply::abort);
    QTimer::singleShot(400, &wait, &QWidget::show);
    QTimer::singleShot(30000, reply, &QNetworkReply::abort);
    if (!reply->isFinished())
        loop.exec();
    if (wait.wasCanceled())
        return {{"cancelled", true}};
    int status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
    if (status < 200 || status >= 300)
        return {{"status", status}};
    if (reply->error() != QNetworkReply::NoError || !reply->isOpen() ||
        reply->bytesAvailable() > limit)
        return {{"status", 0}};
    auto bytes = reply->readAll();
    if (method == "DELETE" && status == 204)
        return {{"status", status}, {"data", Obj{}}};
    auto data = QJsonDocument::fromJson(bytes);
    if (!data.isObject() || data.object().contains("error"))
        return {{"status", 0}};
    return {{"status", status}, {"size", bytes.size()}, {"data", data.object()}};
}
static Obj request(QWidget *parent, const Obj &o) {
    QUrl url(str(o, "url"), QUrl::StrictMode);
    const auto token = str(o, "token"), method = str(o, "method"), tag = str(o, "etag");
    if (!QStringList{"GET", "PATCH", "POST", "DELETE"}.contains(method) || !allowed(url, method) ||
        !oauth::validToken(token) || (!tag.isEmpty() && !dav::strongTag(tag)))
        return {{"status", 0}};
    QNetworkRequest req(url);
    req.setRawHeader("Authorization", "Bearer " + token.toLatin1());
    if (!tag.isEmpty())
        req.setRawHeader("If-Match", tag.toLatin1());
    QByteArray data;
    if (o["body"].isObject())
        data = QJsonDocument(o["body"].toObject()).toJson(QJsonDocument::Compact);
    return send(parent, req, method.toLatin1(), data);
}
} // namespace google
