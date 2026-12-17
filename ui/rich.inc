// Build a small, passive HTML subset before giving any message or clipboard
// content to Qt. Only literal tags and locally chosen styles can reach setHtml.
static QString passiveHtml(const QString &source) {
    static const QSet<QString> tags{
        "p", "div", "span", "b", "strong", "i", "em", "u", "s", "strike", "sub", "sup",
        "pre", "code", "blockquote", "ul", "ol", "li", "h1", "h2", "h3", "h4", "h5", "h6"};
    QString result, skip;
    QStringList opened;
    const bool qtWriter = source.contains("name=\"qrichtext\"");
    int pos = 0;
    while (pos < source.size()) {
        int start = source.indexOf('<', pos);
        if (skip.isEmpty())
            result += source.midRef(pos, start < 0 ? -1 : start - pos);
        if (start < 0)
            break;
        if (source.midRef(start, 4) == "<!--") {
            int end = source.indexOf("-->", start + 4);
            if (end < 0)
                break;
            pos = end + 3;
            continue;
        }
        int end = source.indexOf('>', start + 1);
        if (end < 0) {
            if (skip.isEmpty())
                result += source.mid(start).toHtmlEscaped();
            break;
        }
        pos = end + 1;
        bool closing = source.at(start + 1) == '/';
        int first = start + (closing ? 2 : 1), last = first;
        while (last < end && source.at(last).isLetterOrNumber())
            ++last;
        QString tag = source.mid(first, last - first).toLower();
        if (!skip.isEmpty()) {
            if (closing && tag == skip)
                skip.clear();
            continue;
        }
        if (!closing && (tag == "style" || tag == "script" || tag == "head" || tag == "iframe")) {
            skip = tag;
            continue;
        }
        if ((tag == "br" && !closing) || (tag == "tr" && closing))
            result += "<br/>";
        else if (tag == "hr" && !closing)
            result += "<hr/>";
        else if ((tag == "td" || tag == "th") && closing)
            result += " ";
        else if (closing) {
            int index = opened.lastIndexOf(tag);
            if (index >= 0)
                while (opened.size() > index)
                    result += "</" + opened.takeLast() + ">";
        } else if (tags.contains(tag) && opened.size() < 64) {
            opened.append(tag);
            result += "<" + tag;
            if (qtWriter && (tag == "p" || tag == "li")) {
                // Preserve repeated spaces, indentation and intentionally empty paragraphs.
                result += " style=\"white-space:pre-wrap; margin:0;";
                if (source.midRef(last, end - last).contains("-qt-paragraph-type:empty"))
                    result += "-qt-paragraph-type:empty;";
                result += "\"";
            } else if (tag == "span") {
                // Qt's own HTML writer uses styled spans for the three inline commands.
                QString attrs = source.mid(last, end - last).toLower().remove(' ');
                QString style;
                if (attrs.contains("font-weight:600") || attrs.contains("font-weight:700") ||
                    attrs.contains("font-weight:bold"))
                    style += "font-weight:600;";
                if (attrs.contains("font-style:italic"))
                    style += "font-style:italic;";
                if (attrs.contains("text-decoration:underline"))
                    style += "text-decoration:underline;";
                if (!style.isEmpty())
                    result += " style=\"" + style + "\"";
            }
            result += ">";
        }
    }
    while (!opened.isEmpty())
        result += "</" + opened.takeLast() + ">";
    return result;
}

class OfflineDocument final : public QTextDocument {
  public:
    using QTextDocument::QTextDocument;

  protected:
    QVariant loadResource(int, const QUrl &) override { return QByteArray(); }
};

class MessageText final : public QTextEdit {
  public:
    MessageText() {
        setDocument(new OfflineDocument(this));
        setObjectName("messageText");
        setAccessibleName("Cuerpo del mensaje");
    }

  protected:
    bool canInsertFromMimeData(const QMimeData *data) const override {
        return data->hasText() || (acceptRichText() && data->hasHtml());
    }
    void insertFromMimeData(const QMimeData *data) override {
        if (acceptRichText() && data->hasHtml()) {
            auto safe = passiveHtml(data->html());
            if (!safe.trimmed().isEmpty()) {
                insertHtml(safe);
                return;
            }
        }
        if (data->hasText())
            insertPlainText(data->text());
    }
};

static void readHtml(QWidget *parent, const Obj &o) {
    QDialog dialog(parent);
    dialog.setWindowTitle("Mensaje con formato · Rustbird");
    dialog.resize(780, 590);
    auto layout = boxLayout<Col>(&dialog, 22, 20, 12);
    auto subject = label(str(o, "subject"), "title");
    subject->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    layout->addWidget(subject);
    layout->addWidget(label("Imágenes, enlaces activos y contenido externo bloqueados", "notice"));
    auto text = new MessageText;
    text->setReadOnly(true);
    text->setHtml(passiveHtml(str(o, "html")));
    layout->addWidget(text, 1);
    auto close = button("Cerrar", {}, "chip");
    layout->addWidget(close, 0, Qt::AlignRight);
    QObject::connect(close, &QPushButton::clicked, &dialog, &QDialog::reject);
    dialog.exec();
}

class RichEditor final : public QWidget {
    MessageText *text = new MessageText;
    QPushButton *formatted = button("Con formato", {}, "chip");
    QWidget *tools = new QWidget;
    std::function<void()> changed;

    void mode(bool rich) {
        if (!rich) {
            QMessageBox box(QMessageBox::Question, "Pasar a texto plano",
                            "Se quitará el formato del mensaje. ¿Quieres continuar?",
                            QMessageBox::NoButton, this);
            auto cancel = box.addButton("Cancelar", QMessageBox::RejectRole);
            auto convert = box.addButton("Usar texto plano", QMessageBox::AcceptRole);
            box.setDefaultButton(cancel);
            box.exec();
            if (box.clickedButton() != convert) {
                formatted->setChecked(true);
                return;
            }
            text->setPlainText(plain());
        }
        text->setAcceptRichText(rich);
        tools->setVisible(rich);
        text->setFocus();
        if (changed)
            changed();
    }

    void list(QTextListFormat::Style style) {
        auto cursor = text->textCursor();
        if (cursor.currentList() && cursor.currentList()->format().style() == style)
            cursor.setBlockFormat(QTextBlockFormat());
        else
            cursor.createList(style);
        text->setTextCursor(cursor);
        text->setFocus();
    }

  public:
    RichEditor(QString initialText, QString initialHtml) {
        auto col = boxLayout<Col>(this, 0, 0, 8);
        auto row = boxLayout<Row>(nullptr, 0, 0, 8);
        auto bar = boxLayout<Row>(tools, 0, 0, 4);
        auto bold = button("N", {}, "chip", "Negrita (Ctrl+B)");
        auto italic = button("C", {}, "chip", "Cursiva (Ctrl+I)");
        auto underline = button("S", {}, "chip", "Subrayado (Ctrl+U)");
        auto bullets = button("• Lista", {}, "chip", "Lista con viñetas");
        auto numbers = button("1. Lista", {}, "chip", "Lista numerada");
        bold->setStyleSheet("font-weight:bold;");
        italic->setStyleSheet("font-style:italic;");
        underline->setStyleSheet("text-decoration:underline;");
        bold->setShortcut(QKeySequence::Bold);
        italic->setShortcut(QKeySequence::Italic);
        underline->setShortcut(QKeySequence::Underline);
        for (auto item : {bold, italic, underline, bullets, numbers}) {
            item->setCheckable(true);
            item->setFocusPolicy(Qt::NoFocus);
            bar->addWidget(item);
        }
        formatted->setCheckable(true);
        row->addWidget(formatted);
        row->addWidget(tools);
        row->addStretch();
        col->addLayout(row);
        col->addWidget(text, 1);
        setFocusProxy(text);
        text->setPlaceholderText("Escribe tu mensaje…");
        if (!initialHtml.isEmpty())
            text->setHtml(passiveHtml(initialHtml));
        bool rich = !initialHtml.isEmpty() && (!text->document()->isEmpty() || initialText.isEmpty());
        formatted->setChecked(rich);
        text->setAcceptRichText(rich);
        tools->setVisible(rich);
        if (!rich)
            text->setPlainText(initialText);
        connect(formatted, &QPushButton::clicked, this, &RichEditor::mode);
        connect(bold, &QPushButton::clicked, this, [this](bool on) {
            text->setFontWeight(on ? QFont::Bold : QFont::Normal);
        });
        connect(italic, &QPushButton::clicked, text, &QTextEdit::setFontItalic);
        connect(underline, &QPushButton::clicked, text, &QTextEdit::setFontUnderline);
        connect(bullets, &QPushButton::clicked, this, [this] { list(QTextListFormat::ListDisc); });
        connect(numbers, &QPushButton::clicked, this, [this] { list(QTextListFormat::ListDecimal); });
        auto sync = [this, bold, italic, underline, bullets, numbers] {
            bold->setChecked(text->fontWeight() >= QFont::DemiBold);
            italic->setChecked(text->fontItalic());
            underline->setChecked(text->fontUnderline());
            auto current = text->textCursor().currentList();
            bullets->setChecked(current && current->format().style() == QTextListFormat::ListDisc);
            numbers->setChecked(current && current->format().style() == QTextListFormat::ListDecimal);
        };
        connect(text, &QTextEdit::cursorPositionChanged, this, sync);
        connect(text, &QTextEdit::currentCharFormatChanged, this, sync);
        connect(text, &QTextEdit::textChanged, this, [this, sync] {
            sync();
            if (changed)
                changed();
        });
        sync();
    }
    QString plain() const {
        if (!text->acceptRichText())
            return text->toPlainText();
        QString body;
        for (auto block = text->document()->begin(); block.isValid(); block = block.next()) {
            if (block.blockNumber())
                body += '\n';
            if (auto list = block.textList())
                body += list->format().style() == QTextListFormat::ListDecimal
                            ? list->itemText(block) + " "
                            : "- ";
            body += block.text();
        }
        return body.replace(QChar::LineSeparator, '\n').replace(QChar::Nbsp, ' ');
    }
    QString html() const { return formatted->isChecked() ? text->toHtml() : QString(); }
    void watchEdits(std::function<void()> callback) { changed = std::move(callback); }
};
