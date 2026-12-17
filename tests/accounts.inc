namespace {
#include "../ui/providers.inc"
}
static void testDiscovery(QWidget *w) {
    using namespace accounts;
    auto config = QByteArray(
        R"(<clientConfig version="1.1"><emailProvider id="example.org"><domain>example.org</domain>
    <incomingServer type="imap"><hostname>imap.example.org</hostname><port>993</port><socketType>SSL</socketType><username>%EMAILADDRESS%</username></incomingServer>
    <outgoingServer type="smtp"><hostname>smtp.example.org</hostname><port>587</port><socketType>STARTTLS</socketType><username>%EMAILADDRESS%</username></outgoingServer></emailProvider></clientConfig>)");
    auto known = preset("gmail.com");
    assert(known.provider == "google");
    assert(parse(config, "example.org").outgoing == "smtp.example.org:587");
    assert(parse(config, "example.net").incoming.isEmpty());
    assert(parse("<!DOCTYPE clientConfig>" + config, "example.org").incoming.isEmpty());
    for (auto replacement :
         QList<QPair<QByteArray, QByteArray>>{{"STARTTLS", "plain"},
                                              {"587", "25"},
                                              {"SSL", "STARTTLS"},
                                              {"%EMAILADDRESS%", "%EMAILLOCALPART%"},
                                              {"imap.example.org", "invalid/host"}}) {
        auto changed = config;
        assert(parse(changed.replace(replacement.first, replacement.second), "example.org")
                   .incoming.isEmpty());
    }
    if (qEnvironmentVariableIsSet("RUSTBIRD_TEST_ISPDB")) {
        auto live = lookup(w, "gmail.com");
        assert(live.incoming == known.incoming);
        assert(live.outgoing == known.outgoing || live.outgoing == "smtp.gmail.com:587");
    }
}
static void testAccounts(QWidget *w) {
    testDiscovery(w);
    for (auto domain :
         QStringList{"gmail.com", "hotmail.es", "yahoo.es", "gmx.de", "zoho.com", "aol.com"}) {
        QTimer::singleShot(0, [domain] {
            auto d = QApplication::activeModalWidget();
            d->findChild<QLineEdit *>("address")->setText("test@" + domain);
            button(d, "Detectar")->click();
            if (domain == "gmail.com" && qEnvironmentVariableIsSet("RUSTBIRD_TEST_SHOTS")) {
                QApplication::processEvents();
                assert(d->grab().save("target/account.png"));
            }
            auto protocol = d->findChild<QComboBox *>("authMode");
            auto pass = d->findChild<QLineEdit *>("password");
            auto secret = d->findChild<QLineEdit *>("secret");
            assert(pass->echoMode() == QLineEdit::Password &&
                   secret->echoMode() == QLineEdit::Password);
            auto remember = d->findChild<QCheckBox *>();
            assert(!remember->isChecked());
            remember->click();
            if (domain == "gmail.com" || domain == "hotmail.es") {
                assert(!pass->isVisible());
                assert(secret->isVisible() == (domain == "gmail.com"));
                assert(protocol->currentData() == (domain == "gmail.com" ? "google" : "microsoft"));
                d->findChild<QLineEdit *>("client")->setText("test-app");
                secret->setText("example-secret");
                button(d, "Abrir navegador")->click();
            } else {
                assert(pass->isVisible());
                pass->setText("dummy");
                auto server = d->findChild<QLineEdit *>("outgoing");
                auto before = server->text();
                server->clear();
                assert(pass->text().isEmpty());
                server->setText(before);
                pass->setText("dummy");
                button(d, "Guardar cuenta")->click();
            }
        });
        auto value = call("settings");
        assert(value["remember"].toBool());
        assert(value["imap"].toString().endsWith(":993"));
        if (domain == "gmail.com")
            assert(value["imap"] == "imap.gmail.com:993" && value["smtp"] == "smtp.gmail.com:465" &&
                   value["client_secret"] == "example-secret");
        else if (domain == "hotmail.es")
            assert(value["smtp"] == "smtp-mail.outlook.com:587" &&
                   value["client_secret"].toString().isEmpty());
        else
            assert(value["password"] == "dummy");
    }
    button(w, "Bandeja unificada")->click();
    assert(event()["cmd"] == "unified");
    QTimer::singleShot(0, [] {
        auto dlg = QApplication::activeModalWidget();
        auto tree = dlg->findChild<QTreeWidget *>("inboxes");
        assert(tree->topLevelItemCount() == 2);
        assert(tree->topLevelItem(0)->font(0).bold());
        tree->setCurrentItem(tree->topLevelItem(1));
        assert(tree->currentItem()->text(2) == "other@example.org");
        button(dlg, "Abrir en su cuenta")->click();
    });
    Obj result = call(
        "unified", {{"rows", QJsonArray{Obj{{"account", "a@example.org"}},
                                        Obj{{"account", "other@example.org"}, {"read", true}}}}});
    assert(result["cmd"] == "open" && result["index"] == 1);
    QTimer::singleShot(0, [] {
        auto dlg = QApplication::activeModalWidget();
        auto move = button(dlg, "Mover en el servidor");
        assert(!move->isEnabled());
        dlg->findChild<QComboBox *>()->setCurrentIndex(2);
        move->click();
    });
    assert(call("server-action",
                {{"operation", "remote-move"},
                 {"count", 2},
                 {"folders", QJsonArray{QJsonArray{"trash-id", "Borrados"}}}})["destination"] ==
           "trash-id");
    QTimer::singleShot(0, [] {
        auto dlg = QApplication::activeModalWidget();
        auto folder = dlg->findChild<QComboBox *>();
        assert(folder->count() == 2 && folder->currentIndex() == 1);
        button(dlg, "Mover a la papelera IMAP")->click();
    });
    assert(call("server-action",
                {{"operation", "remote-trash"},
                 {"count", 2},
                 {"trash", "trash-id"},
                 {"folders", QJsonArray{QJsonArray{"trash-id", "Borrados"}}}})["destination"] ==
           "trash-id");
    QTimer::singleShot(0, [] {
        auto d = QApplication::activeModalWidget();
        if (qEnvironmentVariableIsSet("RUSTBIRD_TEST_SHOTS")) {
            QApplication::processEvents();
            assert(d->grab().save("target/delivery.png"));
        }
        auto alerts = d->findChild<QCheckBox *>("alerts");
        assert(!alerts->isEnabled());
        auto parallel = d->findChild<QCheckBox *>("parallel");
        assert(!parallel->isEnabled());
        d->findChild<QCheckBox *>("idle")->click();
        assert(parallel->isEnabled());
        parallel->click();
        d->findChild<QCheckBox *>("all_folders")->click();
        d->findChild<QCheckBox *>("bidirectional")->click();
        assert(alerts->isEnabled());
        button(d, "Guardar opciones")->click();
    });
    auto delivery = call("delivery", {{"imap", true}, {"remember", true}});
    assert(delivery["parallel"] == true && delivery["all_folders"] == true);
    QTimer::singleShot(0, [] {
        auto dlg = QApplication::activeModalWidget();
        auto tree = dlg->findChild<QTreeWidget *>();
        assert(tree->topLevelItemCount() == 2);
        tree->setCurrentItem(tree->topLevelItem(1));
        button(dlg, "Abrir cuenta")->click();
    });
    assert(call("sync-status", {{"rows", QJsonArray{Obj{{"id", 1}}, Obj{{"id", 5}}}}})["profile"] ==
           5);
    assert(delivery["idle"] == true && delivery["bidirectional"] == true &&
           delivery["minutes"] == 0);
    assert(call("batch-progress", {{"title", "Recibidos"}})["cancelled"] == false);
    auto batch = qobject_cast<QProgressDialog *>(QApplication::activeModalWidget());
    assert(batch);
    batch->cancel();
    assert(call("batch-progress", {{"title", "Recibidos"}})["cancelled"] == true);
    call("batch-progress");
    QTimer::singleShot(0, [] { button(QApplication::activeModalWidget(), "Cerrar")->click(); });
    call("batch-result", {{"lines", QJsonArray{"Recibidos"}}});
    call("schedule", {{"watch", true}, {"profile", 19}});
    auto tick = call("event");
    assert(tick["cmd"] == "tick" && tick["profile"] == 19);
    call("schedule");
    call("keyring", {{"show", true}});
    assert(qobject_cast<QProgressDialog *>(QApplication::activeModalWidget()));
    call("keyring", {{"show", false}});
}
