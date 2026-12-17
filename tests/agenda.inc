// Exercise the native widgets and the incremental requests returned to Rust.
static void testAgenda() {
    auto modal = [] {
        auto dialog = QApplication::activeModalWidget();
        assert(dialog);
        return dialog;
    };
    Obj result = call("agenda", {{"zone", "Europe/Madrid"}, {"local", "20260703T130000"}});
    assert(result["utc"] == "20260703T110000Z");
    QTimer::singleShot(0, [=] {
        auto d = modal();
        d->findChild<QCalendarWidget *>()->setSelectedDate(QDate(2028, 2, 28));
        QTimer::singleShot(0, [=] {
            auto editor = modal();
            for (auto field : editor->findChildren<QLineEdit *>())
                if (field->accessibleName() == "Título")
                    field->setText("Revisión del proyecto");
            for (auto check : editor->findChildren<QCheckBox *>())
                if (check->text() == "Todo el día")
                    check->click();
            for (auto field : editor->findChildren<QDateTimeEdit *>())
                if (field->accessibleName() == "Fin")
                    field->setDate(QDate(2028, 2, 29));
            editor->findChild<QPlainTextEdit *>()->setPlainText("<b>Notas</b>");
            button(editor, "Guardar")->click();
        });
        button(d, "Nuevo evento")->click();
    });
    Obj event = call("agenda", {{"tasks", false}});
    assert(event["action"] == "save" && event["title"] == "Revisión del proyecto");
    assert(event["start"] == "20280228" && event["end"] == "20280301");
    event["uid"] = "event";
    QTimer::singleShot(0, [=] {
        auto d = modal();
        assert(d->findChild<QListWidget *>()->count() == 1);
        assert(d->findChild<QPlainTextEdit *>()->toPlainText().contains("<b>Notas</b>"));
        QTimer::singleShot(0, [=] {
            auto editor = modal();
            for (auto field : editor->findChildren<QLineEdit *>())
                if (field->accessibleName() == "Título")
                    field->setText("Revisión mensual");
            button(editor, "Guardar")->click();
        });
        button(d, "Editar")->click();
    });
    Obj updated = call("agenda", {{"rows", QJsonArray{event}}});
    assert(updated["title"] == "Revisión mensual" && updated["end"] == event["end"]);
    QTimer::singleShot(0, [=] {
        auto d = modal();
        button(d, "Tareas")->click();
        QTimer::singleShot(0, [=] {
            auto editor = modal();
            for (auto field : editor->findChildren<QLineEdit *>())
                if (field->accessibleName() == "Título")
                    field->setText("Preparar la presentación");
            button(editor, "Guardar")->click();
        });
        button(d, "Nueva tarea")->click();
    });
    Obj task = call("agenda", {{"rows", QJsonArray{updated}}});
    assert(task["action"] == "save" && task["task"] == true && task["end"] == "20280228");
    task["uid"] = "task";
    QTimer::singleShot(0, [=] { button(modal(), "Completar")->click(); });
    result = call("agenda", {{"rows", QJsonArray{updated, task}}});
    assert(result["action"] == "toggle" && result["uid"] == "task");
    task["done"] = true;
    QTimer::singleShot(0, [=] {
        auto d = modal();
        assert(button(d, "Reabrir")->isEnabled());
        QTimer::singleShot(0, [=] { button(modal(), "Eliminar")->click(); });
        button(d, "Eliminar")->click();
    });
    result = call("agenda", {{"rows", QJsonArray{updated, task}}});
    assert(result["action"] == "delete" && result["uid"] == "task");
    QTimer::singleShot(0, [=] {
        auto d = modal();
        assert(!button(d, "Eliminar")->isEnabled());
        button(d, "Cerrar")->click();
    });
    assert(call("agenda", {{"rows", QJsonArray{updated}}}).isEmpty());
    // A selected occurrence must never overwrite the master with its display dates.
    auto choice = [](QWidget *dialog, QString name) -> QComboBox * {
        for (auto box : dialog->findChildren<QComboBox *>())
            if (box->accessibleName() == name)
                return box;
        qFatal("Missing calendar choice");
    };
    Obj daily{
        {"uid", "series"},          {"title", "Entrenamiento"},      {"start", "20280227T090000"},
        {"end", "20280227T100000"}, {"rrule", "FREQ=DAILY;COUNT=4"}, {"reminder", 10}};
    QTimer::singleShot(0, [=] {
        auto d = modal();
        auto calendar = d->findChild<QCalendarWidget *>();
        calendar->setSelectedDate(QDate(2028, 2, 29));
        auto list = d->findChild<QListWidget *>();
        assert(list->count() == 3 && list->item(2)->text().contains("29/02/2028"));
        assert(calendar->dateTextFormat(QDate(2028, 3, 1)).fontWeight() == QFont::Bold);
        calendar->showNextMonth();
        assert(list->count() == 1 && list->item(0)->text().contains("01/03/2028"));
        QTimer::singleShot(0, [=] {
            auto editor = modal();
            assert(editor->windowTitle() == "Editar toda la serie");
            assert(choice(editor, "Repetición")->currentData() == "DAILY");
            assert(choice(editor, "Aviso")->currentData() == 10);
            choice(editor, "Repetición")->setCurrentIndex(2);
            choice(editor, "Fin de la serie")->setCurrentIndex(1);
            choice(editor, "Aviso")->setCurrentIndex(4);
            for (auto field : editor->findChildren<QDateEdit *>())
                if (field->accessibleName() == "Último día")
                    field->setDate(QDate(2028, 3, 12));
            button(editor, "Guardar")->click();
        });
        button(d, "Editar")->click();
    });
    Obj weekly = call("agenda", {{"rows", QJsonArray{daily}}});
    assert(weekly["start"] == daily["start"] && weekly["end"] == daily["end"]);
    assert(weekly["rrule"] == "FREQ=WEEKLY;UNTIL=20280312T235959" && weekly["reminder"] == 15);
    QTimer::singleShot(0, [=] {
        auto d = modal();
        d->findChild<QCalendarWidget *>()->setSelectedDate(QDate(2028, 3, 12));
        auto list = d->findChild<QListWidget *>();
        assert(list->count() == 2 && list->item(1)->text().contains("12/03/2028"));
        choice(d, "Período")->setCurrentIndex(3);
        assert(list->count() == 1);
        QTimer::singleShot(0, [=] {
            auto question = qobject_cast<QMessageBox *>(modal());
            assert(question && question->text().contains("toda la serie"));
            button(question, "Eliminar")->click();
        });
        button(d, "Eliminar")->click();
    });
    auto removed = call("agenda", {{"rows", QJsonArray{weekly}}});
    assert(removed["action"] == "delete" && removed["uid"] == "series");

    Obj monthly{{"uid", "month"},
                {"title", "Balance"},
                {"start", "20280131"},
                {"end", "20280201"},
                {"rrule", "FREQ=MONTHLY;COUNT=3"}};
    Obj leap{{"uid", "leap"},
             {"title", "Bisiesto"},
             {"start", "20280229"},
             {"end", "20280301"},
             {"rrule", "FREQ=YEARLY;COUNT=2"}};
    Obj endless{{"uid", "forever"},
                {"title", "Archivo"},
                {"start", "17530101"},
                {"end", "17530102"},
                {"rrule", "FREQ=DAILY;INTERVAL=2"}};
    QTimer::singleShot(0, [=] {
        auto d = modal();
        auto calendar = d->findChild<QCalendarWidget *>();
        auto list = d->findChild<QListWidget *>();
        auto search = d->findChild<QLineEdit *>();
        choice(d, "Período")->setCurrentIndex(2);
        search->setText("Balance");
        calendar->setSelectedDate(QDate(2028, 2, 2));
        assert(list->count() == 0);
        calendar->setSelectedDate(QDate(2028, 5, 1));
        assert(list->count() == 1 && list->item(0)->text().contains("31/05/2028"));
        calendar->setSelectedDate(QDate(2028, 7, 1));
        assert(list->count() == 0);
        search->setText("Bisiesto");
        calendar->setSelectedDate(QDate(2032, 2, 1));
        assert(list->count() == 1 && list->item(0)->text().contains("29/02/2032"));
        calendar->setSelectedDate(QDate(2036, 2, 1));
        assert(list->count() == 0);
        search->setText("Archivo");
        calendar->setSelectedDate(QDate(9000, 4, 1));
        assert(list->count() == 15);
        button(d, "Cerrar")->click();
    });
    assert(call("agenda", {{"rows", QJsonArray{monthly, leap, endless}}}).isEmpty());
    // Floating starts keep the local hour across daylight saving transitions.
    // UTC starts keep their instant, regardless of the system time zone.
    Obj floating{{"uid", "floating"},
                 {"title", "Hora local"},
                 {"start", "20280301T090000"},
                 {"end", "20280301T100000"},
                 {"rrule", "FREQ=DAILY;COUNT=31"}};
    Obj universal{{"uid", "utc"},
                  {"title", "UTC"},
                  {"start", "20280301T090000Z"},
                  {"end", "20280301T100000Z"},
                  {"rrule", "FREQ=DAILY;COUNT=31"}};
    QTimer::singleShot(0, [=] {
        auto d = modal();
        auto calendar = d->findChild<QCalendarWidget *>();
        auto list = d->findChild<QListWidget *>();
        auto search = d->findChild<QLineEdit *>();
        auto localDate = QDateTime(QDate(2028, 3, 31), QTime(9, 0), Qt::UTC).toLocalTime();
        calendar->setSelectedDate(localDate.date());
        search->setText("Hora local");
        assert(list->count() == 31 && list->item(30)->text().contains("09:00"));
        search->setText("UTC");
        assert(list->item(list->count() - 1)->text().contains(localDate.toString("HH:mm")));
        button(d, "Cerrar")->click();
    });
    assert(call("agenda", {{"rows", QJsonArray{floating, universal}}}).isEmpty());
    // Madrid sets its clocks forward on 26 March 2028. Both rows represent
    // 09:00 there, displayed in the host's zone. UNTIL is inclusive in UTC.
    Obj madrid{{"uid", "madrid"},          {"title", "Madrid"},
               {"tzid", "Europe/Madrid"},  {"start", "20280319T090000"},
               {"end", "20280319T100000"}, {"rrule", "FREQ=WEEKLY;UNTIL=20280326T070000Z"}};
    QTimer::singleShot(0, [=] {
        auto d = modal();
        auto calendar = d->findChild<QCalendarWidget *>();
        auto list = d->findChild<QListWidget *>();
        calendar->setSelectedDate(QDate(2028, 3, 19));
        assert(list->count() == 2);
        for (int i = 0; i < 2; ++i) {
            auto display = QDateTime(QDate(2028, 3, 19 + i * 7), QTime(8 - i, 0), Qt::UTC);
            assert(list->item(i)->text().contains(
                display.toLocalTime().toString("dd/MM/yyyy  HH:mm")));
        }
        assert(d->findChild<QPlainTextEdit *>()->toPlainText().contains("Europe/Madrid"));
        list->setCurrentRow(1);
        QTimer::singleShot(0, [=] {
            auto editor = modal();
            assert(choice(editor, "Zona horaria")->currentData() == "Europe/Madrid");
            for (auto field : editor->findChildren<QDateTimeEdit *>())
                if (field->accessibleName() == "Inicio")
                    assert(field->time() == QTime(9, 0));
            button(editor, "Guardar")->click();
        });
        button(d, "Editar")->click();
    });
    Obj edited = call("agenda", {{"rows", QJsonArray{madrid}}});
    for (auto key : {"tzid", "start", "end", "rrule"})
        assert(edited[key] == madrid[key]);

    // The omitted Sunday must not consume COUNT.
    Obj gap = madrid;
    gap["start"] = "20280325T023000";
    gap["end"] = "20280325T033000";
    gap["rrule"] = "FREQ=DAILY;COUNT=2";
    QTimer::singleShot(0, [=] {
        auto d = modal();
        auto list = d->findChild<QListWidget *>();
        assert(list->count() == 2);
        auto second = QDateTime(QDate(2028, 3, 27), QTime(0, 30), Qt::UTC).toLocalTime();
        assert(list->item(1)->text().contains(second.toString("dd/MM/yyyy  HH:mm")));
        QTimer::singleShot(0, [=] {
            auto editor = modal();
            choice(editor, "Zona horaria")->setCurrentText("Asia/Tokyo");
            choice(editor, "Fin de la serie")->setCurrentIndex(1);
            for (auto field : editor->findChildren<QDateEdit *>())
                if (field->accessibleName() == "Último día")
                    field->setDate(QDate(2028, 4, 1));
            button(editor, "Guardar")->click();
        });
        button(d, "Editar")->click();
    });
    edited = call("agenda", {{"rows", QJsonArray{gap}}});
    assert(edited["tzid"] == "Asia/Tokyo" && edited["start"] == gap["start"]);
    assert(edited["rrule"] == "FREQ=DAILY;UNTIL=20280401T145959Z");
    QTimer::singleShot(0, [=] { button(modal(), "Cerrar")->click(); });
    assert(call("agenda", {{"rows", QJsonArray{edited}}}).isEmpty());

    call("agenda", {{"reminders", QJsonArray{daily}}});
    assert(qApp->findChild<QTimer *>("agendaReminders")->isActive());
    call("agenda", {{"reminders", QJsonArray{}}});
    assert(!qApp->findChild<QTimer *>("agendaReminders"));
}
