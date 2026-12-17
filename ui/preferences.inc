static Obj deliveryDialog(QWidget *parent, const Obj &o) {
    QDialog d(parent);
    d.setWindowTitle("Opciones de correo · Rustbird");
    d.setMinimumWidth(530);
    auto col = boxLayout<Col>(&d, 24, 24, 12);
    col->addWidget(label("Recibir mensajes", "title"));
    col->addWidget(label(str(o, "email"), "muted"));
    QComboBox interval;
    interval.addItem("Sin comprobaciones periódicas", 0);
    for (int minutes : {5, 10, 15, 30, 60})
        interval.addItem(QString("Cada %1 minutos").arg(minutes), minutes);
    interval.setCurrentIndex(qMax(0, interval.findData(o["minutes"].toInt())));
    interval.setAccessibleName("Intervalo de recepción");
    col->addWidget(&interval);
    auto explain = [&](QString text) {
        auto hint = label(text, "muted");
        hint->setWordWrap(true);
        hint->setMinimumHeight(52);
        col->addWidget(hint);
    };
    explain("Se comprueba Recibidos con Rustbird abierto. Si no guardas las "
            "credenciales, pulsa Recibir para identificarte.");
    QCheckBox idle("Recibir al instante con IMAP IDLE"),
        sync("Sincronizar lectura y destacados en ambos sentidos al recibir");
    idle.setObjectName("idle");
    sync.setObjectName("bidirectional");
    for (auto box : {&idle, &sync}) {
        box->setEnabled(o["imap"].toBool());
        box->setChecked(box->isEnabled() && o[box->objectName()].toBool());
        col->addWidget(box);
    }
    idle.setToolTip("Si el servidor no ofrece IDLE, se usa el intervalo elegido o cinco minutos.");
    sync.setToolTip(
        "Actualiza también el servidor. Las bajas remotas se conservan en Recuperados de IMAP.");
    QCheckBox alerts("Mostrar un aviso de escritorio al recibir correo nuevo");
    alerts.setObjectName("alerts");
    alerts.setChecked(o["alerts"].toBool());
    QCheckBox parallel("Seguir recibiendo al cambiar de cuenta"),
        all("Revisar también las demás carpetas IMAP periódicamente");
    parallel.setObjectName("parallel");
    all.setObjectName("all_folders");
    parallel.setChecked(o["parallel"].toBool() && o["remember"].toBool());
    all.setChecked(o["all_folders"].toBool());
    if (!o["remember"].toBool())
        parallel.setText("Recibir con otras cuentas abiertas · requiere el llavero");
    all.setToolTip(
        "Comprueba cada carpeta al intervalo elegido o cada cinco minutos si solo usas IDLE.");
    col->addWidget(&parallel);
    col->addWidget(&all);
    auto update = [&] {
        bool enabled = interval.currentIndex() > 0 || idle.isChecked();
        alerts.setEnabled(enabled);
        parallel.setEnabled(enabled && o["remember"].toBool());
        all.setEnabled(enabled && o["imap"].toBool());
    };
    update();
    QObject::connect(&interval, qOverload<int>(&QComboBox::currentIndexChanged), &d, update);
    QObject::connect(&idle, &QCheckBox::toggled, &d, update);
    col->addWidget(&alerts);
    col->addWidget(line());
    col->addWidget(label("Copia de mensajes enviados", "title"));
    QComboBox destination;
    destination.setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
    destination.setAccessibleName("Carpeta de copia");
    destination.addItem("Solo en este equipo", QString());
    for (auto v : o["folders"].toArray()) {
        auto pair = v.toArray();
        destination.addItem(icon("folder"), pair.at(1).toString(), pair.at(0).toString());
    }
    destination.setCurrentIndex(qMax(0, destination.findData(str(o, "sent"))));
    col->addWidget(&destination);
    explain(destination.count() > 1 ? "Elige una carpeta IMAP solo si tu proveedor no guarda ya "
                                      "una copia en Enviados. La copia remota excluye Cco."
                                    : "Usa «Carpetas del servidor IMAP» para elegir dónde guardar "
                                      "una segunda copia. La copia local se conserva siempre.");
    auto row = boxLayout<Row>(nullptr, 0, 0, 8);
    auto cancel = button("Cancelar"), ok = button("Guardar opciones", {}, "primary");
    row->addStretch();
    row->addWidget(cancel);
    row->addWidget(ok);
    col->addLayout(row);
    QObject::connect(cancel, &QPushButton::clicked, &d, &QDialog::reject);
    QObject::connect(ok, &QPushButton::clicked, &d, &QDialog::accept);
    if (!d.exec())
        return {};
    return {{"minutes", interval.currentData().toInt()},
            {"sent", destination.currentData().toString()},
            {"idle", idle.isChecked()},
            {"parallel", parallel.isEnabled() && parallel.isChecked()},
            {"all_folders", all.isEnabled() && all.isChecked()},
            {"bidirectional", sync.isChecked()},
            {"alerts", alerts.isChecked() && alerts.isEnabled()}};
}

static void notifyNewMail() {
    // Don't put senders, subjects or account details on a locked desktop.
    auto m = QDBusMessage::createMethodCall("org.freedesktop.Notifications",
                                            "/org/freedesktop/Notifications",
                                            "org.freedesktop.Notifications", "Notify");
    m << QString("Rustbird") << uint(0) << QString("rustbird") << QString("Rustbird")
      << QString("Has recibido correo nuevo") << QStringList{} << QVariantMap{} << int(5000);
    QDBusConnection::sessionBus().send(m);
}

static Obj syncStatusDialog(QWidget *parent, const Obj &o) {
    QDialog d(parent);
    d.setWindowTitle("Estado de sincronización · Rustbird");
    d.resize(740, 375);
    auto col = boxLayout<Col>(&d, 20, 20, 10);
    col->addWidget(label("Recepción por cuenta", "title"));
    col->addWidget(
        label("Activa la recepción simultánea en Opciones de correo de cada cuenta.", "muted"));
    QTreeWidget list;
    list.setHeaderLabels({"Cuenta", "Estado al abrir esta ventana"});
    list.setRootIsDecorated(false);
    list.setColumnWidth(0, 245);
    for (auto raw : o["rows"].toArray()) {
        auto item = raw.toObject();
        auto row = new QTreeWidgetItem(&list, {str(item, "account"), str(item, "status")});
        row->setData(0, Qt::UserRole, item["id"].toInt());
        row->setToolTip(1, Qt::convertFromPlainText(str(item, "status")));
    }
    col->addWidget(&list, 1);
    auto row = boxLayout<Row>(nullptr, 0, 0, 8);
    auto cancel = button("Cerrar"), open = button("Abrir cuenta", {}, "primary");
    row->addStretch();
    row->addWidget(cancel);
    row->addWidget(open);
    col->addLayout(row);
    open->setEnabled(false);
    QObject::connect(&list, &QTreeWidget::currentItemChanged, &d,
                     [&] { open->setEnabled(list.currentItem()); });
    QObject::connect(&list, &QTreeWidget::itemActivated, &d, &QDialog::accept);
    QObject::connect(cancel, &QPushButton::clicked, &d, &QDialog::reject);
    QObject::connect(open, &QPushButton::clicked, &d, &QDialog::accept);
    if (!d.exec() || !list.currentItem())
        return {};
    return {{"profile", list.currentItem()->data(0, Qt::UserRole).toInt()}};
}
