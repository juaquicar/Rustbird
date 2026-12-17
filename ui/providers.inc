// Lookup is explicit. Never submit the mailbox name, password or OAuth parameters.
namespace accounts {
struct Preset {
    QString incoming, outgoing, provider;
};
static Preset preset(QString domain) {
    if (domain == "gmail.com" || domain == "googlemail.com")
        return {"imap.gmail.com:993", "smtp.gmail.com:465", "google"};
    if (QStringList{"outlook.com", "hotmail.com", "live.com", "msn.com", "hotmail.es", "outlook.es",
                    "live.es"}
            .contains(domain))
        return {"outlook.office365.com:993", "smtp-mail.outlook.com:587", "microsoft"};
    if (QStringList{"yahoo.com", "yahoo.es", "yahoo.co.uk", "yahoo.fr", "ymail.com",
                    "rocketmail.com"}
            .contains(domain))
        return {"imap.mail.yahoo.com:993", "smtp.mail.yahoo.com:465", {}};
    if (domain == "gmx.com" || domain == "gmx.us")
        return {"imap.gmx.com:993", "mail.gmx.com:465", {}};
    if (domain == "gmx.de" || domain == "gmx.net")
        return {"imap.gmx.net:993", "mail.gmx.net:465", {}};
    if (domain == "aol.com")
        return {"imap.aol.com:993", "smtp.aol.com:465", {}};
    if (domain == "zoho.com")
        return {"imap.zoho.com:993", "smtp.zoho.com:465", {}};
    return {};
}
static bool hostname(const QString &name) {
    static const QRegularExpression dns(
        R"(^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)+$)");
    return name.size() <= 253 && dns.match(name).hasMatch();
}
static Preset parse(const QByteArray &data, const QString &domain) {
    if (data.size() > 131072)
        return {};
    QXmlStreamReader xml(data);
    Preset result;
    bool matched = false;
    while (!xml.atEnd()) {
        auto token = xml.readNext();
        if (token == QXmlStreamReader::DTD)
            return {};
        if (!xml.isStartElement())
            continue;
        if (xml.name() == "domain") {
            matched |= xml.readElementText().trimmed().toLower() == domain;
            continue;
        }
        bool incoming = xml.name() == "incomingServer" && xml.attributes().value("type") == "imap";
        if (!incoming &&
            !(xml.name() == "outgoingServer" && xml.attributes().value("type") == "smtp"))
            continue;
        QString host, port, tls, user;
        while (xml.readNextStartElement()) {
            if (xml.name() == "hostname")
                host = xml.readElementText().trimmed().toLower();
            else if (xml.name() == "port")
                port = xml.readElementText().trimmed();
            else if (xml.name() == "socketType")
                tls = xml.readElementText().trimmed();
            else if (xml.name() == "username")
                user = xml.readElementText().trimmed();
            else
                xml.skipCurrentElement();
        }
        if (!hostname(host) || user != "%EMAILADDRESS%")
            continue;
        auto &target = incoming ? result.incoming : result.outgoing;
        if (target.isEmpty() && ((tls == "SSL" && port == (incoming ? "993" : "465")) ||
                                 (tls == "STARTTLS" && port == (incoming ? "143" : "587"))))
            target = host + ":" + port;
    }
    if (xml.hasError() || !matched || result.incoming.isEmpty() || result.outgoing.isEmpty())
        return {};
    return result;
}
static Preset lookup(QWidget *parent, const QString &domain) {
    if (!hostname(domain))
        return {};
    QNetworkAccessManager net;
    QNetworkRequest req(QUrl("https://autoconfig.thunderbird.net/v1.1/" + domain));
    req.setAttribute(QNetworkRequest::RedirectPolicyAttribute,
                     QNetworkRequest::ManualRedirectPolicy);
    auto reply = net.get(req);
    QProgressDialog wait("Consultando los servidores de " + domain + "…", "Cancelar", 0, 0, parent);
    wait.setMinimumDuration(0);
    QObject::connect(reply, &QNetworkReply::finished, &wait, &QDialog::accept);
    QObject::connect(reply, &QNetworkReply::readyRead, &wait, [&] {
        if (reply->bytesAvailable() > 131072)
            reply->abort();
    });
    QTimer::singleShot(8000, &wait, &QDialog::reject);
    if (!wait.exec() || reply->error() != QNetworkReply::NoError ||
        reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt() != 200) {
        reply->abort();
        return {};
    }
    return parse(reply->readAll(), domain);
}
} // namespace accounts
