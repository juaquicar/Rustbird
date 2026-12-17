static Obj deliveryDialog(QWidget *parent, const Obj &o) {
    QDialog d(parent);
    d.setWindowTitle("Opciones de correo · Rustbird");
    d.setMinimumWidth(530);
    auto col = boxLayout<Col>(&d, 24, 24, 12);
    col->addWidget(label("Recibir mensajes", "title"));
    col->addWidget(label(str(o, "email"), "muted"));
    QComboBox interval;
    interval.addItem("Solo al pulsar Recibir", 0);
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
    explain("Se comprueba Recibidos con la ventana abierta y la cuenta activa. Al iniciar "
            "Rustbird, pulsa Recibir para identificarte.");
    QCheckBox alerts("Mostrar un aviso de escritorio al recibir correo nuevo");
    alerts.setChecked(o["alerts"].toBool());
    alerts.setEnabled(interval.currentIndex() > 0);
    QObject::connect(&interval, qOverload<int>(&QComboBox::currentIndexChanged), &d,
                     [&](int i) { alerts.setEnabled(i > 0); });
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
