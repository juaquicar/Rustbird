#include "google_http.inc"
namespace google {
static Obj settings(QWidget *parent, const Obj &o) {
    bool contacts = str(o, "kind") == "contacts";
    QDialog d(parent);
    d.setMinimumWidth(560);
    d.setWindowTitle("Vincular con Google · Rustbird");
    auto col = boxLayout<Col>(&d, 24, 22, 12);
    col->addWidget(label(contacts ? "Google Contacts" : "Google Calendar", "title"));
    auto explanation =
        label(contacts ? "Autoriza la lectura y edición de tus contactos con la API de People."
                       : "Autoriza la lista de calendarios y la lectura y edición de eventos. "
                         "Después podrás elegir el calendario.",
              "muted");
    explanation->setWordWrap(true);
    col->addWidget(explanation);
    auto help =
        label("Usa las credenciales de una aplicación de escritorio de Google Cloud. El inicio de "
              "sesión se realiza en el navegador. Nunca escribas aquí tu contraseña de Google.",
              "muted");
    help->setWordWrap(true);
    col->addWidget(help);
    QLineEdit client(str(o, "client_id")), secret;
    client.setObjectName("googleClient");
    secret.setEchoMode(QLineEdit::Password);
    secret.setObjectName("googleSecret");
    client.setPlaceholderText("…apps.googleusercontent.com");
    secret.setPlaceholderText("Según la configuración de tu aplicación");
    auto form = new QFormLayout;
    form->addRow("ID de cliente", &client);
    form->addRow("Secreto del cliente", &secret);
    col->addLayout(form);
    const bool saved = o["saved"].toBool();
    QCheckBox reuse("Usar la autorización guardada de " + str(o, "email")),
        remember("Guardar autorización en el llavero de Ubuntu");
    reuse.setVisible(saved);
    col->addWidget(&reuse);
    remember.setChecked(saved);
    col->addWidget(&remember);
    auto row = boxLayout<Row>(nullptr, 0, 0, 8);
    auto forget = button("Desvincular"), cancel = button("Cancelar"),
         ok = button("Continuar", {}, "primary");
    forget->setVisible(!str(o, "client_id").isEmpty());
    row->addWidget(forget);
    row->addStretch();
    row->addWidget(cancel);
    row->addWidget(ok);
    col->addLayout(row);
    auto update = [&] {
        client.setEnabled(!reuse.isChecked());
        secret.setEnabled(!reuse.isChecked());
        ok->setEnabled(!client.text().trimmed().isEmpty());
    };
    QObject::connect(&reuse, &QCheckBox::toggled, &d, update);
    QObject::connect(&client, &QLineEdit::textChanged, &d, [&] {
        secret.clear();
        update();
    });
    reuse.setChecked(saved);
    update();
    QObject::connect(cancel, &QPushButton::clicked, &d, &QDialog::reject);
    QObject::connect(ok, &QPushButton::clicked, &d, &QDialog::accept);
    bool clear = false;
    QObject::connect(forget, &QPushButton::clicked, &d, [&] {
        if (QMessageBox::question(
                &d, "Desvincular Google",
                "¿Quitar la autorización guardada de este servicio? Se conservarán tus datos "
                "locales. Puedes revocar el permiso en tu cuenta de Google.",
                QMessageBox::Yes | QMessageBox::Cancel, QMessageBox::Cancel) == QMessageBox::Yes) {
            clear = true;
            d.accept();
        }
    });
    if (!d.exec())
        return {};
    if (clear)
        return {{"forget", true}};
    return {{"client_id", client.text().trimmed()},
            {"client_secret", secret.text().trimmed()},
            {"reuse", reuse.isChecked()},
            {"remember", remember.isChecked()}};
}

static Obj chooseCalendar(QWidget *parent, const Obj &o) {
    QDialog d(parent);
    d.setWindowTitle("Google Calendar · Rustbird");
    d.setMinimumWidth(480);
    auto col = boxLayout<Col>(&d, 20, 20, 12);
    col->addWidget(label("Elegir calendario", "title"));
    col->addWidget(label(str(o, "email"), "muted"));
    QComboBox list;
    list.setObjectName("googleCalendars");
    for (auto raw : o["calendars"].toArray()) {
        auto item = raw.toObject();
        QString text = str(item, "name");
        if (item["primary"].toBool())
            text += " · Principal";
        if (item["readonly"].toBool())
            text += " · Solo lectura";
        list.addItem(text, str(item, "id"));
    }
    int index = list.findData(str(o, "last"));
    if (index >= 0)
        list.setCurrentIndex(index);
    col->addWidget(&list);
    auto actions = boxLayout<Row>(nullptr, 0, 0, 8);
    actions->addStretch();
    auto cancel = button("Cancelar"), ok = button("Revisar cambios", {}, "primary");
    ok->setEnabled(list.count() > 0);
    actions->addWidget(cancel);
    actions->addWidget(ok);
    col->addLayout(actions);
    QObject::connect(cancel, &QPushButton::clicked, &d, &QDialog::reject);
    QObject::connect(ok, &QPushButton::clicked, &d, &QDialog::accept);
    if (!d.exec())
        return {};
    return {{"id", list.currentData().toString()}};
}
} // namespace google

// Calendar may return an instant formatted in a different zone from the
// event's own recurrence zone. Resolve its local wall clock at that instant.
extern "C" int rustbird_google_zone_at(const char *id, qint64 instant) {
    const QTimeZone zone(id);
    return zone.isValid() ? zone.offsetFromUtc(QDateTime::fromSecsSinceEpoch(instant, Qt::UTC))
                          : std::numeric_limits<int>::min();
}
