// The manager edits a draft in memory. Rust validates and saves the ordered
// list for the current account only when the user chooses Guardar filtros.
static const QMap<QString, QString> ruleFields{
    {"sender", "Remitente"}, {"subject", "Asunto"},
    {"recipient", "Para o Cc"}, {"body", "Cuerpo"}};

static Obj editRule(QWidget *parent, const Obj &rule, const Array &folders) {
    QDialog d(parent);
    d.setWindowTitle(rule.isEmpty() ? "Nuevo filtro" : "Editar filtro");
    d.setMinimumWidth(495);
    auto col = boxLayout<Col>(&d, 24, 20, 12);
    col->addWidget(label(d.windowTitle(), "title"));
    QLineEdit name(str(rule, "name")), needle(str(rule, "needle"));
    name.setPlaceholderText("Nombre del filtro");
    name.setAccessibleName("Nombre del filtro");
    name.setMaxLength(100);
    col->addWidget(&name);
    col->addWidget(label("Si el campo contiene este texto", "name"));
    auto condition = boxLayout<Row>(nullptr, 0, 0, 8);
    QComboBox field;
    field.setAccessibleName("Campo");
    for (auto key : {"sender", "subject", "recipient", "body"})
        field.addItem(ruleFields.value(key), key);
    field.setCurrentIndex(qMax(0, field.findData(str(rule, "field"))));
    needle.setPlaceholderText("Texto que debe coincidir");
    needle.setAccessibleName("Texto que debe coincidir");
    needle.setMaxLength(256);
    condition->addWidget(&field);
    condition->addWidget(&needle, 1);
    col->addLayout(condition);
    col->addWidget(label("Se ignoran las mayúsculas y minúsculas.", "muted"));
    col->addWidget(line());
    col->addWidget(label("Acciones locales", "name"));
    QComboBox folder;
    folder.setAccessibleName("Mover a carpeta");
    folder.setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
    folder.setMinimumContentsLength(25);
    folder.addItem("Sin mover", "");
    for (auto value : folders) {
        auto pair = value.toArray();
        folder.addItem(icon("folder"), pair.at(1).toString(), pair.at(0).toString());
    }
    folder.setCurrentIndex(folder.findData(str(rule, "folder")));
    auto move = boxLayout<Row>(nullptr, 0, 0, 8);
    move->addWidget(label("Mover a"));
    move->addWidget(&folder, 1);
    col->addLayout(move);
    QCheckBox read("Marcar como leído"), star("Destacar");
    read.setChecked(rule["read"].toBool());
    star.setChecked(rule["star"].toBool());
    col->addWidget(&read);
    col->addWidget(&star);
    auto actions = boxLayout<Row>(nullptr, 0, 0, 8);
    auto cancel = button("Cancelar"), accept = button("Aceptar", {}, "primary");
    actions->addStretch();
    actions->addWidget(cancel);
    actions->addWidget(accept);
    col->addLayout(actions);
    auto validate = [&] {
        auto valid = [](const QString &s) {
            for (auto c : s)
                if (c.category() == QChar::Other_Control)
                    return false;
            return !s.trimmed().isEmpty();
        };
        accept->setEnabled(valid(name.text()) && valid(needle.text()) &&
                           folder.currentIndex() >= 0 &&
                           (folder.currentIndex() > 0 || read.isChecked() || star.isChecked()));
    };
    QObject::connect(&name, &QLineEdit::textChanged, &d, validate);
    QObject::connect(&needle, &QLineEdit::textChanged, &d, validate);
    QObject::connect(&folder, qOverload<int>(&QComboBox::currentIndexChanged), &d, validate);
    QObject::connect(&read, &QCheckBox::toggled, &d, validate);
    QObject::connect(&star, &QCheckBox::toggled, &d, validate);
    QObject::connect(cancel, &QPushButton::clicked, &d, &QDialog::reject);
    QObject::connect(accept, &QPushButton::clicked, &d, &QDialog::accept);
    accept->setDefault(true);
    validate();
    name.setFocus();
    if (!d.exec())
        return {};
    return {{"name", name.text().trimmed()}, {"field", field.currentData().toString()},
            {"needle", needle.text().trimmed()}, {"enabled", rule["enabled"].toBool(true)},
            {"folder", folder.currentData().toString()}, {"read", read.isChecked()},
            {"star", star.isChecked()}};
}

static Obj rulesDialog(QWidget *parent, const Obj &o) {
    QDialog dialog(parent);
    dialog.setWindowTitle("Filtros de mensajes · Rustbird");
    dialog.resize(865, 485);
    const auto folders = o["folders"].toArray();
    auto root = boxLayout<Col>(&dialog, 22, 20, 14);
    auto header = boxLayout<Row>(nullptr, 0, 0, 12);
    auto title = boxLayout<Col>(nullptr, 0, 0, 5);
    title->addWidget(label("Filtros de mensajes", "title"));
    auto account = str(o, "account");
    auto caption = label(account.isEmpty() ? "Cuenta actual" : account, "muted");
    caption->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    title->addWidget(caption);
    header->addLayout(title, 1);
    auto add = button(" Nuevo filtro", "write", "primary");
    header->addWidget(add);
    root->addLayout(header);
    root->addWidget(line());
    auto help = label("Los filtros activos se aplican a los mensajes nuevos de Recibidos. "
                      "Se combinan las marcas y se usa el primer destino que coincida.", "muted");
    help->setWordWrap(true);
    root->addWidget(help);
    QTreeWidget list;
    list.setHeaderLabels({"Filtro activo", "Condición", "Acciones locales"});
    list.setAccessibleName("Filtros en orden de aplicación");
    list.setRootIsDecorated(false);
    list.setSelectionMode(QAbstractItemView::SingleSelection);
    list.setEditTriggers(QAbstractItemView::NoEditTriggers);
    list.header()->setSectionsMovable(false);
    list.header()->setSectionResizeMode(QHeaderView::Stretch);
    list.header()->setSectionResizeMode(0, QHeaderView::Interactive);
    list.setColumnWidth(0, 175);
    list.setStyleSheet("QTreeWidget { border: 1px solid #dfe6f0; border-radius: 7px; }"
                       "QHeaderView::section { border: none; background: #f3f6fb; "
                       "padding: 9px; color: #526883; font-weight: bold; }"
                       "QTreeWidget::item { padding: 9px 5px; }"
                       "QTreeWidget::item:selected { background: #e1efff; color: #104fa9; }");
    root->addWidget(&list, 1);
    auto empty = label("Crea un filtro para organizar los próximos mensajes de esta cuenta.", "empty");
    empty->setAlignment(Qt::AlignCenter);
    empty->setWordWrap(true);
    root->addWidget(empty, 1);
    auto row = boxLayout<Row>(nullptr, 0, 0, 8);
    auto up = button("Subir", {}, "chip"), down = button("Bajar", {}, "chip");
    auto edit = button("Editar", "write", "chip"), remove = button("Eliminar", "trash", "chip");
    row->addWidget(up);
    row->addWidget(down);
    row->addStretch();
    row->addWidget(edit);
    row->addWidget(remove);
    root->addLayout(row);
    root->addWidget(line());
    auto footer = boxLayout<Row>(nullptr, 0, 0, 8);
    auto cancel = button("Cancelar"), save = button("Guardar filtros", {}, "primary");
    footer->addStretch();
    footer->addWidget(cancel);
    footer->addWidget(save);
    root->addLayout(footer);

    auto show = [&](QTreeWidgetItem *item, const Obj &rule) {
        item->setData(0, Qt::UserRole, rule);
        item->setText(0, str(rule, "name"));
        item->setCheckState(0, rule["enabled"].toBool() ? Qt::Checked : Qt::Unchecked);
        item->setText(1, ruleFields.value(str(rule, "field")) + " contiene «" +
                             str(rule, "needle") + "»");
        QStringList actions;
        if (!str(rule, "folder").isEmpty())
            for (const auto &v : folders) {
                auto pair = v.toArray();
                if (rule["folder"] == pair.at(0))
                    actions << "Mover a " + pair.at(1).toString();
            }
        if (rule["read"].toBool())
            actions << "Leído";
        if (rule["star"].toBool())
            actions << "Destacado";
        item->setText(2, actions.join(" · "));
        for (int i = 0; i < 3; ++i)
            item->setToolTip(i, item->text(i).toHtmlEscaped());
    };
    auto value = [](QTreeWidgetItem *item) {
        auto rule = item->data(0, Qt::UserRole).toJsonObject();
        rule["enabled"] = item->checkState(0) == Qt::Checked;
        return rule;
    };
    auto update = [&] {
        int i = list.indexOfTopLevelItem(list.currentItem());
        edit->setEnabled(i >= 0);
        remove->setEnabled(i >= 0);
        up->setEnabled(i > 0);
        down->setEnabled(i >= 0 && i + 1 < list.topLevelItemCount());
        list.setVisible(list.topLevelItemCount() > 0);
        empty->setVisible(list.topLevelItemCount() == 0);
    };
    for (auto rule : o["rows"].toArray())
        show(new QTreeWidgetItem(&list), rule.toObject());
    if (list.topLevelItemCount())
        list.setCurrentItem(list.topLevelItem(0));
    save->setEnabled(false);
    auto modify = [&](QTreeWidgetItem *item) {
        auto rule = editRule(&dialog, item ? value(item) : Obj{}, folders);
        if (rule.isEmpty())
            return;
        if (!item)
            item = new QTreeWidgetItem(&list);
        show(item, rule);
        list.setCurrentItem(item);
        update();
    };
    auto move = [&](int delta) {
        auto index = list.indexOfTopLevelItem(list.currentItem());
        auto item = list.takeTopLevelItem(index);
        list.insertTopLevelItem(index + delta, item);
        list.setCurrentItem(item);
        save->setEnabled(true);
        update();
    };
    QObject::connect(&list, &QTreeWidget::itemChanged, &dialog, [=] { save->setEnabled(true); });
    QObject::connect(&list, &QTreeWidget::currentItemChanged, &dialog, update);
    QObject::connect(&list, &QTreeWidget::itemActivated, &dialog, modify);
    QObject::connect(add, &QPushButton::clicked, &dialog, [&] { modify(nullptr); });
    QObject::connect(edit, &QPushButton::clicked, &dialog, [&] { modify(list.currentItem()); });
    QObject::connect(up, &QPushButton::clicked, &dialog, [&] { move(-1); });
    QObject::connect(down, &QPushButton::clicked, &dialog, [&] { move(1); });
    QObject::connect(remove, &QPushButton::clicked, &dialog, [&] {
        delete list.takeTopLevelItem(list.indexOfTopLevelItem(list.currentItem()));
        save->setEnabled(true);
        update();
    });
    QObject::connect(cancel, &QPushButton::clicked, &dialog, &QDialog::reject);
    QObject::connect(save, &QPushButton::clicked, &dialog, &QDialog::accept);
    update();
    if (!dialog.exec())
        return {};
    Array rows;
    for (int i = 0; i < list.topLevelItemCount(); ++i)
        rows.append(value(list.topLevelItem(i)));
    return {{"rows", rows}};
}
