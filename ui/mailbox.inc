static Obj unifiedDialog(QWidget *parent, const Obj &o) {
    QDialog d(parent);
    d.setWindowTitle("Bandeja unificada · Rustbird");
    d.resize(1020, 620);
    auto col = boxLayout<Col>(&d, 20, 20, 10);
    col->addWidget(label("Bandeja unificada", "title"));
    col->addWidget(
        label("Recibidos de todas las cuentas · mensajes descargados en este equipo", "muted"));
    auto unavailable = o["unavailable"].toArray();
    if (!unavailable.isEmpty())
        col->addWidget(
            label(QString("Buzones no disponibles · %1").arg(unavailable.size()), "muted"));
    auto search = boxLayout<Row>(nullptr, 0, 0, 8);
    QLineEdit query(str(o, "query"));
    query.setMaxLength(1024);
    query.setPlaceholderText("Buscar en Recibidos de todas las cuentas");
    search->addWidget(&query, 1);
    auto find = button("Buscar");
    search->addWidget(find);
    auto receive = button("Recibir de todas", "sync");
    receive->setToolTip(
        "Consultar Recibidos con la sesión activa y las credenciales guardadas en el llavero");
    receive->setAutoDefault(false);
    search->addWidget(receive);
    col->addLayout(search);
    QTreeWidget messages;
    messages.setObjectName("inboxes");
    messages.setHeaderLabels({"Asunto", "De", "Cuenta", "Fecha"});
    messages.setRootIsDecorated(false);
    messages.setUniformRowHeights(true);
    messages.setAlternatingRowColors(true);
    messages.header()->setStretchLastSection(false);
    messages.header()->setSectionResizeMode(0, QHeaderView::Stretch);
    messages.setColumnWidth(1, 182);
    messages.setColumnWidth(2, 202);
    messages.setColumnWidth(3, 165);
    for (auto raw : o["rows"].toArray()) {
        auto m = raw.toObject();
        auto row = new QTreeWidgetItem(
            &messages, {str(m, "subject"), str(m, "sender"), str(m, "account"), str(m, "date")});
        if (m["star"].toBool())
            row->setIcon(0, icon("star", "#edaa30"));
        QFont font = messages.font();
        font.setBold(!m["read"].toBool());
        for (int i = 0; i < 4; i++) {
            row->setFont(i, font);
            row->setToolTip(i, Qt::convertFromPlainText(row->text(i)));
        }
    }
    col->addWidget(&messages, 1);
    auto preview = label({}, "muted");
    preview->setWordWrap(true);
    preview->setFixedHeight(52);
    col->addWidget(preview);
    QObject::connect(&messages, &QTreeWidget::currentItemChanged, &d, [&](QTreeWidgetItem *row) {
        preview->setText(
            str(o["rows"].toArray().at(messages.indexOfTopLevelItem(row)).toObject(), "preview"));
    });
    if (messages.topLevelItemCount())
        messages.setCurrentItem(messages.topLevelItem(0));
    else
        preview->setText("No hay mensajes que mostrar.");
    auto row = boxLayout<Row>(nullptr, 0, 0, 8);
    auto prev = button("Anterior"), next = button("Siguiente"), cancel = button("Cerrar"),
         open = button("Abrir en su cuenta", {}, "primary");
    prev->setEnabled(o["page"].toInt() > 0);
    next->setEnabled(o["next"].toBool());
    open->setEnabled(messages.topLevelItemCount() > 0);
    for (auto b : {prev, next, cancel, open, find})
        b->setAutoDefault(false);
    row->addWidget(prev);
    row->addWidget(label(QString("Página %1").arg(o["page"].toInt() + 1), "muted"));
    row->addWidget(next);
    row->addStretch();
    row->addWidget(cancel);
    row->addWidget(open);
    col->addLayout(row);
    Obj answer;
    auto action = [&](QPushButton *b, QString cmd) {
        QObject::connect(b, &QPushButton::clicked, &d, [&, cmd] {
            answer = {{"cmd", cmd},
                      {"index", messages.indexOfTopLevelItem(messages.currentItem())},
                      {"query", query.text()}};
            d.accept();
        });
    };
    action(receive, "receive");
    action(open, "open");
    action(prev, "prev");
    action(next, "next");
    action(find, "search");
    QObject::connect(&query, &QLineEdit::returnPressed, find, &QPushButton::click);
    QObject::connect(&messages, &QTreeWidget::itemActivated, open, &QPushButton::click);
    QObject::connect(cancel, &QPushButton::clicked, &d, &QDialog::reject);
    d.exec();
    return answer;
}

static Obj serverDialog(QWidget *parent, const Obj &o) {
    QDialog d(parent);
    d.setMinimumWidth(495);
    d.setWindowTitle("Servidor IMAP · Rustbird");
    auto col = boxLayout<Col>(&d, 22, 22, 12);
    auto cmd = str(o, "operation");
    bool trash = cmd == "remote-trash", move = trash || cmd == "remote-move",
         create = cmd == "remote-create", rename = cmd == "remote-rename";
    QString action = trash    ? "Mover a la papelera IMAP"
                     : move   ? "Mover en el servidor"
                     : create ? "Crear carpeta"
                     : rename ? "Renombrar carpeta"
                              : "Sincronizar marcas";
    col->addWidget(label(action, "title"));
    col->addWidget(label(str(o, "email"), "muted"));
    QLineEdit name;
    QComboBox folder;
    folder.setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
    if (move) {
        auto hint =
            label(QString(trash ? "Elige la papelera de tu proveedor. Se moverán %1 mensajes en el "
                                  "servidor y se recordará la carpeta para la próxima vez."
                                : "Se moverán %1 mensajes en el servidor. Esta acción también "
                                  "cambia la carpeta en tus otros dispositivos.")
                      .arg(o["count"].toInt()),
                  "muted");
        hint->setWordWrap(true);
        hint->setMinimumHeight(64);
        col->addWidget(hint);
        folder.addItem("Selecciona la carpeta de destino", QString());
        if (!trash)
            folder.addItem("Recibidos", "inbox");
        for (auto raw : o["folders"].toArray()) {
            auto pair = raw.toArray();
            folder.addItem(pair.at(1).toString(), pair.at(0).toString());
        }
        if (trash)
            folder.setCurrentIndex(qMax(0, folder.findData(str(o, "trash"))));
        col->addWidget(&folder);
    } else {
        if (!create)
            col->addWidget(label(str(o, "folder")));
        if (rename || create) {
            name.setPlaceholderText(create ? "Nombre o ruta, por ejemplo Proyectos/Equipo"
                                           : "Nuevo nombre dentro de la misma carpeta");
            col->addWidget(&name);
        } else {
            auto hint = label("Se actualizarán las marcas de lectura y destacados en ambos "
                              "sentidos. Los mensajes que hayan desaparecido del servidor se "
                              "conservarán en Recuperados de IMAP.",
                              "muted");
            hint->setMinimumHeight(84);
            hint->setWordWrap(true);
            col->addWidget(hint);
        }
    }
    auto row = boxLayout<Row>(nullptr, 0, 0, 8);
    auto cancel = button("Cancelar"), ok = button(action, {}, "primary");
    row->addStretch();
    row->addWidget(cancel);
    row->addWidget(ok);
    col->addLayout(row);
    if (move) {
        ok->setEnabled(folder.currentIndex() > 0);
        QObject::connect(&folder, qOverload<int>(&QComboBox::currentIndexChanged), &d,
                         [&](int i) { ok->setEnabled(i > 0); });
    }
    QObject::connect(cancel, &QPushButton::clicked, &d, &QDialog::reject);
    QObject::connect(ok, &QPushButton::clicked, &d, &QDialog::accept);
    if (!d.exec())
        return {};
    return {{"ok", true}, {"name", name.text()}, {"destination", folder.currentData().toString()}};
}

static Obj batchProgress(QWidget *parent, const Obj &o) {
    static QPointer<QProgressDialog> popup;
    if (!o.contains("title")) {
        delete popup.data();
        return {};
    }
    if (!popup) {
        popup = new QProgressDialog({},
                                    o["history"].toBool() ? "Detener tras este mensaje"
                                                          : "Detener al terminar esta carpeta",
                                    0, 0, parent);
        popup->setWindowModality(Qt::ApplicationModal);
        popup->setMinimumDuration(0);
        popup->setMinimumWidth(405);
        popup->setWindowTitle("Recibir mensajes · Rustbird");
        auto text = label();
        popup->setLabel(text);
        popup->show();
    }
    popup->setLabelText(str(o, "title").left(90));
    QApplication::processEvents();
    return {{"cancelled", popup->wasCanceled()}};
}

static void batchResult(QWidget *parent, const Obj &o) {
    QDialog d(parent);
    d.setWindowTitle("Recibir mensajes · Rustbird");
    d.resize(710, 355);
    auto col = boxLayout<Col>(&d, 20, 20, 12);
    col->addWidget(label(
        o["cancelled"].toBool() ? "Recepción detenida" : "Resultado de la recepción", "title"));
    QStringList rows;
    for (auto line : o["lines"].toArray())
        rows << line.toString();
    QPlainTextEdit result;
    result.setReadOnly(true);
    result.setPlainText(rows.join("\n"));
    col->addWidget(&result);
    auto close = button("Cerrar", {}, "primary");
    col->addWidget(close, 0, Qt::AlignRight);
    QObject::connect(close, &QPushButton::clicked, &d, &QDialog::accept);
    d.exec();
}
