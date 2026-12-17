// Run native controls and dialogs through the same ABI as the Rust event loop.
#include <QtWidgets>
#include <cassert>
extern "C" const char *rustbird_ui(const char *, const char *);
using Obj = QJsonObject;
static Obj call(const char *cmd, Obj args = {}) {
    return QJsonDocument::fromJson(rustbird_ui(cmd, QJsonDocument(args).toJson())).object();
}
static QPushButton *button(QWidget *w, QString label) {
    for (auto b : w->findChildren<QPushButton *>())
        if (b->text().trimmed() == label)
            return b;
    qFatal("Missing button");
}
static Obj event() {
    return call("event", {{"poll", true}});
}
#include "contacts.inc"
#include "agenda.inc"
#include "rich.inc"
#include "autosave.inc"
#include "rules.inc"
#include "saved.inc"
#include "feeds.inc"
#include "oauth.inc"
#include "accounts.inc"
#include "dav_transport.inc"
#include "dav.inc"
#include "google.inc"
static QPushButton *control(QWidget *w, QString name) {
    for (auto b : w->findChildren<QPushButton *>())
        if (b->accessibleName() == name)
            return b;
    qFatal("Missing control");
}
static void testImapFolders(QWidget *w) {
    auto tree = w->findChild<QTreeWidget *>("folders");
    auto load = button(w, "Cargar carpetas IMAP");
    call("list", {{"key", "inbox"}, {"missingImap", true}});
    assert(!tree->isVisible() && load->isVisible());
    load->click();
    assert(event()["cmd"] == "remote");
    call("list", {{"key", "inbox"},
                  {"folders", QJsonArray{QJsonArray{"local-imap-1", "IMAP/Proyectos/2026"}}}});
    assert(tree->isVisible() && !load->isVisible());
    auto root = tree->topLevelItem(0);
    assert(root->text(0) == "IMAP" && root->isExpanded() && root->child(0)->isExpanded());
    tree->setCurrentItem(root->child(0)->child(0));
    auto selected = event();
    assert(selected["cmd"] == "folder" && selected["key"] == "local-imap-1");
    control(w, "Mostrar u ocultar carpetas (F9)")->click();
    assert(!tree->isVisible());
    for (auto action : control(w, "Menú de Rustbird")->menu()->actions()) {
        if (action->text() == "Carpetas del servidor IMAP…")
            action->trigger();
    }
    assert(tree->isVisible() && event()["cmd"] == "remote");
    call("list", {{"key", "inbox"}});
    assert(!load->isVisible() && !tree->isVisible());
}
static void testReading(QWidget *w) {
    auto split = w->findChild<QSplitter *>();
    assert(split->orientation() == Qt::Horizontal);
    control(w, "Disposición del lector")->click();
    assert(split->orientation() == Qt::Vertical);
    control(w, "Aumentar tamaño (Ctrl++)")->click();
    assert(button(w, "110%"));
    control(w, "Restablecer tamaño (Ctrl+0)")->click();
    assert(button(w, "100%"));
    Obj data{{"key", "inbox"},
             {"rows", QJsonArray{Obj{{"id", 1}}, Obj{{"id", 2}}}},
             {"selected", 1},
             {"folders", QJsonArray{QJsonArray{"local-team", "Trabajo/Equipo"}}}};
    call("list", data);
    auto list = w->findChild<QListWidget *>();
    list->selectAll();
    auto menu = control(w, "Mover a carpeta")->menu();
    menu->actions().last()->trigger();
    auto bulk = event();
    assert(bulk["target"] == "local-team" && bulk["ids"].toArray().size() == 2);
    auto tree = w->findChild<QTreeWidget *>("folders");
    auto team = tree->topLevelItem(0)->child(0);
    auto options = control(w, "Menú de Rustbird")->menu();
    QMenu *folderOptions = nullptr;
    for (auto action : options->actions())
        if (action->text() == "Carpetas")
            folderOptions = action->menu();
    assert(folderOptions && folderOptions->actions().size() == 3);
    folderOptions->actions().last()->trigger();
    assert(!tree->topLevelItem(0)->isExpanded());
    folderOptions->actions().at(1)->trigger();
    assert(tree->topLevelItem(0)->isExpanded());
    folderOptions->actions().first()->trigger();
    assert(event()["cmd"] == "set-startup");
    auto account = w->findChild<QPushButton *>("account");
    auto colors = account->menu()->actions().at(1)->menu();
    assert(colors && colors->title() == "Color de la cuenta");
    colors->actions().at(1)->trigger();
    assert(event()["color"] == "#c23b3b");
    QTimer::singleShot(0, [] {
        auto dlg = qobject_cast<QMessageBox *>(QApplication::activeModalWidget());
        dlg->button(QMessageBox::Cancel)->click();
    });
    assert(call("confirm-read", {{"path", "Trabajo"}})["ok"] == false);
    for (int i = 0; i < 2; ++i) {
        tree->setCurrentItem(team);
        assert(event()["key"] == "local-team");
        data["key"] = "local-team";
        call("list", data);
        data["key"] = "inbox";
        call("list", data);
    }
    QTimer::singleShot(0, [] {
        auto dlg = QApplication::activeModalWidget();
        dlg->findChild<QLineEdit *>()->setText("Trabajo");
        qobject_cast<QDialog *>(dlg)->accept();
    });
    assert(call("new-folder")["name"] == "Trabajo");
    QTimer::singleShot(0, [] {
        auto dlg = qobject_cast<QMessageBox *>(QApplication::activeModalWidget());
        dlg->button(QMessageBox::Cancel)->click();
    });
    assert(!call("flags", {{"push", true}})["confirmed"].toBool());
    auto more = control(w, "Más acciones del mensaje")->menu();
    for (auto action : more->actions()) {
        if (action->text() == "Ver conversación") {
            action->trigger();
            assert(event()["cmd"] == "thread");
        }
        if (action->menu() && action->text() == "Etiquetas") {
            action->menu()->actions().first()->trigger();
            auto tag = event();
            assert(tag["operation"] == "tag" && tag["enabled"].toBool());
        }
    }
}
int main() {
    QFile css("ui/style.qss"), svg("ui/rustbird.svg");
    assert(css.open(QIODevice::ReadOnly) && svg.open(QIODevice::ReadOnly));
    call("init",
         {{"folders", QJsonArray{QJsonArray{"inbox", "Recibidos"}, QJsonArray{"sent", "Enviados"}}},
          {"tags", QJsonArray{"Importante", "Trabajo"}},
          {"style", QString::fromUtf8(css.readAll())},
          {"logo", QString::fromUtf8(svg.readAll())}});
    call("list",
         {{"key", "inbox"}, {"rows", QJsonArray{Obj{{"id", 1}}, Obj{{"id", 2}}}}, {"selected", 1}});
    call("message", {{"name", "Ana"},
                     {"subject", "Bienvenida"},
                     {"body", "<b>Texto plano</b>"},
                     {"files", QJsonArray{"hola.txt"}},
                     {"actions", QJsonArray{"star", "reply"}}});
    event();
    auto w = QApplication::activeWindow();
    assert(w);
    assert(w->findChild<QPlainTextEdit *>()->toPlainText() == "<b>Texto plano</b>");
    w->findChild<QListWidget *>()->setCurrentRow(1);
    assert(event()["id"] == 2);
    button(w, "No leídos")->click();
    assert(event()["unread"] == true);
    button(w, "Enviados")->click();
    assert(event()["key"] == "sent");
    button(w, "Redactar")->click();
    assert(event()["cmd"] == "compose");
    QTimer::singleShot(0, [] {
        auto dlg = QApplication::activeModalWidget();
        assert(dlg);
        dlg->findChild<QTextEdit *>("messageText")->setPlainText("Hola España");
        assert(!button(dlg, "Enviar")->isEnabled());
        button(dlg, "Guardar borrador")->click();
    });
    Obj result = call("compose", {{"to", "uno@example.org"}, {"files", QJsonArray{"uno.bin"}}});
    assert(result["body"] == "Hola España" && result["to"] == "uno@example.org");
    assert(result["paths"].toArray().at(0) == 0 && !result["send"].toBool());
    QTimer::singleShot(0, [] {
        auto dlg = QApplication::activeModalWidget();
        assert(dlg);
        dlg->findChild<QComboBox *>("authMode")->setCurrentIndex(3);
        for (auto field : dlg->findChildren<QLineEdit *>())
            if (field->echoMode() == QLineEdit::Password)
                field->setText("test");
        button(dlg, "Guardar cuenta")->click();
    });
    auto settings = call("settings", {{"email", "uno@example.org"}});
    assert(settings["password"] == "test" && settings["oauth"].toBool());
    testDavTransport();
    testDiscovery();
    testDavDialogs();
    testOAuth();
    testGoogle();
    testAccounts(w);
    testContacts();
    testAgenda();
    testRich();
    testAutosave();
    testRules();
    testSaved();
    testFeeds();
    QTimer::singleShot(
        0, [] { button(QApplication::activeModalWidget(), "Guardar en Salida")->click(); });
    auto later =
        call("compose", {{"to", "uno@example.org"}, {"body", "solo local"}, {"send", true}});
    assert(later["queue"] == true && later["send"] == false);
    QTimer::singleShot(0, [] { button(QApplication::activeModalWidget(), "Cancelar")->click(); });
    assert(call("resolve").isEmpty());
    QTimer::singleShot(
        0, [] { button(QApplication::activeModalWidget(), "Volver a Borradores")->click(); });
    assert(call("resolve")["accepted"] == false);
    testReading(w);
    testImapFolders(w);
    QTimer::singleShot(0, [] {
        auto dlg = QApplication::activeModalWidget();
        auto raw = dlg->findChild<QPlainTextEdit *>();
        assert(raw->isReadOnly() && raw->toPlainText().contains("<b>texto</b>"));
        button(dlg, "Cerrar")->click();
    });
    call("source", {{"source", "Subject: Test\n\n<b>texto</b>"}, {"truncated", true}});
    auto sort = control(w, "Ordenar por")->menu();
    sort->actions().at(1)->trigger();
    assert(event()["order"] == "oldest");
    call("list", {{"key", "sent"}, {"sort", "sender"}});
    assert(sort->actions().at(2)->isChecked());
    QTimer::singleShot(0, [] {
        auto dlg = QApplication::activeModalWidget();
        auto boxes = dlg->findChildren<QComboBox *>();
        assert(boxes.size() == 2);
        for (auto combo : boxes)
            combo->setCurrentIndex(1);
        auto alerts = dlg->findChild<QCheckBox *>("alerts");
        assert(alerts->isEnabled());
        alerts->click();
        button(dlg, "Guardar opciones")->click();
    });
    Obj delivery =
        call("delivery", {{"folders", QJsonArray{QJsonArray{"local-imap-1", "IMAP/Enviados"}}}});
    assert(delivery["minutes"] == 5 && delivery["alerts"] == true &&
           delivery["sent"] == "local-imap-1");
    QTimer::singleShot(0, [] {
        auto dlg = QApplication::activeModalWidget();
        auto pass = dlg->findChild<QLineEdit *>();
        assert(pass->echoMode() == QLineEdit::Password);
        pass->setText("example-password");
        button(dlg, "Volver al mensaje")->click();
    });
    assert(call("auth")["password"] == "example-password");
    w->close();
    assert(event()["cmd"] == "close");
    call("quit");
}
