#include <QtNetwork>

// Exercise the flow with an in-process browser and token endpoint. The desktop
// ABI itself has no way to substitute a token endpoint or bypass HTTPS.
namespace {
#include "../ui/oauth.inc"
}

static void testOAuth() {
    assert(call("oauth", {{"provider", "google"}}).contains("error"));
    assert(call("oauth", {{"provider", "other"}, {"client_id", "client"}}).contains("error"));
    QString code;
    for (QByteArray target :
         {"/?state=wrong&code=a", "/?code=a", "/x?state=s&code=a", "/?state=s&state=s&code=a",
          "/?state=s&code=a&code=b", "/?state=s&code=a&error=b", "/?state=s&code=a%0D%0A"}) {
        assert(!oauth::callback("GET " + target + " HTTP/1.1\r\nHost: local", "local", "s", code));
    }
    assert(!oauth::callback("GET /?state=s&code=a HTTP/1.1\r\nHost: foreign", "local", "s", code));

    QTcpServer tokens;
    tokens.setProxy(QNetworkProxy::NoProxy);
    assert(tokens.listen(QHostAddress::LocalHost));
    QUrl endpoint(QString("http://127.0.0.1:%1/token").arg(tokens.serverPort()));
    int status = 200, requests = 0;
    Obj response;
    QByteArray post;
    QObject::connect(&tokens, &QTcpServer::newConnection, [&] {
        auto peer = tokens.nextPendingConnection();
        QObject::connect(peer, &QTcpSocket::readyRead, peer, [&, peer] {
            const auto buffer = peer->peek(peer->bytesAvailable());
            const int end = buffer.indexOf("\r\n\r\n");
            if (end < 0)
                return;
            auto headers = buffer.left(end).toLower();
            assert(headers.startsWith("post /token http/1.1"));
            assert(headers.contains("content-type: application/x-www-form-urlencoded"));
            int length = 0;
            for (const auto &header : headers.split('\n'))
                if (header.startsWith("content-length:"))
                    length = header.mid(15).trimmed().toInt();
            assert(length > 0);
            if (buffer.size() < end + 4 + length)
                return;
            ++requests;
            post = peer->readAll().mid(end + 4);
            auto body = QJsonDocument(response).toJson();
            peer->write("HTTP/1.1 " + QByteArray::number(status) +
                        " Test\r\n"
                        "Content-Type: application/json\r\nLocation: /forbidden\r\n"
                        "Connection: close\r\nContent-Length: " +
                        QByteArray::number(body.size()) + "\r\n\r\n" + body);
            peer->disconnectFromHost();
        });
    });

    QString previousState;
    for (QString name : {"google", "microsoft", "google-contacts", "google-calendar"}) {
        auto service = oauth::provider(name);
        const bool google = name.startsWith("google");
        assert(service.authorize.scheme() == "https" && service.token.scheme() == "https");
        assert(service.authorize.host() ==
               (google ? "accounts.google.com" : "login.microsoftonline.com"));
        assert(service.token.host() ==
               (google ? "oauth2.googleapis.com" : "login.microsoftonline.com"));
        service.token = endpoint;
        Obj user{{"provider", name},
                 {"email", "ana+test@example.org"},
                 {"client_id", "app-id"},
                 {"client_secret", "private+&=value"}};
        QString challenge, redirect;
        QTcpSocket browser;
        browser.setProxy(QNetworkProxy::NoProxy);
        auto open = [&](const QUrl &url) {
            QUrlQuery query(url);
            auto state = query.queryItemValue("state");
            assert(state.size() == 43 && state != previousState);
            previousState = state;
            challenge = query.queryItemValue("code_challenge");
            assert(challenge.size() == 43);
            assert(query.queryItemValue("code_challenge_method") == "S256");
            assert(!query.hasQueryItem("client_secret") && !query.hasQueryItem("code_verifier"));
            assert(url.toEncoded().contains("login_hint=ana%2Btest%40example.org"));
            auto scope = query.queryItemValue("scope", QUrl::FullyDecoded);
            if (google) {
                if (name == "google")
                    assert(scope == "https://mail.google.com/");
                else {
                    assert(scope.contains("openid") && scope.contains("userinfo.email"));
                    assert(!scope.contains("mail.google.com"));
                    assert(scope.contains("auth/contacts") == (name == "google-contacts"));
                    assert(scope.contains("auth/calendar.events") == (name == "google-calendar"));
                    assert(scope.contains("auth/calendar.calendarlist.readonly") ==
                           (name == "google-calendar"));
                }
                assert(query.queryItemValue("access_type") == "offline");
            } else {
                assert(scope.contains("offline_access"));
                assert(scope.contains("https://outlook.office.com/IMAP.AccessAsUser.All"));
                assert(scope.contains("https://outlook.office.com/SMTP.Send"));
            }
            redirect = query.queryItemValue("redirect_uri", QUrl::FullyDecoded);
            QUrl local(redirect);
            assert(local.host() == (google ? "127.0.0.1" : "localhost"));
            browser.connectToHost(QHostAddress::LocalHost, local.port());
            browser.write("GET /?code=test%2Bcode&state=" + state.toLatin1() +
                          " HTTP/1.1\r\nHost: " + local.authority().toLatin1() + "\r\n\r\n");
            return true;
        };
        response = {{"token_type", "Bearer"},
                    {"scope", service.scope},
                    {"access_token", "access"},
                    {"refresh_token", "old+&="},
                    {"expires_in", 3600}};
        auto result = oauth::run(nullptr, user, service, open);
        assert(result["access"] == "access" && result["refresh"] == "old+&=");
        assert(result["expires_in"] == 3600);
        assert(browser.readAll().startsWith("HTTP/1.1 200"));
        assert(post.contains("grant_type=authorization_code") && post.contains("code=test%2Bcode"));
        assert(post.contains("client_secret=private%2B%26%3Dvalue") == google);
        QUrlQuery form(QString::fromLatin1(post));
        assert(form.queryItemValue("redirect_uri", QUrl::FullyDecoded) == redirect);
        auto verifier = form.queryItemValue("code_verifier");
        assert(verifier.size() == 43 && verifier != previousState);
        auto hash = QCryptographicHash::hash(verifier.toLatin1(), QCryptographicHash::Sha256);
        assert(hash.toBase64(QByteArray::Base64UrlEncoding | QByteArray::OmitTrailingEquals) ==
               challenge.toLatin1());

        user["refresh"] = result["refresh"];
        response.remove("refresh_token");
        response.remove("scope");
        auto closed = [](const QUrl &) {
            qFatal("Unexpected browser launch");
            return false;
        };
        assert(oauth::run(nullptr, user, service, closed)["refresh"] == "old+&=");
        assert(post.contains("refresh_token=old%2B%26%3D") && !post.contains("code_verifier"));
        response["refresh_token"] = "rotated";
        assert(oauth::run(nullptr, user, service, closed)["refresh"] == "rotated");
    }
    assert(requests == 12);
    auto google = oauth::provider("google");
    google.token = endpoint;
    Obj account{{"provider", "google"}, {"client_id", "id"}};
    assert(oauth::run(nullptr, account, google, [](const QUrl &) {
               QTimer::singleShot(
                   0, [] { button(QApplication::activeModalWidget(), "Cancelar")->click(); });
               return true;
           }).isEmpty());
    auto failure = oauth::run(nullptr, account, google, [](const QUrl &) { return false; });
    assert(failure.contains("error"));
    assert(requests == 12);
    oauth::Form refresh{{"refresh_token", "sensitive"}};
    status = 307;
    assert(oauth::exchange(google, refresh).contains("error") && requests == 13);
    status = 400;
    response = {{"error", "invalid_grant"}, {"error_description", "sensitive"}};
    auto error = oauth::exchange(google, refresh);
    assert(error.contains("error") && !QJsonDocument(error).toJson().contains("sensitive"));
    status = 200;
    response = {{"token_type", "Bearer"}, {"access_token", "a\nb"}, {"expires_in", 3600}};
    assert(oauth::exchange(google, refresh).contains("error"));
    response["access_token"] = "valid";
    auto temporary = oauth::exchange(google, {{"code", "test"}});
    assert(temporary["access"] == "valid" && temporary["refresh"] == "");
    response["scope"] = "openid";
    assert(oauth::exchange(google, refresh).contains("error"));
    response["scope"] = google.scope;
    response["extra"] = QString(70000, 'a');
    assert(oauth::exchange(google, refresh).contains("error"));
}
