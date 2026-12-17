static void testRules() {
    auto modal = [] {
        auto dialog = QApplication::activeModalWidget();
        assert(dialog);
        return dialog;
    };
    Obj existing{{"enabled", true}, {"name", "Archivo"}, {"field", "subject"},
                 {"needle", "oferta"}, {"folder", "archive"}, {"read", false}, {"star", false}};
    Obj args{{"account", "ana@example.org"},
             {"folders", QJsonArray{QJsonArray{"archive", "Archivo"},
                                    QJsonArray{"local-team", "Trabajo/Equipo"}}},
             {"rows", QJsonArray{existing}}};
    QTimer::singleShot(0, [=] {
        auto dialog = modal();
        auto list = dialog->findChild<QTreeWidget *>();
        assert(list && list->topLevelItemCount() == 1);
        assert(!button(dialog, "Guardar filtros")->isEnabled());
        list->topLevelItem(0)->setCheckState(0, Qt::Unchecked);
        QTimer::singleShot(0, [=] {
            auto editor = modal();
            auto accept = button(editor, "Aceptar");
            assert(!accept->isEnabled());
            auto inputs = editor->findChildren<QLineEdit *>();
            assert(inputs.size() == 2);
            inputs[0]->setText("Equipo");
            inputs[1]->setText("ana@example.org");
            assert(!accept->isEnabled());
            for (auto field : editor->findChildren<QComboBox *>())
                if (field->accessibleName() == "Mover a carpeta")
                    field->setCurrentIndex(field->findData("local-team"));
            assert(accept->isEnabled());
            for (auto check : editor->findChildren<QCheckBox *>())
                check->setChecked(true);
            accept->click();
        });
        button(dialog, "Nuevo filtro")->click();
        assert(list->topLevelItemCount() == 2);
        button(dialog, "Subir")->click();
        assert(list->topLevelItem(0)->text(0) == "Equipo");
        assert(button(dialog, "Guardar filtros")->isEnabled());
        button(dialog, "Guardar filtros")->click();
    });
    Obj result = call("rules", args);
    auto rows = result["rows"].toArray();
    assert(rows.size() == 2);
    auto first = rows.at(0).toObject();
    assert(first["name"] == "Equipo" && first["field"] == "sender");
    assert(first["needle"] == "ana@example.org" && first["folder"] == "local-team");
    assert(first["enabled"] == true && first["read"] == true && first["star"] == true);
    assert(rows.at(1).toObject()["enabled"] == false);
    args["rows"] = rows;
    QTimer::singleShot(0, [=] {
        auto dialog = modal();
        QTimer::singleShot(0, [=] {
            auto editor = modal();
            for (auto field : editor->findChildren<QComboBox *>())
                if (field->accessibleName() == "Campo")
                    field->setCurrentIndex(field->findData("recipient"));
            button(editor, "Aceptar")->click();
        });
        button(dialog, "Editar")->click();
        button(dialog, "Bajar")->click();
        auto list = dialog->findChild<QTreeWidget *>();
        list->setCurrentItem(list->topLevelItem(0));
        button(dialog, "Eliminar")->click();
        button(dialog, "Guardar filtros")->click();
    });
    rows = call("rules", args)["rows"].toArray();
    assert(rows.size() == 1 && rows.at(0).toObject()["field"] == "recipient");
    QTimer::singleShot(0, [=] {
        auto dialog = modal();
        button(dialog, "Eliminar")->click();
        button(dialog, "Cancelar")->click();
    });
    assert(call("rules", args).isEmpty());
}
