#pragma once

#include <QObject>
#include <QStringList>
#include <QTimer>
#include <QtQmlIntegration/qqmlintegration.h>

class QDBusServiceWatcher;

// Knows when the drag wheel should stay away: while a full-screen window or an
// app from the user's list is in front. Holding Shift or Ctrl with the mouse
// button down is how many games are played. On Wayland only the compositor
// knows the active window, so a short KWin script reports it over D-Bus. Without
// KWin nothing is ever paused. App names are kept in memory only.
class ForegroundWatcher : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("Provided by the application")
    Q_PROPERTY(bool paused READ paused NOTIFY pausedChanged)
    // Apps that were in front lately, newest first, to choose from in Settings.
    Q_PROPERTY(QStringList recentApps READ recentApps NOTIFY recentAppsChanged)
    Q_PROPERTY(bool available READ available NOTIFY availableChanged)

public:
    static constexpr int kMaxRecentApps = 8;
    static constexpr int kLoadTries = 20; // 100 ms apart

    explicit ForegroundWatcher(QObject *parent = nullptr);
    ~ForegroundWatcher() override;

    bool paused() const { return m_paused; }
    QStringList recentApps() const { return m_recentApps; }
    bool available() const { return m_loaded; }

    void setRules(bool fullScreen, const QStringList &apps);
    // Loads the script, now and whenever KWin starts. `path` is the object that
    // exports io.github.beratkaanakcan.Nashi1.
    void start(const QString &path);
    void stop();

    // From the script: the active window; empty names when there is none.
    void setForeground(const QString &app, const QString &desktopFile, bool fullScreen);

    // The KWin script that calls ForegroundWindow on `service` and `path`.
    static QString script(const QString &service, const QString &path);

Q_SIGNALS:
    void pausedChanged();
    void recentAppsChanged();
    void availableChanged();

private:
    void load();
    void tryLoad();
    void setLoaded(bool on);
    void update();

    QDBusServiceWatcher *m_watcher = nullptr;
    QString m_path;
    QTimer m_retry;
    int m_triesLeft = 0;
    bool m_loaded = false;
    bool m_pauseFullScreen = true;
    QStringList m_pausedApps;
    QStringList m_recentApps;
    QStringList m_names; // of the active window, lower case
    bool m_fullScreen = false;
    bool m_paused = false;
};
