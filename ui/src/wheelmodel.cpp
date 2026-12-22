#include "wheelmodel.h"

#include <QJsonArray>

WheelModel::WheelModel(QObject *parent)
    : QAbstractListModel(parent)
{
}

QString WheelModel::normalizeMode(const QString &mode)
{
    const QString m = mode.trimmed().toLower();
    if (m == QLatin1String("tools") || m == QLatin1String("actions"))
        return m;
    return QStringLiteral("convert");
}

QString WheelModel::localizedTitle(const QJsonValue &title, const QString &language)
{
    if (title.isString())
        return title.toString();
    const QJsonObject obj = title.toObject();
    const QString wanted = obj.value(language).toString();
    if (!wanted.isEmpty())
        return wanted;
    const QString en = obj.value(QStringLiteral("en")).toString();
    if (!en.isEmpty())
        return en;
    return obj.isEmpty() ? QString() : obj.begin().value().toString();
}

bool WheelModel::hasOptionsForm(const QString &toolId)
{
    static const QStringList forms = {
        QStringLiteral("changeVideoSpeed"), QStringLiteral("trimVideo"),   QStringLiteral("trimAudio"),
        QStringLiteral("cropVideo"),        QStringLiteral("cropImage"),   QStringLiteral("editImage"),
        QStringLiteral("frameImage"),       QStringLiteral("redactImage"), QStringLiteral("redactVideo"),
        QStringLiteral("redactAudio"),      QStringLiteral("organizePDF"), QStringLiteral("annotateImage"),
        QStringLiteral("compress"),        QStringLiteral("splitVideo"),  QStringLiteral("videoSnapshots"),
        QStringLiteral("removeMetadata"),  QStringLiteral("createCollage"), QStringLiteral("normalizeAudio"),
        QStringLiteral("splitPDF"),        QStringLiteral("mergePDF"),    QStringLiteral("joinVideos"),
    };
    return forms.contains(toolId);
}

QList<WheelItem> WheelModel::buildItems(const QJsonObject &wheel, const QString &mode, const QString &language)
{
    const QString m = normalizeMode(mode);
    const QString kind = m == QLatin1String("convert") ? QStringLiteral("convert")
                         : m == QLatin1String("tools") ? QStringLiteral("tool")
                                                        : QStringLiteral("action");
    QList<WheelItem> items;
    const QJsonArray list = wheel.value(m).toArray();
    for (const QJsonValue &v : list) {
        const QJsonObject o = v.toObject();
        WheelItem item;
        item.id = o.value(QStringLiteral("id")).toString();
        if (item.id.isEmpty())
            continue;
        if (o.value(QStringLiteral("needs_editor")).toBool()) {
            if (kind != QLatin1String("tool") || !hasOptionsForm(item.id))
                continue; // no editor for it yet (docs/CLI-PROTOCOL.md)
            item.needsOptions = true;
        }
        item.kind = kind;
        item.title = localizedTitle(o.value(QStringLiteral("title")), language);
        if (item.title.isEmpty())
            item.title = kind == QLatin1String("convert") ? item.id.toUpper() : item.id;
        item.icon = o.value(QStringLiteral("icon")).toString();
        item.available = o.value(QStringLiteral("available")).toBool(true);
        for (const QJsonValue &mv : o.value(QStringLiteral("missing")).toArray())
            item.missing.append(mv.toString());
        items.append(item);
    }
    return items;
}

int WheelModel::rowCount(const QModelIndex &parent) const
{
    return parent.isValid() ? 0 : int(m_items.size());
}

QVariant WheelModel::data(const QModelIndex &index, int role) const
{
    if (!index.isValid() || index.row() >= m_items.size())
        return {};
    const WheelItem &it = m_items.at(index.row());
    switch (role) {
    case IdRole:
        return it.id;
    case KindRole:
        return it.kind;
    case Qt::DisplayRole:
    case TitleRole:
        return it.title;
    case IconRole:
        return it.icon;
    case AvailableRole:
        return it.available;
    case MissingRole:
        return it.missing.join(QStringLiteral(", "));
    case NeedsOptionsRole:
        return it.needsOptions;
    default:
        return {};
    }
}

QHash<int, QByteArray> WheelModel::roleNames() const
{
    return {{IdRole, "itemId"},       {KindRole, "kind"},           {TitleRole, "title"},
            {IconRole, "iconName"},   {AvailableRole, "available"}, {MissingRole, "missing"},
            {NeedsOptionsRole, "needsOptions"}};
}

void WheelModel::setMode(const QString &mode)
{
    const QString m = normalizeMode(mode);
    if (m == m_mode)
        return;
    m_mode = m;
    Q_EMIT modeChanged();
    rebuild();
}

void WheelModel::setLanguage(const QString &language)
{
    if (language == m_language)
        return;
    m_language = language;
    Q_EMIT languageChanged();
    rebuild();
}

void WheelModel::setWheel(const QJsonObject &wheel)
{
    m_wheel = wheel;
    m_hasData = true;
    rebuild();
}

void WheelModel::clear()
{
    m_wheel = {};
    m_hasData = false;
    rebuild();
}

QVariantMap WheelModel::get(int row) const
{
    if (row < 0 || row >= m_items.size())
        return {};
    const WheelItem &it = m_items.at(row);
    return {{QStringLiteral("itemId"), it.id},
            {QStringLiteral("kind"), it.kind},
            {QStringLiteral("title"), it.title},
            {QStringLiteral("iconName"), it.icon},
            {QStringLiteral("available"), it.available},
            {QStringLiteral("missing"), it.missing.join(QStringLiteral(", "))}};
}

int WheelModel::countFor(const QString &mode) const
{
    return int(visibleItems(mode).size());
}

void WheelModel::setHidden(const QHash<QString, QStringList> &hidden)
{
    if (hidden == m_hidden)
        return;
    m_hidden = hidden;
    rebuild();
}

QList<WheelItem> WheelModel::visibleItems(const QString &mode, bool *allHidden) const
{
    const QList<WheelItem> items = buildItems(m_wheel, mode, m_language);
    const QStringList hidden = m_hidden.value(normalizeMode(mode));
    QList<WheelItem> shown;
    for (const WheelItem &item : items) {
        if (!hidden.contains(item.id))
            shown.append(item);
    }
    // Without its actions the wheel could not even be used to open the folder.
    if (shown.isEmpty() && normalizeMode(mode) == QLatin1String("actions"))
        shown = items;
    if (allHidden)
        *allHidden = shown.isEmpty() && !items.isEmpty();
    return shown;
}

void WheelModel::rebuild()
{
    beginResetModel();
    m_items = visibleItems(m_mode, &m_allHidden);
    endResetModel();
    Q_EMIT countChanged();
}
