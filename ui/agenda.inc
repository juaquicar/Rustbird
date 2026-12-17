// The desktop adapter includes this inside its anonymous namespace.
static const QString agendaTimeFormat = "yyyyMMdd'T'HHmmss";

static QDateTime agendaTime(QString value) {
    if (value.size() == 8)
        return QDate::fromString(value, "yyyyMMdd").startOfDay();
    QDateTime dt(QDate::fromString(value.left(8), "yyyyMMdd"),
                 QTime::fromString(value.mid(9, 6), "HHmmss"),
                 value.endsWith('Z') ? Qt::UTC : Qt::LocalTime);
    return dt.toLocalTime();
}

static QString agendaStamp(QDateTime dt, bool day) {
    return day ? dt.date().toString("yyyyMMdd") : dt.toUTC().toString(agendaTimeFormat) + "Z";
}

static Obj agendaEdit(QWidget *parent, Obj item, bool task, QDate date) {
    const bool fresh = str(item, "uid").isEmpty();
    const bool day = fresh ? task : str(item, "start").size() == 8 ||
                                     str(item, "end").size() == 8;
    QDialog d(parent);
    d.setWindowTitle(task ? (fresh ? "Nueva tarea" : "Editar tarea")
                          : (fresh ? "Nuevo evento" : "Editar evento"));
    d.resize(530, 490);
    auto col = boxLayout<Col>(&d, 24, 22, 12);
    col->addWidget(label(d.windowTitle(), "title"));
    QLineEdit title(str(item, "title")), location(str(item, "location"));
    title.setAccessibleName("Título");
    title.setPlaceholderText(task ? "¿Qué necesitas hacer?" : "Título del evento");
    location.setPlaceholderText("Lugar o enlace");
    location.setAccessibleName("Lugar o enlace");
    title.setMaxLength(4096);
    location.setMaxLength(4096);
    col->addWidget(&title);
    col->addWidget(&location);
    QDateTime start = agendaTime(str(item, "start")), end = agendaTime(str(item, "end"));
    bool hasStart = start.isValid(), hasEnd = end.isValid();
    if (!hasStart)
        start = QDateTime(date, QTime(9, 0));
    if (!hasEnd)
        end = start.addSecs(3600);
    else if (!task && day)
        end = end.addDays(-1);
    QDateTimeEdit from(start), until(end);
    QCheckBox startCheck("Inicio"), endCheck("Vencimiento"), allDay("Todo el día"),
        completed("Completada");
    auto grid = new QFormLayout;
    grid->setSpacing(10);
    for (auto edit : {&from, &until}) {
        edit->setLocale(QLocale("es_ES"));
        edit->setCalendarPopup(true);
        edit->setMinimumHeight(34);
        edit->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Preferred);
        edit->setAccessibleName(edit == &from ? "Inicio" : task ? "Vencimiento" : "Fin");
    }
    startCheck.setChecked(hasStart);
    endCheck.setChecked(fresh || hasEnd);
    if (task) {
        grid->addRow(&startCheck, &from);
        grid->addRow(&endCheck, &until);
    } else {
        grid->addRow("Inicio", &from);
        grid->addRow("Fin", &until);
    }
    auto checks = boxLayout<Row>(nullptr, 0, 0, 18);
    allDay.setChecked(day);
    checks->addWidget(&allDay);
    completed.setChecked(item["done"].toBool());
    if (task)
        checks->addWidget(&completed);
    checks->addStretch();
    grid->addRow("", checks);
    auto updateDates = [&] {
        from.setEnabled(!task || startCheck.isChecked());
        until.setEnabled(!task || endCheck.isChecked());
        allDay.setEnabled(from.isEnabled() || until.isEnabled());
        for (auto field : {&from, &until})
            field->setDisplayFormat(allDay.isChecked() ? "dd/MM/yyyy" : "dd/MM/yyyy   HH:mm");
    };
    updateDates();
    for (auto toggle : {&startCheck, &endCheck, &allDay})
        QObject::connect(toggle, &QCheckBox::toggled, &d, updateDates);
    QObject::connect(&from, &QDateTimeEdit::dateTimeChanged, &d, [&](QDateTime dt) {
        if (allDay.isChecked() && until.date() < dt.date())
            until.setDate(dt.date());
        if (!allDay.isChecked() && until.dateTime() <= dt)
            until.setDateTime(dt.addSecs(3600));
    });
    QComboBox priority;
    priority.addItem("Sin prioridad", 0);
    priority.addItem("Alta", 1);
    priority.addItem("Normal", 5);
    priority.addItem("Baja", 9);
    auto rank = item["priority"].toInt();
    if (priority.findData(rank) < 0)
        priority.addItem(QString::number(rank), rank);
    priority.setCurrentIndex(priority.findData(rank));
    grid->addRow("Prioridad", &priority);
    col->addLayout(grid);
    QPlainTextEdit notes;
    notes.setPlaceholderText("Notas");
    notes.setAccessibleName("Notas");
    notes.setPlainText(str(item, "notes"));
    col->addWidget(&notes, 1);
    auto actions = boxLayout<Row>(nullptr, 0, 0, 8);
    auto cancel = button("Cancelar"), save = button("Guardar", {}, "primary");
    actions->addStretch();
    actions->addWidget(cancel);
    actions->addWidget(save);
    col->addLayout(actions);
    QObject::connect(cancel, &QPushButton::clicked, &d, &QDialog::reject);
    QObject::connect(save, &QPushButton::clicked, &d, [&] {
        auto first = from.isEnabled() ? agendaStamp(from.dateTime(), allDay.isChecked()) : QString();
        auto lastDate = until.dateTime();
        if (!task && allDay.isChecked())
            lastDate = lastDate.addDays(1);
        auto last = until.isEnabled() ? agendaStamp(lastDate, allDay.isChecked()) : QString();
        if (title.text().trimmed().isEmpty()) {
            QMessageBox::warning(&d, "Agenda", "Escribe un título.");
            title.setFocus();
            return;
        }
        if ((!first.isEmpty() && !last.isEmpty() && last <= first) ||
            (until.isEnabled() && last.isEmpty())) {
            QMessageBox::warning(&d, "Agenda", "El fin debe ser posterior al inicio.");
            return;
        }
        if (title.text().toUtf8().size() > 4096 || location.text().toUtf8().size() > 4096 ||
            notes.toPlainText().toUtf8().size() > 65536) {
            QMessageBox::warning(&d, "Agenda", "El título y el lugar admiten 4 KiB cada uno. "
                                               "Las notas admiten 64 KiB.");
            return;
        }
        item = {{"action", "save"}, {"uid", str(item, "uid")}, {"task", task},
                {"title", title.text().trimmed()}, {"location", location.text().trimmed()},
                {"notes", notes.toPlainText()}, {"start", first}, {"end", last},
                {"done", completed.isChecked()}, {"priority", priority.currentData().toInt()}};
        d.accept();
    });
    title.setFocus();
    return d.exec() ? item : Obj{};
}

class Agenda : public QDialog {
    QEventLoop loop;
    Obj command;
    bool tasks;
    QCalendarWidget *calendar = new QCalendarWidget;
    QPushButton *events = button("Calendario", {}, "chip"), *todos = button("Tareas", {}, "chip"),
                *create = button({}, "write", "primary"), *edit = button("Editar", "write", "chip"),
                *remove = button("Eliminar", "trash", "chip"), *toggle = button({}, {}, "chip");
    QLabel *heading = label({}, "name"), *hint = label({}, "empty"), *notice = label({}, "muted");
    QLineEdit *search = new QLineEdit;
    QComboBox *scope = new QComboBox, *status = new QComboBox;
    QListWidget *list = new QListWidget;
    QPlainTextEdit *details = new QPlainTextEdit;
    Array rows;
    QLocale spanish{"es_ES"};

    Obj current() const {
        return list->currentItem() ? list->currentItem()->data(Qt::UserRole).toJsonObject() : Obj{};
    }
    void submit(Obj action) {
        if (!action.isEmpty()) {
            command = action;
            loop.quit();
        }
    }
    void modify(const Obj &item) {
        auto result = agendaEdit(this, item, tasks, calendar->selectedDate());
        if (result.isEmpty())
            return;
        const auto first = agendaTime(str(result, tasks ? "end" : "start"));
        if (first.isValid())
            calendar->setSelectedDate(first.date());
        else
            scope->setCurrentIndex(3);
        search->clear();
        status->setCurrentIndex(0);
        submit(result);
    }
    void updateDetails() {
        auto item = current();
        auto selected = !item.isEmpty();
        edit->setEnabled(selected);
        remove->setEnabled(selected);
        toggle->setEnabled(selected);
        toggle->setVisible(tasks);
        toggle->setText(item["done"].toBool() ? "Reabrir" : "Completar");
        QStringList lines;
        for (auto key : {"title", "location", "notes"})
            if (!str(item, key).isEmpty())
                lines << str(item, key);
        details->setPlainText(lines.join("\n"));
        details->setVisible(selected);
    }
    void render() {
        auto keep = str(current(), "uid");
        auto date = calendar->selectedDate(), first = date, last = date;
        auto month = QDate(calendar->yearShown(), calendar->monthShown(), 1);
        auto view = scope->currentIndex();
        if (view == 1) {
            first = date.addDays(1 - date.dayOfWeek());
            last = first.addDays(6);
        } else if (view == 2) {
            first = month;
            last = first.addDays(first.daysInMonth() - 1);
        }
        const auto q = search->text().trimmed();
        auto now = QDateTime::currentDateTime();
        auto format = [](QDateTime dt, bool day) {
            return dt.toString(day ? "dd/MM/yyyy" : "dd/MM/yyyy  HH:mm");
        };
        QSet<QDate> marks;
        QMultiMap<QString, QPair<QString, Obj>> visible;
        for (auto v : rows) {
            auto item = v.toObject();
            if (item["task"].toBool() != tasks)
                continue;
            bool done = item["done"].toBool();
            if (tasks && status->currentIndex() && (status->currentIndex() == 2) != done)
                continue;
            if (!q.isEmpty() && !str(item, "title").contains(q, Qt::CaseInsensitive) &&
                !str(item, "notes").contains(q, Qt::CaseInsensitive) &&
                !str(item, "location").contains(q, Qt::CaseInsensitive))
                continue;
            auto start = agendaTime(str(item, "start")), end = agendaTime(str(item, "end"));
            bool day = str(item, "start").size() == 8 || str(item, "end").size() == 8;
            auto at = tasks && end.isValid() ? end : start;
            auto through = tasks ? at.date() : end.addMSecs(-1).date();
            if (at.isValid()) {
                auto from = qMax(at.date(), month.addDays(-7));
                auto to = qMin(through, month.addDays(41));
                for (auto d = from; d <= to; d = d.addDays(1))
                    marks.insert(d);
            }
            if (view != 3 && (!at.isValid() || at.date() > last || through < first))
                continue;
            QString when;
            if (tasks) {
                when = done ? "Completada" : "Pendiente";
                if (end.isValid() && !done && (day ? end.date() < now.date() : end < now))
                    when = "Vencida";
                when += end.isValid() ? "   ·   " + format(end, day) : "   ·   Sin vencimiento";
            } else {
                when = format(start, day);
                if (day)
                    when += through == start.date() ? "   ·   Todo el día"
                                                    : "  –  " + through.toString("dd/MM/yyyy");
                else
                    when += "  –  " + (start.date() == end.date() ? end.toString("HH:mm")
                                                                  : format(end, false));
            }
            const auto rank = item["priority"].toInt();
            if (rank > 0 && rank < 5)
                when += "   ·   Prioridad alta";
            QString sort = done ? "1" : "0";
            sort += at.isValid() ? at.toString(agendaTimeFormat) : "z";
            visible.insert(sort, {when, item});
        }

        calendar->setDateTextFormat(QDate(), QTextCharFormat());
        QTextCharFormat mark;
        mark.setFontWeight(QFont::Bold);
        mark.setForeground(QColor("#1255b2"));
        mark.setBackground(QColor("#e6f0ff"));
        for (auto d : marks)
            calendar->setDateTextFormat(d, mark);
        auto range = view == 0 ? spanish.toString(date, "dddd, d 'de' MMMM")
                   : view == 1 ? first.toString("dd/MM") + "  –  " + last.toString("dd/MM/yyyy")
                   : view == 2 ? spanish.toString(month, "MMMM yyyy")
                   : tasks ? QString("Todas las tareas") : QString("Todos los eventos");
        range[0] = range.at(0).toUpper();
        heading->setText(range + "   ·   " + QString::number(visible.size()));
        QSignalBlocker block(list);
        list->clear();
        for (const auto &pair : visible) {
            const auto &item = pair.second;
            auto row = new QListWidgetItem(str(item, "title") + "\n" + pair.first, list);
            row->setData(Qt::UserRole, item);
            if (str(item, "uid") == keep)
                list->setCurrentItem(row);
        }
        if (!list->currentItem() && list->count())
            list->setCurrentRow(0);
        hint->setText(!q.isEmpty() ? "Sin coincidencias" :
                      tasks ? "No hay tareas en esta vista" : "No hay eventos en esta vista");
        hint->setVisible(visible.isEmpty());
        list->setVisible(!visible.isEmpty());
        updateDetails();
    }
    void switchView(bool toTasks) {
        tasks = toTasks;
        events->setChecked(!tasks);
        todos->setChecked(tasks);
        create->setText(tasks ? " Nueva tarea" : " Nuevo evento");
        status->setVisible(tasks);
        scope->setCurrentIndex(tasks ? 3 : 2);
        search->clear();
        render();
    }

  public:
    Agenda(QWidget *parent, bool toTasks) : QDialog(parent), tasks(toTasks) {
        setWindowTitle("Agenda · Rustbird");
        setModal(true);
        resize(925, 590);
        setStyleSheet(
            "QCalendarWidget QWidget#qt_calendar_navigationbar { background: #eef2ff; }"
            "QCalendarWidget QToolButton { color: #334886; border-radius: 6px; padding: 6px; }"
            "QCalendarWidget QToolButton:hover { background: #dce5fe; }"
            "QCalendarWidget QAbstractItemView { background: white; selection-background-color:"
            " #1864d4; selection-color:white; outline:none; border:none; }"
            "QListWidget::item { padding:10px; border-bottom:1px solid #e8ecf4; }"
            "QListWidget::item:hover { background:#f6f8fe; }"
            "QListWidget::item:selected { background:#e6f0ff; color:#273774; }");
        auto root = boxLayout<Col>(this, 22, 20, 14);
        auto header = boxLayout<Row>(nullptr, 0, 0, 8);
        header->addWidget(label("Agenda", "title"));
        header->addSpacing(12);
        for (auto tab : {events, todos}) {
            tab->setCheckable(true);
            header->addWidget(tab);
        }
        header->addStretch();
        header->addWidget(create);
        root->addLayout(header);
        root->addWidget(line());
        auto panes = boxLayout<Row>(nullptr, 0, 0, 22);
        auto left = boxLayout<Col>(nullptr, 0, 0, 12);
        calendar->setLocale(spanish);
        calendar->setFirstDayOfWeek(Qt::Monday);
        calendar->setVerticalHeaderFormat(QCalendarWidget::NoVerticalHeader);
        calendar->setMinimumDate(QDate(1753, 1, 1));
        calendar->setMinimumSize(310, 263);
        auto today = button("Hoy", {}, "chip");
        auto dateActions = boxLayout<Row>(nullptr, 0, 0, 6);
        dateActions->addWidget(today);
        dateActions->addStretch();
        dateActions->addWidget(label("Hora local", "muted"));
        left->addWidget(calendar);
        left->addLayout(dateActions);
        left->addStretch();
        auto help = label("Las fechas en azul tienen elementos.\n"
                          "Haz doble clic en un día para añadir uno.", "muted");
        left->addWidget(help);
        panes->addLayout(left, 4);
        auto right = boxLayout<Col>(nullptr, 0, 0, 12);
        auto filters = boxLayout<Row>(nullptr, 0, 0, 6);
        search->addAction(icon("search"), QLineEdit::LeadingPosition);
        search->setPlaceholderText("Buscar en esta vista");
        search->setClearButtonEnabled(true);
        filters->addWidget(search, 1);
        scope->addItems({"Día", "Semana", "Mes", "Todo"});
        scope->setAccessibleName("Período");
        status->addItems({"Todas", "Pendientes", "Completadas"});
        status->setAccessibleName("Estado");
        filters->addWidget(scope);
        filters->addWidget(status);
        right->addLayout(filters);
        right->addWidget(heading);
        list->setUniformItemSizes(true);
        list->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
        list->setAccessibleName("Elementos de la agenda");
        right->addWidget(list, 1);
        hint->setAlignment(Qt::AlignCenter);
        right->addWidget(hint, 1);
        details->setReadOnly(true);
        details->setMaximumHeight(90);
        details->setAccessibleName("Detalles");
        right->addWidget(details);
        auto actions = boxLayout<Row>(nullptr, 0, 0, 6);
        actions->addWidget(toggle);
        actions->addStretch();
        actions->addWidget(edit);
        actions->addWidget(remove);
        right->addLayout(actions);
        panes->addLayout(right, 6);
        root->addLayout(panes, 1);
        root->addWidget(line());
        auto footer = boxLayout<Row>(nullptr, 0, 0, 6);
        auto load = button("Importar ICS", "import", {}, "Eventos y tareas individuales");
        auto save = button("Exportar ICS", {}, {}, "Guardar todos los eventos y tareas");
        auto close = button("Cerrar", {}, "chip");
        footer->addWidget(load);
        footer->addWidget(save);
        notice->setWordWrap(true);
        footer->addWidget(notice, 1);
        footer->addWidget(close);
        root->addLayout(footer);

        connect(this, &QDialog::finished, &loop, &QEventLoop::quit);
        connect(close, &QPushButton::clicked, this, &QDialog::reject);
        connect(events, &QPushButton::clicked, this, [this] { switchView(false); });
        connect(todos, &QPushButton::clicked, this, [this] { switchView(true); });
        connect(calendar, &QCalendarWidget::currentPageChanged, this, &Agenda::render);
        connect(calendar, &QCalendarWidget::selectionChanged, this, &Agenda::render);
        connect(calendar, &QCalendarWidget::clicked, this, [this] { scope->setCurrentIndex(0); });
        connect(today, &QPushButton::clicked, this, [this] {
            calendar->setSelectedDate(QDate::currentDate());
            calendar->showToday();
            scope->setCurrentIndex(0);
        });
        connect(calendar, &QCalendarWidget::activated, this, [this] { modify({}); });
        connect(search, &QLineEdit::textChanged, this, &Agenda::render);
        for (auto filter : {scope, status})
            connect(filter, qOverload<int>(&QComboBox::currentIndexChanged), this, &Agenda::render);
        connect(list, &QListWidget::currentItemChanged, this, &Agenda::updateDetails);
        connect(list, &QListWidget::itemActivated, this, [this] { modify(current()); });
        connect(create, &QPushButton::clicked, this, [this] { modify({}); });
        create->setShortcut(QKeySequence::New);
        connect(edit, &QPushButton::clicked, this, [this] { modify(current()); });
        connect(toggle, &QPushButton::clicked, this, [this] {
            submit({{"action", "toggle"}, {"uid", str(current(), "uid")}});
        });
        connect(remove, &QPushButton::clicked, this, [this] {
            QMessageBox box(QMessageBox::Question, "Agenda",
                            tasks ? "¿Eliminar esta tarea?" : "¿Eliminar este evento?",
                            QMessageBox::Yes | QMessageBox::Cancel, this);
            box.button(QMessageBox::Yes)->setText("Eliminar");
            box.button(QMessageBox::Cancel)->setText("Cancelar");
            box.setDefaultButton(QMessageBox::Cancel);
            if (box.exec() == QMessageBox::Yes)
                submit({{"action", "delete"}, {"uid", str(current(), "uid")}});
        });
        connect(load, &QPushButton::clicked, this, [this] {
            auto path = QFileDialog::getOpenFileName(this, "Importar eventos y tareas",
                                                     {}, "iCalendar (*.ics *.ICS)");
            if (!path.isEmpty())
                submit({{"action", "import"}, {"path", path}});
        });
        connect(save, &QPushButton::clicked, this, [this] {
            auto path = QFileDialog::getSaveFileName(this, "Exportar agenda a un archivo nuevo",
                                                     "agenda.ics", "iCalendar (*.ics)");
            if (!path.isEmpty())
                submit({{"action", "export"}, {"path", path}});
        });
        switchView(tasks);
    }

    // Keep this modal window alive while Rust commits each action to SQLite.
    Obj next(const Obj &o) {
        command = {};
        rows = o["rows"].toArray();
        notice->setText(str(o, "message"));
        if (o["imported"].toBool()) {
            scope->setCurrentIndex(3);
            status->setCurrentIndex(0);
            search->clear();
        }
        render();
        auto selected = str(o, "select");
        if (!selected.isEmpty())
            for (int i = 0; i < list->count(); ++i)
                if (str(list->item(i)->data(Qt::UserRole).toJsonObject(), "uid") == selected) {
                    list->setCurrentRow(i);
                    list->scrollToItem(list->item(i));
                    break;
                }
        if (!isVisible())
            show();
        if (o.contains("error")) {
            QMessageBox box(QMessageBox::Warning, "Agenda", "", QMessageBox::Ok, this);
            box.setTextFormat(Qt::PlainText);
            box.setText(str(o, "error"));
            box.exec();
        }
        loop.exec();
        return command;
    }
};

static Obj agendaDialog(QWidget *parent, const Obj &o) {
    if (o.contains("zone")) {
        auto zone = str(o, "zone").toUtf8();
        if (!QTimeZone::isTimeZoneIdAvailable(zone))
            return {};
        auto local = str(o, "local");
        QDateTime dt(QDate::fromString(local.left(8), "yyyyMMdd"),
                     QTime::fromString(local.mid(9), "HHmmss"), QTimeZone(zone));
        if (!dt.isValid())
            return {};
        return {{"utc", agendaStamp(dt, false)}};
    }
    static QPointer<Agenda> session;
    if (o["close"].toBool()) {
        delete session.data();
        return {};
    }
    if (!session)
        session = new Agenda(parent, o["tasks"].toBool());
    auto answer = session->next(o);
    if (answer.isEmpty())
        delete session.data();
    return answer;
}
