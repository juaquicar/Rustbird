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
int main() {
    QFile css("ui/style.qss"), svg("ui/rustbird.svg");
    assert(css.open(QIODevice::ReadOnly) && svg.open(QIODevice::ReadOnly));
    call("init",
         {{"folders", QJsonArray{QJsonArray{"inbox", "Recibidos"}, QJsonArray{"sent", "Enviados"}}},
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
        dlg->findChild<QPlainTextEdit *>()->setPlainText("Hola España");
        assert(!button(dlg, "Enviar")->isEnabled());
        button(dlg, "Guardar borrador")->click();
    });
    Obj result = call("compose", {{"to", "uno@example.org"}, {"files", QJsonArray{"uno.bin"}}});
    assert(result["body"] == "Hola España" && result["to"] == "uno@example.org");
    assert(result["paths"].toArray().at(0) == 0 && !result["send"].toBool());
    QTimer::singleShot(0, [] {
        auto dlg = QApplication::activeModalWidget();
        assert(dlg);
        for (auto field : dlg->findChildren<QLineEdit *>())
            if (field->echoMode() == QLineEdit::Password)
                field->setText("test");
        button(dlg, "Guardar cuenta")->click();
    });
    assert(call("settings", {{"email", "uno@example.org"}})["password"] == "test");
    w->close();
    assert(event()["cmd"] == "close");
    call("quit");
}
