#include "foregroundwatcher.h"

#include <QDBusConnection>
#include <QDBusConnectionInterface>
#include <QDBusMessage>
#include <QDBusPendingCallWatcher>
#include <QDBusPendingReply>
#include <QDBusServiceWatcher>
#include <QDir>
#include <QFile>
#include <QLoggingCategory>
#include <QStandardPaths>

#include <algorithm>

Q_LOGGING_CATEGORY(lcForeground, "nashi.foreground")

namespace {
constexpr auto kKWin = "org.kde.KWin";
constexpr auto kPlugin = "nashi-foreground";

QDBusMessage scripting(const char *method)
{
    return QDBusMessage::createMethodCall(QLatin1String(kKWin), QStringLiteral("/Scripting"),
                                          QStringLiteral("org.kde.kwin.Scripting"), QLatin1String(method));
}

QString scriptDir()
{
    return QStandardPaths::writableLocation(QStandardPaths::CacheLocation) + QStringLiteral("/kwin");
}

QString scriptFile()
{
    return scriptDir() + QStringLiteral("/foreground.js");
}

bool isOwn(const QString &name)
{
    return name == QLatin1String("nashi") || name == QLatin1String("io.github.beratkaanakcan.nashi");
}

bool isDesktop(const QString &name)
{
    return name == QLatin1String("plasmashell") || name == QLatin1String("org.kde.plasmashell");
}

// Files are dragged out of these, also when they fill the screen.
bool holdsFiles(const QString &name)
{
    static const QStringList apps{
        QStringLiteral("org.kde.dolphin"),    QStringLiteral("dolphin"),    QStringLiteral("org.kde.krusader"), QStringLiteral("krusader"),
        QStringLiteral("org.gnome.nautilus"), QStringLiteral("nautilus"),   QStringLiteral("nemo"),
        QStringLiteral("thunar"),             QStringLiteral("pcmanfm-qt"), QStringLiteral("pcmanfm"),
    };
    return isDesktop(name) || apps.contains(name);
}
} // namespace

ForegroundWatcher::ForegroundWatcher(QObject *parent)
    : QObject(parent)
{
    m_retry.setSingleShot(true);
    m_retry.setInterval(100);
    connect(&m_retry, &QTimer::timeout, this, &ForegroundWatcher::tryLoad);
}

ForegroundWatcher::~ForegroundWatcher()
{
    stop();
}

QString ForegroundWatcher::script(const QString &service, const QString &path)
{
    // `service` is the unique bus name: a well-known name would let D-Bus start
    // Nashi again after it was closed.
    return QStringLiteral(R"JS((function () {
  var current = null;
  function send() {
    var w = workspace.activeWindow;
    callDBus("%1", "%2", "io.github.beratkaanakcan.Nashi1", "ForegroundWindow",
             w ? String(w.resourceClass) : "", w ? String(w.desktopFileName) : "", !!(w && w.fullScreen));
  }
  function follow(w) {
    if (current) {
      try { current.fullScreenChanged.disconnect(send); } catch (e) { /* the window is gone */ }
    }
    current = w;
    if (w)
      w.fullScreenChanged.connect(send);
    send();
  }
  workspace.windowActivated.connect(follow);
  follow(workspace.activeWindow);
})();
)JS")
        .arg(service, path);
}

void ForegroundWatcher::setRules(bool fullScreen, const QStringList &apps)
{
    m_pauseFullScreen = fullScreen;
    m_pausedApps.clear();
    for (const QString &app : apps)
        m_pausedApps.append(app.trimmed().toLower());
    update();
}

void ForegroundWatcher::start(const QString &path)
{
    m_path = path;
    QDBusConnection bus = QDBusConnection::sessionBus();
    if (!bus.isConnected())
        return;
    if (!m_watcher) {
        m_watcher = new QDBusServiceWatcher(QLatin1String(kKWin), bus, QDBusServiceWatcher::WatchForOwnerChange, this);
        connect(m_watcher, &QDBusServiceWatcher::serviceOwnerChanged, this,
                [this](const QString &, const QString &, const QString &owner) {
                    setLoaded(false);
                    if (!owner.isEmpty())
                        load();
                });
    }
    if (bus.interface()->isServiceRegistered(QLatin1String(kKWin)))
        load();
}

void ForegroundWatcher::load()
{
    m_retry.stop();
    QDBusConnection bus = QDBusConnection::sessionBus();
    QDir().mkpath(scriptDir());
    const QString file = scriptFile();
    QFile out(file);
    if (!out.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
        qCWarning(lcForeground) << "cannot write" << file;
        return;
    }
    out.write(script(bus.baseService(), m_path).toUtf8());
    out.close();

    // One left by a Nashi that was killed would report to nobody, and keeps the name.
    QDBusMessage unload = scripting("unloadScript");
    unload << QLatin1String(kPlugin);
    bus.asyncCall(unload);
    m_triesLeft = kLoadTries;
    tryLoad();
}

void ForegroundWatcher::tryLoad()
{
    --m_triesLeft;
    QDBusMessage loadScript = scripting("loadScript");
    loadScript << scriptFile() << QLatin1String(kPlugin);
    auto *pending = new QDBusPendingCallWatcher(QDBusConnection::sessionBus().asyncCall(loadScript), this);
    connect(pending, &QDBusPendingCallWatcher::finished, this, [this](QDBusPendingCallWatcher *call) {
        call->deleteLater();
        const QDBusPendingReply<int> id = *call;
        // KWin removes an unloaded script a moment later and refuses its name until then.
        if (!id.isError() && id.value() < 0 && m_triesLeft > 0) {
            m_retry.start();
            return;
        }
        if (id.isError() || id.value() < 0) {
            qCWarning(lcForeground) << "KWin refused the script:" << id.error().message();
            return;
        }
        QDBusConnection::sessionBus().asyncCall(QDBusMessage::createMethodCall(
            QLatin1String(kKWin), QStringLiteral("/Scripting/Script%1").arg(id.value()),
            QStringLiteral("org.kde.kwin.Script"), QStringLiteral("run")));
        setLoaded(true);
    });
}

void ForegroundWatcher::stop()
{
    if (!m_loaded)
        return;
    QDBusMessage unload = scripting("unloadScript");
    unload << QLatin1String(kPlugin);
    QDBusConnection::sessionBus().send(unload);
    setLoaded(false);
}

void ForegroundWatcher::setLoaded(bool on)
{
    if (on == m_loaded)
        return;
    m_loaded = on;
    if (!on)
        setForeground(QString(), QString(), false);
    Q_EMIT availableChanged();
}

void ForegroundWatcher::setForeground(const QString &app, const QString &desktopFile, bool fullScreen)
{
    m_names.clear();
    for (const QString &name : {app, desktopFile}) {
        const QString n = name.trimmed().toLower();
        if (!n.isEmpty() && !m_names.contains(n))
            m_names.append(n);
    }
    m_fullScreen = fullScreen;
    const QString shown = desktopFile.trimmed().isEmpty() ? app.trimmed() : desktopFile.trimmed();
    const auto cannotPause = [](const QString &name) { return isOwn(name) || isDesktop(name); };
    if (!m_names.isEmpty() && std::none_of(m_names.cbegin(), m_names.cend(), cannotPause)
        && m_recentApps.value(0) != shown) {
        m_recentApps.removeAll(shown);
        m_recentApps.prepend(shown);
        while (m_recentApps.size() > kMaxRecentApps)
            m_recentApps.removeLast();
        Q_EMIT recentAppsChanged();
    }
    update();
}

void ForegroundWatcher::update()
{
    bool chosen = false;
    bool exempt = false;
    for (const QString &name : std::as_const(m_names)) {
        chosen = chosen || m_pausedApps.contains(name);
        exempt = exempt || holdsFiles(name) || isOwn(name);
    }
    const bool paused = chosen || (m_pauseFullScreen && m_fullScreen && !exempt);
    if (paused == m_paused)
        return;
    m_paused = paused;
    Q_EMIT pausedChanged();
}
