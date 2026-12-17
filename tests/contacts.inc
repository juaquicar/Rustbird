// Included after the test helpers in desktop.cpp. Only synthetic addresses are used.
static void testContacts() {
    Obj ana{{"id", 1},
            {"name", "Ana Álvarez"},
            {"email", "ana@example.org"},
            {"other_emails", QJsonArray{"casa@example.org", "oficina@example.org"}},
            {"notes", "<b>Texto plano</b>"}};
    Obj zoe{{"id", 2}, {"name", "Zoë"}, {"email", "zoe@example.org"}};
    Obj data{{"rows", QJsonArray{ana, zoe}}, {"selected", 1}};
    auto modal = [] {
        auto dialog = QApplication::activeModalWidget();
        assert(dialog);
        return dialog;
    };
    QTimer::singleShot(0, [=] {
        auto d = modal();
        auto search = d->findChild<QLineEdit *>();
        auto list = d->findChild<QListWidget *>();
        assert(list->count() == 2 && list->currentRow() == 0);
        assert(d->findChild<QPlainTextEdit *>()->toPlainText() == ana["notes"].toString());
        search->setText("sin resultados");
        assert(list->currentRow() == -1);
        search->setText("alvarez");
        assert(list->currentRow() == 0 && list->item(1)->isHidden());
        search->setText("zoe");
        assert(list->currentRow() == 1 && list->item(0)->isHidden());
        button(d, "Redactar")->click();
    });
    Obj result = call("contacts", data);
    assert(result["action"] == "write" && result["id"] == 2);
    QTimer::singleShot(0, [=] {
        auto d = modal();
        auto search = d->findChild<QLineEdit *>();
        auto addresses = d->findChild<QComboBox *>();
        assert(addresses && addresses->count() == 3);
        search->setText("oficina@");
        assert(addresses->currentText() == "oficina@example.org");
        addresses->setCurrentIndex(1);
        button(d, "Redactar")->click();
    });
    result = call("contacts", data);
    assert(result["id"] == 1 && result["email"] == "casa@example.org");
    QTimer::singleShot(0, [=] {
        QTimer::singleShot(0, [=] {
            auto editor = modal();
            auto inputs = editor->findChildren<QLineEdit *>();
            auto save = button(editor, "Guardar contacto");
            assert(inputs.size() == 4 && !save->isEnabled());
            inputs[0]->setText("Estrella");
            inputs[1]->setText("estrella@example.org");
            assert(save->isEnabled());
            save->click();
        });
        button(modal(), "Nuevo contacto")->click();
    });
    result = call("contacts");
    assert(result["action"] == "save" && result["contact"].toObject()["name"] == "Estrella");
    QTimer::singleShot(0, [=] {
        QTimer::singleShot(0, [=] {
            auto editor = modal();
            auto inputs = editor->findChildren<QLineEdit *>();
            assert(inputs[1]->text() == "ana@example.org");
            inputs[0]->setText("Anna");
            auto others = editor->findChild<QPlainTextEdit *>();
            assert(others->toPlainText() == "casa@example.org\noficina@example.org");
            others->setPlainText("  otra@example.org\n\n");
            button(editor, "Guardar contacto")->click();
        });
        button(modal(), "Editar")->click();
    });
    result = call("contacts", data);
    assert(result["action"] == "save" && result["contact"].toObject()["id"] == 1);
    assert(result["contact"].toObject()["name"] == "Anna");
    assert(result["contact"].toObject()["other_emails"] == QJsonArray{"otra@example.org"});
    QTimer::singleShot(0, [=] {
        auto d = modal();
        QTimer::singleShot(0, [=] { button(modal(), "Cancelar")->click(); });
        button(d, "Eliminar")->click();
        assert(modal() == d);
        QTimer::singleShot(0, [=] { button(modal(), "Eliminar")->click(); });
        button(d, "Eliminar")->click();
    });
    result = call("contacts", data);
    assert(result["action"] == "delete" && result["id"] == 1);

    // Check To, Cc and Bcc with the cursor in a list of recipients.
    QTimer::singleShot(0, [=] {
        auto d = modal();
        int tested = 0;
        for (auto field : d->findChildren<QLineEdit *>()) {
            auto completer = field->completer();
            if (!completer)
                continue;
            ++tested;
            field->setText("uno@example.org, ZOE; tres@example.org");
            field->setCursorPosition(field->text().indexOf(';'));
            completer->setCompletionPrefix(field->text());
            assert(completer->completionCount() == 1);
            assert(completer->currentCompletion() ==
                   "uno@example.org, zoe@example.org; tres@example.org");
            field->setText("uno@example.org; ana");
            completer->setCompletionPrefix(field->text());
            assert(completer->currentCompletion() == "uno@example.org; ana@example.org");
        }
        assert(tested == 3);
        button(d, "Guardar borrador")->click();
    });
    call("compose", {{"suggestions", QJsonArray{"ana@example.org", "zoe@example.org"}}});
}
