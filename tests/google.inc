namespace {
static QString str(const Obj &o, const char *k) {
    return o[k].toString();
}
#include "../ui/google_http.inc"
} // namespace
static void testGoogle() {
    for (QString s :
         {"http://people.googleapis.com/v1/people/me",
          "https://people.googleapis.com.example.org/v1/people/me",
          "https://invalid@people.googleapis.com/v1/people/me",
          "https://people.googleapis.com:444/v1/people/me", "https://accounts.google.com/token",
          "https://www.googleapis.com/drive/v3/files"}) {
        assert(!google::allowed(QUrl(s), "GET"));
        assert(google::request(
                   nullptr, {{"url", s}, {"token", "fixture"}, {"method", "GET"}})["status"] == 0);
    }
    assert(google::allowed(QUrl("https://people.googleapis.com/v1/people:createContact"), "POST"));
    assert(google::allowed(QUrl("https://www.googleapis.com/calendar/v3/users/me/calendarList"),
                           "GET"));
    assert(!google::allowed(QUrl("https://people.googleapis.com/v1/people/c1"), "DELETE"));
    assert(!google::allowed(QUrl("https://openidconnect.googleapis.com/v1/userinfo"), "PATCH"));
    QTimer::singleShot(0, [] {
        auto w = QApplication::activeModalWidget();
        auto client = w->findChild<QLineEdit *>("googleClient");
        auto secret = w->findChild<QLineEdit *>("googleSecret");
        assert(secret->echoMode() == QLineEdit::Password);
        assert(!button(w, "Continuar")->isEnabled());
        client->setText("test");
        secret->setText("only-a-test");
        client->setText("new");
        assert(secret->text().isEmpty());
        button(w, "Continuar")->click();
    });
    auto args = call("google-settings", {{"kind", "contacts"}});
    assert(args["client_id"] == "new" && !args["remember"].toBool());
    QTimer::singleShot(0, [] {
        auto w = QApplication::activeModalWidget();
        auto list = w->findChild<QComboBox *>("googleCalendars");
        assert(list->count() == 2 && list->currentData() == "two");
        assert(list->currentText().contains("Solo lectura"));
        list->setCurrentIndex(0);
        button(w, "Revisar cambios")->click();
    });
    auto picked = call(
        "google-calendars",
        {{"last", "two"},
         {"calendars", QJsonArray{Obj{{"name", "Agenda"}, {"id", "one"}},
                                  Obj{{"name", "Lector"}, {"id", "two"}, {"readonly", true}}}}});
    assert(picked["id"] == "one");
    QTcpServer server;
    server.setProxy(QNetworkProxy::NoProxy);
    assert(server.listen(QHostAddress::LocalHost));
    int status = 200;
    int requests = 0;
    QObject::connect(&server, &QTcpServer::newConnection, [&] {
        auto peer = server.nextPendingConnection();
        QObject::connect(peer, &QTcpSocket::readyRead, peer, [&, peer] {
            auto bytes = peer->peek(peer->bytesAvailable());
            if (!bytes.endsWith("{\"name\":\"test\"}"))
                return;
            ++requests;
            assert(bytes.startsWith("PATCH /resource HTTP/1.1"));
            assert(bytes.contains("If-Match: \"test\""));
            auto data = QByteArray("{\"result\":true}");
            peer->write("HTTP/1.1 " + QByteArray::number(status) +
                        " Test\r\nLocation: /forbidden\r\nConnection: close\r\nContent-Type: "
                        "application/json\r\nContent-Length: " +
                        QByteArray::number(data.size()) + "\r\n\r\n" + data);
            peer->disconnectFromHost();
        });
    });
    QNetworkRequest req(QUrl(QString("http://127.0.0.1:%1/resource").arg(server.serverPort())));
    req.setRawHeader("If-Match", "\"test\"");
    for (int code : {200, 302, 401, 412, 429}) {
        status = code;
        auto reply = google::send(nullptr, req, "PATCH", "{\"name\":\"test\"}");
        assert(reply["status"] == code);
        assert(reply["data"].toObject()["result"].toBool() == (code == 200));
    }
    assert(requests == 5);
}
