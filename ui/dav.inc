static Obj davDialog(QWidget *parent, const Obj &o) {
    const bool cards = str(o, "kind") == "contacts";
    QDialog d(parent);
    d.setWindowTitle(cards ? "CardDAV · Rustbird" : "CalDAV · Rustbird");
    d.setMinimumWidth(595);
    auto col = boxLayout<Col>(&d, 24, 22, 12);
    col->addWidget(
        label(cards ? "Sincronizar contactos" : "Sincronizar calendario y tareas", "title"));
    auto explain = label(cards ? "Introduce la URL HTTPS de tu libreta o busca las libretas desde "
                                 "la URL base de CardDAV."
                               : "Introduce la URL HTTPS del calendario o busca los calendarios "
                                 "desde la URL base de CalDAV.",
                         "muted");
    explain->setWordWrap(true);
    col->addWidget(explain);
    auto form = new QFormLayout;
    form->setSpacing(10);
    QLineEdit url(str(o, "url")), user(str(o, "user")), password;
    url.setObjectName("davUrl");
    user.setObjectName("davUser");
    password.setObjectName("davPassword");
    password.setEchoMode(QLineEdit::Password);
    url.setPlaceholderText(cards ? "https://ejemplo.es/dav/libretas/personal/"
                                 : "https://ejemplo.es/dav/calendarios/personal/");
    user.setPlaceholderText("Usuario del servidor DAV");
    form->addRow("Colección", &url);
    form->addRow("Usuario", &user);
    form->addRow("Contraseña", &password);
    col->addLayout(form);
    QCheckBox remember("Recordar en el llavero de Ubuntu");
    remember.setChecked(o["remember"].toBool());
    col->addWidget(&remember);
    auto hint = label("Primero verás los cambios pendientes. Para usar Google abre Menú → Google.",
                      "muted");
    hint->setWordWrap(true);
    hint->setMinimumHeight(60);
    col->addWidget(hint);
    auto actions = boxLayout<Row>(nullptr, 0, 0, 8);
    auto forget = button("Desvincular"), cancel = button("Cancelar"),
         ok = button("Revisar cambios", {}, "primary");
    forget->setVisible(!str(o, "url").isEmpty());
    actions->addWidget(forget);
    auto discover = button(cards ? "Buscar libretas" : "Buscar calendarios");
    actions->addWidget(discover);
    actions->addStretch();
    actions->addWidget(cancel);
    actions->addWidget(ok);
    col->addLayout(actions);
    bool remove = false;
    auto saved = [&] {
        return o["remember"].toBool() && str(o, "url") == url.text().trimmed() &&
               str(o, "user") == user.text().trimmed();
    };
    auto changed = [&] {
        password.clear();
        password.setPlaceholderText(saved() ? "Guardada en el llavero"
                                            : "Contraseña de aplicación del servicio DAV");
    };
    changed();
    QObject::connect(&url, &QLineEdit::textChanged, &d, changed);
    QObject::connect(&user, &QLineEdit::textChanged, &d, changed);
    QObject::connect(forget, &QPushButton::clicked, &d, [&] {
        if (QMessageBox::question(&d, "Desvincular colección",
                                  "¿Quitar la configuración y las credenciales locales? Se "
                                  "conservarán los elementos y el historial de sincronización.",
                                  QMessageBox::Yes | QMessageBox::Cancel,
                                  QMessageBox::Cancel) == QMessageBox::Yes) {
            remove = true;
            d.accept();
        }
    });
    QObject::connect(cancel, &QPushButton::clicked, &d, &QDialog::reject);
    auto targetUrl = [&] {
        auto target = dav::collection(url.text().trimmed());
        auto host = target.host().toLower();
        if (target.isEmpty()) {
            hint->setText("Usa una URL HTTPS sin contraseña, parámetros ni fragmentos.");
            return QUrl();
        }
        if (host == "google.com" || host.endsWith(".google.com") || host == "googleapis.com" ||
            host.endsWith(".googleapis.com")) {
            hint->setText("Para autorizar Google usa Menú → Google. No introduzcas aquí tu "
                          "contraseña de Google.");
            return QUrl();
        }
        if (user.text().trimmed().isEmpty() || (password.text().isEmpty() && !saved())) {
            hint->setText("Escribe el nombre de usuario y la contraseña de este servicio.");
            return QUrl();
        }
        return target;
    };
    QObject::connect(discover, &QPushButton::clicked, &d, [&] {
        auto base = targetUrl();
        if (base.isEmpty())
            return;
        if (password.text().isEmpty()) {
            hint->setText("Escribe la contraseña para buscar en otras colecciones.");
            return;
        }
        const Obj args{{"kind", str(o, "kind")},
                       {"method", "discover"},
                       {"user", user.text().trimmed()},
                       {"password", password.text()}};
        QSet<QUrl> visited;
        while (!base.isEmpty() && visited.size() < 3 && !visited.contains(base)) {
            visited.insert(base);
            const auto response = dav::request(&d, args, base);
            if (response["cancelled"].toBool())
                return;
            if (response.contains("error")) {
                hint->setText(str(response, "error"));
                return;
            }
            auto options = response["collections"].toArray();
            if (!options.isEmpty()) {
                QStringList names;
                for (auto row : options) {
                    auto item = row.toObject();
                    names << str(item, "name") + " · " + QUrl(str(item, "url")).path();
                }
                bool picked = false;
                const auto name = QInputDialog::getItem(
                    &d, "Colecciones disponibles", "Elige la colección", names, 0, false, &picked);
                if (!picked)
                    return;
                auto selected =
                    dav::collection(str(options.at(names.indexOf(name)).toObject(), "url"));
                if (selected.isEmpty())
                    break;
                QSignalBlocker block(&url);
                url.setText(selected.toString(QUrl::FullyEncoded));
                hint->setText("Colección seleccionada. Revisa los cambios antes de aplicarlos.");
                return;
            }
            auto next = str(response, "home");
            if (next.isEmpty())
                next = str(response, "principal");
            base = dav::collection(next);
        }
        hint->setText("No se encontraron colecciones. Introduce la URL directa de tu proveedor.");
    });
    QObject::connect(ok, &QPushButton::clicked, &d, [&] {
        if (!targetUrl().isEmpty())
            d.accept();
    });
    ok->setDefault(true);
    if (!d.exec())
        return {};
    if (remove)
        return {{"forget", true}};
    return {{"url", dav::collection(url.text().trimmed()).toString(QUrl::FullyEncoded)},
            {"user", user.text().trimmed()},
            {"password", password.text()},
            {"remember", remember.isChecked()}};
}

static QString davActionTitle(QString key) {
    if (key == "pull")
        return "Usar versión del servidor";
    if (key == "push")
        return "Enviar versión local";
    if (key == "remove-local")
        return "Eliminar del equipo";
    if (key == "remove-remote")
        return "Eliminar del servidor";
    return "Omitir";
}

static Obj davReview(QWidget *parent, const Obj &o) {
    QDialog d(parent);
    d.setWindowTitle("Revisar cambios · Rustbird");
    d.resize(900, 600);
    auto col = boxLayout<Col>(&d, 20, 20, 10);
    const auto rows = o["rows"].toArray();
    col->addWidget(label(
        str(o, "kind") == "contacts" ? "Cambios en contactos" : "Cambios en la agenda", "title"));
    auto host = label((str(o, "title").isEmpty() ? QUrl(str(o, "url")).host() : str(o, "title")) +
                          "   ·   " + QString::number(rows.size()) + " pendientes   ·   " +
                          QString::number(o["skipped"].toInt()) + " incompatibles",
                      "muted");
    col->addWidget(host);
    auto hint = label("Solo se han seleccionado las altas del servidor. Revisa las versiones antes "
                      "de sustituir o eliminar datos.",
                      "muted");
    hint->setWordWrap(true);
    col->addWidget(hint);
    QTreeWidget list;
    list.setObjectName("davReview");
    list.setRootIsDecorated(false);
    list.setUniformRowHeights(true);
    list.setAlternatingRowColors(true);
    list.setHeaderLabels({"Elemento", "Situación", "Acción"});
    list.setColumnWidth(0, 305);
    list.setColumnWidth(1, 270);
    auto set = [](QTreeWidgetItem *row, QString key) {
        row->setData(2, Qt::UserRole, key);
        row->setText(2, davActionTitle(key));
    };
    for (auto raw : rows) {
        auto v = raw.toObject();
        auto row = new QTreeWidgetItem(&list, {str(v, "title"), str(v, "reason"), {}});
        set(row, v["options"].toArray().at(0).toString());
    }
    col->addWidget(&list, 1);
    auto comparison = boxLayout<Row>(nullptr, 0, 0, 12);
    auto panel = [&](QString heading) {
        auto column = boxLayout<Col>(nullptr, 0, 0, 5);
        column->addWidget(label(heading, "muted"));
        auto field = new QPlainTextEdit;
        field->setReadOnly(true);
        field->setAccessibleName(heading);
        field->setFixedHeight(122);
        column->addWidget(field);
        comparison->addLayout(column, 1);
        return field;
    };
    auto local = panel("En este equipo");
    auto remote = panel("En el servidor");
    col->addLayout(comparison);
    QComboBox choice;
    choice.setObjectName("davChoice");
    auto edit = boxLayout<Row>(nullptr, 0, 0, 8);
    edit->addWidget(label("Acción para esta fila"));
    edit->addWidget(&choice, 1);
    auto upload = button("Enviar altas locales"), reset = button("Omitir todo");
    edit->addWidget(upload);
    edit->addWidget(reset);
    col->addLayout(edit);
    auto selected = [&] {
        QSignalBlocker block(&choice);
        choice.clear();
        auto row = list.currentItem();
        if (!row)
            return;
        auto v = rows.at(list.indexOfTopLevelItem(row)).toObject();
        for (auto raw : v["options"].toArray())
            choice.addItem(davActionTitle(raw.toString()), raw.toString());
        choice.setCurrentIndex(choice.findData(row->data(2, Qt::UserRole)));
        local->setPlainText(str(v, "local"));
        remote->setPlainText(str(v, "remote"));
    };
    QObject::connect(&list, &QTreeWidget::currentItemChanged, &d, selected);
    QObject::connect(&choice, qOverload<int>(&QComboBox::currentIndexChanged), &d, [&] {
        if (auto item = list.currentItem())
            set(item, choice.currentData().toString());
    });
    QObject::connect(reset, &QPushButton::clicked, &d, [&] {
        for (int i = 0; i < rows.size(); ++i)
            set(list.topLevelItem(i), "skip");
        selected();
    });
    QObject::connect(upload, &QPushButton::clicked, &d, [&] {
        for (int i = 0; i < rows.size(); ++i) {
            auto options = rows.at(i).toObject()["options"].toArray();
            if (options == Array{"skip", "push"})
                set(list.topLevelItem(i), "push");
        }
        selected();
    });
    if (!rows.isEmpty())
        list.setCurrentItem(list.topLevelItem(0));
    auto buttons = boxLayout<Row>(nullptr, 0, 0, 8);
    auto ok = button("Aplicar cambios", {}, "primary"), cancel = button("Cancelar");
    buttons->addStretch();
    buttons->addWidget(cancel);
    buttons->addWidget(ok);
    col->addLayout(buttons);
    Array result;
    QObject::connect(cancel, &QPushButton::clicked, &d, &QDialog::reject);
    QObject::connect(ok, &QPushButton::clicked, &d, [&] {
        int sent = 0, deleted = 0, replace = 0;
        result = {};
        for (int i = 0; i < rows.size(); ++i) {
            auto op = list.topLevelItem(i)->data(2, Qt::UserRole).toString();
            result.append(op);
            if (op == "push")
                ++sent;
            if (op.startsWith("remove-"))
                ++deleted;
            if (op == "pull" && rows.at(i).toObject()["options"].toArray().at(0) != "pull")
                ++replace;
        }
        if ((sent || deleted || replace) &&
            QMessageBox::question(
                &d, "Confirmar sincronización",
                QString("Envíos al servidor · %1\nReemplazos o restauraciones locales · "
                        "%2\nEliminaciones · %3\n\n¿Aplicar estos cambios?")
                    .arg(sent)
                    .arg(replace)
                    .arg(deleted),
                QMessageBox::Yes | QMessageBox::Cancel, QMessageBox::Cancel) != QMessageBox::Yes)
            return;
        d.accept();
    });
    if (!d.exec())
        return {};
    return {{"actions", result}};
}
static void davResult(QWidget *parent, const Obj &o) {
    QMessageBox dialog(parent);
    dialog.setWindowTitle("Sincronización DAV · Rustbird");
    dialog.setTextFormat(Qt::PlainText);
    auto errors = o["errors"].toArray();
    dialog.setText(errors.isEmpty() ? "Revisión finalizada" : "Sincronización interrumpida");
    QString text = QString("Aplicados · %1\nSin cambios · %2\nPendientes · %3\nIncompatibles · %4")
                       .arg(o["done"].toInt())
                       .arg(o["unchanged"].toInt())
                       .arg(o["pending"].toInt())
                       .arg(o["unsupported"].toInt());
    if (!errors.isEmpty())
        text += "\n\n" + errors.first().toString();
    dialog.setInformativeText(text);
    dialog.exec();
}
