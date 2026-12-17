extern "C" const char *rustbird_compose(const char *, bool (*)(const void *, const char *),
                                        const void *);

static void testAutosave() {
    // Exercise the real repeating timer with a shorter interval. One failed
    // write must be retried, then unchanged content should produce no writes.
    struct Log {
        mutable QVector<Obj> writes;
    } log;
    auto save = [](const void *context, const char *input) {
        auto &entries = static_cast<const Log *>(context)->writes;
        entries.append(QJsonDocument::fromJson(input).object());
        return entries.size() > 1;
    };
    QTimer::singleShot(0, [&] {
        auto dlg = QApplication::activeModalWidget();
        auto timer = dlg->findChild<QTimer *>("composeAutosave");
        assert(timer && timer->isActive() && timer->interval() == 5000 && !timer->isSingleShot());
        auto body = dlg->findChild<QTextEdit *>("messageText");
        button(dlg, "Con formato")->click();
        body->insertPlainText("Primera versión");
        auto files = dlg->findChild<QListWidget *>();
        auto item = new QListWidgetItem("adjunto", files);
        item->setData(Qt::UserRole, "/private/path");
        auto subject = dlg->findChildren<QLineEdit *>();
        for (auto field : subject)
            if (field->placeholderText() == "Asunto")
                field->setText("Prueba");
        timer->setInterval(10);
        int ticks = 0;
        QEventLoop loop;
        QObject::connect(timer, &QTimer::timeout, &loop, [&] {
            ++ticks;
            if (ticks == 3) {
                assert(log.writes.size() == 2 && log.writes.first() == log.writes.last());
                assert(body->document()->isUndoAvailable());
                body->insertPlainText(" y segunda");
            }
            if (ticks == 4)
                loop.quit();
        });
        loop.exec();
        assert(log.writes.size() == 3);
        auto copy = log.writes.last();
        assert(copy["body"] == "Primera versión y segunda" && copy["subject"] == "Prueba");
        assert(!copy["html"].toString().isEmpty() && copy["bcc"] == "privado@example.org");
        assert(copy["parts"].toArray() == QJsonArray({0, QJsonValue::Null}));
        assert(!copy.contains("paths") && !copy.contains("send") && !copy.contains("password"));
        QTimer::singleShot(0, [] {
            auto box = qobject_cast<QMessageBox *>(QApplication::activeModalWidget());
            box->button(QMessageBox::Cancel)->click();
        });
        qobject_cast<QDialog *>(dlg)->reject();
        assert(dlg->isVisible());
        QTimer::singleShot(0, [] {
            auto box = qobject_cast<QMessageBox *>(QApplication::activeModalWidget());
            box->button(QMessageBox::Discard)->click();
        });
        qobject_cast<QDialog *>(dlg)->reject();
    });
    Obj options{{"files", QJsonArray{"uno.bin"}}, {"bcc", "privado@example.org"}};
    auto result = rustbird_compose(QJsonDocument(options).toJson(), save, &log);
    assert(QJsonDocument::fromJson(result).object()["discard"] == true);

    QTimer::singleShot(0, [] { button(QApplication::activeModalWidget(), "Más tarde")->click(); });
    assert(call("recover-compose").isEmpty());
    QTimer::singleShot(
        0, [] { button(QApplication::activeModalWidget(), "Descartar copia")->click(); });
    assert(call("recover-compose")["action"] == "discard");
    QTimer::singleShot(
        0, [] { button(QApplication::activeModalWidget(), "Revisar borrador")->click(); });
    assert(call("recover-compose")["action"] == "review");
    auto recover = log.writes.last();
    recover["modified"] = true;
    recover["recover"] = true;
    recover["send"] = true;
    QTimer::singleShot(0, [] {
        auto dlg = QApplication::activeModalWidget();
        assert(!button(dlg, "Enviar")->isVisible() &&
               !button(dlg, "Guardar en Salida")->isVisible());
        auto body = dlg->findChild<QTextEdit *>("messageText");
        assert(body->acceptRichText() && body->toPlainText() == "Primera versión y segunda");
        QTimer::singleShot(0, [] {
            auto box = qobject_cast<QMessageBox *>(QApplication::activeModalWidget());
            box->button(QMessageBox::Save)->click();
        });
        qobject_cast<QDialog *>(dlg)->reject();
    });
    auto draft = call("compose", recover);
    assert(draft["send"] == false && draft["queue"] == false && draft["body"] == recover["body"]);
}
