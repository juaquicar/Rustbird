// Parsed articles are plain text. No link, enclosure or embedded resource in
// the feed becomes a request. Only the explicit Actualizar action uses HTTPS.
static constexpr int feedLimit = 2 * 1024 * 1024;

static QUrl feedUrl(const QString &source) {
    QUrl url(source, QUrl::StrictMode);
    if (!url.isValid() || url.scheme() != "https" || url.host().isEmpty() ||
        url.authority().contains('@') || !url.userInfo().isEmpty() ||
        url.hasFragment() || url.toEncoded().size() > 4096)
        return {};
    static const QSet<QString> credentialKeys{
        "password", "passwd", "authorization", "access_token", "api_key",
        "apikey", "client_secret", "secret", "token"};
    for (const auto &param : QUrlQuery(url).queryItems(QUrl::FullyDecoded))
        if (credentialKeys.contains(param.first.toLower()))
            return {};
    return url;
}

static QString feedText(QString text) {
    if (!text.contains('<') && !text.contains('&'))
        return text.trimmed();
    OfflineDocument doc;
    doc.setHtml(passiveHtml(text));
    return doc.toPlainText().trimmed();
}

static Obj parseFeed(const QByteArray &data) {
    if (data.size() > feedLimit)
        return {{"error", "La fuente supera los 2 MiB."}};
    QXmlStreamReader xml(data);
    xml.setEntityExpansionLimit(0);
    Array entries;
    QString root, field, content;
    QStringList path;
    int entryDepth = 0;
    QHash<QString, QString> values;
    while (!xml.atEnd()) {
        auto token = xml.readNext();
        if (token == QXmlStreamReader::DTD || token == QXmlStreamReader::EntityReference)
            return {{"error", "No se admiten DTD ni entidades externas."}};
        if (xml.isStartElement()) {
            auto tag = xml.name().toString().toLower();
            path.append(tag);
            if (path.size() > 48)
                return {{"error", "La fuente tiene demasiados niveles XML."}};
            if (path.size() == 1) {
                root = tag;
                if (root != "rss" && root != "feed" && root != "rdf")
                    return {{"error", "El documento no es una fuente RSS ni Atom."}};
            }
            if (!entryDepth &&
                ((root == "feed" && path.size() == 2 && tag == "entry") ||
                 (root == "rss" && path.size() == 3 && path[1] == "channel" && tag == "item") ||
                 (root == "rdf" && path.size() == 2 && tag == "item"))) {
                entryDepth = path.size();
                values.clear();
            } else if (entryDepth && path.size() == entryDepth + 1) {
                field = tag;
                content.clear();
                if (tag == "link" && root == "feed") {
                    auto rel = xml.attributes().value("rel").toString();
                    if (rel.isEmpty() || rel == "alternate")
                        content = xml.attributes().value("href").toString();
                }
            } else if (entryDepth && !content.isEmpty()) {
                content += ' ';
            }
        } else if (xml.isCharacters() && !field.isEmpty()) {
            content += xml.text();
        } else if (xml.isEndElement()) {
            if (entryDepth && path.size() == entryDepth + 1) {
                static const QSet<QString> fields{"id", "guid", "link", "title", "pubdate", "date",
                    "updated", "published", "description", "summary", "encoded", "content"};
                if (fields.contains(field) && !content.trimmed().isEmpty())
                    values[field] = content.trimmed();
                field.clear();
            } else if (entryDepth && path.size() == entryDepth) {
                entryDepth = 0;
                auto title = feedText(values.value("title")).simplified();
                auto body = feedText(values.value("encoded", values.value("content",
                            values.value("description", values.value("summary")))));
                auto id = values.value("id", values.value("guid"));
                QUrl link(values.value("link"), QUrl::StrictMode);
                auto stamp = values.value("published", values.value("pubdate",
                             values.value("updated", values.value("date"))));
                auto date = QDateTime::fromString(stamp, Qt::ISODate);
                if (!date.isValid())
                    date = QDateTime::fromString(stamp, Qt::RFC2822Date);
                Obj item{{"title", title}, {"body", body}, {"id", id}};
                if (date.isValid())
                    item["stamp"] = date.toSecsSinceEpoch();
                if (link.isValid() && !link.host().isEmpty() && link.userInfo().isEmpty() &&
                    (link.scheme() == "https" || link.scheme() == "http"))
                    item["link"] = link.toString(QUrl::FullyEncoded);
                if (!title.isEmpty() || !body.isEmpty()) {
                    if (entries.size() >= 500)
                        return {{"error", "La fuente supera las 500 entradas."}};
                    entries.append(item);
                }
            }
            path.removeLast();
        }
        if (content.size() > 256 * 1024)
            return {{"error", "Un campo de la fuente supera los 262 144 caracteres."}};
    }
    if (xml.hasError() || root.isEmpty())
        return {{"error", "La fuente contiene XML incompleto o no válido."}};
    return {{"entries", entries}};
}

static Obj fetchFeed(QWidget *parent, const QString &source) {
    const auto url = feedUrl(source);
    if (url.isEmpty())
        return {{"error", "Se necesita una dirección HTTPS sin credenciales."}};
    QNetworkAccessManager network;
    network.setProxy(QNetworkProxy::NoProxy);
    QNetworkRequest request(url);
    request.setRawHeader("Accept", "application/rss+xml, application/atom+xml, application/xml, text/xml");
    request.setRawHeader("Accept-Encoding", "identity");
    request.setRawHeader("User-Agent", "Rustbird Feed Reader");
    request.setAttribute(QNetworkRequest::RedirectPolicyAttribute, QNetworkRequest::ManualRedirectPolicy);
    request.setAttribute(QNetworkRequest::CookieLoadControlAttribute, QNetworkRequest::Manual);
    request.setAttribute(QNetworkRequest::CookieSaveControlAttribute, QNetworkRequest::Manual);
    request.setAttribute(QNetworkRequest::AuthenticationReuseAttribute, QNetworkRequest::Manual);
    QProgressDialog progress("Descargando de " + url.host(), "Cancelar", 0, 0, parent);
    progress.setWindowTitle("Actualizar fuente");
    progress.setWindowModality(Qt::WindowModal);
    progress.setMinimumDuration(0);
    progress.show();
    QEventLoop loop;
    QTimer deadline;
    deadline.setSingleShot(true);
    QByteArray data;
    QString failure;
    auto reply = network.get(request);
    reply->setReadBufferSize(65536);
    auto consume = [&] {
        if (!failure.isEmpty() || !reply->isOpen())
            return;
        data += reply->read(qMin<qint64>(reply->bytesAvailable(), feedLimit + 1 - data.size()));
        if (data.size() > feedLimit) {
            failure = "La fuente supera los 2 MiB.";
            reply->abort();
        }
    };
    QObject::connect(reply, &QNetworkReply::readyRead, &loop, consume);
    QObject::connect(reply, &QNetworkReply::finished, &loop, &QEventLoop::quit);
    QObject::connect(&deadline, &QTimer::timeout, &loop, [&] {
        failure = "La descarga superó los 15 segundos.";
        reply->abort();
    });
    QObject::connect(&progress, &QProgressDialog::canceled, &loop, [&] {
        failure = "Descarga cancelada.";
        reply->abort();
    });
    deadline.start(15000);
    if (!reply->isFinished())
        loop.exec();
    deadline.stop();
    consume();
    if (!failure.isEmpty())
        return {{"error", failure}};
    auto status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
    if (status >= 300 && status < 400)
        return {{"error", "La fuente redirige a otra dirección. Suscríbete a su URL HTTPS final."}};
    if (reply->error() != QNetworkReply::NoError || status != 200)
        return {{"error", "No se pudo descargar la fuente HTTPS. " + reply->errorString()}};
    return parseFeed(data);
}

static Obj addFeed(QWidget *parent) {
    QDialog d(parent);
    d.setWindowTitle("Nueva suscripción");
    d.setMinimumWidth(495);
    auto layout = boxLayout<Col>(&d, 24, 22, 12);
    layout->addWidget(label("Nueva suscripción", "title"));
    QLineEdit name, url;
    name.setPlaceholderText("Nombre de la fuente");
    name.setAccessibleName("Nombre de la fuente");
    name.setMaxLength(100);
    url.setPlaceholderText("https://ejemplo.org/noticias.xml");
    url.setAccessibleName("Dirección HTTPS");
    layout->addWidget(&name);
    layout->addWidget(&url);
    layout->addWidget(label("Usa una URL pública HTTPS sin usuario, contraseña ni claves.\n"
                            "Solo se descargará contenido cuando pulses Actualizar.", "muted"));
    auto actions = boxLayout<Row>(nullptr, 0, 0, 8);
    auto cancel = button("Cancelar"), save = button("Guardar fuente", {}, "primary");
    actions->addStretch();
    actions->addWidget(cancel);
    actions->addWidget(save);
    layout->addLayout(actions);
    auto validate = [&] {
        auto title = name.text().trimmed();
        save->setEnabled(!title.isEmpty() && title != "." && title != ".." &&
                         !title.contains('/') && !feedUrl(url.text().trimmed()).isEmpty());
    };
    QObject::connect(&name, &QLineEdit::textChanged, &d, validate);
    QObject::connect(&url, &QLineEdit::textChanged, &d, validate);
    QObject::connect(cancel, &QPushButton::clicked, &d, &QDialog::reject);
    QObject::connect(save, &QPushButton::clicked, &d, &QDialog::accept);
    validate();
    name.setFocus();
    if (!d.exec())
        return {};
    return {{"action", "add"}, {"name", name.text().trimmed()},
            {"url", QString::fromUtf8(feedUrl(url.text().trimmed()).toEncoded())}};
}

static Obj feedsDialog(QWidget *parent, const Obj &o) {
    if (o.contains("xml"))
        return parseFeed(str(o, "xml").toUtf8());
    QDialog d(parent);
    d.setWindowTitle("Fuentes RSS y Atom · Rustbird");
    d.resize(760, 465);
    auto root = boxLayout<Col>(&d, 22, 20, 12);
    auto header = boxLayout<Row>(nullptr, 0, 0, 8);
    header->addWidget(label("Fuentes RSS y Atom", "title"), 1);
    auto add = button(" Nueva suscripción", "plus", "primary");
    header->addWidget(add);
    root->addLayout(header);
    root->addWidget(line());
    if (!str(o, "account").isEmpty())
        root->addWidget(label(str(o, "account"), "muted"));
    QListWidget list;
    list.setAccessibleName("Suscripciones");
    list.setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    list.setStyleSheet("QListWidget::item {padding: 10px 8px; border-bottom:1px solid #e8ecf4;}"
                       "QListWidget::item:selected {background:#e1efff; color:#104fa9;}");
    for (auto v : o["rows"].toArray()) {
        auto source = v.toObject();
        auto stamp = source["checked"].toVariant().toLongLong();
        auto checked = stamp ? QDateTime::fromSecsSinceEpoch(stamp).toString("dd/MM/yyyy HH:mm")
                             : QString("Sin actualizar");
        auto item = new QListWidgetItem(str(source, "name") + "   ·   " + checked +
                                        "\n" + str(source, "url"), &list);
        item->setData(Qt::UserRole, str(source, "url"));
        item->setToolTip(str(source, "url").toHtmlEscaped());
        if (o["selected"] == source["url"])
            list.setCurrentItem(item);
    }
    if (list.count() && !list.currentItem())
        list.setCurrentRow(0);
    auto empty = label("Añade una fuente RSS o Atom para leerla en Rustbird.", "empty");
    empty->setAlignment(Qt::AlignCenter);
    empty->setWordWrap(true);
    empty->setVisible(list.count() == 0);
    list.setVisible(list.count() > 0);
    root->addWidget(&list, 1);
    root->addWidget(empty, 1);
    auto actions = boxLayout<Row>(nullptr, 0, 0, 8);
    auto remove = button("Cancelar suscripción", "trash");
    auto update = button("Actualizar", "sync", "chip");
    auto open = button("Leer entradas", "folder", "chip");
    actions->addWidget(remove);
    actions->addStretch();
    actions->addWidget(update);
    actions->addWidget(open);
    for (auto b : {remove, update, open})
        b->setEnabled(list.count() > 0);
    root->addLayout(actions);
    root->addWidget(line());
    auto footer = boxLayout<Row>(nullptr, 0, 0, 8);
    auto notice = label(str(o, "notice"), "muted");
    if (notice->text().isEmpty())
        notice->setText("Las entradas se guardan como texto en la carpeta Fuentes.");
    notice->setWordWrap(true);
    auto close = button("Cerrar", {}, "chip");
    footer->addWidget(notice, 1);
    footer->addWidget(close);
    root->addLayout(footer);

    Obj result;
    auto current = [&] { return list.currentItem()->data(Qt::UserRole).toString(); };
    QObject::connect(close, &QPushButton::clicked, &d, &QDialog::reject);
    QObject::connect(add, &QPushButton::clicked, &d, [&] {
        result = addFeed(&d);
        if (!result.isEmpty())
            d.accept();
    });
    auto read = [&] {
        result = {{"action", "open"}, {"url", current()}};
        d.accept();
    };
    QObject::connect(open, &QPushButton::clicked, &d, read);
    QObject::connect(&list, &QListWidget::itemActivated, &d, read);
    QObject::connect(remove, &QPushButton::clicked, &d, [&] {
        QMessageBox box(QMessageBox::Question, "Fuentes RSS y Atom",
                        "¿Cancelar la suscripción? Las entradas guardadas se conservarán.",
                        QMessageBox::Yes | QMessageBox::Cancel, &d);
        box.button(QMessageBox::Yes)->setText("Cancelar suscripción");
        box.button(QMessageBox::Cancel)->setText("Volver");
        box.setDefaultButton(QMessageBox::Cancel);
        if (box.exec() == QMessageBox::Yes) {
            result = {{"action", "remove"}, {"url", current()}};
            d.accept();
        }
    });
    QObject::connect(update, &QPushButton::clicked, &d, [&] {
        auto response = fetchFeed(&d, current());
        if (response.contains("error")) {
            notice->setText(str(response, "error"));
            return;
        }
        result = {{"action", "update"}, {"url", current()}, {"entries", response["entries"]}};
        d.accept();
    });
    return d.exec() ? result : Obj{};
}
