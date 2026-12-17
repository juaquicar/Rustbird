// Qt Widgets adapter. Rust owns all mail state, storage, commands and network
// I/O. Calls are synchronous on the main thread. Events cross the ABI as UTF-8
// JSON.
#include <QtWidgets>
#include <QtPrintSupport>
#include <QtDBus>
#include <QtNetwork>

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
        {"folder", "M3 5h7l2 3h9v12H3z M3 10h18"},
        {"sort", "M4 5h11 M4 10h8 M4 15h5 M18 6v14m-4-4 4 4 4-4"},
        {"settings", "M10 3h4l1 3 3-1 2 3-2 3 3 2-1 4-4 0-1 4H9l-1-4-4 0-1-4 3-2-2-3 2-3 3 1z M15 "
                     "12a3 3 0 1 1-6 0 3 3 0 1 1 6 0"},
        {"book", "M5 3h15v18H5z M3 7h4 M3 12h4 M3 17h4 M12 7a2 2 0 1 1 .1 4 2 2 0 1 1-.1-4 M9 "
                 "17c0-5 8-5 8 0"},
        {"feeds", "M5 18a1 1 0 1 1 0 1 M4 11a9 9 0 0 1 9 9 M4 4a16 16 0 0 1 16 16"},
        {"calendar",
         "M3 5h18v16H3z M3 10h18 M8 3v4 M16 3v4 M8 14h1 M12 14h1 M16 14h1 M8 17h1 M12 17h1"},
        {"tasks", "M3 6l2 2 4-5 M12 6h9 M3 13l2 2 4-5 M12 13h9 M4 20h4 M12 20h9"},
        {"layout", "M3 4h18v16H3z M9 4v16 M9 11h12"},
        {"folders", "M3 4h18v16H3z M10 4v16 M6 8h1 M6 12h1 M6 16h1"},
        {"menu", "M3 6h18 M3 12h18 M3 18h18"},
        {"filter", "M3 5h18 M6 12h12 M9 19h6"},
        {"plus", "M5 12h14 M12 5v14"},
        {"minus", "M5 12h14"},
        {"inbox", "M3 13 6 4h12l3 9v6H3z M3 13h5l2 3h4l2-3h5"},
        {"star", "M12 2l3 6.4 7 1-5 5 .9 7L12 18l-6 3.4 1-7-5-5 7-1z"},
        {"all", "M3 5h18v14H3z M3 6l9 7 9-7"},
        {"sent", "M2 10 22 3l-7 18-4-7z M11 14 22 3"},
        {"outbox", "M3 14v6h18v-6 M12 16V4 M6 10l6-6 6 6"},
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
        auto color = style == "nav"       ? "#526d90"
                     : style == "compose" ? "#ffffff"
                     : style == "primary" ? "#ffffff"
                                          : "#51627e";
        b->setIcon(icon(glyph, color));
        b->setIconSize(QSize(18, 18));
    }
    return b;
}
#include "contacts.inc"
#include "agenda.inc"
#include "rich.inc"
#include "feeds.inc"
#include "rules.inc"
#include "preferences.inc"
#include "dav_transport.inc"
#include "dav.inc"
#include "oauth.inc"
#include "google.inc"
#include "accounts.inc"
#include "mailbox.inc"
#include "saved.inc"

const QStringList tagColors = {"#c23b3b", "#cb6407", "#208257", "#1966d5", "#8a51c1"};
QIcon tagIcon(int pos) {
    QPixmap pixmap(14, 14);
    pixmap.fill(Qt::transparent);
    QPainter p(&pixmap);
    p.setRenderHint(QPainter::Antialiasing);
    p.setBrush(QColor(tagColors.value(pos)));
    p.setPen(Qt::NoPen);
    p.drawEllipse(1, 1, 12, 12);
    return QIcon(pixmap);
}
void printMessage(QWidget *parent, const Obj &o) {
    QPrinter printer(QPrinter::HighResolution);
    QPrintDialog dialog(&printer, parent);
    dialog.setWindowTitle("Imprimir mensaje");
    if (dialog.exec() != QDialog::Accepted)
        return;
    QTextDocument document;
    document.setPlainText(str(o, "text"));
    document.print(&printer);
}

class MessageList : public QStyledItemDelegate {
  public:
    using QStyledItemDelegate::QStyledItemDelegate;
    bool classic = false;
    int percent = 100;
    int px(int size) const { return qRound(size * percent / 100.0); }
    QSize sizeHint(const QStyleOptionViewItem &, const QModelIndex &) const override {
        return {260, px(classic ? 39 : 92)};
    }
    void paint(QPainter *p, const QStyleOptionViewItem &opt,
               const QModelIndex &idx) const override {
        p->save();
        p->translate(opt.rect.topLeft());
        auto m = idx.data(Qt::UserRole).toJsonObject();
        if (m["uncertain"].toBool())
            m["subject"] = "Envío sin confirmar · " + str(m, "subject");
        bool unread = !m["read"].toBool(), selected = opt.state & QStyle::State_Selected;
        int w = opt.rect.width(), h = opt.rect.height();
        p->fillRect(0, 0, w, h,
                    QColor(selected                              ? "#e1efff"
                           : opt.state & QStyle::State_MouseOver ? "#f1f6fc"
                                                                 : "#ffffff"));
        if (selected)
            p->fillRect(0, 0, 3, h, QColor("#1970e5"));
        p->fillRect(16, h - 1, w - 30, 1, QColor("#e7edf5"));
        auto text = [&](QString key, int left, int top, int width, int size, bool bold,
                        QString ink) {
            auto f = opt.font;
            f.setPixelSize(px(size));
            f.setBold(bold);
            p->setFont(f);
            p->setPen(QColor(ink));
            p->drawText(QRect(left, px(top), width, px(23)), Qt::AlignVCenter | Qt::AlignLeft,
                        QFontMetrics(f).elidedText(m.value(key).toString(), Qt::ElideRight, width));
        };
        if (unread) {
            p->setRenderHint(QPainter::Antialiasing);
            p->setPen(Qt::NoPen);
            p->setBrush(QColor("#2575e6"));
            p->drawEllipse(QRect(10, px(classic ? 16 : 19), px(7), px(7)));
        }
        int y = classic ? 3 : 40;
        for (int i = 0; i < tagColors.size(); ++i)
            if (m["tags"].toInt() & (1 << i)) {
                p->fillRect(5, px(y), classic ? 3 : 12, px(classic ? 5 : 6), QColor(tagColors[i]));
                y += classic ? 6 : 9;
            }
        int dateWidth = px(79), xDate = w - dateWidth - 8;
        if (classic) {
            int senderWidth = qMin(w / 3, px(300));
            text("name", 28, 8, senderWidth - 42, 15, unread, "#192e48");
            text("subject", senderWidth, 8, xDate - senderWidth - 58, 15, unread, "#203b56");
        } else {
            text("name", 28, 10, xDate - 36, 16, unread, "#162f4b");
            text("subject", 28, 35, w - 70, 15, unread, "#223b57");
            text("preview", 28, 60, w - 69, 14, false, "#5a718a");
        }
        text("date", xDate, classic ? 8 : 10, dateWidth, 13, false, "#59718e");
        if (m["star"].toBool())
            icon("star", "#edaa30")
                .paint(p, classic ? xDate - 28 : w - 33, px(classic ? 11 : 38), 17, 17);
        if (m["file"].toBool())
            icon("clip").paint(p, classic ? xDate - 52 : w - 33, px(classic ? 11 : 63), 16, 16);
        p->restore();
    }
};

using SaveComposition = bool (*)(const void *, const char *);

class Composer : public QDialog {
  public:
    using QDialog::QDialog;
    bool modified = false, discarded = false;
    void reject() override {
        if (modified) {
            QMessageBox box(QMessageBox::Question, "Redactar",
                            "¿Guardar los cambios en Borradores?",
                            QMessageBox::Save | QMessageBox::Discard | QMessageBox::Cancel, this);
            box.button(QMessageBox::Save)->setText("Guardar borrador");
            box.button(QMessageBox::Discard)->setText("Descartar cambios");
            box.button(QMessageBox::Cancel)->setText("Seguir redactando");
            box.setDefaultButton(QMessageBox::Save);
            box.setEscapeButton(QMessageBox::Cancel);
            auto choice = box.exec();
            if (choice == QMessageBox::Save) {
                accept();
                return;
            }
            if (choice != QMessageBox::Discard)
                return;
            discarded = true;
        }
        QDialog::reject();
    }
};

class Window : public QWidget {
    QQueue<Obj> events;
    QMenu *sorting = new QMenu(this);
    QAction *startup = nullptr;
    QMenu *colors = new QMenu("Color de la cuenta", this);
    QSystemTrayIcon *tray = new QSystemTrayIcon(this);
    QString summary;
    void reveal() {
        setWindowState(windowState() & ~Qt::WindowMinimized);
        show();
        raise();
        activateWindow();
    }
    void trayOptions(QMenu *options) {
        if (!QSystemTrayIcon::isSystemTrayAvailable())
            return;
        auto area = options->addAction("Mostrar icono de Rustbird en la bandeja");
        area->setCheckable(true);
        area->setChecked(prefs.value("tray", false).toBool());
        auto actions = new QMenu(this);
        actions->addAction("Mostrar Rustbird", this, [this] { reveal(); });
        actions->addAction("Redactar", this, [this] {
            reveal();
            notify("compose");
        });
        actions->addAction("Recibir", this, [this] {
            reveal();
            notify("sync");
        });
        actions->addSeparator();
        actions->addAction("Salir", this, [this] { notify("close"); });
        tray->setIcon(windowIcon());
        tray->setContextMenu(actions);
        tray->setVisible(area->isChecked());
        connect(area, &QAction::toggled, this, [this](bool on) {
            prefs.setValue("tray", on);
            tray->setVisible(on);
        });
        connect(tray, &QSystemTrayIcon::activated, this,
                [this](QSystemTrayIcon::ActivationReason reason) {
                    if (reason == QSystemTrayIcon::Trigger ||
                        reason == QSystemTrayIcon::DoubleClick)
                        reveal();
                });
    }
    QLabel *title = label({}, "title"), *page = label({}, "muted");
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
    QPushButton *migrate = button("Importar perfil o Maildir", "folder", "chip");
    QStackedWidget *view = new QStackedWidget;
    QPlainTextEdit *body = new QPlainTextEdit;
    QComboBox *files = new QComboBox;
    QWidget *downloads = new QWidget;
    QTimer debounce, checkIdle;
    int timerProfile = 0;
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
                        {"starred", starred->isChecked()},
                        {"global", global->isChecked()},
                        {"file", attached->isChecked()}});
    }
    QWidget *folderSpacer = new QWidget;
    QPushButton *loadFolders = button("  Cargar carpetas IMAP", "sync", "nav");
    QTreeWidget *folders = new QTreeWidget;
    Array paths;
    QString currentFolder;
    QMenu *tags = new QMenu("Etiquetas", this);
    QAction *pushFlags = nullptr, *pullFlags = nullptr;
    QAction *htmlAction = nullptr, *replyAll = nullptr, *threadAction = nullptr;
    QMenu *moveTargets = new QMenu(this);
    QList<qint64> selectedIds() const {
        QList<qint64> ids;
        for (auto item : list->selectedItems())
            ids << item->data(Qt::UserRole).toJsonObject()["id"].toVariant().toLongLong();
        return ids;
    }
    void remoteMove(bool trash = false) {
        Array ids;
        for (auto id : selectedIds())
            ids.append(id);
        events.enqueue({{"cmd", trash ? "remote-trash" : "remote-move"}, {"ids", ids}});
    }
    void bulk(QString operation, QString target = {}, bool enabled = false) {
        Array ids;
        for (auto id : selectedIds())
            ids.append(id);
        if (!ids.isEmpty())
            events.enqueue({{"cmd", "bulk"},
                            {"operation", operation},
                            {"ids", ids},
                            {"target", target},
                            {"enabled", enabled}});
    }
    void populateFolders(const Array &items, QString selected) {
        const QSignalBlocker block(folders);
        if (moveTargets->isEmpty() || paths != items) {
            currentFolder.clear();
            paths = items;
            folders->clear();
            moveTargets->clear();
            QHash<QString, QTreeWidgetItem *> nodes;
            auto destination = [this](QString key, QString name) {
                moveTargets->addAction(name.replace("&", "&&"), this,
                                       [this, key] { bulk("move", key); });
            };
            destination("inbox", "Recibidos");
            destination("archive", "Archivo");
            for (auto entry : items) {
                auto pair = entry.toArray();
                auto key = pair[0].toString(), name = pair[1].toString();
                QTreeWidgetItem *node = nullptr;
                QString path;
                for (auto part : name.split('/', Qt::SkipEmptyParts)) {
                    if (!path.isEmpty())
                        path += "/";
                    path += part;
                    if (!nodes.contains(path)) {
                        auto child =
                            node ? new QTreeWidgetItem(node) : new QTreeWidgetItem(folders);
                        child->setText(0, part.trimmed());
                        child->setData(0, Qt::UserRole + 1, path);
                        child->setIcon(0, icon("folder"));
                        child->setToolTip(0, path.toHtmlEscaped());
                        nodes.insert(path, child);
                    }
                    node = nodes[path];
                }
                if (node) {
                    node->setData(0, Qt::UserRole, key);
                    destination(key, name);
                }
            }
            folders->expandToDepth(0);
            if (auto root = nodes.value("IMAP")) {
                for (int i = 0; i < root->childCount(); ++i)
                    root->child(i)->setExpanded(true);
            }
        }
        folders->setVisible(!paths.isEmpty());
        folderSpacer->setVisible(paths.isEmpty());
        if (currentFolder != selected) {
            currentFolder = selected;
            folders->setCurrentItem(nullptr);
            for (QTreeWidgetItemIterator it(folders); *it; ++it) {
                if ((*it)->data(0, Qt::UserRole).toString() == selected) {
                    folders->setCurrentItem(*it);
                    folders->scrollToItem(*it);
                    break;
                }
            }
        }
    }
    QSettings prefs{"Rustbird", "Desktop"};
    QString baseStyle;
    int zoom = 100;
    bool classic = false;
    QWidget *foldersPane = nullptr;
    QSplitter *split = new QSplitter;
    QPushButton *accountMenu = button({}, "user", "account");
    QMenu *accounts = new QMenu(this);
    QPushButton *starred = button("Destacados", "star", "chip");
    QPushButton *zoomReset = button("100%", {}, "small", "Restablecer tamaño (Ctrl+0)");
    QPushButton *layoutToggle = button({}, "layout", {}, "Alternar vista clásica y vertical");
    QLabel *statusCount = label({}, "muted");
    QLabel *badge = label({}, "badge");
    QCheckBox *global = new QCheckBox("Todos los buzones");
    MessageList *delegate = new MessageList(list);
    QWidget *quick = new QWidget;
    void resetFilter() {
        debounce.stop();
        search->clear();
        for (auto b : {unread, attached, starred})
            b->setChecked(false);
        global->setChecked(false);
    }
    void adjustZoom(int percent) {
        zoom = qBound(80, percent, 150);
        prefs.setValue("zoom", zoom);
        QString css = baseStyle;
        static const QRegularExpression fontsize("font-size:\\s*(\\d+)px");
        auto matches = fontsize.globalMatch(baseStyle);
        int delta = 0;
        while (matches.hasNext()) {
            auto m = matches.next();
            auto n = QString::number(qRound(m.captured(1).toInt() * zoom / 100.0));
            css.replace(m.capturedStart(1) + delta, m.capturedLength(1), n);
            delta += n.size() - m.capturedLength(1);
        }
        zoomReset->setText(QString::number(zoom) + "%");
        delegate->percent = zoom;
        qApp->setStyleSheet(css);
        if (zoom >= 130 && width() < 1380 && !classic)
            layoutMode(true);
        if (foldersPane)
            foldersPane->setFixedWidth(252 + qMax(0, zoom - 100) * 2);
        list->doItemsLayout();
        list->viewport()->update();
    }
    void layoutMode(bool horizontalList) {
        classic = horizontalList;
        prefs.setValue("classic", classic);
        delegate->classic = classic;
        split->setOrientation(classic ? Qt::Vertical : Qt::Horizontal);
        split->setSizes(classic ? QList<int>{300, 520} : QList<int>{405, 720});
        split->setStretchFactor(0, 0);
        split->setStretchFactor(1, 1);
        layoutToggle->setAccessibleName("Disposición del lector");
        layoutToggle->setToolTip(classic ? "Vista vertical con tarjetas"
                                         : "Vista clásica con filas");
        list->doItemsLayout();
        list->viewport()->update();
    }
    void toggleFolders() {
        auto visible = foldersPane->isHidden();
        foldersPane->setVisible(visible);
        prefs.setValue("foldersVisible", visible);
    }
    QWidget *spaces(const QPixmap &logo) {
        auto root = new QWidget;
        root->setObjectName("rail");
        root->setFixedWidth(60);
        auto col = boxLayout<Col>(root, 8, 13, 9);
        auto image = label();
        image->setPixmap(logo.scaled(38, 38, Qt::KeepAspectRatio, Qt::SmoothTransformation));
        col->addWidget(image, 0, Qt::AlignCenter);
        col->addSpacing(13);
        auto space = [&](QString glyph, QString tip) {
            auto b = button({}, glyph, "space", tip);
            b->setIcon(icon(glyph, "#e3efff"));
            b->setIconSize({22, 22});
            col->addWidget(b);
            return b;
        };
        auto mail = space("all", "Correo · mostrar u ocultar carpetas (F9)");
        mail->setCheckable(true);
        mail->setChecked(true);
        connect(mail, &QPushButton::clicked, this, [this, mail] {
            mail->setChecked(true);
            toggleFolders();
        });
        watch(space("book", "Libreta de direcciones"), "contacts");
        watch(space("calendar", "Calendario"), "calendar");
        watch(space("tasks", "Tareas"), "tasks");
        watch(space("feeds", "Fuentes RSS y Atom"), "feeds");
        col->addStretch();
        watch(space("settings", "Configuración de cuenta"), "settings");
        return root;
    }
    QWidget *unified() {
        auto root = new QWidget;
        root->setObjectName("toolbar");
        auto row = boxLayout<Row>(root, 16, 10, 8);
        auto brand = label("Rustbird", "brand");
        brand->setContentsMargins(5, 0, 0, 0);
        row->addWidget(brand);
        auto folders = button({}, "folders", {}, "Mostrar u ocultar carpetas (F9)");
        connect(folders, &QPushButton::clicked, this, [this] { toggleFolders(); });
        row->addWidget(folders);
        row->addStretch(1);
        search->setObjectName("search");
        search->setMaximumWidth(750);
        search->setMinimumWidth(210);
        search->setPlaceholderText("Buscar mensajes   ·   Ctrl+K");
        search->setToolTip("Prueba de:ana asunto:viaje -hotel");
        search->setClearButtonEnabled(true);
        search->addAction(icon("search"), QLineEdit::LeadingPosition);
        auto saved = search->addAction(icon("star"), QLineEdit::TrailingPosition);
        saved->setToolTip("Búsquedas guardadas");
        connect(saved, &QAction::triggered, this, [this] {
            filter();
            notify("saved");
        });
        row->addWidget(search, 7);
        global->setToolTip("Incluir todas las carpetas de la cuenta salvo la papelera");
        row->addWidget(global);
        row->addStretch(1);
        debounce.setSingleShot(true);
        connect(search, &QLineEdit::textEdited, this, [this] { debounce.start(180); });
        connect(&debounce, &QTimer::timeout, this, [this] { filter(); });
        connect(search, &QLineEdit::returnPressed, this, [this] { filter(); });
        connect(global, &QCheckBox::clicked, this, [this] { filter(); });
        auto sync = button(" Recibir", "sync", {}, "Recibir correo (F5)");
        watch(sync, "sync");
        row->addWidget(sync);
        auto menuButton = button({}, "menu", "menu", "Menú de Rustbird");
        auto options = new QMenu(menuButton);
        auto action = [&](QString title, QString cmd) {
            options->addAction(title, this, [this, cmd] { notify(cmd); });
        };
        action("Nuevo mensaje", "compose");
        action("Recibir mensajes anteriores", "older");
        action("Recibir en todas las cuentas…", "check-profiles");
        action("Crear copia de seguridad…", "backup");
        action("Importar correo…", "import");
        action("Importar perfil o Maildir…", "import-tree");
        options->addAction("Carpetas del servidor IMAP…", this, [this] {
            if (foldersPane->isHidden())
                toggleFolders();
            this->folders->expandAll();
            notify("remote");
        });
        auto server = options->addMenu("Acciones en el servidor IMAP");
        server->addAction("Recibir en todas las carpetas…", this,
                          [this] { notify("check-folders"); });
        server->addAction("Descargar historial de esta carpeta…", this,
                          [this] { notify("history"); });
        server->addAction("Sincronizar marcas de esta carpeta…", this,
                          [this] { notify("reconcile"); });
        server->addAction("Mover selección en el servidor…", this, [this] { remoteMove(); });
        server->addAction("Mover a la papelera IMAP…", this, [this] { remoteMove(true); });
        server->addAction("Crear carpeta en el servidor…", this,
                          [this] { notify("remote-create"); });
        server->addAction("Renombrar carpeta seleccionada…", this,
                          [this] { notify("remote-rename"); });
        options->addSeparator();
        options->addAction("Vista vertical con tarjetas", this, [this] { layoutMode(false); });
        options->addAction("Vista clásica con filas", this, [this] { layoutMode(true); });
        options->addAction("Mostrar u ocultar carpetas", this, [this] { toggleFolders(); });
        options->addSeparator();
        auto folderActions = options->addMenu("Carpetas");
        startup = folderActions->addAction("Abrir aquí al iniciar la cuenta", this,
                                           [this] { notify("set-startup"); });
        startup->setCheckable(true);
        folderActions->addAction("Desplegar todas", this->folders, &QTreeWidget::expandAll);
        folderActions->addAction("Contraer todas", this->folders, &QTreeWidget::collapseAll);
        trayOptions(options);
        auto googleServices = options->addMenu("Google");
        googleServices->addAction("Google Contacts…", this, [this] { notify("google-contacts"); });
        googleServices->addAction("Google Calendar…", this, [this] { notify("google-calendar"); });
        action("Contactos CardDAV…", "carddav");
        action("Calendario CalDAV…", "caldav");
        action("Estado de sincronización…", "sync-status");
        action("Opciones de correo…", "delivery");
        action("Búsquedas guardadas…", "saved");
        action("Filtros de mensajes…", "rules");
        action("Firma de esta cuenta…", "signature");
        options->addSeparator();
        action("Añadir cuenta…", "add-account");
        action("Configurar cuenta…", "settings");
        options->addAction("Olvidar credenciales…", this, [this] {
            if (QMessageBox::question(
                    this, "Olvidar credenciales",
                    "¿Cerrar la sesión de esta cuenta y eliminar sus credenciales del llavero?",
                    QMessageBox::Yes | QMessageBox::Cancel,
                    QMessageBox::Cancel) == QMessageBox::Yes)
                notify("forget");
        });
        options->addAction("Acerca de Rustbird", this, [this] {
            QMessageBox box(this);
            box.setWindowTitle("Acerca de Rustbird");
            box.setIconPixmap(windowIcon().pixmap(64, 64));
            box.setTextFormat(Qt::PlainText);
            box.setText("Rustbird " + QCoreApplication::applicationVersion());
            box.setInformativeText("Cliente de correo para Ubuntu\nRust · Qt " +
                                   QString(qVersion()) +
                                   "\nLicencia MIT\n\nPara conectar Google Contacts o Google "
                                   "Calendar abre Menú → Google.");
            box.exec();
        });
        action("Salir", "close");
        menuButton->setMenu(options);
        row->addWidget(menuButton);
        return root;
    }
    QWidget *sidebar(const Array &standardFolders) {
        auto side = new QWidget;
        side->setObjectName("side");
        side->setFixedWidth(252);
        auto col = boxLayout<Col>(side, 12, 16, 3);
        auto compose = button("  Redactar", "write", "compose", "Nuevo mensaje (Ctrl+N)");
        watch(compose, "compose");
        col->addWidget(compose);
        col->addSpacing(10);
        accountMenu->setMenu(accounts);
        accountMenu->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
        col->addWidget(accountMenu);
        auto unified = button("  Bandeja unificada", "inbox", "nav");
        watch(unified, "unified");
        col->addWidget(unified);
        col->addSpacing(5);
        for (auto item : standardFolders) {
            auto pair = item.toArray();
            auto id = pair[0].toString();
            auto b = button("  " + pair[1].toString(), id == "starred" ? "star" : id, "nav");
            if (id == "starred")
                b->setIcon(icon("star", "#edaa30"));
            if (id == "inbox") {
                auto row = boxLayout<Row>(b, 9, 0);
                row->addStretch();
                row->addWidget(badge, 0, Qt::AlignVCenter);
                badge->setAttribute(Qt::WA_TransparentForMouseEvents);
            }
            b->setCheckable(true);
            menu[id] = b;
            col->addWidget(b);
            connect(b, &QPushButton::clicked, this, [this, id] {
                resetFilter();
                events.enqueue({{"cmd", "folder"}, {"key", id}});
            });
        }
        auto local = boxLayout<Row>(nullptr, 6, 2, 2);
        local->addWidget(label("Carpetas", "section"), 1);
        auto plus = button({}, "plus", "small", "Crear carpeta");
        watch(plus, "new-folder");
        local->addWidget(plus);
        auto remote = button({}, "sync", "small", "Carpetas del servidor IMAP");
        watch(remote, "remote");
        local->addWidget(remote);
        col->addLayout(local);
        watch(loadFolders, "remote");
        col->addWidget(loadFolders);
        this->folders->setHeaderHidden(true);
        folders->setRootIsDecorated(true);
        folders->setIndentation(13);
        folders->setUniformRowHeights(true);
        folders->setObjectName("folders");
        folders->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
        folders->setMinimumHeight(56);
        folders->setContextMenuPolicy(Qt::CustomContextMenu);
        connect(folders, &QTreeWidget::customContextMenuRequested, this, [this](QPoint p) {
            auto node = folders->itemAt(p);
            if (!node)
                return;
            auto path = node->data(0, Qt::UserRole + 1).toString();
            QMenu context(this);
            context.addAction("Marcar carpeta y subcarpetas como leídas…", this, [this, path] {
                events.enqueue({{"cmd", "read-subtree"}, {"path", path}});
            });
            context.addAction("Desplegar todas", this->folders, &QTreeWidget::expandAll);
            context.addAction("Contraer todas", this->folders, &QTreeWidget::collapseAll);
            context.exec(folders->viewport()->mapToGlobal(p));
        });
        connect(folders, &QTreeWidget::currentItemChanged, this, [this](QTreeWidgetItem *item) {
            if (!item)
                return;
            auto key = item->data(0, Qt::UserRole).toString();
            if (key.isEmpty())
                return;
            resetFilter();
            events.enqueue({{"cmd", "folder"}, {"key", key}});
        });
        col->addWidget(folders, 1);
        col->addWidget(folderSpacer, 1);
        auto import =
            button("  Importar correo", "import", "nav", "Abrir archivo EML o mbox (Ctrl+O)");
        watch(import, "import");
        col->addWidget(import);
        auto add = button("  Añadir cuenta", "plus", "nav");
        watch(add, "add-account");
        col->addWidget(add);
        return side;
    }
    QWidget *footer() {
        auto foot = new QWidget;
        foot->setObjectName("foot");
        auto row = boxLayout<Row>(foot, 13, 3, 3);
        row->addWidget(statusCount, 1);
        row->addWidget(page);
        row->addWidget(prev);
        row->addWidget(next);
        prev->setObjectName("small");
        next->setObjectName("small");
        watch(prev, "prev");
        watch(next, "next");
        row->addSpacing(18);
        auto minus = button({}, "minus", "small", "Reducir tamaño (Ctrl+-)");
        auto plus = button({}, "plus", "small", "Aumentar tamaño (Ctrl++)");
        row->addWidget(minus);
        row->addWidget(zoomReset);
        row->addWidget(plus);
        connect(minus, &QPushButton::clicked, this, [this] { adjustZoom(zoom - 10); });
        connect(plus, &QPushButton::clicked, this, [this] { adjustZoom(zoom + 10); });
        connect(zoomReset, &QPushButton::clicked, this, [this] { adjustZoom(100); });
        return foot;
    }
    QWidget *inbox() {
        auto root = new QWidget;
        root->setObjectName("panel");
        root->setMinimumWidth(324);
        auto col = boxLayout<Col>(root);
        auto head = boxLayout<Col>(nullptr, 14, 11, 7);
        auto row = boxLayout<Row>(nullptr);
        title->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
        row->addWidget(title, 1);
        auto filters = button({}, "filter", {}, "Mostrar u ocultar filtros rápidos");
        filters->setCheckable(true);
        filters->setChecked(true);
        connect(filters, &QPushButton::clicked, this, [this](bool on) { quick->setVisible(on); });
        connect(layoutToggle, &QPushButton::clicked, this, [this] { layoutMode(!classic); });
        auto sort = button({}, "sort", "menu", "Ordenar por");
        auto group = new QActionGroup(sorting);
        for (auto pair : QList<QPair<QString, QString>>{{"recent", "Más recientes"},
                                                        {"oldest", "Más antiguos"},
                                                        {"sender", "Remitente"},
                                                        {"subject", "Asunto"},
                                                        {"unread", "No leídos primero"},
                                                        {"starred", "Destacados primero"}}) {
            auto a = sorting->addAction(pair.second);
            group->addAction(a);
            a->setCheckable(true);
            a->setData(pair.first);
            a->setChecked(pair.first == "recent");
            connect(a, &QAction::triggered, this,
                    [this, pair] { events.enqueue({{"cmd", "sort"}, {"order", pair.first}}); });
        }
        sort->setMenu(sorting);
        row->addWidget(sort);
        row->addWidget(filters);
        row->addWidget(layoutToggle);
        head->addLayout(row);
        auto chips = boxLayout<Row>(quick, 0, 0, 6);
        for (auto b : {unread, starred, attached}) {
            b->setCheckable(true);
            chips->addWidget(b);
            connect(b, &QPushButton::clicked, this, [this] { filter(); });
        }
        chips->addStretch();
        head->addWidget(quick);
        col->addLayout(head);
        col->addWidget(line());
        list->setItemDelegate(delegate);
        list->setSelectionMode(QAbstractItemView::ExtendedSelection);
        list->setContextMenuPolicy(Qt::CustomContextMenu);
        connect(list, &QListWidget::customContextMenuRequested, this, [this](QPoint p) {
            if (list->selectedItems().isEmpty())
                return;
            QMenu context(this);
            context.addAction("Marcar como leído", this, [this] { bulk("read"); });
            context.addAction("Marcar como no leído", this, [this] { bulk("unread"); });
            context.addAction("Cambiar destacado", this, [this] { bulk("star"); });
            context.addMenu(tags);
            context.addSeparator();
            moveTargets->setTitle("Mover a…");
            context.addMenu(moveTargets);
            context.addAction("Mover en el servidor IMAP…", this, [this] { remoteMove(); });
            context.addAction("Mover a la papelera IMAP…", this, [this] { remoteMove(true); });
            context.addAction("Mover a la papelera local", this, [this] { bulk("trash"); });
            context.exec(list->viewport()->mapToGlobal(p));
        });
        list->setUniformItemSizes(true);
        list->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
        list->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
        list->setMouseTracking(true);
        list->setCursor(Qt::PointingHandCursor);
        list->setAccessibleName("Mensajes");
        auto select = [this](QListWidgetItem *item) {
            if (item &&
                !(QApplication::keyboardModifiers() & (Qt::ControlModifier | Qt::ShiftModifier)))
                events.enqueue(
                    {{"cmd", "select"}, {"id", item->data(Qt::UserRole).toJsonObject()["id"]}});
        };
        connect(list, &QListWidget::itemSelectionChanged, this, [this] {
            int n = list->selectedItems().size();
            statusCount->setText(n > 1 ? QString("%1 seleccionados").arg(n) : summary);
        });
        connect(list, &QListWidget::itemClicked, this, select);
        connect(list, &QListWidget::currentItemChanged, this, [select](QListWidgetItem *item) {
            if (!QApplication::mouseButtons())
                select(item);
        });
        col->addWidget(list, 1);
        return root;
    }
    QWidget *reader() {
        auto root = new QWidget;
        root->setMinimumWidth(440);
        auto col = boxLayout<Col>(root);
        auto actions = boxLayout<Row>(nullptr, 13, 12, 2);
        auto tool = [&](QString cmd, QString title, QString glyph, QString text = {}) {
            auto b = button(text, glyph, cmd == "reply" ? "reply" : "", title);
            actions->addWidget(b);
            tools[cmd] = b;
            watch(b, cmd);
        };
        tool("resolve", "Revisar el estado del envío", "older", " Revisar envío");
        tool("reply", "Responder (Ctrl+R)", "reply", " Responder");
        tool("forward", "Reenviar", "forward");
        tool("edit", "Editar borrador", "write", " Editar");
        actions->addStretch();
        auto move = button({}, "folder", "menu", "Mover a carpeta");
        move->setMenu(moveTargets);
        actions->addWidget(move);
        tool("star", "Destacar", "star");
        tool("toggle", "Marcar como no leído", "all");
        tool("archive", "Archivar", "archive");
        tool("restore", "Restaurar", "restore");
        tool("trash", "Mover a papelera", "trash");
        auto more = button({}, "menu", "menu", "Más acciones del mensaje");
        auto extra = new QMenu(more);
        replyAll = extra->addAction("Responder a todos    Ctrl+Mayús+R", this,
                                    [this] { notify("reply-all"); });
        threadAction = extra->addAction("Ver conversación", this, [this] { notify("thread"); });
        htmlAction = extra->addAction("Ver con formato HTML", this, [this] { notify("html"); });
        extra->addMenu(tags);
        pullFlags =
            extra->addAction("Recuperar marcas de IMAP…", this, [this] { notify("pull-flags"); });
        pushFlags =
            extra->addAction("Enviar marcas a IMAP…", this, [this] { notify("push-flags"); });
        extra->addSeparator();
        extra->addAction("Ver código fuente    Ctrl+U", this, [this] { notify("source"); });
        extra->addAction("Imprimir…    Ctrl+P", this, [this] { notify("print"); });
        extra->addAction("Guardar como EML…", this, [this] { notify("export"); });
        more->setMenu(extra);
        actions->addWidget(more);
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
        avatar->setFixedSize(46, 46);
        meta->addWidget(avatar);
        auto sender = boxLayout<Col>(nullptr, 0, 0, 4);
        for (auto l : {name, address}) {
            l->setTextInteractionFlags(Qt::TextSelectableByMouse);
            l->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
            sender->addWidget(l);
        }
        address->setWordWrap(true);
        address->setMaximumHeight(78);
        meta->addLayout(sender, 1);
        auto contact = button({}, "book", {}, "Guardar remitente en la libreta");
        watch(contact, "contact-from");
        meta->addWidget(contact);
        meta->addWidget(date, 0, Qt::AlignVCenter);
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
        auto col = boxLayout<Col>(root, 22, 18, 12);
        col->addStretch();
        auto image = label();
        auto badgeLogo = logo;
        badgeLogo.setDevicePixelRatio(logo.width() / 82.);
        image->setPixmap(badgeLogo);
        col->addWidget(image, 0, Qt::AlignCenter);
        col->addWidget(emptyTitle, 0, Qt::AlignCenter);
        hint->setWordWrap(true);
        hint->setAlignment(Qt::AlignCenter);
        hint->setFixedWidth(350);
        hint->setMinimumHeight(85);
        col->addWidget(hint, 0, Qt::AlignCenter);
        watch(link, "settings");
        watch(open, "import");
        watch(migrate, "import-tree");
        col->addWidget(link, 0, Qt::AlignCenter);
        col->addWidget(open, 0, Qt::AlignCenter);
        col->addWidget(migrate, 0, Qt::AlignCenter);
        col->addStretch();
        return root;
    }

  public:
    explicit Window(const Obj &init) {
        connect(&checkIdle, &QTimer::timeout, this, [this] {
            if (!QApplication::activeModalWidget() && events.isEmpty())
                events.enqueue({{"cmd", "tick"}, {"profile", timerProfile}});
        });
        setWindowTitle("Rustbird");
        setObjectName("window");
        QPixmap logo;
        auto svg = str(init, "logo").toUtf8();
        svg.replace("width=\"64\" height=\"64\"", "width=\"164\" height=\"164\"");
        logo.loadFromData(svg, "SVG");
        setWindowIcon(QIcon(logo));
        baseStyle = str(init, "style");
        auto group = new QActionGroup(colors);
        int colorIndex = -1;
        for (auto name :
             QStringList{"Predeterminado", "Rojo", "Naranja", "Verde", "Azul", "Violeta"}) {
            auto value = tagColors.value(colorIndex);
            auto option =
                colors->addAction(colorIndex < 0 ? icon("user") : tagIcon(colorIndex), name);
            option->setCheckable(true);
            option->setData(value);
            group->addAction(option);
            connect(option, &QAction::triggered, this, [this, value] {
                events.enqueue({{"cmd", "account-color"}, {"color", value}});
            });
            ++colorIndex;
        }
        for (auto tag : init["tags"].toArray()) {
            int pos = tags->actions().size();
            auto action = tags->addAction(tagIcon(pos), tag.toString());
            action->setCheckable(true);
            connect(action, &QAction::triggered, this,
                    [this, pos](bool enabled) { bulk("tag", QString::number(pos), enabled); });
        }
        auto layout = boxLayout<Row>(this);
        layout->addWidget(spaces(logo));
        auto outer = boxLayout<Col>(nullptr);
        outer->addWidget(unified());
        auto middle = boxLayout<Row>(nullptr);
        foldersPane = sidebar(init["folders"].toArray());
        middle->addWidget(foldersPane);
        foldersPane->setVisible(prefs.value("foldersVisible", true).toBool());
        split->addWidget(inbox());
        view->addWidget(empty(logo));
        view->addWidget(reader());
        split->addWidget(view);
        split->setHandleWidth(3);
        split->setChildrenCollapsible(false);
        middle->addWidget(split, 1);
        outer->addLayout(middle, 1);
        outer->addWidget(notice);
        notice->hide();
        outer->addWidget(footer());
        layout->addLayout(outer, 1);
        QSize available = QGuiApplication::primaryScreen()->availableGeometry().size();
        if (QGuiApplication::platformName() == "offscreen")
            available = {1560, 965};
        resize(qBound(960, qRound(available.width() * .86), 1830),
               qBound(640, qRound(available.height() * .86), 1120));
        layoutMode(prefs.value("classic", false).toBool());
        adjustZoom(prefs.value("zoom", 100).toInt());
        auto shortcut = [this](QString key, auto handler) {
            connect(new QShortcut(QKeySequence(key), this), &QShortcut::activated, this, handler);
        };
        shortcut("Ctrl++", [this] { adjustZoom(zoom + 10); });
        shortcut("Ctrl+=", [this] { adjustZoom(zoom + 10); });
        shortcut("Ctrl+-", [this] { adjustZoom(zoom - 10); });
        shortcut("Ctrl+0", [this] { adjustZoom(100); });
        shortcut("Ctrl+U", [this] { notify("source"); });
        shortcut("Ctrl+P", [this] { notify("print"); });
        shortcut("Ctrl+Shift+R", [this] { notify("reply-all"); });
        shortcut("F9", [this] { toggleFolders(); });
        shortcut("Ctrl+K", [this] {
            search->setFocus();
            search->selectAll();
        });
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
    void schedule(const Obj &o) {

        checkIdle.stop();
        if (o["watch"].toBool())
            checkIdle.start(1000);
        timerProfile = o["profile"].toInt();
    }
    void applyFilter(const Obj &o) {
        resetFilter();
        search->setText(str(o, "q"));
        global->setChecked(o["global"].toBool());
    }
    void clearSearch() { resetFilter(); }
    void render(const Obj &o) {
        QString key = str(o, "key");
        loadFolders->setVisible(o["missingImap"].toBool());
        populateFolders(o["folders"].toArray(), key);
        auto caption = str(o, "account");
        auto color = str(o, "color");
        for (auto action : sorting->actions())
            action->setChecked(action->data().toString() == o["sort"].toString("recent"));
        for (auto action : colors->actions())
            action->setChecked(action->data().toString() == color);
        accountMenu->setIcon(icon("user", tagColors.contains(color) ? color : "#51627e"));
        startup->setChecked(str(o, "startup") == key);
        startup->setEnabled(!key.startsWith("thread-"));
        tray->setToolTip(str(o, "count").isEmpty() ? "Rustbird"
                                                   : "Rustbird · " + str(o, "count") + " sin leer");
        accountMenu->setText("  " +
                             QFontMetrics(accountMenu->font())
                                 .elidedText(caption, Qt::ElideMiddle, foldersPane->width() - 90));
        accountMenu->setToolTip(caption.toHtmlEscaped());
        accounts->clear();
        for (auto entry : o["accounts"].toArray()) {
            auto pair = entry.toArray();
            auto id = pair[0].toInt();
            auto action = accounts->addAction(pair[1].toString().replace("&", "&&"));
            action->setCheckable(true);
            action->setChecked(id == o["active"].toInt());
            connect(action, &QAction::triggered, this,
                    [this, id] { events.enqueue({{"cmd", "switch"}, {"profile", id}}); });
        }
        accounts->addSeparator();
        accounts->addMenu(colors);
        accounts->addAction("Configurar cuenta…", this, [this] { notify("settings"); });
        accounts->addAction("Añadir cuenta…", this, [this] { notify("add-account"); });
        summary = str(o, "summary");
        statusCount->setText(summary);
        title->setToolTip(str(o, "title").toHtmlEscaped());
        title->setText(QFontMetrics(title->font())
                           .elidedText(str(o, "title"), Qt::ElideRight, qMax(168, title->width())));
        for (auto i = menu.begin(); i != menu.end(); ++i)
            i.value()->setChecked(i.key() == key);
        badge->setText(str(o, "count"));
        badge->setVisible(!str(o, "count").isEmpty());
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
            migrate->setVisible(o["import"].toBool());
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
        int index = 0;
        for (auto action : tags->actions())
            action->setChecked(m["tags"].toInt() & (1 << index++));
        pullFlags->setVisible(m["linked"].toBool());
        pushFlags->setVisible(m["linked"].toBool());
        htmlAction->setVisible(m["html"].toBool());
        replyAll->setVisible(actions.contains("reply"));
        threadAction->setVisible(!m["trash"].toBool());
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
        notice->setWordWrap(true);
        notice->setTextInteractionFlags(Qt::TextSelectableByMouse);
        notice->setText(s);
        notice->setVisible(!s.isEmpty());
    }
    Obj compose(const Obj &o, SaveComposition save, const void *context) {
        Composer dialog(this);
        dialog.modified = o["modified"].toBool();
        const bool recovering = o["recover"].toBool();
        bool pending = false;
        dialog.setWindowTitle("Redactar · Rustbird");
        dialog.resize(720, 580);
        auto col = boxLayout<Col>(&dialog, 24, 22, 12);
        col->addWidget(label(recovering ? "Revisar borrador recuperado" : "Redactar", "title"));
        if (recovering && o["stale"].toBool()) {
            auto warning = label("El original cambió o ya no está. Se guardará una copia. "
                                 "Comprueba Enviados antes de enviarla.",
                                 "notice");
            warning->setWordWrap(true);
            col->addWidget(warning);
        }
        if (recovering && o["missing"].toBool()) {
            auto warning = label("Faltan adjuntos. Vuelve a añadirlos antes de guardar.", "notice");
            warning->setWordWrap(true);
            col->addWidget(warning);
        }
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
        QStringList addresses;
        for (auto address : o["suggestions"].toArray())
            addresses << address.toString();
        for (auto field : {&to, &cc, &bcc}) {
            auto completer = new RecipientCompleter(addresses, field);
            completer->setCaseSensitivity(Qt::CaseInsensitive);
            completer->setFilterMode(Qt::MatchContains);
            field->setCompleter(completer);
        }
        auto copies = boxLayout<Row>(nullptr, 0, 0, 10);
        copies->addWidget(&cc);
        copies->addWidget(&bcc);
        col->addWidget(&to);
        col->addLayout(copies);
        col->addWidget(&topic);
        RichEditor text(str(o, "body"), str(o, "html"));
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
        auto queue = button("Guardar en Salida", {}, "chip", "Revisar y enviar más tarde");
        queue->setEnabled(!recovering);
        connect(queue, &QPushButton::clicked, &dialog, [&] { dialog.done(3); });
        auto draft = button("Guardar borrador", {}, "chip"),
             send = button("Enviar", "sent", "primary");
        send->setEnabled(!recovering && o["send"].toBool());
        if (o["login"].toBool())
            send->setText("Identificarse para enviar…");
        send->setAutoDefault(false);
        connect(draft, &QPushButton::clicked, &dialog, &QDialog::accept);
        connect(send, &QPushButton::clicked, &dialog, [&] {
            if (o["login"].toBool()) {
                dialog.done(2);
                return;
            }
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
        row->addWidget(queue);
        row->addWidget(send);
        col->addLayout(row);
        queue->setVisible(!recovering);
        send->setVisible(!recovering);
        auto fields = [&] {
            return Obj{{"to", to.text()},         {"cc", cc.text()},      {"bcc", bcc.text()},
                       {"subject", topic.text()}, {"body", text.plain()}, {"html", text.html()}};
        };
        auto notice = label("Copia local cada 5 s · sin adjuntos nuevos o reenviados", "muted");
        col->addWidget(notice);
        notice->setVisible(save != nullptr);
        auto dirty = [&dialog, &pending, notice, save] {
            if (save && !pending)
                notice->setText("Cambios pendientes · copia local cada 5 s");
            pending = true;
            dialog.modified = true;
        };
        // One repeating timer also protects continuous typing. Keep the editor,
        // cursor and undo history intact while the Rust callback commits a copy.
        QTimer timer(&dialog);
        timer.setObjectName("composeAutosave");
        auto snapshot = [&] {
            if (!save || !pending)
                return;
            auto data = fields();
            Array parts;
            for (int i = 0; i < attachments.count(); ++i) {
                auto value = QJsonValue::fromVariant(attachments.item(i)->data(Qt::UserRole));
                parts.append(value.isDouble() ? value : QJsonValue(QJsonValue::Null));
            }
            data["parts"] = parts;
            pending =
                !save(context, QJsonDocument(data).toJson(QJsonDocument::Compact).constData());
            notice->setText(pending
                                ? "Error de autoguardado · se volverá a intentar"
                                : "Copia local a las " + QTime::currentTime().toString("HH:mm:ss") +
                                      " · sin adjuntos nuevos o reenviados");
        };
        if (save) {
            connect(&timer, &QTimer::timeout, &dialog, snapshot);
            timer.start(5000);
        }
        for (auto field : {&to, &cc, &bcc, &topic})
            connect(field, &QLineEdit::textChanged, &dialog, dirty);
        text.watchEdits(dirty);
        connect(attachments.model(), &QAbstractItemModel::rowsInserted, &dialog, dirty);
        connect(attachments.model(), &QAbstractItemModel::rowsRemoved, &dialog, dirty);
        if (!to.text().isEmpty())
            text.setFocus();
        int result = dialog.exec();
        timer.stop();
        if (!result)
            return dialog.discarded ? Obj{{"discard", true}} : Obj{};
        snapshot(); // Retain edits across validation and authentication dialogs.
        Array paths;
        for (int i = 0; i < attachments.count(); i++)
            paths.append(QJsonValue::fromVariant(attachments.item(i)->data(Qt::UserRole)));
        auto data = fields();
        for (auto key : {"to", "cc", "bcc"})
            data[key] = str(data, key).trimmed();
        data["send"] = !recovering && result == 2;
        data["queue"] = !recovering && result == 3;
        data["paths"] = paths;
        return data;
    }
};
} // namespace

static const char *dispatch(const char *command, const char *input, SaveComposition save,
                            const void *context) {
    static int argc = 1;
    static char name[] = "rustbird";
    static char *argv[] = {name, nullptr};
    static const bool dpi = [] {
        QApplication::setAttribute(Qt::AA_EnableHighDpiScaling);
        QApplication::setAttribute(Qt::AA_UseHighDpiPixmaps);
        return true;
    }();
    Q_UNUSED(dpi)
    static std::unique_ptr<QApplication> instance;
    if (!instance)
        instance = std::make_unique<QApplication>(argc, argv);
    auto &app = *instance;
    static std::unique_ptr<Window> win;
    static QByteArray output;
    const auto o = QJsonDocument::fromJson(input).object();
    const QByteArray cmd(command);
    Obj answer;
    if (cmd == "init") {
        app.setApplicationVersion(str(o, "version"));
        app.setStyle("Fusion");
        auto palette = app.style()->standardPalette();
        palette.setColor(QPalette::Highlight, QColor("#1966d5"));
        palette.setColor(QPalette::HighlightedText, Qt::white);
        app.setPalette(palette);
        app.setQuitOnLastWindowClosed(false);
        win = std::make_unique<Window>(o);
    } else if (cmd == "clear-filter")
        win->clearSearch();
    else if (cmd == "list")
        win->render(o);
    else if (cmd == "message")
        win->message(o);
    else if (cmd == "show")
        win->show();
    else if (cmd == "event")
        answer = win->eventLoop(o["poll"].toBool());
    else if (cmd == "status")
        win->status(str(o, "text"));
    else if (cmd == "settings")
        answer = accountDialog(win.get(), o);
    else if (cmd == "confirm-history") {
        auto prompt = QMessageBox(QMessageBox::Question, "Historial IMAP",
                                  "¿Descargar todo el historial pendiente de esta carpeta? Puede "
                                  "ocupar mucho espacio en disco.",
                                  QMessageBox::Yes | QMessageBox::Cancel, win.get());
        prompt.setDefaultButton(QMessageBox::Cancel);
        answer = {{"ok", prompt.exec() == QMessageBox::Yes}};
    } else if (cmd == "batch-progress")
        answer = batchProgress(win.get(), o);
    else if (cmd == "batch-result")
        batchResult(win.get(), o);
    else if (cmd == "unified")
        answer = unifiedDialog(win.get(), o);
    else if (cmd == "server-action")
        answer = serverDialog(win.get(), o);
    else if (cmd == "oauth")
        answer = oauthDialog(win.get(), o);
    else if (cmd == "keyring") {
        static QPointer<QProgressDialog> popup;
        if (!o["show"].toBool()) {
            delete popup.data();
        } else {
            if (!popup) {
                popup = new QProgressDialog("Accediendo al llavero de Ubuntu…", "Cancelar", 0, 0,
                                            win.get());
                popup->setWindowModality(Qt::ApplicationModal);
                popup->setMinimumDuration(0);
                popup->show();
            }
            app.processEvents();
            answer = {{"cancelled", !popup || popup->wasCanceled()}};
        }
    } else if (cmd == "contacts")
        answer = contactsDialog(win.get(), o);
    else if (cmd == "source") {
        QDialog dlg(win.get());
        dlg.setWindowTitle("Código fuente · Rustbird");
        dlg.resize(870, 620);
        auto col = boxLayout<Col>(&dlg, 16, 16, 10);
        auto title = label(str(o, "subject"), "title");
        title->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
        col->addWidget(title);
        if (o["truncated"].toBool())
            col->addWidget(
                label("Primer MiB del mensaje. Guarda el EML para obtener el original completo.",
                      "notice"));
        auto raw = new QPlainTextEdit;
        raw->setReadOnly(true);
        raw->setStyleSheet("font-family:monospace");
        raw->setLineWrapMode(QPlainTextEdit::NoWrap);
        raw->setPlainText(str(o, "source"));
        col->addWidget(raw, 1);
        auto close = button("Cerrar", {}, "chip");
        col->addWidget(close, 0, Qt::AlignRight);
        QObject::connect(close, &QPushButton::clicked, &dlg, &QDialog::reject);
        dlg.exec();
    } else if (cmd == "confirm-read") {
        QMessageBox box(QMessageBox::Question, "Marcar como leídos", "",
                        QMessageBox::Yes | QMessageBox::Cancel, win.get());
        box.setTextFormat(Qt::PlainText);
        box.setText("¿Marcar como leídos todos los mensajes de esta carpeta y sus subcarpetas en "
                    "este equipo?\n\n" +
                    str(o, "path"));
        box.setDefaultButton(QMessageBox::Cancel);
        answer["ok"] = box.exec() == QMessageBox::Yes;
    } else if (cmd == "resolve") {
        QMessageBox box(QMessageBox::Question, "Revisar entrega", "", QMessageBox::NoButton,
                        win.get());
        box.setTextFormat(Qt::PlainText);
        box.setText("Comprueba en el servidor si se aceptó este mensaje. Enviarlo de nuevo podría "
                    "duplicar la entrega.\n\n" +
                    str(o, "subject"));
        auto cancel = box.addButton("Cancelar", QMessageBox::RejectRole);
        auto sent = box.addButton("Marcar como enviado", QMessageBox::AcceptRole);
        auto retry = box.addButton("Volver a Borradores", QMessageBox::ActionRole);
        box.setDefaultButton(cancel);
        box.exec();
        if (box.clickedButton() == sent || box.clickedButton() == retry)
            answer["accepted"] = box.clickedButton() == sent;
    } else if (cmd == "flags") {
        bool push = o["push"].toBool();
        QMessageBox box(QMessageBox::Question, "Sincronizar marcas de IMAP", "",
                        QMessageBox::Yes | QMessageBox::Cancel, win.get());
        box.setTextFormat(Qt::PlainText);
        box.setText((push ? QString("¿Reemplazar las marcas de lectura y destacado del servidor "
                                    "por las de este equipo?")
                          : QString("¿Reemplazar las marcas locales de lectura y destacado por las "
                                    "del servidor?")) +
                    "\n\n" + str(o, "subject") + "\n" + str(o, "server"));
        box.setDefaultButton(QMessageBox::Cancel);
        answer["confirmed"] = box.exec() == QMessageBox::Yes;
    } else if (cmd == "print")
        printMessage(win.get(), o);
    else if (cmd == "feeds")
        answer = feedsDialog(win.get(), o);
    else if (cmd == "saved")
        answer = savedDialog(win.get(), o);
    else if (cmd == "apply-filter")
        win->applyFilter(o);
    else if (cmd == "auth") {
        QDialog login(win.get());
        login.setWindowTitle("Identificarse · Rustbird");
        auto layout = boxLayout<Col>(&login, 24, 24, 12);
        layout->addWidget(label(str(o, "email"), "title"));
        layout->addWidget(label("Servidores de esta sesión", "muted"));
        layout->addWidget(label(str(o, "imap") + "  " + str(o, "smtp")));
        QLineEdit pass;
        pass.setPlaceholderText(o["oauth"].toBool() ? "Token de acceso OAuth2 sin Bearer"
                                                    : "Contraseña de sesión");
        pass.setEchoMode(QLineEdit::Password);
        pass.setMinimumWidth(390);
        layout->addWidget(&pass);
        auto ok = button("Volver al mensaje", {}, "primary");
        ok->setDefault(true);
        layout->addWidget(ok);
        QObject::connect(ok, &QPushButton::clicked, &login, &QDialog::accept);
        if (login.exec())
            answer["password"] = pass.text();
    } else if (cmd == "delivery")
        answer = deliveryDialog(win.get(), o);
    else if (cmd == "backup") {
        auto parent = QFileDialog::getExistingDirectory(
            win.get(), "Guardar copia sin cifrar de todos los buzones en una carpeta nueva");
        if (!parent.isEmpty())
            answer["path"] = QDir(parent).filePath(
                "Rustbird-" + QDateTime::currentDateTime().toString("yyyyMMdd-HHmmss"));
    } else if (cmd == "google-request")
        answer = google::request(win.get(), o);
    else if (cmd == "google-settings")
        answer = google::settings(win.get(), o);
    else if (cmd == "google-calendars")
        answer = google::chooseCalendar(win.get(), o);
    else if (cmd == "dav-request")
        answer = davRequest(win.get(), o);
    else if (cmd == "dav-settings")
        answer = davDialog(win.get(), o);
    else if (cmd == "dav-review")
        answer = davReview(win.get(), o);
    else if (cmd == "dav-result")
        davResult(win.get(), o);
    else if (cmd == "sync-status")
        answer = syncStatusDialog(win.get(), o);
    else if (cmd == "schedule")
        win->schedule(o);
    else if (cmd == "notify")
        notifyNewMail();
    else if (cmd == "rules")
        answer = rulesDialog(win.get(), o);
    else if (cmd == "signature") {
        bool ok = false;
        auto signature = QInputDialog::getMultiLineText(
            win.get(), "Firma de la cuenta", "Texto para mensajes nuevos, respuestas y reenvíos",
            str(o, "signature"), &ok);
        if (ok)
            answer["signature"] = signature;
    } else if (cmd == "html")
        readHtml(win.get(), o);
    else if (cmd == "agenda")
        answer = agendaDialog(win.get(), o);
    else if (cmd == "compose")
        answer = win->compose(o, save, context);
    else if (cmd == "recover-compose") {
        QMessageBox box(QMessageBox::Question, "Redacción interrumpida", "", QMessageBox::NoButton,
                        win.get());
        box.setTextFormat(Qt::PlainText);
        box.setText("Hay un mensaje sin terminar. ¿Quieres revisarlo?\n\n" + str(o, "email") +
                    "\n" + str(o, "subject").left(120));
        QString note = "Solo podrás guardarla en Borradores. No se enviará ningún mensaje.";
        if (o["edit"].toBool())
            note += "\nAl guardar se sustituirá el borrador original si sigue disponible.";
        if (o["missing"].toBool())
            note += "\nTendrás que volver a añadir los adjuntos que faltan.";
        box.setInformativeText(note);
        auto later = box.addButton("Más tarde", QMessageBox::RejectRole);
        auto discard = box.addButton("Descartar copia", QMessageBox::DestructiveRole);
        auto review = box.addButton("Revisar borrador", QMessageBox::AcceptRole);
        if (o["damaged"].toBool()) {
            box.setText("La copia de recuperación está dañada.");
            box.setInformativeText("Puedes conservarla para revisarla más tarde o descartarla.");
            review->setEnabled(false);
        }
        box.setDefaultButton(review->isEnabled() ? review : later);
        box.setEscapeButton(later);
        box.exec();
        if (box.clickedButton() == review && review->isEnabled())
            answer["action"] = "review";
        else if (box.clickedButton() == discard)
            answer["action"] = "discard";
    } else if (cmd == "new-folder") {
        bool ok = false;
        auto name = QInputDialog::getText(win.get(), "Crear carpeta",
                                          "Nombre o ruta, por ejemplo Trabajo/Clientes",
                                          QLineEdit::Normal, {}, &ok);
        if (ok)
            answer["name"] = name;
    } else if (cmd == "import-tree")
        answer["path"] = QFileDialog::getExistingDirectory(
            win.get(), "Importar una carpeta de correo o copia de perfil");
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
    } else if (cmd == "quit") {
        win.reset();
        instance.reset();
    }
    output = QJsonDocument(answer).toJson(QJsonDocument::Compact);
    return output.constData();
}

extern "C" const char *rustbird_ui(const char *command, const char *input) {
    return dispatch(command, input, nullptr, nullptr);
}

extern "C" const char *rustbird_compose(const char *input, SaveComposition save,
                                        const void *context) {
    return dispatch("compose", input, save, context);
}
