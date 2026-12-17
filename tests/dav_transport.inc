#include <QtNetwork>

// Exercise the real network stack on loopback. Only this test calls the
// transport directly with a cleartext URL. The desktop ABI requires HTTPS.
namespace {
#include "../ui/dav_transport.inc"
}

static void testDavTransport() {
    const auto https = dav::collection("https://dav.example.org/home/a%20b");
    assert(https.toEncoded() == "https://dav.example.org/home/a%20b/");
    assert(dav::member(https, "https://dav.example.org:443/home/a%20b/contact.vcf") ==
           dav::member(https, "contact.vcf"));
    for (QString value : {"http://dav.example.org/", "https://user:pw@dav.example.org/",
                          "https://dav.example.org/%2E%2e/book", "https://dav.example.org/?a",
                          "https://dav.example.org/#", "file:///tmp/test", "https:///home"})
        assert(davRequest(nullptr, {{"url", value}}).contains("error"));

    QTcpServer server;
    server.setProxy(QNetworkProxy::NoProxy);
    assert(server.listen(QHostAddress::LocalHost));
    const auto root = QString("http://127.0.0.1:%1/book/").arg(server.serverPort());
    const QUrl base(root);
    int status = 207, requests = 0;
    QByteArray response, extra, headers, body;
    QObject::connect(&server, &QTcpServer::newConnection, [&] {
        auto peer = server.nextPendingConnection();
        QObject::connect(peer, &QTcpSocket::readyRead, peer, [&, peer] {
            auto data = peer->peek(peer->bytesAvailable());
            int end = data.indexOf("\r\n\r\n");
            if (end < 0)
                return;
            headers = data.left(end);
            int length = 0;
            for (const auto &line : headers.toLower().split('\n'))
                if (line.startsWith("content-length:"))
                    length = line.mid(15).trimmed().toInt();
            if (data.size() < end + 4 + length)
                return;
            ++requests;
            body = peer->readAll().mid(end + 4);
            if (!status)
                return; // Hold the connection open for cancellation and timeout tests.
            peer->write("HTTP/1.1 " + QByteArray::number(status) + " Test\r\n" + extra +
                        "Connection: close\r\nContent-Length: " +
                        QByteArray::number(response.size()) + "\r\n\r\n" + response);
            peer->disconnectFromHost();
        });
    });
    Obj o{{"url", root},
          {"user", "ana"},
          {"password", "private"},
          {"kind", "contacts"},
          {"method", "list"}};
    assert(call("dav-request", o).contains("error") && !requests);
    auto run = [&] { return dav::request(nullptr, o, base, 3000); };
    const QByteArray start =
        "<D:multistatus xmlns:D=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:carddav\">"
        "<D:response><D:href>/book</D:href><D:propstat><D:prop><D:resourcetype>"
        "<D:collection/><c:addressbook/></D:resourcetype></D:prop>"
        "<D:status>HTTP/1.1 200 OK</D:status></D:propstat><D:propstat><D:prop>"
        "<D:getetag/></D:prop><D:status>HTTP/1.1 404 Not Found</D:status></D:propstat>"
        "</D:response>";
    const QByteArray child = "<D:response><D:href>/book/a%20b.vcf</D:href><D:propstat><D:prop>"
                             "<D:resourcetype/><D:getetag>&quot;v1&quot;</D:getetag></D:prop>"
                             "<D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>";
    const QByteArray end = "</D:multistatus>";
    response = start + child + end;
    const auto entries = run()["entries"].toArray();
    assert(requests == 1 && headers.startsWith("PROPFIND /book/ HTTP/1.1"));
    assert(headers.contains("Authorization: Basic " + QByteArray("ana:private").toBase64()));
    assert(headers.toLower().contains("depth: 1") && body.contains("getetag") &&
           body.contains("resourcetype"));
    assert(entries.size() == 1 && entries[0].toObject()["href"] == root + "a%20b.vcf" &&
           entries[0].toObject()["etag"] == "\"v1\"");

    auto badList = [&](QByteArray xml) {
        const auto result = dav::listing(base, true, xml);
        assert(result.contains("error") && !result.contains("entries"));
    };
    badList(start + child);
    badList(start + child + end + "<extra/>");
    badList(start + child + child + end);
    badList(start + child + "extra text" + end);
    badList(QByteArray(response).replace("<D:getetag>&quot;", "<D:getetag/><D:getetag>&quot;"));
    badList(QByteArray(response).replace("<D:href>/book", "<D:href/><D:href>/book"));
    badList(QByteArray(response).replace("<D:collection/>", "<D:collection>bad</D:collection>"));
    badList("<!DOCTYPE foo>" + response);
    badList(QByteArray(response).replace("DAV:", "other:"));
    badList(QByteArray(response).replace("c:addressbook", "c:calendar"));
    badList(QByteArray(response).replace("&quot;v1&quot;", ""));
    badList(QByteArray(response).replace("&quot;v1&quot;", "W/&quot;v1&quot;"));
    badList(QByteArray(response).replace("200 OK", "403 Forbidden"));
    badList(QByteArray(response).replace("/book/a%20b.vcf", "https://external.example/a.vcf"));
    badList(start + child +
            "<D:response><D:href>/book/a</D:href>"
            "<D:status>HTTP/1.1 507 Limit</D:status></D:response>" +
            end);
    response = start + end;
    response.replace("carddav", "caldav").replace("addressbook", "calendar");
    response.replace("<D:getetag/>", "<D:getetag>W/\"collection\"</D:getetag>")
        .replace("404 Not Found", "200 OK");
    o["kind"] = "calendar";
    assert(run()["entries"].isArray());

    o["kind"] = "contacts";
    o["method"] = "get";
    o["href"] = root + "a%20b.vcf";
    o["etag"] = "\"v1\"";
    status = 200;
    response = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:María\r\nEND:VCARD\r\n";
    extra = "ETag: \"v1\"\r\n";
    auto result = run();
    assert(result["body"].toString().toUtf8() == response && result["etag"] == "\"v1\"");
    assert(headers.startsWith("GET /book/a%20b.vcf ") && headers.contains("If-Match: \"v1\""));
    response.prepend("\xef\xbb\xbf");
    assert(run()["body"] == result["body"]);
    response[0] = char(0xff);
    assert(run().contains("error"));
    response.remove(0, 3);
    extra = "ETag: \"v2\"\r\n";
    assert(run()["status"] == 412);
    extra.clear();
    assert(run()["status"] == 412);
    o["method"] = "put";
    o["body"] = QString::fromUtf8(response);
    response.clear();
    status = 204;
    result = run();
    assert(!result.contains("error") && result["etag"].toString().isEmpty());
    assert(headers.startsWith("PUT /book/a%20b.vcf ") && headers.contains("If-Match: \"v1\"") &&
           headers.contains("text/vcard") && body == o["body"].toString().toUtf8());
    status = 201;
    o["kind"] = "calendar";
    o["body"] = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n";
    o["href"] = "new.ics";
    o["etag"] = "";
    extra = "ETag: \"v3\"\r\n";
    result = run();
    assert(result["href"] == root + "new.ics" && result["etag"] == "\"v3\"");
    assert(headers.startsWith("PUT /book/new.ics ") && headers.contains("If-None-Match: *") &&
           headers.contains("text/calendar") && body == o["body"].toString().toUtf8());
    o["method"] = "delete";
    const int before = requests;
    for (QString tag : {"", "*", "v1", "W/\"weak\"", "\"one\",\"two\"", "\"a\r\nInjected: b\""}) {
        o["etag"] = tag;
        assert(run().contains("error"));
    }
    o["etag"] = "\"v3\"";
    for (QString path : {"", "/book", "/book/", "../outside", "child/file.ics", "/bookish/a",
                         "%2e%2e/file", "..%2fother", "%255cother", "x%00.ics", "/book/x?query",
                         "//another.example/book/x", "http://127.0.0.1:1/book/x", "https://a/b",
                         "http://ana:private@127.0.0.1/book/x", "other#frag"}) {
        o["href"] = path;
        assert(run().contains("error"));
    }
    assert(requests == before);
    o["href"] = result["href"];
    status = 204;
    assert(!run().contains("error"));
    assert(headers.startsWith("DELETE /book/new.ics ") && headers.contains("If-Match: \"v3\""));
    response = "private";
    for (int code : {401, 403, 404, 412, 500}) {
        status = code;
        result = run();
        assert(result["status"] == code && !QJsonDocument(result).toJson().contains("private"));
    }
    status = 307;
    extra = "Location: /book/redirected\r\n";
    const int count = requests;
    assert(run()["status"] == 307 && requests == count + 1);
    o["method"] = "get";
    status = 200;
    extra = "ETag: \"v3\"\r\n";
    response = QByteArray(dav::maxResource + 1, 'x');
    assert(run().contains("error"));
    status = 0;
    assert(dav::request(nullptr, o, base, 50).contains("error"));
    QTimer::singleShot(500, [] { button(QApplication::activeModalWidget(), "Cancelar")->click(); });
    assert(run()["cancelled"] == true);
}

static void testDiscovery() {
    const QUrl base("https://mail.example.org/dav/");
    const QByteArray start =
        "<D:multistatus xmlns:D=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:caldav\">"
        "<D:response><D:href>/dav/</D:href><D:propstat><D:prop>"
        "<D:current-user-principal><D:href>/principal/</D:href></D:current-user-principal>"
        "<c:calendar-home-set><D:href>/cal/</D:href></c:calendar-home-set>"
        "</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>";
    const QByteArray child =
        "<D:response><D:href>/dav/personal/</D:href><D:propstat><D:prop>"
        "<D:resourcetype><D:collection/><c:calendar/></D:resourcetype><D:displayname>Mi "
        "agenda</D:displayname>"
        "</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>";
    const QByteArray end = "</D:multistatus>";
    const auto reply = dav::discovery(base, false, start + child + end);
    assert(reply["home"] == "https://mail.example.org/cal/");
    assert(reply["principal"] == "https://mail.example.org/principal/");
    assert(reply["collections"].toArray()[0].toObject()["name"] == "Mi agenda");
    auto cards = start + child + end;
    cards.replace("caldav", "carddav").replace("calendar", "addressbook");
    assert(dav::discovery(base, true, cards)["collections"].toArray().size() == 1);
    assert(dav::discovery(base, false, start + child).contains("error"));
    assert(dav::discovery(base, false, start + child + child + end).contains("error"));
    for (QString s : {"//elsewhere/", "https://elsewhere/", "https://mail.example.org:444/a/",
                      "../abc/", "/dav/%2Fprivate", "http://mail.example.org/dav/"}) {
        assert(dav::reference(base, s).isEmpty());
    }
    assert(dav::discoveryQuery(false).contains("calendar-home-set"));
}
