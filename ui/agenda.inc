// The desktop adapter includes this inside its anonymous namespace.
static const QString agendaTimeFormat = "yyyyMMdd'T'HHmmss";

// Do not change the process TZ. Sync may validate a remote item off the UI
// thread, and the same zone rules must be used for reminders and rendering.
static QDateTime agendaZoned(QDate date, QTime time, const QTimeZone &zone) {
    if (!zone.isValid())
        return {};
    QDateTime at(date, time, zone);
    if (!at.isValid() || at.date() != date || at.time() != time)
        return {}; // Skipped hour at a spring transition.
    // RFC 5545 uses the earlier instant when a clock reading occurs twice.
    const int overlap = at.addSecs(-86400).offsetFromUtc() - at.offsetFromUtc();
    if (overlap > 0) {
        const auto earlier = at.addSecs(-overlap);
        if (earlier.date() == date && earlier.time() == time)
            return earlier;
    }
    return at;
}

static const QList<QByteArray> &agendaZones() {
    static const auto ids = [] {
        QList<QByteArray> result;
        for (auto id : QTimeZone::availableTimeZoneIds())
            if (!id.contains(':')) // Exclude synthetic Qt offsets such as UTC+03:30.
                result.append(id);
        return result;
    }();
    return ids;
}

extern "C" int rustbird_agenda_offset(const char *id, qint64 wallSeconds) {
    const QByteArray name(id);
    if (!agendaZones().contains(name))
        return std::numeric_limits<int>::min();
    const auto wall = QDateTime::fromSecsSinceEpoch(wallSeconds, Qt::UTC);
    const auto at = agendaZoned(wall.date(), wall.time(), QTimeZone(name));
    return at.isValid() ? at.offsetFromUtc() : std::numeric_limits<int>::min();
}

// Recognise the common Google VTIMEZONE form with two yearly Sunday rules
// anchored in 1970. Both observances must describe the installed IANA rules
// throughout the modern period, including months with five Sundays.
static QByteArray agendaObservance(const QTimeZone &zone, QTimeZone::OffsetData change) {
    auto before = zone.offsetFromUtc(change.atUtc.addSecs(-1));
    const auto wall = change.atUtc.addSecs(before);
    auto date = wall.date();
    if (date.dayOfWeek() != Qt::Sunday || before % 60 || change.offsetFromUtc % 60)
        return {};
    const int week = date.addDays(7).month() != date.month() ? -1 : (date.day() - 1) / 7 + 1;
    auto seed = QDate(1970, date.month(), 1);
    seed = seed.addDays((7 - seed.dayOfWeek()) % 7);
    if (week < 0) {
        while (seed.addDays(7).month() == seed.month())
            seed = seed.addDays(7);
    } else {
        seed = seed.addDays(7 * (week - 1));
    }
    auto offset = [](int seconds) {
        const auto minutes = qAbs(seconds) / 60;
        return QByteArray(seconds < 0 ? "-" : "+") +
               QByteArray::number(minutes / 60 * 100 + minutes % 60).rightJustified(4, '0');
    };
    const QByteArray kind = change.daylightTimeOffset ? "DAYLIGHT" : "STANDARD";
    return "BEGIN:" + kind + "\nTZOFFSETFROM:" + offset(before) +
           "\nTZOFFSETTO:" + offset(change.offsetFromUtc) +
           "\nTZNAME:" + change.abbreviation.toUtf8() +
           "\nDTSTART:" + seed.toString("yyyyMMdd").toUtf8() + wall.toString("'T'HHmmss").toUtf8() +
           "\nRRULE:FREQ=YEARLY;BYMONTH=" + QByteArray::number(date.month()) +
           ";BYDAY=" + QByteArray::number(week) + "SU\nEND:" + kind + "\n";
}

static QList<QByteArray> agendaDefinitions(const QByteArray &name) {
    const QTimeZone zone(name);
    const auto changes = zone.transitions(QDateTime(QDate(2008, 1, 1), QTime(0, 0), Qt::UTC),
                                          QDateTime(QDate(2037, 1, 1), QTime(0, 0), Qt::UTC));
    if (changes.size() != 2 * (2037 - 2008))
        return {};
    QByteArray daylight, standard;
    for (const auto &change : changes) {
        auto &part = change.daylightTimeOffset ? daylight : standard;
        auto rule = agendaObservance(zone, change);
        if (rule.isEmpty() || (!part.isEmpty() && rule != part))
            return {};
        part = rule;
    }
    if (daylight.isEmpty() || standard.isEmpty())
        return {};
    auto header = "BEGIN:VTIMEZONE\nTZID:" + name + "\n";
    QList<QByteArray> result;
    for (int i = 0; i < 2; ++i) {
        result << header + daylight + standard + "END:VTIMEZONE"
               << header + standard + daylight + "END:VTIMEZONE";
        header += "X-LIC-LOCATION:" + name + "\n";
    }
    return result;
}

extern "C" bool rustbird_agenda_definition(const char *id, const char *body) {
    const QByteArray name(id);
    if (!agendaZones().contains(name))
        return false;
    // Once per installed zone, even when importing thousands of events.
    static thread_local QHash<QByteArray, QList<QByteArray>> definitions;
    if (!definitions.contains(name))
        definitions.insert(name, agendaDefinitions(name));
    return definitions[name].contains(body);
}

static QDateTime agendaTime(QString value, QString zone = {}) {
    if (value.size() == 8)
        return QDate::fromString(value, "yyyyMMdd").startOfDay();
    auto date = QDate::fromString(value.left(8), "yyyyMMdd");
    auto time = QTime::fromString(value.mid(9, 6), "HHmmss");
    if (!zone.isEmpty())
        return agendaZoned(date, time, QTimeZone(zone.toUtf8())).toLocalTime();
    return QDateTime(date, time, value.endsWith('Z') ? Qt::UTC : Qt::LocalTime).toLocalTime();
}

static QString agendaStamp(QDateTime dt, bool day) {
    return day ? dt.date().toString("yyyyMMdd") : dt.toUTC().toString(agendaTimeFormat) + "Z";
}

// A series stays one database row. The visible copies only carry display
// times, so editing any occurrence always opens the original start and end.
struct AgendaRule {
    QString frequency, until;
    int interval = 1, count = 0;
    explicit AgendaRule(QString rule) {
        for (auto part : rule.split(';')) {
            auto key = part.section('=', 0, 0), value = part.section('=', 1, 1);
            if (key == "FREQ")
                frequency = value;
            if (key == "INTERVAL")
                interval = qBound(1, value.toInt(), 9999);
            if (key == "UNTIL")
                until = value;
            if (key == "COUNT")
                count = value.toInt();
        }
    }
};

using AgendaSpan = QPair<QDateTime, QDateTime>;
static QVector<AgendaSpan> agendaOccurrences(const Obj &item, QDate first, QDate last) {
    auto raw = str(item, "start");
    const auto id = str(item, "tzid");
    auto start = agendaTime(raw, id), end = agendaTime(str(item, "end"), id);
    AgendaRule rule(str(item, "rrule"));
    if (rule.frequency.isEmpty())
        return {{start, end}};
    if (!start.isValid() || !end.isValid())
        return {};
    bool day = raw.size() == 8;
    const QTimeZone zone(id.toUtf8());
    if (!id.isEmpty()) {
        start = start.toTimeZone(zone);
        end = end.toTimeZone(zone);
    } else if (raw.endsWith('Z')) {
        start = start.toUTC();
        end = end.toUTC();
    }
    const auto anchor = start.date();
    const auto days = anchor.daysTo(end.date());
    const auto seconds = start.secsTo(end);
    const auto limit = agendaTime(rule.until);
    const bool months = rule.frequency == "MONTHLY" || rule.frequency == "YEARLY";
    int step = rule.interval * (rule.frequency == "WEEKLY"   ? 7
                                : rule.frequency == "YEARLY" ? 12
                                                             : 1);
    // Include events spanning the start of the view and a margin for UTC offsets.
    auto lower = first.addDays(-days - 2), upper = last.addDays(2);
    int distance = months ? (lower.year() - anchor.year()) * 12 + lower.month() - anchor.month()
                          : int(anchor.daysTo(lower));
    int index = qMax(0, distance / step);
    // Invalid month days and nonexistent local times are skipped, not counted.
    // COUNT is bounded by the parser. Open-ended series jump directly to the view.
    if (rule.count && ((months && anchor.day() > 28) || start.timeSpec() != Qt::UTC))
        index = 0;
    QVector<AgendaSpan> result;
    for (int ordinal = index; !rule.count || ordinal < rule.count; ++index) {
        const auto d = months ? anchor.addMonths(index * step) : anchor.addDays(index * step);
        if (!d.isValid() || d > upper || d.year() > 9999)
            break;
        if (months && d.day() != anchor.day())
            continue;
        auto at = day             ? d.startOfDay()
                  : !id.isEmpty() ? agendaZoned(d, start.time(), zone)
                                  : QDateTime(d, start.time(), start.timeSpec());
        if (!at.isValid())
            continue;
        if (limit.isValid() && at > limit)
            break;
        ++ordinal;
        auto finish = day ? d.addDays(days).startOfDay() : at.addSecs(seconds);
        at = at.toLocalTime();
        finish = finish.toLocalTime();
        if (at.date() <= last && finish.addMSecs(-1).date() >= first)
            result.append({at, finish});
    }
    return result;
}

static void agendaReminders(Array rows) {
    static QPointer<QTimer> timer;
    if (timer)
        delete timer.data();
    if (rows.isEmpty())
        return;
    timer = new QTimer(qApp);
    timer->setObjectName("agendaReminders");
    timer->setInterval(30000);
    QObject::connect(
        timer, &QTimer::timeout, timer, [rows, previous = QDateTime::currentDateTime()]() mutable {
            const auto now = QDateTime::currentDateTime();
            const auto since = qMax(previous, now.addSecs(-300));
            previous = now;
            for (auto row : rows) {
                const auto item = row.toObject();
                const auto advance = item["reminder"].toInt() * 60;
                const auto spans = agendaOccurrences(item, since.addSecs(advance).date(),
                                                     now.addSecs(advance).date());
                for (const auto &span : spans) {
                    auto due = span.first.addSecs(-advance);
                    if (due <= since || due > now)
                        continue;
                    // Keep titles and locations off the desktop lock screen.
                    auto m = QDBusMessage::createMethodCall(
                        "org.freedesktop.Notifications", "/org/freedesktop/Notifications",
                        "org.freedesktop.Notifications", "Notify");
                    m << QString("Rustbird") << uint(0) << QString("rustbird")
                      << QString("Rustbird") << QString("Tienes un aviso en el calendario")
                      << QStringList{} << QVariantMap{} << int(10000);
                    QDBusConnection::sessionBus().send(m);
                    return; // Coalesce concurrent reminders.
                }
            }
        });
    timer->start();
}

static Obj agendaEdit(QWidget *parent, Obj item, bool task, QDate date) {
    const bool fresh = str(item, "uid").isEmpty();
    const bool day = fresh ? task : str(item, "start").size() == 8 || str(item, "end").size() == 8;
    QDialog d(parent);
    d.setWindowTitle(task ? (fresh ? "Nueva tarea" : "Editar tarea")
                          : (fresh ? "Nuevo evento" : "Editar evento"));
    const auto original = str(item, "rrule");
    AgendaRule rule(original);
    if (!original.isEmpty())
        d.setWindowTitle("Editar toda la serie");
    d.resize(550, task ? 490 : 580);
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
    // QDateTimeEdit defaults to the computer's zone. UTC here is a neutral
    // carrier for wall fields, including hours missing only in the host zone.
    auto wallTime = [](QString value) {
        return QDateTime(QDate::fromString(value.left(8), "yyyyMMdd"),
                         value.size() == 8 ? QTime(0, 0)
                                           : QTime::fromString(value.mid(9, 6), "HHmmss"),
                         Qt::UTC);
    };
    QDateTime start = wallTime(str(item, "start")), end = wallTime(str(item, "end"));
    bool hasStart = start.isValid(), hasEnd = end.isValid();
    if (!hasStart)
        start = QDateTime(date, QTime(9, 0), Qt::UTC);
    if (!hasEnd)
        end = start.addSecs(3600);
    else if (!task && day)
        end = end.addDays(-1);
    QDateTimeEdit from, until;
    from.setTimeSpec(Qt::UTC);
    until.setTimeSpec(Qt::UTC);
    from.setDateTime(start);
    until.setDateTime(end);
    QComboBox zone;
    zone.setAccessibleName("Zona horaria");
    zone.setToolTip("Las horas de inicio y fin se expresan en esta zona. "
                    "La agenda muestra cada cita en la hora local del equipo.");
    zone.setEditable(true);
    zone.setInsertPolicy(QComboBox::NoInsert);
    zone.setMaxVisibleItems(12);
    zone.setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
    zone.addItem("Hora local flotante", "");
    zone.addItem("UTC (hora universal)", "Z");
    for (const auto &name : agendaZones()) {
        auto id = QString::fromUtf8(name);
        zone.addItem(id, id);
    }
    zone.completer()->setFilterMode(Qt::MatchContains);
    auto initialZone = str(item, "tzid");
    if (fresh || day)
        initialZone = QString::fromUtf8(QTimeZone::systemTimeZoneId());
    else if (str(item, "start").endsWith('Z') || str(item, "end").endsWith('Z'))
        initialZone = "Z";
    if (!fresh && !day && zone.findData(initialZone) < 0)
        zone.addItem(initialZone, initialZone);
    zone.setCurrentIndex(qMax(0, zone.findData(initialZone)));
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
    grid->addRow("Zona horaria", &zone);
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
        zone.setEnabled(allDay.isEnabled() && !allDay.isChecked());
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
    QComboBox frequency, stop, reminder;
    QSpinBox interval, count;
    QDateEdit limit;
    auto originalLimit = wallTime(rule.until);
    if (rule.until.endsWith('Z') && !str(item, "tzid").isEmpty())
        originalLimit = originalLimit.toTimeZone(QTimeZone(initialZone.toUtf8()));
    if (!task) {
        frequency.setAccessibleName("Repetición");
        frequency.addItem("Sin repetición", "");
        frequency.addItem("Diaria", "DAILY");
        frequency.addItem("Semanal", "WEEKLY");
        frequency.addItem("Mensual", "MONTHLY");
        frequency.addItem("Anual", "YEARLY");
        frequency.setCurrentIndex(qMax(0, frequency.findData(rule.frequency)));
        auto repeat = boxLayout<Row>(nullptr, 0, 0, 6);
        interval.setAccessibleName("Intervalo de repetición");
        interval.setRange(1, 9999);
        interval.setValue(rule.interval);
        interval.setPrefix("Cada ");
        repeat->addWidget(&frequency, 1);
        repeat->addWidget(&interval, 1);
        grid->addRow("Repetición", repeat);
        stop.setAccessibleName("Fin de la serie");
        stop.addItems({"Sin fin", "Hasta el día", "Tras un número de citas"});
        stop.setCurrentIndex(rule.count ? 2 : rule.until.isEmpty() ? 0 : 1);
        count.setRange(1, 9999);
        count.setValue(rule.count ? rule.count : 10);
        count.setAccessibleName("Número de citas");
        count.setToolTip("Se incluye el primer evento");
        limit.setAccessibleName("Último día");
        limit.setLocale(QLocale("es_ES"));
        limit.setDisplayFormat("dd/MM/yyyy");
        limit.setCalendarPopup(true);
        limit.setDate(rule.until.isEmpty() ? start.date().addMonths(1) : originalLimit.date());
        auto ends = boxLayout<Row>(nullptr, 0, 0, 6);
        ends->addWidget(&stop, 1);
        ends->addWidget(&limit, 1);
        ends->addWidget(&count, 1);
        auto endsLabel = label("Fin de serie");
        grid->addRow(endsLabel, ends);
        auto updateRule = [&, endsLabel] {
            auto enabled = frequency.currentIndex() > 0;
            interval.setVisible(enabled);
            const auto units = interval.value() == 1
                                   ? QStringList{"", " día", " semana", " mes", " año"}
                                   : QStringList{"", " días", " semanas", " meses", " años"};
            interval.setSuffix(units.at(frequency.currentIndex()));
            stop.setVisible(enabled);
            endsLabel->setVisible(enabled);
            limit.setVisible(enabled && stop.currentIndex() == 1);
            count.setVisible(enabled && stop.currentIndex() == 2);
        };
        updateRule();
        for (auto combo : {&frequency, &stop})
            QObject::connect(combo, qOverload<int>(&QComboBox::currentIndexChanged), &d,
                             updateRule);
        QObject::connect(&interval, qOverload<int>(&QSpinBox::valueChanged), &d, updateRule);
        reminder.setAccessibleName("Aviso");
        reminder.addItem("Sin aviso", -1);
        reminder.addItem("Al comenzar", 0);
        for (int minutes : {5, 10, 15, 30, 60})
            reminder.addItem(QString("%1 minutos antes").arg(minutes), minutes);
        reminder.addItem("24 horas antes", 1440);
        auto minutes = item["reminder"].toInt(-1);
        if (reminder.findData(minutes) < 0)
            reminder.addItem(QString("%1 minutos antes").arg(minutes), minutes);
        reminder.setCurrentIndex(reminder.findData(minutes));
        reminder.setToolTip("Aviso de escritorio con Rustbird abierto y la cuenta activa. "
                            "Los eventos de día completo empiezan a medianoche.");
        grid->addRow("Aviso", &reminder);
    }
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
        const bool recurring = !task && frequency.currentIndex() > 0;
        const int chosen = zone.findText(zone.currentText(), Qt::MatchFixedString);
        if (zone.isEnabled() && chosen < 0) {
            QMessageBox::warning(&d, "Agenda", "Elige una zona horaria de la lista.");
            zone.setFocus();
            return;
        }
        const QString mode = zone.isEnabled() ? zone.itemData(chosen).toString() : QString();
        const QString tzid = mode == "Z" ? QString() : mode;
        const QTimeZone selected(tzid.toUtf8());
        auto stamp = [&](QDateTime dt) {
            return allDay.isChecked() || mode == "Z" ? agendaStamp(dt, allDay.isChecked())
                                                     : dt.toString(agendaTimeFormat);
        };
        auto instant = [&](QDateTime dt) {
            return tzid.isEmpty() ? dt : agendaZoned(dt.date(), dt.time(), selected);
        };
        if ((from.isEnabled() && !instant(from.dateTime()).isValid()) ||
            (until.isEnabled() && !instant(until.dateTime()).isValid())) {
            QMessageBox::warning(&d, "Agenda", "La hora no existe en la zona elegida.");
            return;
        }
        auto first = from.isEnabled() ? stamp(from.dateTime()) : QString();
        auto lastDate = until.dateTime();
        if (!task && allDay.isChecked())
            lastDate = lastDate.addDays(1);
        auto last = until.isEnabled() ? stamp(lastDate) : QString();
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
            QMessageBox::warning(&d, "Agenda",
                                 "El título y el lugar admiten 4 KiB cada uno. "
                                 "Las notas admiten 64 KiB.");
            return;
        }
        QString rrule;
        if (recurring) {
            if (from.date().daysTo(lastDate.date()) > 366) {
                QMessageBox::warning(&d, "Agenda", "Cada cita puede durar hasta 366 días.");
                return;
            }
            rrule = "FREQ=" + frequency.currentData().toString();
            if (interval.value() != 1)
                rrule += ";INTERVAL=" + QString::number(interval.value());
            if (stop.currentIndex() == 1) {
                auto boundary = instant(QDateTime(limit.date(), QTime(23, 59, 59), Qt::UTC));
                auto cutoff = tzid.isEmpty() ? stamp(boundary) : agendaStamp(boundary, false);
                if (mode == initialZone && cutoff.size() == rule.until.size() &&
                    limit.date() == originalLimit.date())
                    cutoff = rule.until;
                if (cutoff <
                    (tzid.isEmpty() ? first : agendaStamp(instant(from.dateTime()), false))) {
                    QMessageBox::warning(&d, "Agenda", "La serie termina antes de empezar.");
                    return;
                }
                rrule += ";UNTIL=" + cutoff;
            } else if (stop.currentIndex() == 2) {
                rrule += ";COUNT=" + QString::number(count.value());
            }
        }
        const int minutes = task ? -1 : reminder.currentData().toInt();
        item = {{"action", "save"},
                {"uid", str(item, "uid")},
                {"task", task},
                {"title", title.text().trimmed()},
                {"location", location.text().trimmed()},
                {"notes", notes.toPlainText()},
                {"start", first},
                {"end", last},
                {"tzid", tzid},
                {"vtimezone", tzid == initialZone ? str(item, "vtimezone") : QString()},
                {"done", completed.isChecked()},
                {"priority", priority.currentData().toInt()},
                {"rrule", rrule},
                {"reminder", minutes < 0 ? QJsonValue() : QJsonValue(minutes)},
                {"metadata", str(item, "metadata")},
                {"alarmText", minutes < 0 ? QString() : str(item, "alarmText")}};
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
        const auto first = agendaTime(str(result, tasks ? "end" : "start"), str(result, "tzid"));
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
        if (!str(item, "rrule").isEmpty())
            lines << "Editar y eliminar afectan a toda la serie.";
        if (!str(item, "tzid").isEmpty())
            lines << "Zona horaria del evento · " + str(item, "tzid");
        if (item["reminder"].isDouble()) {
            int m = item["reminder"].toInt();
            lines << (m ? QString("Aviso %1 minutos antes").arg(m) : QString("Aviso al comenzar"));
        }
        for (auto key : {"title", "location", "notes"})
            if (!str(item, key).isEmpty())
                lines << str(item, key);
        details->setPlainText(lines.join("\n"));
        details->setVisible(selected);
    }
    void render() {
        auto keep = str(current(), "uid"), occurrence = str(current(), "occurrence");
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
            bool day = str(item, "start").size() == 8 || str(item, "end").size() == 8;
            auto spans = agendaOccurrences(item, month.addDays(-7), month.addDays(41));
            for (const auto &span : spans) {
                auto at = tasks && span.second.isValid() ? span.second : span.first;
                auto through = tasks ? at.date() : span.second.addMSecs(-1).date();
                if (at.isValid()) {
                    auto from = qMax(at.date(), month.addDays(-7));
                    auto to = qMin(through, month.addDays(41));
                    for (auto d = from; d <= to; d = d.addDays(1))
                        marks.insert(d);
                }
            }
            // All shows each series only once, including series with no visible dates.
            if (view == 3)
                spans = {{agendaTime(str(item, "start"), str(item, "tzid")),
                          agendaTime(str(item, "end"), str(item, "tzid"))}};
            else if (first < month.addDays(-7) || last > month.addDays(41))
                spans = agendaOccurrences(item, first, last);
            for (const auto &span : spans) {
                auto start = span.first, end = span.second;
                auto at = tasks && end.isValid() ? end : start;
                auto through = tasks ? at.date() : end.addMSecs(-1).date();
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
                if (!str(item, "rrule").isEmpty())
                    when += "   ·   Serie";
                const auto rank = item["priority"].toInt();
                if (rank > 0 && rank < 5)
                    when += "   ·   Prioridad alta";
                QString sort = done ? "1" : "0";
                sort += at.isValid() ? at.toString(agendaTimeFormat) : "z";
                item["occurrence"] = at.toString(agendaTimeFormat);
                visible.insert(sort, {when, item});
            }
        }

        calendar->setDateTextFormat(QDate(), QTextCharFormat());
        QTextCharFormat mark;
        mark.setFontWeight(QFont::Bold);
        mark.setForeground(QColor("#1255b2"));
        mark.setBackground(QColor("#e6f0ff"));
        for (auto d : marks)
            calendar->setDateTextFormat(d, mark);
        auto range = view == 0   ? spanish.toString(date, "dddd, d 'de' MMMM")
                     : view == 1 ? first.toString("dd/MM") + "  –  " + last.toString("dd/MM/yyyy")
                     : view == 2 ? spanish.toString(month, "MMMM yyyy")
                     : tasks     ? QString("Todas las tareas")
                                 : QString("Todos los eventos");
        range[0] = range.at(0).toUpper();
        heading->setText(range + "   ·   " + QString::number(visible.size()));
        QSignalBlocker block(list);
        list->clear();
        for (const auto &pair : visible) {
            const auto &item = pair.second;
            auto row = new QListWidgetItem(str(item, "title") + "\n" + pair.first, list);
            row->setData(Qt::UserRole, item);
            if (str(item, "uid") == keep && str(item, "occurrence") == occurrence)
                list->setCurrentItem(row);
        }
        if (!list->currentItem() && list->count())
            list->setCurrentRow(0);
        hint->setText(!q.isEmpty() ? "Sin coincidencias"
                      : tasks      ? "No hay tareas en esta vista"
                                   : "No hay eventos en esta vista");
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
                          "Haz doble clic en un día para añadir uno.",
                          "muted");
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
        auto load = button("Importar ICS", "import", {}, "Importar eventos, series y tareas");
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
        connect(toggle, &QPushButton::clicked, this,
                [this] { submit({{"action", "toggle"}, {"uid", str(current(), "uid")}}); });
        connect(remove, &QPushButton::clicked, this, [this] {
            QMessageBox box(QMessageBox::Question, "Agenda",
                            tasks ? "¿Eliminar esta tarea?"
                            : str(current(), "rrule").isEmpty()
                                ? "¿Eliminar este evento?"
                                : "¿Eliminar toda la serie, incluidas todas sus fechas?",
                            QMessageBox::Yes | QMessageBox::Cancel, this);
            box.button(QMessageBox::Yes)->setText("Eliminar");
            box.button(QMessageBox::Cancel)->setText("Cancelar");
            box.setDefaultButton(QMessageBox::Cancel);
            if (box.exec() == QMessageBox::Yes)
                submit({{"action", "delete"}, {"uid", str(current(), "uid")}});
        });
        connect(load, &QPushButton::clicked, this, [this] {
            auto path = QFileDialog::getOpenFileName(this, "Importar eventos y tareas", {},
                                                     "iCalendar (*.ics *.ICS)");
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
    if (o.contains("reminders")) {
        agendaReminders(o["reminders"].toArray());
        return {};
    }
    if (o.contains("zone")) {
        auto zone = str(o, "zone").toUtf8();
        if (!QTimeZone::isTimeZoneIdAvailable(zone))
            return {};
        auto local = str(o, "local");
        auto dt = agendaZoned(QDate::fromString(local.left(8), "yyyyMMdd"),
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
