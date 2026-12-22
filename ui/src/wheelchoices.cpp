#include "wheelchoices.h"

#include "wheelmodel.h"
#include "wheelquery.h"

#include <QHash>
#include <QJsonArray>
#include <QLoggingCategory>
#include <QSet>

Q_LOGGING_CATEGORY(lcChoices, "nashi.wheelchoices")

namespace {
enum Group { General, Images, Documents, Spreadsheets, Audio, Video, Archives, Subtitles, GroupCount };

QString groupTitle(int group)
{
    switch (group) {
    case Images:
        return WheelChoices::tr("Images");
    case Documents:
        return WheelChoices::tr("Documents");
    case Spreadsheets:
        return WheelChoices::tr("Spreadsheets");
    case Audio:
        return WheelChoices::tr("Audio");
    case Video:
        return WheelChoices::tr("Video");
    case Archives:
        return WheelChoices::tr("Archives");
    case Subtitles:
        return WheelChoices::tr("Subtitles");
    default:
        return WheelChoices::tr("General");
    }
}

Group groupOfCategory(const QString &category)
{
    static const QHash<QString, Group> groups{
        {QStringLiteral("image"), Images},         {QStringLiteral("spreadsheet"), Spreadsheets},
        {QStringLiteral("audio"), Audio},          {QStringLiteral("video"), Video},
        {QStringLiteral("gif"), Video},            {QStringLiteral("archive"), Archives},
        {QStringLiteral("subtitle"), Subtitles},
    };
    return groups.value(category, Documents);
}

// A tool that serves several kinds of files belongs to no kind.
Group groupOfTool(const QString &id, const QJsonArray &formats)
{
    QSet<Group> served;
    for (const QJsonValue &v : formats) {
        const QJsonObject f = v.toObject();
        for (const char *list : {"single_tools", "multiple_tools"}) {
            if (f.value(QLatin1String(list)).toArray().contains(id))
                served.insert(groupOfCategory(f.value(QStringLiteral("category")).toString()));
        }
    }
    return served.size() == 1 ? *served.cbegin() : General;
}
} // namespace

WheelChoices::WheelChoices(QObject *parent)
    : QObject(parent)
{
}

void WheelChoices::setLanguage(const QString &language)
{
    if (language == m_language)
        return;
    m_language = language;
    Q_EMIT changed();
}

QVariantList WheelChoices::build(const QJsonObject &catalog, const QString &mode, const QString &language)
{
    QVariantList grouped[GroupCount];
    const auto add = [&grouped](Group group, const QString &id, const QString &title) {
        grouped[group].append(QVariantMap{{QStringLiteral("id"), id}, {QStringLiteral("title"), title}});
    };
    const QJsonArray formats = catalog.value(QStringLiteral("formats")).toArray();
    const QString m = WheelModel::normalizeMode(mode);
    if (m == QLatin1String("convert")) {
        QStringList targets;
        QHash<QString, Group> groups;
        for (const QJsonValue &v : formats) {
            const QJsonObject f = v.toObject();
            groups.insert(f.value(QStringLiteral("ext")).toString(),
                          groupOfCategory(f.value(QStringLiteral("category")).toString()));
            const QJsonArray unsupported = f.value(QStringLiteral("unsupported_targets")).toArray();
            for (const QJsonValue &t : f.value(QStringLiteral("targets")).toArray()) {
                if (!unsupported.contains(t) && !targets.contains(t.toString()))
                    targets.append(t.toString());
            }
        }
        for (const QString &t : std::as_const(targets))
            add(groups.value(t, Documents), t, t.toUpper());
    } else {
        const bool tools = m == QLatin1String("tools");
        for (const QJsonValue &v : catalog.value(m).toArray()) {
            const QJsonObject o = v.toObject();
            const QString id = o.value(QStringLiteral("id")).toString();
            if (id.isEmpty() || (o.value(QStringLiteral("needs_editor")).toBool() && !WheelModel::hasOptionsForm(id)))
                continue;
            add(tools ? groupOfTool(id, formats) : General, id,
                WheelModel::localizedTitle(o.value(QStringLiteral("title")), language));
        }
    }
    QVariantList out;
    for (int g = 0; g < GroupCount; ++g) {
        if (!grouped[g].isEmpty()) {
            out.append(QVariantMap{{QStringLiteral("title"), m == QLatin1String("actions") ? QString() : groupTitle(g)},
                                   {QStringLiteral("items"), grouped[g]}});
        }
    }
    return out;
}

void WheelChoices::load()
{
    if (ready() || m_loading)
        return;
    m_loading = true;
    CliCall::run(this, m_program, {QStringLiteral("catalog"), QStringLiteral("--json")},
                 [this](bool ok, const QJsonObject &catalog, const QString &error) {
                     m_loading = false;
                     if (!ok) {
                         qCWarning(lcChoices) << "no catalog:" << error;
                         return;
                     }
                     m_catalog = catalog;
                     Q_EMIT changed();
                 });
}
