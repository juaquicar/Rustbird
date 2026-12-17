static void testSaved() {
    auto modal = [] {
        auto d = QApplication::activeModalWidget();
        assert(d);
        return d;
    };
    QTimer::singleShot(0, [=] {
        assert(!button(modal(), "Abrir búsqueda")->isEnabled());
        QTimer::singleShot(0, [=] {
            auto editor = modal();
            auto fields = editor->findChildren<QLineEdit *>();
            assert(fields.size() == 2 && fields[1]->text() == "etiqueta:trabajo");
            assert(editor->findChild<QCheckBox *>()->isChecked());
            assert(!button(editor, "Guardar búsqueda")->isEnabled());
            fields[0]->setText("Equipo");
            button(editor, "No leídos")->click();
            button(editor, "Guardar búsqueda")->click();
        });
        button(modal(), "Nueva búsqueda")->click();
    });
    Obj row = call("saved", {{"query", "etiqueta:trabajo"}, {"global", true}});
    assert(row["action"] == "save" && row["name"] == "Equipo" && row["global"] == true);
    assert(row["query"] == "etiqueta:trabajo es:pendiente");
    row["id"] = 9;
    Obj data{{"rows", QJsonArray{row}}, {"selected", 9}};
    QTimer::singleShot(0, [=] { button(modal(), "Abrir búsqueda")->click(); });
    Obj result = call("saved", data);
    assert(result["action"] == "open" && result["id"] == 9);
    QTimer::singleShot(0, [=] {
        QTimer::singleShot(0, [=] {
            auto editor = modal();
            editor->findChild<QCheckBox *>()->setChecked(false);
            button(editor, "Adjuntos")->click();
            button(editor, "Guardar búsqueda")->click();
        });
        button(modal(), "Editar")->click();
    });
    result = call("saved", data);
    assert(result["id"] == 9 && result["global"] == false);
    assert(result["query"] == "etiqueta:trabajo es:pendiente con:adjunto");
    QTimer::singleShot(0, [=] {
        auto d = modal();
        QTimer::singleShot(0, [=] { button(modal(), "Cancelar")->click(); });
        button(d, "Eliminar")->click();
        assert(modal() == d);
        QTimer::singleShot(0, [=] { button(modal(), "Eliminar")->click(); });
        button(d, "Eliminar")->click();
    });
    result = call("saved", data);
    assert(result["action"] == "delete" && result["id"] == 9);
}
