#include "foregroundwatcher.h"

#include <QDBusConnection>
#include <QJSEngine>
#include <QProcess>
#include <QSignalSpy>
#include <QStandardPaths>
#include <QTest>
#include <QTimer>

// KWin's /Scripting: a script that was unloaded is only gone a moment later,
// and until then loading one with the same name is refused with -1.
class FakeKWin : public QObject
{
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "org.kde.kwin.Scripting")
public:
    QStringList loaded;
    bool stuck = false;
    int loadCalls = 0;
public Q_SLOTS:
    bool unloadScript(const QString &name)
    {
        if (!loaded.contains(name))
            return false;
        if (!stuck)
            QTimer::singleShot(50, this, [this, name] { loaded.removeAll(name); });
        return true;
    }
    int loadScript(const QString &, const QString &name)
    {
        ++loadCalls;
        if (loaded.contains(name))
            return -1;
        loaded.append(name);
        return 0;
    }
};

class TestForeground : public QObject
{
    Q_OBJECT
    QProcess m_daemon; // a bus of our own, never the user's
    QString m_noBus;

    bool startBus()
    {
        const QString program = QStandardPaths::findExecutable(QStringLiteral("dbus-daemon"));
        if (program.isEmpty())
            return false;
        m_daemon.start(program, {QStringLiteral("--session"), QStringLiteral("--nofork"), QStringLiteral("--print-address")});
        if (!m_daemon.waitForReadyRead(5000))
            return false;
        // Before the first use of QDBusConnection::sessionBus().
        qputenv("DBUS_SESSION_BUS_ADDRESS", m_daemon.readLine().trimmed());
        return QDBusConnection::sessionBus().isConnected();
    }

private Q_SLOTS:
    void initTestCase()
    {
        if (!startBus())
            m_noBus = QStringLiteral("no dbus-daemon");
    }

    void cleanupTestCase()
    {
        m_daemon.kill();
        m_daemon.waitForFinished();
    }

    // A Nashi that was killed leaves its script in KWin.
    void replacesTheScriptOfANashiThatWasKilled()
    {
        if (!m_noBus.isEmpty())
            QSKIP(qPrintable(m_noBus));
        FakeKWin kwin;
        kwin.loaded = {QStringLiteral("nashi-foreground")};
        QDBusConnection bus = QDBusConnection::connectToBus(QDBusConnection::SessionBus, QStringLiteral("fake-kwin"));
        QVERIFY(bus.registerObject(QStringLiteral("/Scripting"), &kwin, QDBusConnection::ExportAllSlots));
        QVERIFY(bus.registerService(QStringLiteral("org.kde.KWin")));

        ForegroundWatcher w;
        w.start(QStringLiteral("/n"));
        QTRY_VERIFY(w.available());
        QCOMPARE(kwin.loaded, QStringList{QStringLiteral("nashi-foreground")});
        const int calls = kwin.loadCalls;
        QTest::qWait(300);
        QCOMPARE(kwin.loadCalls, calls); // no more once it is loaded

        w.stop();
        QTRY_VERIFY(kwin.loaded.isEmpty());
        QVERIFY(!w.available());
        bus.unregisterService(QStringLiteral("org.kde.KWin"));
        bus.unregisterObject(QStringLiteral("/Scripting"));
    }

    void givesUpWhenKWinKeepsRefusing()
    {
        if (!m_noBus.isEmpty())
            QSKIP(qPrintable(m_noBus));
        FakeKWin kwin;
        kwin.loaded = {QStringLiteral("nashi-foreground")};
        kwin.stuck = true;
        QDBusConnection bus = QDBusConnection::connectToBus(QDBusConnection::SessionBus, QStringLiteral("fake-kwin"));
        QVERIFY(bus.registerObject(QStringLiteral("/Scripting"), &kwin, QDBusConnection::ExportAllSlots));
        QVERIFY(bus.registerService(QStringLiteral("org.kde.KWin")));

        ForegroundWatcher w;
        w.start(QStringLiteral("/n"));
        QTRY_COMPARE(kwin.loadCalls, ForegroundWatcher::kLoadTries);
        QTest::qWait(300);
        QCOMPARE(kwin.loadCalls, ForegroundWatcher::kLoadTries);
        QVERIFY(!w.available());
        bus.unregisterService(QStringLiteral("org.kde.KWin"));
        bus.unregisterObject(QStringLiteral("/Scripting"));
    }

    void fullScreenWindowsPauseTheWheel()
    {
        ForegroundWatcher w;
        QSignalSpy changed(&w, &ForegroundWatcher::pausedChanged);
        QVERIFY(!w.paused());
        w.setForeground(QStringLiteral("game"), QString(), false);
        QVERIFY(!w.paused());
        w.setForeground(QStringLiteral("game"), QString(), true);
        QVERIFY(w.paused());
        w.setForeground(QString(), QString(), false);
        QVERIFY(!w.paused());
        QCOMPARE(changed.count(), 2);
        w.setForeground(QStringLiteral("game"), QString(), true);
        w.setRules(false, {});
        QVERIFY(!w.paused());
    }

    // Files are dragged out of file managers, also full screen ones.
    void fileManagersAndNashiAreNotPausedByFullScreen()
    {
        ForegroundWatcher w;
        for (const char *app : {"org.kde.dolphin", "org.gnome.Nautilus", "plasmashell", "nashi"}) {
            w.setForeground(QString::fromLatin1(app), QString::fromLatin1(app), true);
            QVERIFY2(!w.paused(), app);
        }
        w.setForeground(QStringLiteral("nashi"), QStringLiteral("io.github.beratkaanakcan.Nashi"), true);
        QVERIFY(!w.paused());
        // Choosing one by hand still counts.
        w.setRules(true, {QStringLiteral("org.kde.dolphin")});
        w.setForeground(QStringLiteral("dolphin"), QStringLiteral("org.kde.dolphin"), false);
        QVERIFY(w.paused());
    }

    void chosenAppsMatchTheWholeNameInAnyCase()
    {
        ForegroundWatcher w;
        w.setRules(false, {QStringLiteral("Blender")});
        w.setForeground(QStringLiteral("blender"), QString(), false);
        QVERIFY(w.paused());
        w.setForeground(QStringLiteral("blender-launcher"), QString(), false);
        QVERIFY(!w.paused());
        w.setForeground(QStringLiteral("x"), QStringLiteral("blender"), false);
        QVERIFY(w.paused());
    }

    void recentAppsAreNewestFirstWithoutNashiAndTheDesktop()
    {
        ForegroundWatcher w;
        w.setForeground(QStringLiteral("a"), QStringLiteral("org.a"), false);
        w.setForeground(QStringLiteral("b"), QString(), false);
        w.setForeground(QStringLiteral("nashi"), QStringLiteral("io.github.beratkaanakcan.Nashi"), false);
        w.setForeground(QStringLiteral("plasmashell"), QStringLiteral("org.kde.plasmashell"), false);
        w.setForeground(QString(), QString(), false);
        QCOMPARE(w.recentApps(), (QStringList{QStringLiteral("b"), QStringLiteral("org.a")}));
        w.setForeground(QStringLiteral("a"), QStringLiteral("org.a"), false);
        QCOMPARE(w.recentApps(), (QStringList{QStringLiteral("org.a"), QStringLiteral("b")}));
        for (int i = 0; i < 20; ++i)
            w.setForeground(QStringLiteral("app%1").arg(i), QString(), false);
        QCOMPARE(w.recentApps().size(), ForegroundWatcher::kMaxRecentApps);
        QCOMPARE(w.recentApps().constFirst(), QStringLiteral("app19"));
    }

    // The script against stand-ins for KWin's objects.
    void scriptReportsTheActiveWindowAndItsFullScreenState()
    {
        QJSEngine js;
        const QJSValue setup = js.evaluate(QStringLiteral(R"JS(
            var calls = [];
            function callDBus() { calls.push(Array.prototype.slice.call(arguments).join("|")); }
            function Signal() {
              var self = this; self.slots = [];
              self.connect = function (f) { self.slots.push(f); };
              self.disconnect = function (f) { self.slots.splice(self.slots.indexOf(f), 1); };
              self.emit = function (a) { self.slots.slice().forEach(function (f) { f(a); }); };
            }
            function Win(app, desktop) {
              this.resourceClass = app; this.desktopFileName = desktop; this.fullScreen = false;
              this.fullScreenChanged = new Signal();
            }
            var one = new Win("one", "org.one"), two = new Win("two", "");
            var workspace = { activeWindow: one, windowActivated: new Signal() };
            function activate(w) { workspace.activeWindow = w; workspace.windowActivated.emit(w); }
        )JS"));
        QVERIFY2(!setup.isError(), qPrintable(setup.toString()));
        const QJSValue run = js.evaluate(ForegroundWatcher::script(QStringLiteral(":1.7"), QStringLiteral("/n")));
        QVERIFY2(!run.isError(), qPrintable(run.toString()));
        const auto calls = [&] { return js.evaluate(QStringLiteral("var c = calls; calls = []; c")).toVariant().toStringList(); };
        const QString to = QStringLiteral(":1.7|/n|io.github.beratkaanakcan.Nashi1|ForegroundWindow|");
        QCOMPARE(calls(), QStringList{to + QStringLiteral("one|org.one|false")});
        js.evaluate(QStringLiteral("one.fullScreen = true; one.fullScreenChanged.emit()"));
        QCOMPARE(calls(), QStringList{to + QStringLiteral("one|org.one|true")});
        js.evaluate(QStringLiteral("activate(two)"));
        QCOMPARE(calls(), QStringList{to + QStringLiteral("two||false")});
        js.evaluate(QStringLiteral("one.fullScreenChanged.emit()")); // no longer followed
        QCOMPARE(calls(), QStringList());
        js.evaluate(QStringLiteral("activate(null)"));
        QCOMPARE(calls(), QStringList{to + QStringLiteral("||false")});
    }
};

QTEST_GUILESS_MAIN(TestForeground)
#include "tst_foreground.moc"
