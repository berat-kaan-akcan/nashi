#include "selection.h"
#include "wheelchoices.h"
#include "wheelmodel.h"
#include "wheelquery.h"

#include <QJsonArray>
#include <QJsonDocument>
#include <QSignalSpy>
#include <QTest>

namespace {
QJsonObject sampleWheel()
{
    return QJsonDocument::fromJson(R"({
      "files": [{"path": "/a.mp4", "ext": "mp4", "category": "video"}],
      "convert": [{"id": "mp3", "title": "MP3", "available": true},
                  {"id": "webm", "title": "WEBM", "available": false, "missing": ["ffmpeg"]},
                  {"title": "no id"}],
      "tools": [{"id": "compress", "title": {"en": "Compress", "tr": "Sıkıştır", "fr": "Compresser"}, "icon": "compress", "available": true, "needs_editor": false},
                {"id": "trim", "title": {"en": "Trim", "tr": "Kırp"}, "available": true, "needs_editor": true},
                {"id": "removeMetadata", "title": {"en": "Remove Metadata"}, "available": false, "missing": ["exiftool", "qpdf"]}],
      "actions": [{"id": "copyPath", "title": {"en": "Copy Path", "tr": "Yolu Kopyala"}, "icon": "edit-copy"}]
    })").object();
}
} // namespace

class TestWheelModel : public QObject
{
    Q_OBJECT
private Q_SLOTS:
    void convertList()
    {
        const auto items = WheelModel::buildItems(sampleWheel(), QStringLiteral("convert"), QStringLiteral("en"));
        QCOMPARE(items.size(), 2); // entry without id dropped
        QCOMPARE(items.at(0).id, QStringLiteral("mp3"));
        QCOMPARE(items.at(0).kind, QStringLiteral("convert"));
        QCOMPARE(items.at(0).title, QStringLiteral("MP3"));
        QVERIFY(items.at(0).available);
        QVERIFY(!items.at(1).available);
        QCOMPARE(items.at(1).missing, QStringList{QStringLiteral("ffmpeg")});
    }

    void toolsHideEditorsAndLocalise()
    {
        const auto tr = WheelModel::buildItems(sampleWheel(), QStringLiteral("tools"), QStringLiteral("tr"));
        QCOMPARE(tr.size(), 2);
        QCOMPARE(tr.at(0).id, QStringLiteral("compress"));
        QCOMPARE(tr.at(0).title, QStringLiteral("Sıkıştır"));
        QCOMPARE(tr.at(0).kind, QStringLiteral("tool"));
        QCOMPARE(tr.at(1).title, QStringLiteral("Remove Metadata")); // falls back to en
        QCOMPARE(tr.at(1).missing.size(), 2);
        for (const auto &i : tr)
            QVERIFY(i.id != QLatin1String("trim"));
    }

    // Editor tools with an options form are shown (and flagged); others stay hidden.
    void editorToolsWithFormsAreShown()
    {
        QJsonObject wheel = sampleWheel();
        QJsonArray tools = wheel.value(QStringLiteral("tools")).toArray();
        tools.append(QJsonObject{{QStringLiteral("id"), QStringLiteral("cropImage")},
                                 {QStringLiteral("title"), QStringLiteral("Crop Image")},
                                 {QStringLiteral("needs_editor"), true}});
        tools.append(QJsonObject{{QStringLiteral("id"), QStringLiteral("annotateImage")},
                                 {QStringLiteral("title"), QStringLiteral("Annotate Image")},
                                 {QStringLiteral("needs_editor"), true}});
        wheel.insert(QStringLiteral("tools"), tools);
        const auto items = WheelModel::buildItems(wheel, QStringLiteral("tools"), QStringLiteral("en"));
        QCOMPARE(items.size(), 4);
        QCOMPARE(items.at(2).id, QStringLiteral("cropImage"));
        QVERIFY(items.at(2).needsOptions);
        QCOMPARE(items.at(3).id, QStringLiteral("annotateImage"));
        QVERIFY(items.at(3).needsOptions);
        QVERIFY(!items.at(0).needsOptions);
        QVERIFY(WheelModel::hasOptionsForm(QStringLiteral("trimVideo")));
        QVERIFY(WheelModel::hasOptionsForm(QStringLiteral("annotateImage")));
        QVERIFY(!WheelModel::hasOptionsForm(QStringLiteral("trim")));
    }

    void hiddenItemsLeaveTheWheel()
    {
        WheelModel model;
        model.setWheel(sampleWheel());
        QCOMPARE(model.rowCount(), 2);
        model.setHidden({{QStringLiteral("convert"), {QStringLiteral("mp3")}}});
        QCOMPARE(model.rowCount(), 1);
        QCOMPARE(model.countFor(QStringLiteral("convert")), 1);
        QCOMPARE(model.countFor(QStringLiteral("tools")), 2);
        QVERIFY(!model.allHidden());
        model.setHidden({{QStringLiteral("convert"), {QStringLiteral("mp3"), QStringLiteral("webm")}}});
        QCOMPARE(model.rowCount(), 0);
        QVERIFY(model.allHidden());
        model.setHidden({});
        QCOMPARE(model.rowCount(), 2);
        QVERIFY(!model.allHidden());
        model.setWheel(QJsonObject());
        QVERIFY(!model.allHidden()); // nothing to hide in the first place
    }

    void theActionsWheelIsNeverEmptied()
    {
        WheelModel model;
        model.setWheel(sampleWheel());
        model.setHidden({{QStringLiteral("actions"), {QStringLiteral("copyPath")}}});
        QCOMPARE(model.countFor(QStringLiteral("actions")), 1);
    }

    void choicesAreGroupedByTheKindOfFile()
    {
        const QJsonObject catalog = QJsonDocument::fromJson(R"({
          "formats": [
            {"ext": "png", "category": "image", "targets": ["jpg", "pdf", "heic"], "unsupported_targets": ["heic"], "single_tools": ["compress", "removeBackground"]},
            {"ext": "jpg", "category": "image", "targets": ["png"], "single_tools": ["compress"], "multiple_tools": ["makeGIF"]},
            {"ext": "mp4", "category": "video", "targets": ["gif", "png"], "single_tools": ["compress"]},
            {"ext": "gif", "category": "gif", "targets": []},
            {"ext": "pdf", "category": "pdf", "targets": ["jpg"]}],
          "tools": [{"id": "compress", "title": {"en": "Compress", "tr": "Sıkıştır"}},
                    {"id": "removeBackground", "title": "Remove Background"},
                    {"id": "makeGIF", "title": "Make GIF"},
                    {"id": "noSuchForm", "title": "No form", "needs_editor": true}],
          "actions": [{"id": "copy", "title": "Copy"}]
        })").object();
        const auto flat = [&](const char *mode, const char *language = "en") {
            QStringList out;
            for (const QVariant &g : WheelChoices::build(catalog, QString::fromLatin1(mode), QString::fromLatin1(language))) {
                QStringList titles;
                for (const QVariant &i : g.toMap().value(QStringLiteral("items")).toList())
                    titles.append(i.toMap().value(QStringLiteral("title")).toString());
                out.append(g.toMap().value(QStringLiteral("title")).toString() + QLatin1Char(':') + titles.join(QLatin1Char(',')));
            }
            return out;
        };
        QCOMPARE(flat("convert"), (QStringList{QStringLiteral("Images:JPG,PNG"), QStringLiteral("Documents:PDF"),
                                               QStringLiteral("Video:GIF")}));
        QCOMPARE(flat("tools", "tr"), (QStringList{QStringLiteral("General:Sıkıştır"),
                                                   QStringLiteral("Images:Remove Background,Make GIF")}));
        QCOMPARE(flat("actions"), QStringList{QStringLiteral(":Copy")});
    }

    void actionsAndModeNormalisation()
    {
        const auto a = WheelModel::buildItems(sampleWheel(), QStringLiteral("ACTIONS"), QStringLiteral("en"));
        QCOMPARE(a.size(), 1);
        QCOMPARE(a.at(0).kind, QStringLiteral("action"));
        QVERIFY(a.at(0).available); // actions have no "available" → true
        QCOMPARE(WheelModel::normalizeMode(QStringLiteral("bogus")), QStringLiteral("convert"));
        QCOMPARE(WheelModel::normalizeMode(QString()), QStringLiteral("convert"));
    }

    void modelRoles()
    {
        WheelModel m;
        QSignalSpy count(&m, &WheelModel::countChanged);
        m.setWheel(sampleWheel());
        QCOMPARE(m.rowCount(), 2);
        m.setMode(QStringLiteral("tools"));
        QCOMPARE(m.rowCount(), 2);
        QCOMPARE(m.data(m.index(1), WheelModel::MissingRole).toString(), QStringLiteral("exiftool, qpdf"));
        QCOMPARE(m.data(m.index(1), WheelModel::AvailableRole).toBool(), false);
        m.setLanguage(QStringLiteral("tr"));
        QCOMPARE(m.get(0).value(QStringLiteral("title")).toString(), QStringLiteral("Sıkıştır"));
        QCOMPARE(m.countFor(QStringLiteral("actions")), 1);
        QVERIFY(count.count() >= 3);
        m.clear();
        QCOMPARE(m.rowCount(), 0);
        QVERIFY(!m.hasData());
    }

    void queryAgainstFakeCli()
    {
        WheelQuery q;
        q.setProgram(QStringLiteral(FAKE_CLI));
        QSignalSpy ready(&q, &WheelQuery::ready);
        const QStringList files{QStringLiteral("/tmp/clip.mp4")};
        const QString key = q.request(files);
        QVERIFY(ready.wait(10000));
        QCOMPARE(ready.at(0).at(0).toString(), key);
        const QJsonObject w = ready.at(0).at(1).toJsonObject();
        QCOMPARE(w.value(QStringLiteral("files")).toArray().size(), 1);
        QVERIFY(q.cached(files));

        // Cached answers are still delivered asynchronously.
        q.request(files);
        QCOMPARE(ready.count(), 1);
        QVERIFY(ready.wait(1000));
        QCOMPARE(ready.count(), 2);
        QCOMPARE(WheelQuery::keyFor({QStringLiteral("b"), QStringLiteral("a")}),
                 WheelQuery::keyFor({QStringLiteral("a"), QStringLiteral("b")}));
    }

    void queryFailure()
    {
        WheelQuery q;
        q.setProgram(QStringLiteral(FAKE_CLI));
        QSignalSpy failed(&q, &WheelQuery::failed);
        q.request({QStringLiteral("/tmp/x.bad")});
        QVERIFY(failed.wait(10000));
        QVERIFY(failed.at(0).at(1).toString().contains(QStringLiteral("cannot inspect")));
    }

    void selectionFiltersLocalFiles()
    {
        const QStringList f = Selection::localFiles(
            {QUrl(QStringLiteral("file:///tmp/a.png")), QUrl(QStringLiteral("https://example.com/x.png")),
             QUrl(QStringLiteral("file:///tmp/a.png")), QUrl(QStringLiteral("file:///tmp/b%20c.jpg"))});
        QCOMPARE(f, QStringList({QStringLiteral("/tmp/a.png"), QStringLiteral("/tmp/b c.jpg")}));

        WheelQuery q;
        q.setProgram(QStringLiteral(FAKE_CLI));
        Selection sel(&q);
        sel.setFiles({QStringLiteral("/tmp/a.png")});
        QVERIFY(sel.loading());
        QTRY_VERIFY_WITH_TIMEOUT(sel.ready(), 10000);
        QCOMPARE(sel.model()->rowCount(), 3); // convert: mp3, gif, webm (unavailable)
        QCOMPARE(sel.summary(), QStringLiteral("a.png"));
    }
};

QTEST_GUILESS_MAIN(TestWheelModel)
#include "tst_wheelmodel.moc"
