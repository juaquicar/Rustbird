static Obj editSearch(QWidget *parent, const Obj &row) {
    QDialog d(parent);
    d.setWindowTitle(row["id"].toInt() ? "Editar búsqueda" : "Nueva búsqueda");
    d.resize(590, 380);
    auto col = boxLayout<Col>(&d, 24, 20, 12);
    col->addWidget(label(d.windowTitle(), "title"));
    auto form = new QFormLayout;
    form->setSpacing(10);
    QLineEdit name(str(row, "name")), query(str(row, "query"));
    name.setPlaceholderText("Contratos pendientes");
    query.setPlaceholderText("asunto:contrato es:pendiente");
    form->addRow("&Nombre", &name);
    form->addRow("&Consulta", &query);
    QCheckBox global("Todos los buzones de esta cuenta, salvo la papelera");
    global.setChecked(row["global"].toBool());
    form->addRow(&global);
    form->addRow(label("Si desmarcas la opción, se buscará en la carpeta abierta.", "muted"));
    col->addLayout(form);

    auto filters = boxLayout<Row>(nullptr, 0, 0, 6);
    auto insert = [&](QString term) {
        auto q = query.text().trimmed();
        query.setText(q.isEmpty() ? term : q + " " + term);
        query.setFocus();
    };
    auto fields = button("Campo", "search", "chip");
    fields->setStyleSheet("QPushButton {padding-right:24px;}"
                          "QPushButton::menu-indicator {subcontrol-position:center right;right:6px;}");
    auto menu = new QMenu(fields);
    for (QString field : {"de:", "para:", "asunto:", "texto:", "etiqueta:"})
        menu->addAction(field, &d, [=] { insert(field); });
    fields->setMenu(menu);
    filters->addWidget(fields);
    auto quick = [&](QString caption, QString term) {
        auto b = button(caption, {}, "chip", term);
        QObject::connect(b, &QPushButton::clicked, &d, [=] { insert(term); });
        filters->addWidget(b);
    };
    quick("No leídos", "es:pendiente");
    quick("Destacados", "es:destacado");
    quick("Adjuntos", "con:adjunto");
    filters->addStretch();
    col->addLayout(filters);
    auto help = label("Usa comillas para una frase y un guion para excluir palabras.\n"
                      "Ejemplo   asunto:\"costa norte\" -hotel etiqueta:trabajo", "muted");
    help->setWordWrap(true);
    col->addWidget(help);
    col->addStretch();
    auto bottom = boxLayout<Row>(nullptr, 0, 0, 8);
    auto cancel = button("Cancelar"), save = button("Guardar búsqueda", {}, "primary");
    auto validate = [&] {
        save->setEnabled(!name.text().trimmed().isEmpty() && !query.text().trimmed().isEmpty());
    };
    QObject::connect(&name, &QLineEdit::textChanged, &d, validate);
    QObject::connect(&query, &QLineEdit::textChanged, &d, validate);
    QObject::connect(cancel, &QPushButton::clicked, &d, &QDialog::reject);
    QObject::connect(save, &QPushButton::clicked, &d, &QDialog::accept);
    save->setDefault(true);
    validate();
    bottom->addStretch();
    bottom->addWidget(cancel);
    bottom->addWidget(save);
    col->addLayout(bottom);
    name.setFocus();
    if (!d.exec())
        return {};
    return {{"action", "save"}, {"id", row.value("id")}, {"name", name.text().trimmed()},
            {"query", query.text().trimmed()}, {"global", global.isChecked()}};
}

static Obj savedDialog(QWidget *parent, const Obj &o) {
    QDialog d(parent);
    d.setWindowTitle("Búsquedas guardadas · Rustbird");
    d.resize(780, 500);
    auto col = boxLayout<Col>(&d, 22, 20, 12);
    auto top = boxLayout<Row>(nullptr, 0, 0, 8);
    top->addWidget(label("Búsquedas guardadas", "title"), 1);
    auto create = button("Nueva búsqueda", "plus", "primary", "Guardar la consulta actual o crear otra");
    create->setShortcut(QKeySequence::New);
    top->addWidget(create);
    col->addLayout(top);
    if (!str(o, "account").isEmpty())
        col->addWidget(label(str(o, "account"), "muted"));
    col->addWidget(line());

    QTreeWidget list;
    list.setAccessibleName("Búsquedas de esta cuenta");
    list.setRootIsDecorated(false);
    list.setAlternatingRowColors(true);
    list.setFrameShape(QFrame::NoFrame);
    list.setHeaderLabels({"Nombre", "Ámbito", "Consulta"});
    list.setColumnWidth(0, 200);
    list.setColumnWidth(1, 180);
    list.setStyleSheet("QHeaderView::section {background:#f3f6fb; border:0; padding:7px; color:#526883;}"
                       "QTreeWidget::item {padding:8px 4px;}"
                       "QTreeWidget::item:selected {background:#e1efff;color:#104fa9;}");
    for (auto v : o["rows"].toArray()) {
        auto row = v.toObject();
        QString scope = row["global"].toBool() ? "Todos los buzones" : "Carpeta actual";
        auto item = new QTreeWidgetItem(&list, {str(row, "name"), scope, str(row, "query")});
        item->setData(0, Qt::UserRole, row);
        item->setToolTip(2, str(row, "query").toHtmlEscaped());
        if (row["id"] == o["selected"])
            list.setCurrentItem(item);
    }
    bool populated = list.topLevelItemCount() > 0;
    if (populated && !list.currentItem())
        list.setCurrentItem(list.topLevelItem(0));
    col->addWidget(&list, 1);
    list.setVisible(populated);
    if (!populated) {
        auto empty = label("Guarda tu primera búsqueda para repetirla cuando recibas correo nuevo.", "empty");
        empty->setAlignment(Qt::AlignCenter);
        empty->setWordWrap(true);
        col->addWidget(empty, 1);
    }
    auto help = label("Combina de:ana, para:luis, asunto:viaje o texto:hotel con etiqueta:trabajo, "
                      "es:pendiente, es:leído, es:destacado, con:adjunto o sin:adjunto.\n"
                      "Separa alternativas con | y excluye términos con un guion, por ejemplo "
                      "de:ana | de:luis -hotel.", "notice");
    help->setWordWrap(true);
    col->addWidget(help);
    auto actions = boxLayout<Row>(nullptr, 0, 0, 8);
    auto remove = button("Eliminar", "trash"), edit = button("Editar", "write", "chip");
    auto close = button("Cerrar"), open = button("Abrir búsqueda", "search", "primary");
    for (auto b : {remove, edit, open})
        b->setEnabled(populated);
    actions->addWidget(remove);
    actions->addWidget(edit);
    actions->addWidget(label(str(o, "notice"), "muted"), 1);
    actions->addWidget(close);
    actions->addWidget(open);
    col->addLayout(actions);
    Obj answer;
    auto current = [&] {
        return list.currentItem() ? list.currentItem()->data(0, Qt::UserRole).toJsonObject() : Obj{};
    };
    auto modify = [&](const Obj &row) {
        auto result = editSearch(&d, row);
        if (!result.isEmpty()) {
            answer = result;
            d.accept();
        }
    };
    auto apply = [&] {
        answer = {{"action", "open"}, {"id", current().value("id")}};
        d.accept();
    };
    QObject::connect(create, &QPushButton::clicked, &d, [&] {
        modify({{"query", o["query"]}, {"global", o["global"]}});
    });
    QObject::connect(edit, &QPushButton::clicked, &d, [&] { modify(current()); });
    QObject::connect(open, &QPushButton::clicked, &d, apply);
    QObject::connect(&list, &QTreeWidget::itemActivated, &d, apply);
    QObject::connect(close, &QPushButton::clicked, &d, &QDialog::reject);
    QObject::connect(remove, &QPushButton::clicked, &d, [&] {
        QMessageBox confirm(QMessageBox::Question, "Eliminar búsqueda", "", QMessageBox::NoButton, &d);
        confirm.setTextFormat(Qt::PlainText);
        confirm.setText("¿Eliminar la búsqueda «" + str(current(), "name") + "»?");
        auto cancel = confirm.addButton("Cancelar", QMessageBox::RejectRole);
        auto erase = confirm.addButton("Eliminar", QMessageBox::DestructiveRole);
        confirm.setDefaultButton(cancel);
        confirm.exec();
        if (confirm.clickedButton() == erase) {
            answer = {{"action", "delete"}, {"id", current().value("id")}};
            d.accept();
        }
    });
    if (o["draft"].isObject())
        QTimer::singleShot(0, &d, [&] { modify(o["draft"].toObject()); });
    d.exec();
    return answer;
}
