static void testRich() {
    // All file URLs point to a synthetic resource owned by this test.
    QTemporaryFile resource;
    assert(resource.open());
    resource.write("contenido de prueba");
    resource.flush();
    const auto url = QUrl::fromLocalFile(resource.fileName());
    auto hostile = QString(
        "<head><link rel='stylesheet' href='%1'><style>@import url('https://example.invalid/css');"
        "</style></head><body background='%1'><script>script-no-visible</script>"
        "<p style='background-image:url(%1)'><strong>Hola</strong> mundo</p>"
        "<img src='%1'><IMG SRC='https://example.invalid/tracker'>"
        "<img src='data:image/png;base64,AAAA'><a href='%1'>Enlace</a></body>").arg(url.toString());
    auto inspect = [url](QTextEdit *view) {
        auto html = view->toHtml();
        assert(view->toPlainText().contains("Hola mundo"));
        for (auto value : {"example.invalid", "script-no-visible", "file:", "data:image",
                           "<img", "href=", "background-image"})
            assert(!html.contains(value, Qt::CaseInsensitive));
        assert(view->document()->resource(QTextDocument::StyleSheetResource, url)
                   .toByteArray().isEmpty());
    };
    QTimer::singleShot(0, [=] {
        auto dlg = QApplication::activeModalWidget();
        auto view = dlg->findChild<QTextEdit *>("messageText");
        assert(view && view->isReadOnly());
        inspect(view);
        button(dlg, "Cerrar")->click();
    });
    call("html", {{"html", hostile}, {"subject", "<b>Texto literal</b>"}});

    QTimer::singleShot(0, [=] {
        auto dlg = QApplication::activeModalWidget();
        auto text = dlg->findChild<QTextEdit *>("messageText");
        assert(text && !text->acceptRichText());
        button(dlg, "Con formato")->click();
        assert(text->acceptRichText());
        if (QGuiApplication::platformName() == "offscreen") {
            auto data = new QMimeData;
            data->setHtml(hostile);
            QApplication::clipboard()->setMimeData(data);
            text->paste();
            inspect(text);
            QApplication::clipboard()->clear();
        }
        text->setPlainText("Hola   mundo\n\nSegundo punto");
        auto cursor = text->textCursor();
        cursor.select(QTextCursor::WordUnderCursor);
        text->setTextCursor(cursor);
        button(dlg, "N")->click();
        button(dlg, "C")->click();
        button(dlg, "S")->click();
        text->moveCursor(QTextCursor::End);
        button(dlg, "1. Lista")->click();
        button(dlg, "Guardar borrador")->click();
    });
    auto draft = call("compose");
    assert(draft["body"] == "Hola   mundo\n\n1. Segundo punto" &&
           !draft["html"].toString().isEmpty());

    QTimer::singleShot(0, [] {
        auto dlg = QApplication::activeModalWidget();
        auto text = dlg->findChild<QTextEdit *>("messageText");
        assert(text->acceptRichText());
        auto check = [text] {
            auto cursor = text->textCursor();
            cursor.setPosition(1);
            auto format = cursor.charFormat();
            assert(format.fontWeight() >= QFont::DemiBold);
            assert(format.fontItalic() && format.fontUnderline());
        };
        check();
        QTimer::singleShot(0, [] { button(QApplication::activeModalWidget(), "Cancelar")->click(); });
        button(dlg, "Con formato")->click();
        check();
        QTimer::singleShot(0, [] {
            button(QApplication::activeModalWidget(), "Usar texto plano")->click();
        });
        button(dlg, "Con formato")->click();
        assert(!text->acceptRichText());
        button(dlg, "Guardar borrador")->click();
    });
    auto plain = call("compose", draft);
    assert(plain["html"].toString().isEmpty() && plain["body"] == draft["body"]);

    QTimer::singleShot(0, [] {
        auto dlg = QApplication::activeModalWidget();
        auto text = dlg->findChild<QTextEdit *>("messageText");
        assert(!text->acceptRichText() && text->toPlainText() == "Alternativa legible");
        button(dlg, "Guardar borrador")->click();
    });
    call("compose", {{"body", "Alternativa legible"}, {"html", "<img src='cid:imagen'>"}});
}
