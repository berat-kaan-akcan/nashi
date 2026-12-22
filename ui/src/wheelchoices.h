#pragma once

#include <QJsonObject>
#include <QObject>
#include <QVariantList>
#include <QtQmlIntegration/qqmlintegration.h>

// Everything the drag wheel can show, grouped for Settings, where items can be
// hidden. Built from `nashi-cli catalog --json`.
class WheelChoices : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("Provided by the application")
    Q_PROPERTY(bool ready READ ready NOTIFY changed)

public:
    explicit WheelChoices(QObject *parent = nullptr);

    void setProgram(const QString &program) { m_program = program; }
    void setLanguage(const QString &language);
    bool ready() const { return !m_catalog.isEmpty(); }

    // [{title, items: [{id, title}]}]; empty groups are left out.
    static QVariantList build(const QJsonObject &catalog, const QString &mode, const QString &language);
    Q_INVOKABLE QVariantList groups(const QString &mode) const { return build(m_catalog, mode, m_language); }
    // Reads the catalog once.
    Q_INVOKABLE void load();

Q_SIGNALS:
    void changed();

private:
    QString m_program;
    QString m_language = QStringLiteral("en");
    QJsonObject m_catalog;
    bool m_loading = false;
};
