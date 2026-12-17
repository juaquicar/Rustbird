// Included inside namespace dav. Discovery can follow DAV properties only on
// the origin the user explicitly supplied. No redirects, guesses or DNS probes.
static QUrl reference(const QUrl &base, const QString &value) {
    if (value.isEmpty() || value.size() > 4096 || value.startsWith("//"))
        return {};
    const QUrl rel(value, QUrl::StrictMode);
    if (!safeUrl(rel))
        return {};
    auto target = base.resolved(rel);
    if (!safeUrl(target) || target.scheme() != base.scheme() || target.host() != base.host() ||
        target.port(443) != base.port(443))
        return {};
    target.setPort(base.port());
    return target;
}
static QByteArray discoveryQuery(bool cards) {
    return QByteArray("<d:propfind xmlns:d=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:") +
           (cards ? "carddav" : "caldav") +
           "\"><d:prop><d:resourcetype/><d:displayname/><d:current-user-principal/>" +
           (cards ? "<c:addressbook-home-set/>" : "<c:calendar-home-set/>") +
           "</d:prop></d:propfind>";
}
static Obj discovery(const QUrl &base, bool cards, const QByteArray &data) {
    Obj bad = failure("El servidor no ha proporcionado una lista válida de colecciones.");
    QXmlStreamReader xml(data);
    auto ns = cards ? "urn:ietf:params:xml:ns:carddav" : "urn:ietf:params:xml:ns:caldav";
    auto home = cards ? "addressbook-home-set" : "calendar-home-set";
    if (!nextChild(xml) || !element(xml, "multistatus"))
        return bad;
    QJsonArray options;
    QSet<QUrl> seen;
    QString principal, folder;
    int count = 0;
    while (nextChild(xml)) {
        if (!element(xml, "response") || ++count > maxEntries)
            return bad;
        QString href, caption, location, owner;
        bool matches = false;
        while (nextChild(xml)) {
            if (element(xml, "href") && href.isNull()) {
                href = xml.readElementText().trimmed();
                if (href.isEmpty())
                    return bad;
            } else if (element(xml, "propstat")) {
                QString status, title, where, who;
                Properties props;
                while (nextChild(xml)) {
                    if (element(xml, "status")) {
                        status = xml.readElementText().trimmed();
                    } else if (element(xml, "prop")) {
                        while (nextChild(xml)) {
                            const bool root = xml.namespaceUri() == ns && xml.name() == home;
                            if (element(xml, "displayname"))
                                title = xml.readElementText().trimmed();
                            else if (element(xml, "resourcetype")) {
                                if (!readType(xml, cards, props))
                                    return bad;
                            } else if (root || element(xml, "current-user-principal")) {
                                auto &value = root ? where : who;
                                while (nextChild(xml)) {
                                    if (element(xml, "href") && value.isEmpty())
                                        value = xml.readElementText().trimmed();
                                    else
                                        xml.skipCurrentElement();
                                }
                            } else
                                xml.skipCurrentElement();
                        }
                    } else
                        xml.skipCurrentElement();
                }
                if (status.section(' ', 1, 1) == "200") {
                    matches |= props.collection && props.expectedKind;
                    if (!title.isEmpty())
                        caption = title.left(160);
                    if (!where.isEmpty())
                        location = where;
                    if (!who.isEmpty())
                        owner = who;
                }
            } else
                xml.skipCurrentElement();
        }
        auto url = reference(base, href);
        if (url.isEmpty())
            return bad;
        const bool same = url == base || url.path() + "/" == base.path();
        if (same) {
            if (!location.isEmpty())
                folder = reference(base, location).toString(QUrl::FullyEncoded);
            if (!owner.isEmpty())
                principal = reference(base, owner).toString(QUrl::FullyEncoded);
        }
        if (!matches)
            continue;
        if (!same &&
            (!url.path().startsWith(base.path()) || url.path()
                                                        .mid(base.path().size())
                                                        .chopped(url.path().endsWith('/') ? 1 : 0)
                                                        .contains('/')))
            return bad;
        if (seen.contains(url) || options.size() >= 500)
            return bad;
        seen.insert(url);
        options.append(Obj{{"url", url.toString(QUrl::FullyEncoded)}, {"name", caption}});
    }
    if (nextChild(xml) || xml.hasError() || count == 0)
        return bad;
    return {{"collections", options}, {"principal", principal}, {"home", folder}};
}
