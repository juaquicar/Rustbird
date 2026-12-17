// Exercise the native widgets and the incremental requests returned to Rust.
static void testAgenda() {
    auto modal = [] {
        auto dialog = QApplication::activeModalWidget();
        assert(dialog);
        return dialog;
    };
    Obj result = call("agenda", {{"zone", "Europe/Madrid"}, {"local", "20260703T130000"}});
    assert(result["utc"] == "20260703T110000Z");
    QTimer::singleShot(0, [=] {
        auto d = modal();
        d->findChild<QCalendarWidget *>()->setSelectedDate(QDate(2028, 2, 28));
        QTimer::singleShot(0, [=] {
            auto editor = modal();
            for (auto field : editor->findChildren<QLineEdit *>())
                if (field->accessibleName() == "Título")
                    field->setText("Revisión del proyecto");
            for (auto check : editor->findChildren<QCheckBox *>())
                if (check->text() == "Todo el día")
                    check->click();
            for (auto field : editor->findChildren<QDateTimeEdit *>())
                if (field->accessibleName() == "Fin")
                    field->setDate(QDate(2028, 2, 29));
            editor->findChild<QPlainTextEdit *>()->setPlainText("<b>Notas</b>");
            button(editor, "Guardar")->click();
        });
        button(d, "Nuevo evento")->click();
    });
    Obj event = call("agenda", {{"tasks", false}});
    assert(event["action"] == "save" && event["title"] == "Revisión del proyecto");
    assert(event["start"] == "20280228" && event["end"] == "20280301");
    event["uid"] = "event";
    QTimer::singleShot(0, [=] {
        auto d = modal();
        assert(d->findChild<QListWidget *>()->count() == 1);
        assert(d->findChild<QPlainTextEdit *>()->toPlainText().contains("<b>Notas</b>"));
        QTimer::singleShot(0, [=] {
            auto editor = modal();
            for (auto field : editor->findChildren<QLineEdit *>())
                if (field->accessibleName() == "Título")
                    field->setText("Revisión mensual");
            button(editor, "Guardar")->click();
        });
        button(d, "Editar")->click();
    });
    Obj updated = call("agenda", {{"rows", QJsonArray{event}}});
    assert(updated["title"] == "Revisión mensual" && updated["end"] == event["end"]);
    QTimer::singleShot(0, [=] {
        auto d = modal();
        button(d, "Tareas")->click();
        QTimer::singleShot(0, [=] {
            auto editor = modal();
            for (auto field : editor->findChildren<QLineEdit *>())
                if (field->accessibleName() == "Título")
                    field->setText("Preparar la presentación");
            button(editor, "Guardar")->click();
        });
        button(d, "Nueva tarea")->click();
    });
    Obj task = call("agenda", {{"rows", QJsonArray{updated}}});
    assert(task["action"] == "save" && task["task"] == true && task["end"] == "20280228");
    task["uid"] = "task";
    QTimer::singleShot(0, [=] { button(modal(), "Completar")->click(); });
    result = call("agenda", {{"rows", QJsonArray{updated, task}}});
    assert(result["action"] == "toggle" && result["uid"] == "task");
    task["done"] = true;
    QTimer::singleShot(0, [=] {
        auto d = modal();
        assert(button(d, "Reabrir")->isEnabled());
        QTimer::singleShot(0, [=] { button(modal(), "Eliminar")->click(); });
        button(d, "Eliminar")->click();
    });
    result = call("agenda", {{"rows", QJsonArray{updated, task}}});
    assert(result["action"] == "delete" && result["uid"] == "task");
    QTimer::singleShot(0, [=] {
        auto d = modal();
        assert(!button(d, "Eliminar")->isEnabled());
        button(d, "Cerrar")->click();
    });
    assert(call("agenda", {{"rows", QJsonArray{updated}}}).isEmpty());
}
