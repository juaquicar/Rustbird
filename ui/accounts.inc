#include "providers.inc"
static Obj accountDialog(QWidget *parent, const Obj &o) {
    QDialog d(parent);
    d.setWindowTitle("Mi cuenta · Rustbird");
    d.setMinimumWidth(570);
    auto col = boxLayout<Col>(&d, 24, 22, 12);
    col->addWidget(label(o["new"].toBool() ? "Añadir cuenta" : "Cuenta de correo", "title"));
    auto form = new QFormLayout;
    form->setSpacing(10);
    QLineEdit email(str(o, "email")), imap(str(o, "imap")), smtp(str(o, "smtp")), pass,
        client(str(o, "client_id")), secret;
    email.setObjectName("address");
    imap.setObjectName("incoming");
    smtp.setObjectName("outgoing");
    pass.setObjectName("password");
    client.setObjectName("client");
    secret.setObjectName("secret");
    email.setPlaceholderText("nombre@ejemplo.es");
    email.setReadOnly(o["locked"].toBool());
    imap.setPlaceholderText("imap.ejemplo.es:993");
    smtp.setPlaceholderText("smtp.ejemplo.es:465");
    pass.setEchoMode(QLineEdit::Password);
    secret.setEchoMode(QLineEdit::Password);
    client.setPlaceholderText("Identificador de la aplicación de escritorio");
    secret.setPlaceholderText("Si figura en las credenciales de Google");
    auto address = boxLayout<Row>(nullptr, 0, 0, 6);
    auto detect = button("Detectar");
    detect->setAutoDefault(false);
    detect->setToolTip(
        "Si faltan ajustes locales, consulta el dominio en el directorio de Thunderbird");
    address->addWidget(&email, 1);
    address->addWidget(detect);
    form->addRow("Correo", address);
    form->addRow("Entrante", &imap);
    form->addRow("Saliente", &smtp);
    QComboBox mode;
    mode.setObjectName("authMode");
    mode.addItem("Contraseña o contraseña de aplicación", "");
    mode.addItem("Google · iniciar sesión en el navegador", "google");
    mode.addItem("Microsoft · iniciar sesión en el navegador", "microsoft");
    mode.addItem("Token de acceso manual · XOAUTH2", "token");
    QString current = str(o, "provider");
    if (current.isEmpty() && o["oauth"].toBool())
        current = "token";
    mode.setCurrentIndex(qMax(0, mode.findData(current)));
    form->addRow("Acceso", &mode);
    auto credential = label(), idLabel = label("ID de cliente"), secretLabel = label("Secreto");
    form->addRow(credential, &pass);
    form->addRow(idLabel, &client);
    form->addRow(secretLabel, &secret);
    col->addLayout(form);
    QCheckBox remember("Recordar en el llavero de Ubuntu");
    remember.setChecked(o["remember"].toBool());
    col->addWidget(&remember);
    auto help = label({}, "muted");
    help->setWordWrap(true);
    help->setMinimumHeight(72);
    col->addWidget(help);
    auto row = boxLayout<Row>(nullptr, 0, 0, 8);
    auto cancel = button("Cancelar"), ok = button("Guardar cuenta", {}, "primary");
    row->addStretch();
    row->addWidget(cancel);
    row->addWidget(ok);
    col->addLayout(row);
    auto update = [&] {
        auto method = mode.currentData().toString();
        bool token = method == "token", browser = method == "google" || method == "microsoft";
        pass.setVisible(!browser);
        credential->setVisible(!browser);
        credential->setText(token ? "Token" : "Contraseña");
        pass.setPlaceholderText(token ? "Token sin el prefijo Bearer"
                                      : "Contraseña de la cuenta o de aplicación");
        client.setVisible(browser);
        idLabel->setVisible(browser);
        secret.setVisible(method == "google");
        secretLabel->setVisible(method == "google");
        remember.setEnabled(!token);
        if (token)
            remember.setChecked(false);
        ok->setText(browser ? "Abrir navegador" : "Guardar cuenta");
        help->setText(
            browser ? "Registra un cliente OAuth2 de escritorio en el proveedor. Al continuar se "
                      "abrirá el navegador para autorizar el acceso al correo."
            : token ? "El token manual se descarta al cambiar de cuenta o al salir."
                    : "En Yahoo y Gmail usa una contraseña de aplicación. Con otros proveedores, "
                      "comprueba los puertos IMAP 993 o 143, POP3 995 o 110 y SMTP 465 o 587.");
    };
    QObject::connect(&mode, qOverload<int>(&QComboBox::currentIndexChanged), &d, [&] {
        pass.clear();
        secret.clear();
        client.clear();
        update();
    });
    update();
    auto domain = [&] { return email.text().trimmed().section('@', -1).toLower(); };
    auto fill = [&](bool explicitLookup) {
        auto host = domain();
        if (!email.text().contains('@') || !accounts::hostname(host)) {
            if (explicitLookup)
                help->setText("Escribe primero una dirección de correo completa.");
            return;
        }
        auto p = accounts::preset(host);
        if (p.incoming.isEmpty() && explicitLookup) {
            if (QMessageBox::question(
                    &d, "Detectar servidores",
                    "¿Consultar el dominio " + host +
                        " en autoconfig.thunderbird.net? Se enviará solo el dominio.") !=
                QMessageBox::Yes)
                return;
            p = accounts::lookup(&d, host);
        }
        if (p.incoming.isEmpty()) {
            if (explicitLookup)
                help->setText("Sin ajustes compatibles. Escribe los servidores manualmente.");
            return;
        }
        imap.setText(p.incoming);
        smtp.setText(p.outgoing);
        mode.setCurrentIndex(qMax(0, mode.findData(p.provider)));
        update();
    };
    QObject::connect(detect, &QPushButton::clicked, &d, [&] { fill(true); });
    QObject::connect(&email, &QLineEdit::textEdited, &d, [&] {
        if (!email.isReadOnly()) {
            imap.clear();
            smtp.clear();
            client.clear();
            mode.setCurrentIndex(0);
        }
    });
    QObject::connect(&email, &QLineEdit::editingFinished, &d, [&] {
        if (imap.text().isEmpty() && smtp.text().isEmpty())
            fill(false);
    });
    // Changing destination invalidates any credential already typed.
    for (auto line : {&email, &imap, &smtp})
        QObject::connect(line, &QLineEdit::textChanged, &d, [&] {
            pass.clear();
            secret.clear();
        });
    QObject::connect(cancel, &QPushButton::clicked, &d, &QDialog::reject);
    QObject::connect(ok, &QPushButton::clicked, &d, [&] {
        if (remember.isChecked() && mode.currentIndex() == 0 && pass.text().isEmpty()) {
            help->setText("Para actualizar el llavero escribe la contraseña. Desmarca la casilla "
                          "para dejar de recordarla.");
            pass.setFocus();
            return;
        }
        d.accept();
    });
    ok->setDefault(true);
    if (!d.exec())
        return {};
    auto method = mode.currentData().toString();
    bool browser = method == "google" || method == "microsoft";
    return {{"email", email.text().trimmed()},
            {"imap", imap.text().trimmed()},
            {"smtp", smtp.text().trimmed()},
            {"oauth", method == "token"},
            {"provider", browser ? method : QString()},
            {"client_id", browser ? client.text().trimmed() : QString()},
            {"client_secret", method == "google" ? secret.text() : QString()},
            {"password", browser ? QString() : pass.text()},
            {"remember", remember.isEnabled() && remember.isChecked()}};
}
