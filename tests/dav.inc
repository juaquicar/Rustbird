static void testDavDialogs() {
    QTimer::singleShot(0, [] {
        auto w = QApplication::activeModalWidget();
        auto url = w->findChild<QLineEdit *>("davUrl");
        auto user = w->findChild<QLineEdit *>("davUser");
        auto pass = w->findChild<QLineEdit *>("davPassword");
        assert(pass->echoMode() == QLineEdit::Password);
        user->setText("tester");
        url->setText("http://server.invalid/test/");
        pass->setText("demo");
        button(w, "Revisar cambios")->click();
        assert(w->isVisible());
        url->setText("https://www.googleapis.com/carddav/");
        pass->setText("demo");
        button(w, "Revisar cambios")->click();
        assert(w->isVisible());
        url->setText("https://server.invalid/book");
        assert(pass->text().isEmpty());
        pass->setText("demo");
        button(w, "Revisar cambios")->click();
    });
    auto args = call("dav-settings", {{"kind", "contacts"}});
    assert(args["url"] == "https://server.invalid/book/" && args["user"] == "tester" &&
           !args["remember"].toBool());
    QTimer::singleShot(0, [] {
        auto w = QApplication::activeModalWidget();
        auto list = w->findChild<QTreeWidget *>("davReview");
        auto choice = w->findChild<QComboBox *>("davChoice");
        assert(list->topLevelItemCount() == 3 && choice->currentData() == "pull");
        list->setCurrentItem(list->topLevelItem(1));
        assert(choice->currentData() == "skip");
        button(w, "Enviar altas locales")->click();
        assert(list->topLevelItem(2)->data(2, Qt::UserRole) == "push");
        assert(choice->currentData() == "skip");
        button(w, "Omitir todo")->click();
        list->setCurrentItem(list->topLevelItem(0));
        choice->setCurrentIndex(choice->findData("pull"));
        button(w, "Aplicar cambios")->click();
    });
    auto result = call(
        "dav-review",
        {{"kind", "calendar"},
         {"rows",
          QJsonArray{Obj{{"title", "Evento"}, {"options", QJsonArray{"pull", "skip"}}},
                     Obj{{"title", "Conflicto"}, {"options", QJsonArray{"skip", "pull", "push"}}},
                     Obj{{"title", "Local"}, {"options", QJsonArray{"skip", "push"}}}}}});
    assert((result["actions"].toArray() == QJsonArray{"pull", "skip", "skip"}));
}
