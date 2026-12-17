// Feed parser and subscription UI tests. No network request is performed.
static void testFeeds() {
    auto parse = [](const QString &xml) { return call("feeds", {{"xml", xml}}); };
    auto rss = parse(R"(<rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/">
        <channel><title>Diario</title><item><guid>abc</guid>
        <title>Sol &amp; luna</title><description>Resumen</description>
        <content:encoded><![CDATA[<p>Texto <b>visible</b></p>
        <img src="https://example.org/tracker"><script>oculto()</script>]]></content:encoded>
        <link>https://example.org/articulo</link>
        <pubDate>Tue, 14 Nov 2023 22:13:20 +0000</pubDate>
        </item></channel></rss>)");
    assert(rss["entries"].toArray().size() == 1);
    auto article = rss["entries"].toArray().at(0).toObject();
    assert(article["id"] == "abc" && article["title"] == "Sol & luna");
    assert(article["body"] == "Texto visible" && article["stamp"] == 1700000000);
    assert(article["link"] == "https://example.org/articulo");
    auto atom = parse(R"(<feed xmlns="http://www.w3.org/2005/Atom"><entry>
        <id>tag:example.org,2023:uno</id><title>España</title>
        <link rel="alternate" href="https://example.org/uno"/>
        <link rel="enclosure" href="https://example.org/adjunto"/>
        <updated>2023-11-14T22:13:20Z</updated><summary type="html">Texto &lt;b&gt;plano&lt;/b&gt;</summary>
        </entry><entry><title>Dos</title><link href="file:///ignored"/>
        <content type="xhtml"><div xmlns="http://www.w3.org/1999/xhtml"><p>Otro</p></div></content>
        </entry></feed>)")["entries"].toArray();
    assert(atom.size() == 2);
    auto first = atom.at(0).toObject();
    assert(first["title"] == "España" && first["body"] == "Texto plano");
    assert(first["stamp"] == 1700000000 && first["link"] == "https://example.org/uno");
    assert(atom.at(1).toObject()["body"] == "Otro" && !atom.at(1).toObject().contains("link"));
    assert(parse("<!DOCTYPE feed><feed/>").contains("error"));
    assert(parse("<!DOCTYPE feed [<!ENTITY x 'test'>]><feed>&x;</feed>").contains("error"));
    assert(parse("<rss><channel>").contains("error"));
    assert(parse("<html/>").contains("error"));
    assert(parse("<feed><entry><link href='" + QString(262145, 'a') +
                 "'/></entry></feed>").contains("error"));
    assert(parse("<feed>" + QString("<entry><title>x</title></entry>").repeated(501) +
                 "</feed>").contains("error"));
    assert(parse(QString(2 * 1024 * 1024 + 1, ' ')).contains("error"));

    auto modal = [] {
        auto dialog = QApplication::activeModalWidget();
        assert(dialog);
        return dialog;
    };
    QTimer::singleShot(0, [=] {
        assert(!button(modal(), "Actualizar")->isEnabled());
        QTimer::singleShot(0, [=] {
            auto d = modal();
            auto inputs = d->findChildren<QLineEdit *>();
            assert(inputs.size() == 2);
            inputs[0]->setText("Ciencia");
            auto save = button(d, "Guardar fuente");
            for (auto url : {"file:///test.xml", "http://example.org/", "https:///feed",
                             "https://user:pass@example.org/rss", "https://example.org/#token",
                             "https://example.org/rss?access_token=secret"}) {
                inputs[1]->setText(url);
                assert(!save->isEnabled());
            }
            inputs[1]->setText("https://example.org/rss");
            assert(save->isEnabled());
            save->click();
        });
        button(modal(), "Nueva suscripción")->click();
    });
    Obj source = call("feeds");
    assert(source["action"] == "add" && source["url"] == "https://example.org/rss");
    assert(source["name"] == "Ciencia");
    Obj data{{"rows", QJsonArray{source}}};
    QTimer::singleShot(0, [=] { button(modal(), "Leer entradas")->click(); });
    auto open = call("feeds", data);
    assert(open["action"] == "open" && open["url"] == source["url"]);
    QTimer::singleShot(0, [=] {
        QTimer::singleShot(0, [=] { button(modal(), "Cancelar suscripción")->click(); });
        button(modal(), "Cancelar suscripción")->click();
    });
    auto remove = call("feeds", data);
    assert(remove["action"] == "remove" && remove["url"] == source["url"]);
}
