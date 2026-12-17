// Complete only the address at the cursor. Preserve other recipients and their separators.
class RecipientCompleter final : public QCompleter {
    QLineEdit *field;
    QPair<int, int> range(const QString &text) const {
        int left = qMin(field->cursorPosition(), text.size()), right = left;
        auto separator = [](QChar c) { return c == ',' || c == ';'; };
        while (left && !separator(text.at(left - 1)))
            --left;
        while (right < text.size() && !separator(text.at(right)))
            ++right;
        while (left < right && text.at(left).isSpace())
            ++left;
        while (right > left && text.at(right - 1).isSpace())
            --right;
        return {left, right};
    }

  public:
    RecipientCompleter(const QStringList &addresses, QLineEdit *target)
        : QCompleter(addresses, target), field(target) {}
    QStringList splitPath(const QString &text) const override {
        auto [left, right] = range(text);
        return {text.mid(left, right - left)};
    }
    QString pathFromIndex(const QModelIndex &index) const override {
        auto text = field->text();
        auto [left, right] = range(text);
        return text.left(left) + QCompleter::pathFromIndex(index) + text.mid(right);
    }
};

static Obj editContact(QWidget *parent, const Obj &c) {
    QDialog dialog(parent);
    dialog.setWindowTitle(c["id"].toInt() ? "Editar contacto" : "Nuevo contacto");
    dialog.setMinimumWidth(440);
    auto col = boxLayout<Col>(&dialog, 24, 22, 14);
    col->addWidget(label(dialog.windowTitle(), "title"));
    auto form = new QFormLayout;
    form->setSpacing(10);
    QLineEdit name(str(c, "name")), email(str(c, "email")), company(str(c, "company")),
        phone(str(c, "phone"));
    email.setPlaceholderText("nombre@ejemplo.es");
    QPlainTextEdit notes;
    notes.setPlainText(str(c, "notes"));
    notes.setMaximumHeight(110);
    form->addRow("&Nombre", &name);
    form->addRow("&Correo", &email);
    form->addRow("&Empresa", &company);
    form->addRow("&Teléfono", &phone);
    form->addRow("N&otas", &notes);
    col->addLayout(form);
    auto actions = boxLayout<Row>(nullptr, 0, 0, 8);
    auto cancel = button("Cancelar"), save = button("Guardar contacto", {}, "primary");
    actions->addStretch();
    actions->addWidget(cancel);
    actions->addWidget(save);
    col->addLayout(actions);
    save->setDefault(true);
    auto validate = [&] { save->setEnabled(!email.text().trimmed().isEmpty()); };
    QObject::connect(&email, &QLineEdit::textChanged, &dialog, validate);
    validate();
    QObject::connect(cancel, &QPushButton::clicked, &dialog, &QDialog::reject);
    QObject::connect(save, &QPushButton::clicked, &dialog, &QDialog::accept);
    if (!dialog.exec())
        return {};
    return {{"id", c.value("id")}, {"name", name.text()}, {"email", email.text()},
            {"company", company.text()}, {"phone", phone.text()}, {"notes", notes.toPlainText()}};
}

static QString contactKey(const QString &s) {
    auto key = s.normalized(QString::NormalizationForm_D).toCaseFolded();
    static const QRegularExpression marks("\\p{Mn}+");
    return key.remove(marks);
}

static Obj contactsDialog(QWidget *parent, const Obj &o) {
    QDialog dialog(parent);
    dialog.setWindowTitle("Libreta de direcciones · Rustbird");
    dialog.resize(830, 580);
    auto content = boxLayout<Col>(&dialog, 22, 20, 14);
    auto header = boxLayout<Row>(nullptr, 0, 0, 8);
    header->addWidget(label("Libreta de direcciones", "title"), 1);
    auto add = button("Nuevo contacto", "user", "primary");
    header->addWidget(add);
    content->addLayout(header);
    content->addWidget(line());

    auto panes = boxLayout<Row>(nullptr, 0, 0, 18);
    auto left = boxLayout<Col>(nullptr, 0, 0, 8);
    QLineEdit search(str(o, "search"));
    search.setPlaceholderText("Buscar contactos…");
    search.setClearButtonEnabled(true);
    search.addAction(icon("search"), QLineEdit::LeadingPosition);
    left->addWidget(&search);
    QListWidget list;
    list.setAccessibleName("Contactos");
    list.setUniformItemSizes(true);
    list.setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    list.setStyleSheet("QListWidget::item {padding:9px 5px; border-radius:7px;}"
                       "QListWidget::item:hover {background:#f3f6fb;}"
                       "QListWidget::item:selected {background:#e1efff; color:#104fa9;}");
    left->addWidget(&list, 1);
    auto count = label({}, "muted");
    left->addWidget(count);
    panes->addLayout(left, 4);
    auto separator = new QFrame;
    separator->setObjectName("line");
    separator->setFixedWidth(1);
    panes->addWidget(separator);

    QStackedWidget stack;
    auto empty = label({}, "empty");
    empty->setAlignment(Qt::AlignCenter);
    empty->setWordWrap(true);
    stack.addWidget(empty);
    auto details = new QWidget;
    auto right = boxLayout<Col>(details, 4, 0, 12);
    auto person = boxLayout<Row>(nullptr, 0, 0, 12);
    auto avatar = label({}, "avatar");
    avatar->setFixedSize(46, 46);
    avatar->setAlignment(Qt::AlignCenter);
    auto name = label({}, "title");
    person->addWidget(avatar);
    person->addWidget(name, 1);
    right->addLayout(person);
    auto summary = new QFormLayout;
    summary->setSpacing(12);
    auto email = label(), company = label(), phone = label();
    summary->addRow(label("Correo", "muted"), email);
    summary->addRow(label("Empresa", "muted"), company);
    summary->addRow(label("Teléfono", "muted"), phone);
    for (auto field : {name, email, company, phone}) {
        field->setTextInteractionFlags(Qt::TextSelectableByMouse | Qt::TextSelectableByKeyboard);
        field->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    }
    right->addLayout(summary);
    right->addWidget(label("Notas", "muted"));
    auto notes = new QPlainTextEdit;
    notes->setAccessibleName("Notas");
    notes->setReadOnly(true);
    right->addWidget(notes, 1);
    auto actions = boxLayout<Row>(nullptr, 0, 0, 8);
    auto remove = button("Eliminar", "trash"), edit = button("Editar", {}, "chip"),
         write = button("Redactar", "write", "primary");
    actions->addWidget(remove);
    actions->addStretch();
    actions->addWidget(edit);
    actions->addWidget(write);
    right->addLayout(actions);
    stack.addWidget(details);
    panes->addWidget(&stack, 5);
    content->addLayout(panes, 1);
    content->addWidget(line());
    auto footer = boxLayout<Row>(nullptr, 0, 0, 8);
    auto load = button("Importar vCard", "import", {}, "Importar contactos de un archivo vCard");
    auto save = button("Exportar todo", {}, {}, "Guardar la libreta en un archivo vCard");
    auto close = button("Cerrar", {}, "chip");
    auto notice = label(str(o, "notice"), "muted");
    notice->setWordWrap(true);
    footer->addWidget(load);
    footer->addWidget(save);
    footer->addWidget(notice, 1);
    footer->addWidget(close);
    content->addLayout(footer);
    QObject::connect(close, &QPushButton::clicked, &dialog, &QDialog::reject);

    list.ensurePolished();
    int itemHeight = qMax(58, 2 * list.fontMetrics().height() + 18);
    for (auto value : o["rows"].toArray()) {
        auto c = value.toObject();
        auto title = str(c, "name");
        auto text = (title.isEmpty() ? QString() : title + "\n") + str(c, "email");
        auto item = new QListWidgetItem(icon("user"), text, &list);
        item->setSizeHint({0, itemHeight});
        item->setData(Qt::UserRole, c);
        auto key = text + "\n" + str(c, "company") + "\n" + str(c, "phone");
        item->setData(Qt::UserRole + 1, contactKey(key));
        if (c["id"] == o["selected"])
            list.setCurrentItem(item);
    }
    save->setEnabled(list.count() != 0);

    auto current = [&]() {
        auto item = list.currentItem();
        return item ? item->data(Qt::UserRole).toJsonObject() : Obj{};
    };
    auto show = [&] {
        auto c = current();
        stack.setCurrentIndex(c.isEmpty() ? 0 : 1);
        auto value = [](QLabel *field, QString text) {
            field->setText(text.isEmpty() ? "—" : text);
            field->setToolTip(text.toHtmlEscaped());
        };
        auto title = str(c, "name").isEmpty() ? str(c, "email") : str(c, "name");
        avatar->setText(title.left(1).toUpper());
        value(name, title);
        value(email, str(c, "email"));
        value(company, str(c, "company"));
        value(phone, str(c, "phone"));
        notes->setPlainText(str(c, "notes"));
    };
    auto filter = [&] {
        const QSignalBlocker block(&list);
        auto key = contactKey(search.text().simplified());
        QListWidgetItem *first = nullptr;
        int visible = 0;
        for (int i = 0; i < list.count(); ++i) {
            auto item = list.item(i);
            bool match = item->data(Qt::UserRole + 1).toString().contains(key);
            item->setHidden(!match);
            if (match) {
                ++visible;
                if (!first)
                    first = item;
            }
        }
        count->setText(visible == 1 ? "1 contacto" : QString("%1 contactos").arg(visible));
        empty->setText(list.count() ? "No hay contactos que coincidan con tu búsqueda."
                                    : "Crea tu primer contacto o importa un archivo vCard (.vcf).");
        if (!list.currentItem() || list.currentItem()->isHidden())
            list.setCurrentItem(first);
        if (list.currentItem())
            list.scrollToItem(list.currentItem());
        show();
    };
    QObject::connect(&search, &QLineEdit::textChanged, &dialog, filter);
    QObject::connect(&list, &QListWidget::currentItemChanged, &dialog, show);
    QObject::connect(new QShortcut(QKeySequence::Find, &dialog), &QShortcut::activated, &dialog, [&] {
        search.setFocus();
        search.selectAll();
    });
    filter();
    search.setFocus();

    Obj answer;
    auto submit = [&](QString action) {
        answer["action"] = action;
        answer["id"] = current().value("id");
        answer["search"] = search.text();
        dialog.accept();
    };
    auto editor = [&](const Obj &c) {
        auto contact = editContact(&dialog, c);
        if (!contact.isEmpty()) {
            answer["contact"] = contact;
            submit("save");
        }
    };
    auto compose = [&] {
        if (!current().isEmpty())
            submit("write");
    };
    add->setShortcut(QKeySequence::New);
    QObject::connect(add, &QPushButton::clicked, &dialog, [&] { editor({}); });
    QObject::connect(edit, &QPushButton::clicked, &dialog, [&] { editor(current()); });
    QObject::connect(write, &QPushButton::clicked, &dialog, compose);
    QObject::connect(&list, &QListWidget::itemActivated, &dialog, compose);
    QObject::connect(remove, &QPushButton::clicked, &dialog, [&] {
        QMessageBox confirm(QMessageBox::Question, "Eliminar contacto", "", QMessageBox::NoButton,
                            &dialog);
        confirm.setTextFormat(Qt::PlainText);
        confirm.setText("¿Eliminar de la libreta a " + str(current(), "email") + "?");
        auto cancel = confirm.addButton("Cancelar", QMessageBox::RejectRole);
        auto erase = confirm.addButton("Eliminar", QMessageBox::DestructiveRole);
        confirm.setDefaultButton(cancel);
        confirm.exec();
        if (confirm.clickedButton() == erase)
            submit("delete");
    });
    QObject::connect(load, &QPushButton::clicked, &dialog, [&] {
        auto path = QFileDialog::getOpenFileName(&dialog, "Importar contactos", {},
                                                 "vCard (*.vcf *.VCF *.vcard);;Todos los archivos (*)");
        if (!path.isEmpty()) {
            answer["path"] = path;
            submit("import");
        }
    });
    QObject::connect(save, &QPushButton::clicked, &dialog, [&] {
        QFileDialog target(&dialog, "Exportar contactos a un archivo nuevo", {}, "vCard (*.vcf)");
        target.setAcceptMode(QFileDialog::AcceptSave);
        target.setOption(QFileDialog::DontConfirmOverwrite);
        target.setDefaultSuffix("vcf");
        target.selectFile("contactos.vcf");
        if (target.exec()) {
            answer["path"] = target.selectedFiles().first();
            submit("export");
        }
    });
    if (o["edit"].isObject())
        QTimer::singleShot(0, &dialog, [&] { editor(o["edit"].toObject()); });
    dialog.exec();
    return answer;
}
