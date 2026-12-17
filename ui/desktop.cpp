// Qt Widgets adapter. Rust owns all mail state, storage, commands and network
// I/O. Calls are synchronous on the main thread. Events cross the ABI as UTF-8
// JSON.
#include <QtWidgets>

namespace {
using Obj = QJsonObject;
using Array = QJsonArray;
QString str(const Obj &o, const char *key) {
    return o.value(key).toString();
}
QLabel *label(QString text = {}, QString name = {}) {
    auto l = new QLabel(text);
    l->setTextFormat(Qt::PlainText);
    l->setObjectName(name);
    return l;
}
QFrame *line() {
    auto l = new QFrame;
    l->setObjectName("line");
    l->setFixedHeight(1);
    return l;
}
template <class T> T *boxLayout(QWidget *w, int x = 0, int y = 0, int gap = 0) {
    auto l = new T(w);
    l->setContentsMargins(x, y, x, y);
    l->setSpacing(gap);
    return l;
}
using Row = QHBoxLayout;
using Col = QVBoxLayout;

QIcon icon(QString id, QString color = "#51627e") {
    static const QHash<QString, QString> paths{
        {"inbox", "M3 13 6 4h12l3 9v6H3z M3 13h5l2 3h4l2-3h5"},
        {"star", "M12 2l3 6.4 7 1-5 5 .9 7L12 18l-6 3.4 1-7-5-5 7-1z"},
        {"all", "M3 5h18v14H3z M3 6l9 7 9-7"},
        {"sent", "M2 10 22 3l-7 18-4-7z M11 14 22 3"},
        {"drafts", "M5 3h9l5 5v13H5z M14 3v6h5 M9 13h6 M9 17h4"},
        {"write", "M14 5H4v15h15V10 M9 15l1-4 9-9 3 3-9 9z"},
        {"archive", "M3 4h18v5H3z M5 9v11h14V9 M10 13h4"},
        {"trash", "M3 6h18 M9 6V3h6v3 M6 6l1 15h10l1-15 M10 10v7 M14 10v7"},
        {"import", "M4 15v5h16v-5 M12 3v12 M7 10l5 5 5-5"},
        {"user", "M12 3a4 4 0 1 0 .1 0 M4 21c0-10 16-10 16 0"},
        {"sync", "M21 5v6h-6 M3 19v-6h6 M4 8a9 9 0 0 1 17 3 M20 16a9 9 0 0 1-17-3"},
        {"search", "M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0 M15 15l6 6"},
        {"clip", "M21 11 12 20A6 6 0 0 1 3.5 11.5L12 3A4 4 0 0 1 18 9L9 18A2 2 0 "
                 "0 1 6 15L14 7"},
        {"reply", "M10 5 3 12l7 7v-5q8-1 11 5-1-10-11-10z"},
        {"forward", "M14 5l7 7-7 7v-5q-8-1-11 5 1-10 11-10z"},
        {"prev", "M15 5l-7 7 7 7"},
        {"next", "M9 5l7 7-7 7"},
        {"older", "M3 4v6h6 M3 10a9 9 0 1 1 1 7 M12 7v6l4 2"},
        {"restore", "M4 6v6h6 M4 12C8 3 20 4 20 13a7 7 0 0 1-7 7"}};
    static QHash<QString, QIcon> cache;
    auto key = id + color;
    if (!cache.contains(key)) {
        QString svg = QString("<svg xmlns='http://www.w3.org/2000/svg' width='48' "
                              "height='48' viewBox='0 0 24 24'><path d='%1' stroke='%2' "
                              "fill='%3' stroke-width='1.8' stroke-linejoin='round' "
                              "stroke-linecap='round'/></svg>")
                          .arg(paths.value(id), color, color == "#edaa30" ? color : "none");
        QPixmap p;
        p.loadFromData(svg.toUtf8(), "SVG");
        cache.insert(key, QIcon(p));
    }
    return cache.value(key);
}
QPushButton *button(QString text, QString glyph = {}, QString style = {}, QString tip = {}) {
    auto b = new QPushButton(text);
    b->setCursor(Qt::PointingHandCursor);
    b->setAutoDefault(false);
    b->setObjectName(style);
    if (!tip.isEmpty()) {
        b->setToolTip(tip);
        b->setAccessibleName(tip);
    }
    if (!glyph.isEmpty()) {
        auto color = style == "nav"       ? "#c2d1ed"
                     : style == "compose" ? "#142741"
                     : style == "primary" ? "#ffffff"
                                          : "#51627e";
        b->setIcon(icon(glyph, color));
        b->setIconSize(QSize(18, 18));
    }
    return b;
}
class MessageList : public QStyledItemDelegate {
  public:
    using QStyledItemDelegate::QStyledItemDelegate;
    QSize sizeHint(const QStyleOptionViewItem &, const QModelIndex &) const override {
        return {240, 89};
    }
    void paint(QPainter *p, const QStyleOptionViewItem &opt,
               const QModelIndex &idx) const override {
        p->save();
        auto m = idx.data(Qt::UserRole).toJsonObject();
        bool unread = !m["read"].toBool(), selected = opt.state & QStyle::State_Selected;
        p->translate(opt.rect.topLeft());
        int w = opt.rect.width();
        p->fillRect(0, 0, w, 89,
                    QColor(selected                              ? "#edf1ff"
                           : opt.state & QStyle::State_MouseOver ? "#f7f9fd"
                                                                 : "#ffffff"));
        if (selected)
            p->fillRect(0, 0, 3, 89, QColor("#5367e6"));
        p->fillRect(21, 88, w - 40, 1, QColor("#e9edf4"));
        auto text = [&](QString value, int left, int top, int width, int size, bool bold,
                        QString color) {
            auto f = opt.font;
            f.setPixelSize(size);
            f.setBold(bold);
            p->setFont(f);
            p->setPen(QColor(color));
            p->drawText(QRect(left, top, width, 20), Qt::AlignVCenter | Qt::AlignLeft,
                        QFontMetrics(f).elidedText(value, Qt::ElideRight, width));
        };
        if (unread) {
            p->setRenderHint(QPainter::Antialiasing);
            p->setPen(Qt::NoPen);
            p->setBrush(QColor("#5167ec"));
            p->drawEllipse(QRect(11, 17, 7, 7));
        }
        text(str(m, "name"), 26, 10, w - 118, 15, unread, "#192540");
        text(str(m, "date"), w - 76, 10, 70, 12, false, "#647591");
        text(str(m, "subject"), 26, 33, w - 75, 14, unread, "#263650");
        text(str(m, "preview"), 26, 56, w - 72, 13, false, "#718099");
        if (m["star"].toBool())
            icon("star", "#edaa30").paint(p, w - 36, 34, 16, 16);
        if (m["file"].toBool())
            icon("clip").paint(p, w - 36, 56, 15, 15);
        p->restore();
    }
};

class Composer : public QDialog {
  public:
    using QDialog::QDialog;
    bool modified = false;
    void reject() override {
        if (modified) {
            auto choice = QMessageBox::question(
                this, "Redactar", "¿Guardar los cambios en Borradores?",
                QMessageBox::Save | QMessageBox::Discard | QMessageBox::Cancel, QMessageBox::Save);
            if (choice == QMessageBox::Cancel)
                return;
            if (choice == QMessageBox::Save) {
                accept();
                return;
            }
        }
        QDialog::reject();
    }
};

class Window : public QWidget {
    QQueue<Obj> events;
    QLabel *account = label({}, "account"), *title = label({}, "title"), *page = label({}, "muted");
    QLabel *subject = label({}, "subject"), *name = label({}, "name"), *date = label({}, "muted");
    QLabel *address = label({}, "muted"), *avatar = label({}, "avatar"),
           *notice = label({}, "notice");
    QLabel *hint = label({}, "empty"), *emptyTitle = label({}, "title");
    QHash<QString, QPushButton *> menu, tools;
    QLineEdit *search = new QLineEdit;
    QListWidget *list = new QListWidget;
    QPushButton *unread = button("No leídos", {}, "chip"),
                *attached = button("Adjuntos", "clip", "chip");
    QPushButton *prev = button({}, "prev", {}, "Página anterior"),
                *next = button({}, "next", {}, "Página siguiente");
    QPushButton *link = button("Configurar cuenta", "user", "primary");
    QPushButton *open = button("Importar correo", "import", "chip");
    QStackedWidget *view = new QStackedWidget;
    QPlainTextEdit *body = new QPlainTextEdit;
    QComboBox *files = new QComboBox;
    QWidget *downloads = new QWidget;
    QTimer debounce;
    void notify(QString cmd) { events.enqueue({{"cmd", cmd}}); }
    void watch(QPushButton *b, QString cmd) {
        connect(b, &QPushButton::clicked, this, [this, cmd] { notify(cmd); });
    }
    void closeEvent(QCloseEvent *e) override {
        e->ignore();
        notify("close");
    }
    void filter() {
        debounce.stop();
        events.enqueue({{"cmd", "filter"},
                        {"q", search->text()},
                        {"unread", unread->isChecked()},
                        {"file", attached->isChecked()}});
    }
    QWidget *sidebar(const QPixmap &logo, const Array &folders) {
        auto side = new QWidget;
        side->setObjectName("side");
        side->setFixedWidth(213);
        auto col = boxLayout<Col>(side, 15, 22, 5);
        auto brand = boxLayout<Row>(nullptr, 6, 0, 8);
        auto image = label();
        image->setPixmap(logo.scaled(39, 39, Qt::KeepAspectRatio, Qt::SmoothTransformation));
        brand->addWidget(image);
        brand->addWidget(label("Rustbird", "brand"), 1);
        col->addLayout(brand);
        col->addSpacing(18);
        auto compose = button("  Redactar", "write", "compose", "Nuevo mensaje (Ctrl+N)");
        watch(compose, "compose");
        col->addWidget(compose);
        col->addSpacing(22);
        col->addWidget(label("   BUZONES", "section"));
        col->addSpacing(4);
        for (auto item : folders) {
            auto pair = item.toArray();
            auto id = pair[0].toString();
            auto b = button("  " + pair[1].toString(), id == "starred" ? "star" : id, "nav");
            b->setCheckable(true);
            menu[id] = b;
            col->addWidget(b);
            connect(b, &QPushButton::clicked, this, [this, id] {
                debounce.stop();
                search->clear();
                unread->setChecked(false);
                attached->setChecked(false);
                events.enqueue({{"cmd", "folder"}, {"key", id}});
            });
        }
        col->addStretch();
        auto import =
            button("  Importar correo", "import", "nav", "Abrir archivo EML o mbox (Ctrl+O)");
        watch(import, "import");
        col->addWidget(import);
        auto settings = button("  Mi cuenta", "user", "nav");
        watch(settings, "settings");
        col->addWidget(settings);
        account->setContentsMargins(14, 0, 0, 0);
        account->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
        col->addWidget(account);
        return side;
    }
    QWidget *inbox() {
        auto root = new QWidget;
        root->setObjectName("panel");
        root->setMinimumWidth(290);
        auto col = boxLayout<Col>(root);
        auto head = boxLayout<Col>(nullptr, 18, 16, 10);
        auto row = boxLayout<Row>(nullptr);
        row->addWidget(title, 1);
        auto older = button({}, "older", {}, "Descargar anteriores");
        auto sync = button({}, "sync", {}, "Recibir correo (F5)");
        watch(older, "older");
        watch(sync, "sync");
        row->addWidget(older);
        row->addWidget(sync);
        head->addLayout(row);
        search->setPlaceholderText("Buscar en este buzón");
        search->setToolTip("Ctrl+F · Prueba de:ana asunto:viaje -hotel");
        search->setClearButtonEnabled(true);
        search->addAction(icon("search"), QLineEdit::LeadingPosition);
        head->addWidget(search);
        debounce.setSingleShot(true);
        connect(search, &QLineEdit::textEdited, this, [this] { debounce.start(180); });
        connect(&debounce, &QTimer::timeout, this, [this] { filter(); });
        connect(search, &QLineEdit::returnPressed, this, [this] { filter(); });
        auto chips = boxLayout<Row>(nullptr, 0, 0, 8);
        for (auto b : {unread, attached}) {
            b->setCheckable(true);
            chips->addWidget(b);
            connect(b, &QPushButton::clicked, this, [this] { filter(); });
        }
        chips->addStretch();
        head->addLayout(chips);
        col->addLayout(head);
        col->addWidget(line());
        list->setItemDelegate(new MessageList(list));
        list->setUniformItemSizes(true);
        list->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
        list->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
        list->setMouseTracking(true);
        list->setCursor(Qt::PointingHandCursor);
        list->setAccessibleName("Mensajes");
        auto select = [this](QListWidgetItem *item) {
            if (item)
                events.enqueue(
                    {{"cmd", "select"}, {"id", item->data(Qt::UserRole).toJsonObject()["id"]}});
        };
        connect(list, &QListWidget::itemClicked, this, select);
        connect(list, &QListWidget::currentItemChanged, this,
                [this, select](QListWidgetItem *item) {
                    if (!QApplication::mouseButtons())
                        select(item);
                });
        col->addWidget(list, 1);
        col->addWidget(line());
        auto pages = boxLayout<Row>(nullptr, 14, 5, 4);
        pages->addWidget(page, 1);
        pages->addWidget(prev);
        pages->addWidget(next);
        watch(prev, "prev");
        watch(next, "next");
        col->addLayout(pages);
        return root;
    }
    QWidget *reader() {
        auto root = new QWidget;
        root->setMinimumWidth(440);
        auto col = boxLayout<Col>(root);
        auto actions = boxLayout<Row>(nullptr, 13, 12, 2);
        auto tool = [&](QString cmd, QString title, QString glyph, QString text = {}) {
            auto b = button(text, glyph, {}, title);
            actions->addWidget(b);
            tools[cmd] = b;
            watch(b, cmd);
        };
        tool("reply", "Responder (Ctrl+R)", "reply", " Responder");
        tool("forward", "Reenviar", "forward");
        tool("edit", "Editar borrador", "write", " Editar");
        actions->addStretch();
        tool("star", "Destacar", "star");
        tool("toggle", "Marcar como no leído", "all");
        tool("archive", "Archivar", "archive");
        tool("restore", "Restaurar", "restore");
        tool("trash", "Mover a papelera", "trash");
        tool("export", "Guardar como EML", "import");
        col->addLayout(actions);
        col->addWidget(line());
        auto content = boxLayout<Col>(nullptr, 30, 26, 12);
        subject->setWordWrap(true);
        subject->setTextInteractionFlags(Qt::TextSelectableByMouse);
        subject->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
        subject->setMaximumHeight(98);
        content->addWidget(subject);
        auto meta = boxLayout<Row>(nullptr, 0, 6, 12);
        avatar->setAlignment(Qt::AlignCenter);
        avatar->setFixedSize(42, 42);
        meta->addWidget(avatar);
        auto sender = boxLayout<Col>(nullptr, 0, 0, 4);
        for (auto l : {name, address}) {
            l->setTextInteractionFlags(Qt::TextSelectableByMouse);
            l->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
            sender->addWidget(l);
        }
        meta->addLayout(sender, 1);
        meta->addWidget(date, 0, Qt::AlignTop);
        content->addLayout(meta);
        auto attachments = boxLayout<Row>(downloads, 0, 0, 8);
        files->setMinimumHeight(37);
        files->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
        attachments->addWidget(files, 1);
        auto save = button("Guardar", "import", "file");
        connect(save, &QPushButton::clicked, this, [this] {
            events.enqueue({{"cmd", "download"}, {"index", files->currentIndex()}});
        });
        attachments->addWidget(save);
        content->addWidget(downloads);
        content->addSpacing(2);
        content->addWidget(line());
        content->addSpacing(4);
        body->setObjectName("body");
        body->setReadOnly(true);
        body->setAccessibleName("Cuerpo del mensaje");
        body->setWordWrapMode(QTextOption::WrapAtWordBoundaryOrAnywhere);
        content->addWidget(body, 1);
        col->addLayout(content, 1);
        return root;
    }
    QWidget *empty(const QPixmap &logo) {
        auto root = new QWidget;
        auto col = boxLayout<Col>(root, 30, 20, 16);
        col->addStretch();
        auto image = label();
        image->setPixmap(logo);
        col->addWidget(image, 0, Qt::AlignCenter);
        col->addWidget(emptyTitle, 0, Qt::AlignCenter);
        hint->setWordWrap(true);
        hint->setAlignment(Qt::AlignCenter);
        hint->setFixedWidth(350);
        hint->setMinimumHeight(64);
        col->addWidget(hint, 0, Qt::AlignCenter);
        watch(link, "settings");
        watch(open, "import");
        col->addWidget(link, 0, Qt::AlignCenter);
        col->addWidget(open, 0, Qt::AlignCenter);
        col->addStretch();
        return root;
    }

  public:
    explicit Window(const Obj &init) {
        setWindowTitle("Rustbird");
        setObjectName("window");
        QPixmap logo;
        logo.loadFromData(str(init, "logo").toUtf8(), "SVG");
        setWindowIcon(QIcon(logo));
        auto row = boxLayout<Row>(this);
        row->addWidget(sidebar(logo, init["folders"].toArray()));
        auto pane = boxLayout<Col>(nullptr);
        auto split = new QSplitter;
        split->addWidget(inbox());
        view->addWidget(empty(logo));
        view->addWidget(reader());
        split->addWidget(view);
        split->setHandleWidth(1);
        split->setChildrenCollapsible(false);
        split->setSizes({355, 672});
        split->setStretchFactor(1, 1);
        pane->addWidget(split, 1);
        pane->addWidget(notice);
        notice->hide();
        row->addLayout(pane, 1);
        resize(1240, 780);
        connect(new QShortcut(QKeySequence::Find, this), &QShortcut::activated, this, [this] {
            search->setFocus();
            search->selectAll();
        });
        for (auto key : {"Ctrl+N", "Ctrl+O", "Ctrl+R", "F5"}) {
            auto sc = new QShortcut(QKeySequence(key), this);
            auto cmd = QHash<QString, QString>{{"Ctrl+N", "compose"},
                                               {"Ctrl+O", "import"},
                                               {"Ctrl+R", "reply"},
                                               {"F5", "sync"}}
                           .value(key);
            connect(sc, &QShortcut::activated, this, [this, cmd] { notify(cmd); });
        }
    }
    void render(const Obj &o) {
        QString key = str(o, "key");
        auto caption = str(o, "account");
        account->setText(QFontMetrics(account->font()).elidedText(caption, Qt::ElideMiddle, 163));
        title->setText(str(o, "title"));
        for (auto i = menu.begin(); i != menu.end(); ++i)
            i.value()->setChecked(i.key() == key);
        menu["inbox"]->setText("  Recibidos    " + str(o, "count"));
        page->setText(str(o, "page"));
        prev->setEnabled(o["prev"].toBool());
        next->setEnabled(o["next"].toBool());
        const QSignalBlocker block(list);
        int scroll = list->verticalScrollBar()->value();
        list->clear();
        for (auto v : o["rows"].toArray()) {
            auto m = v.toObject();
            auto item = new QListWidgetItem(list);
            item->setData(Qt::UserRole, m);
            item->setData(Qt::AccessibleTextRole, str(m, "name") + " " + str(m, "subject"));
            if (m["id"] == o["selected"])
                list->setCurrentItem(item);
        }
        if (o["keep"].toBool())
            list->verticalScrollBar()->setValue(scroll);
        else
            list->scrollToTop();
        if (list->count() == 0) {
            view->setCurrentIndex(0);
            emptyTitle->setText(str(o, "empty"));
            hint->setText(str(o, "hint"));
            link->setVisible(o["setup"].toBool());
            open->setVisible(o["import"].toBool());
        }
    }
    void message(const Obj &m) {
        view->setCurrentIndex(1);
        subject->setText(str(m, "subject"));
        subject->setToolTip(str(m, "subject").toHtmlEscaped());
        name->setText(str(m, "name"));
        date->setText(str(m, "date"));
        avatar->setText(str(m, "initials"));
        address->setText(str(m, "address"));
        address->setToolTip(str(m, "address").toHtmlEscaped());
        body->setPlainText(str(m, "body"));
        body->verticalScrollBar()->setValue(0);
        files->clear();
        for (auto file : m["files"].toArray())
            files->addItem(icon("clip"), file.toString());
        downloads->setVisible(files->count() > 0);
        auto actions = m["actions"].toArray();
        for (auto i = tools.begin(); i != tools.end(); ++i)
            i.value()->setVisible(actions.contains(i.key()));
        bool star = m["star"].toBool();
        tools["star"]->setIcon(icon("star", star ? "#edaa30" : "#51627e"));
        tools["star"]->setToolTip(star ? "Quitar destacado" : "Destacar");
        tools["toggle"]->setToolTip(m["read"].toBool() ? "Marcar como no leído"
                                                       : "Marcar como leído");
    }
    Obj eventLoop(bool poll) {
        if (!isVisible())
            show();
        while (events.isEmpty()) {
            if (poll) {
                QEventLoop loop;
                QTimer::singleShot(75, &loop, &QEventLoop::quit);
                loop.exec();
                if (events.isEmpty())
                    return {{"cmd", "poll"}};
            } else
                QApplication::processEvents(QEventLoop::WaitForMoreEvents);
        }
        return events.dequeue();
    }
    void status(QString s) {
        notice->setText(s);
        notice->setVisible(!s.isEmpty());
    }
    Obj settings(const Obj &o) {
        QDialog dialog(this);
        dialog.setWindowTitle("Mi cuenta");
        dialog.setMinimumWidth(460);
        auto col = boxLayout<Col>(&dialog, 26, 24, 14);
        col->addWidget(label("Cuenta de correo", "title"));
        auto form = new QFormLayout;
        form->setSpacing(10);
        QLineEdit email(str(o, "email")), imap(str(o, "imap")), smtp(str(o, "smtp")), pass;
        email.setPlaceholderText("nombre@ejemplo.es");
        imap.setPlaceholderText("imap.ejemplo.es");
        smtp.setPlaceholderText("smtp.ejemplo.es");
        pass.setEchoMode(QLineEdit::Password);
        pass.setPlaceholderText("Solo para esta sesión");
        form->addRow("Correo", &email);
        form->addRow("IMAP · 993", &imap);
        form->addRow("SMTP · 465", &smtp);
        form->addRow("Contraseña", &pass);
        col->addLayout(form);
        col->addWidget(label("TLS implícito · Usa una contraseña de "
                             "aplicación.\nEl usuario es tu dirección de correo.",
                             "muted"));
        auto ok = button("Guardar cuenta", {}, "primary");
        col->addWidget(ok);
        connect(ok, &QPushButton::clicked, &dialog, &QDialog::accept);
        if (!dialog.exec())
            return {};
        return {{"email", email.text().trimmed()},
                {"imap", imap.text().trimmed()},
                {"smtp", smtp.text().trimmed()},
                {"password", pass.text()}};
    }
    Obj compose(const Obj &o) {
        Composer dialog(this);
        dialog.setWindowTitle("Redactar · Rustbird");
        dialog.resize(720, 580);
        auto col = boxLayout<Col>(&dialog, 24, 22, 12);
        col->addWidget(label("Redactar", "title"));
        col->addWidget(label("De   " + str(o, "email"), "muted"));
        QLineEdit to(str(o, "to")), topic(str(o, "subject"));
        to.setPlaceholderText("Para · separa las direcciones con comas");
        topic.setPlaceholderText("Asunto");
        to.setMaxLength(4000);
        topic.setMaxLength(998);
        QLineEdit cc(str(o, "cc")), bcc(str(o, "bcc"));
        cc.setPlaceholderText("Cc");
        bcc.setPlaceholderText("Cco · copia oculta");
        cc.setMaxLength(4000);
        bcc.setMaxLength(4000);
        auto copies = boxLayout<Row>(nullptr, 0, 0, 10);
        copies->addWidget(&cc);
        copies->addWidget(&bcc);
        col->addWidget(&to);
        col->addLayout(copies);
        col->addWidget(&topic);
        QPlainTextEdit text;
        text.setPlainText(str(o, "body"));
        text.setPlaceholderText("Escribe tu mensaje…");
        col->addWidget(&text, 1);
        QListWidget attachments;
        attachments.setMaximumHeight(88);
        auto add = [&](QString name, QJsonValue value) {
            auto it = new QListWidgetItem(icon("clip"), name, &attachments);
            it->setData(Qt::UserRole, value.toVariant());
            attachments.setVisible(true);
        };
        for (auto file : o["files"].toArray())
            add(file.toString(), attachments.count());
        attachments.setVisible(attachments.count() > 0);
        col->addWidget(&attachments);
        auto row = boxLayout<Row>(nullptr, 0, 0, 8);
        auto attach = button("Adjuntar", "clip", "chip"),
             remove = button({}, "trash", {}, "Quitar adjunto");
        row->addWidget(attach);
        row->addWidget(remove);
        row->addStretch();
        connect(attach, &QPushButton::clicked, &dialog, [&] {
            for (auto path : QFileDialog::getOpenFileNames(&dialog, "Adjuntar archivos"))
                add(QFileInfo(path).fileName(), path);
        });
        connect(remove, &QPushButton::clicked, &dialog, [&] {
            delete attachments.takeItem(attachments.currentRow());
            attachments.setVisible(attachments.count() > 0);
        });
        auto draft = button("Guardar borrador", {}, "chip"),
             send = button("Enviar", "sent", "primary");
        send->setEnabled(o["send"].toBool());
        send->setAutoDefault(false);
        connect(draft, &QPushButton::clicked, &dialog, &QDialog::accept);
        connect(send, &QPushButton::clicked, &dialog, [&] {
            QMessageBox box(QMessageBox::Question, "Confirmar envío", "",
                            QMessageBox::Yes | QMessageBox::Cancel, &dialog);
            box.setTextFormat(Qt::PlainText);
            box.setText("¿Enviar este correo?\n\nPara   " + to.text() + "\nCc   " + cc.text() +
                        "\nCco   " + bcc.text());
            box.setDefaultButton(QMessageBox::Cancel);
            if (box.exec() == QMessageBox::Yes)
                dialog.done(2);
        });
        row->addWidget(draft);
        row->addWidget(send);
        col->addLayout(row);
        auto dirty = [&dialog] { dialog.modified = true; };
        for (auto field : {&to, &cc, &bcc, &topic})
            connect(field, &QLineEdit::textEdited, &dialog, dirty);
        connect(&text, &QPlainTextEdit::textChanged, &dialog, dirty);
        connect(attachments.model(), &QAbstractItemModel::rowsInserted, &dialog, dirty);
        connect(attachments.model(), &QAbstractItemModel::rowsRemoved, &dialog, dirty);
        if (!to.text().isEmpty())
            text.setFocus();
        int result = dialog.exec();
        if (!result)
            return {};
        Array paths;
        for (int i = 0; i < attachments.count(); i++)
            paths.append(QJsonValue::fromVariant(attachments.item(i)->data(Qt::UserRole)));
        return {{"to", to.text().trimmed()},
                {"cc", cc.text().trimmed()},
                {"bcc", bcc.text().trimmed()},
                {"subject", topic.text()},
                {"body", text.toPlainText()},
                {"send", result == 2},
                {"paths", paths}};
    }
};
} // namespace

extern "C" const char *rustbird_ui(const char *command, const char *input) {
    static int argc = 1;
    static char name[] = "rustbird";
    static char *argv[] = {name, nullptr};
    static QApplication app(argc, argv);
    static std::unique_ptr<Window> win;
    static QByteArray output;
    const auto o = QJsonDocument::fromJson(input).object();
    const QByteArray cmd(command);
    Obj answer;
    if (cmd == "init") {
        app.setStyle("Fusion");
        app.setStyleSheet(str(o, "style"));
        app.setQuitOnLastWindowClosed(false);
        win = std::make_unique<Window>(o);
    } else if (cmd == "list")
        win->render(o);
    else if (cmd == "message")
        win->message(o);
    else if (cmd == "event")
        answer = win->eventLoop(o["poll"].toBool());
    else if (cmd == "status")
        win->status(str(o, "text"));
    else if (cmd == "settings")
        answer = win->settings(o);
    else if (cmd == "compose")
        answer = win->compose(o);
    else if (cmd == "import")
        answer["path"] = QFileDialog::getOpenFileName(win.get(), "Importar EML o mbox");
    else if (cmd == "save")
        answer["path"] = QFileDialog::getSaveFileName(win.get(), "Guardar archivo", str(o, "name"));
    else if (cmd == "error") {
        QMessageBox box(QMessageBox::Warning, "Rustbird", "", QMessageBox::Ok, win.get());
        box.setTextFormat(Qt::PlainText);
        box.setText(str(o, "text"));
        box.exec();
    } else if (cmd == "snapshot") {
        win->show();
        app.processEvents();
        app.processEvents();
        answer["ok"] = win->grab().save(str(o, "path"), "PNG");
    } else if (cmd == "quit")
        win.reset();
    output = QJsonDocument(answer).toJson(QJsonDocument::Compact);
    return output.constData();
}
