#pragma once

#include <QAbstractListModel>
#include <QHash>
#include <QJsonObject>
#include <QList>
#include <QStringList>
#include <QtQmlIntegration/qqmlintegration.h>

struct WheelItem
{
    QString id;
    QString kind; // "convert" | "tool" | "action"
    QString title;
    QString icon;
    bool available = true;
    QStringList missing;
    // An editor tool that runs after the options dialog (OptionsWindow.qml).
    bool needsOptions = false;
};

// Wheel items for one mode, built from `nashi-cli wheel --json`.
class WheelModel : public QAbstractListModel
{
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("Provided by the application")

    Q_PROPERTY(QString mode READ mode WRITE setMode NOTIFY modeChanged)
    Q_PROPERTY(QString language READ language WRITE setLanguage NOTIFY languageChanged)
    Q_PROPERTY(int count READ rowCount NOTIFY countChanged)
    Q_PROPERTY(bool hasData READ hasData NOTIFY countChanged)
    // The wheel is empty only because the user hid everything it would show.
    Q_PROPERTY(bool allHidden READ allHidden NOTIFY countChanged)

public:
    enum Roles { IdRole = Qt::UserRole + 1, KindRole, TitleRole, IconRole, AvailableRole, MissingRole, NeedsOptionsRole };

    explicit WheelModel(QObject *parent = nullptr);

    // Pure builder (unit-tested): picks the list for `mode` ("convert",
    // "tools", "actions"), drops tools with needs_editor, localises titles.
    static QList<WheelItem> buildItems(const QJsonObject &wheel, const QString &mode, const QString &language);
    // Localised title from either a plain string or an {"en","tr","fr"} object.
    static QString localizedTitle(const QJsonValue &title, const QString &language);
    static QString normalizeMode(const QString &mode);
    // Editor tools (`needs_editor`) that OptionsWindow.qml has a form for.
    // Others stay hidden until their visual editor exists.
    static bool hasOptionsForm(const QString &toolId);

    int rowCount(const QModelIndex &parent = QModelIndex()) const override;
    QVariant data(const QModelIndex &index, int role) const override;
    QHash<int, QByteArray> roleNames() const override;

    QString mode() const { return m_mode; }
    void setMode(const QString &mode);
    QString language() const { return m_language; }
    void setLanguage(const QString &language);
    bool hasData() const { return m_hasData; }
    bool allHidden() const { return m_allHidden; }
    // Ids to leave out, by mode.
    void setHidden(const QHash<QString, QStringList> &hidden);

    void setWheel(const QJsonObject &wheel);
    void clear();
    const QList<WheelItem> &items() const { return m_items; }
    Q_INVOKABLE QVariantMap get(int row) const;
    Q_INVOKABLE int countFor(const QString &mode) const;

Q_SIGNALS:
    void modeChanged();
    void languageChanged();
    void countChanged();

private:
    void rebuild();
    QList<WheelItem> visibleItems(const QString &mode, bool *allHidden = nullptr) const;

    QJsonObject m_wheel;
    bool m_hasData = false;
    bool m_allHidden = false;
    QHash<QString, QStringList> m_hidden;
    QString m_mode = QStringLiteral("convert");
    QString m_language = QStringLiteral("en");
    QList<WheelItem> m_items;
};
