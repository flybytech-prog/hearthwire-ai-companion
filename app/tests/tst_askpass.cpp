// hearthwire-askpass (task 013 P2, app/askpass/Askpass.h).
// - parseArguments' table on raw argv, the text and passphrase rules;
// - task 015 B1: --textinputbox LABEL (argv, the text rules, the window:
//   plain text, OK off while empty, Return a new line, paste in and copy
//   out allowed, a refused text stays open, cancel ways, a signal exits 1);
// - the writer: exact bytes and one LF into a pipe; a closed pipe is a
//   failed write, and the dialog then ends with 2 and the fixed line;
// - the window offscreen, in this process (the module the binary links):
//   type then OK or Enter gives the bytes, Escape / Cancel / close give 1,
//   a mismatched new passphrase or a line break stays open, the field's
//   copy and cut leave the clipboard as it was, paste works;
// - the message handler with QT_LOGGING_RULES-style "*.debug=true": none of
//   the typed bytes reach stderr;
// - harden(): PR_GET_DUMPABLE 0, RLIMIT_CORE 0, PR_GET_PDEATHSIG SIGTERM;
// - signals around the answer (in a forked child): after the answer 0,
//   after a cancel or before anything 1, during the write the write ends
//   first; the answer channel is private (printf/write(1) never reach it);
// - QT_QPA_PLATFORM's allow-list, the environment and cache switches (Qt's
//   generic input plugin variables by name and prefix too), the zeroing of
//   the answer buffer;
// - accessibility never gets the typed text, and the window's QML never sets
//   a passphrase field's text from code (a static check of the shipped file);
// - the real binary, in an environment built from nothing: bad arguments, a
//   refused platform, no display and a closed stdout exit 2 with one fixed
//   line before any window; QT_QPA_GENERIC_PLUGINS=tuiotouch opens no
//   listening socket while the window is up; SIGTERM, SIGINT, SIGHUP and
//   the parent's death exit 1 with nothing on stdout or stderr, nothing
//   written under HOME, even with a library that writes to fd 1; /proc/<pid>/status is not ours and environ
//   can't be read (not dumpable). The window-dependent ones need root mapped
//   (see rootIsMapped); with HW_REQUIRE_BINARY_TESTS=1 (the gate) a missing
//   root is a failure, not a skip.
#include <QAccessible>
#include <QClipboard>
#include <QDir>
#include <QDirIterator>
#include <QFileInfo>
#include <QGuiApplication>
#include <QLibraryInfo>
#include <QLoggingCategory>
#include <QProcess>
#include <QQmlApplicationEngine>
#include <QQmlProperty>
#include <QQuickItem>
#include <QQuickStyle>
#include <QQuickWindow>
#include <QRegularExpression>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QTemporaryFile>
#include <QTest>
#include <QtQml/qqmlextensionplugin.h>

#include <fcntl.h>
#include <sys/prctl.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

#include <algorithm>
#include <csignal>
#include <cstdio>
#include <functional>
#include <memory>
#include <vector>

#include "Askpass.h"
#include "InetSockets.h"
#include "UrlGuard.h"

Q_IMPORT_QML_PLUGIN(Hearthwire_AskpassPlugin)

namespace {

// The uid root's files show as here: 0 on a normal system, the overflow
// uid under a user namespace that does not map root (a test sandbox).
uid_t rootHere()
{
    struct stat info {};
    return ::stat("/", &info) == 0 ? info.st_uid : 0;
}

// The binary trusts only uid 0's folders: under a user namespace that does
// not map root (some sandboxes) Qt's QML folder is dropped and the binary
// can't show its window (fail closed, ImportTrust.h). The gate maps root.
bool rootIsMapped() { return rootHere() == 0; }

// Where the binary tests must run (the gate: HW_REQUIRE_BINARY_TESTS=1 from
// app/tests/CMakeLists.txt), a missing root fails instead of skipping, so a
// changed image can't drop the signal, parent-death and dumpable proofs.
#define HW_NEED_ROOT_MAPPED()                                                                                     \
    do {                                                                                                          \
        if (!rootIsMapped()) {                                                                                    \
            if (qEnvironmentVariable("HW_REQUIRE_BINARY_TESTS") == QLatin1String("1"))                            \
                QFAIL("root is not mapped, but HW_REQUIRE_BINARY_TESTS=1: the binary tests must run here");       \
            QSKIP("root is not mapped here: the binary drops Qt's QML folder and shows no window (fail closed)"); \
        }                                                                                                         \
    } while (0)

const QByteArray kTitle = QByteArrayLiteral("Hearthwire");
const QByteArray kPrompt = QByteArrayLiteral("Enter the passphrase for the Hearthwire encrypted chat folder.");
// The helper's prompt-library label (promptstore.LABELS["prompt"]).
const QByteArray kLabel = QByteArrayLiteral("Type or paste the prompt to save in the Hearthwire library.");

// A pipe whose ends close with it.
struct Pipe {
    int read = -1;
    int write = -1;
    Pipe()
    {
        int fds[2];
        if (::pipe2(fds, O_CLOEXEC) == 0) {
            read = fds[0];
            write = fds[1];
        }
    }
    ~Pipe()
    {
        closeRead();
        closeWrite();
    }
    Pipe(const Pipe &) = delete;
    Pipe &operator=(const Pipe &) = delete;
    void closeRead()
    {
        if (read >= 0)
            ::close(read);
        read = -1;
    }
    void closeWrite()
    {
        if (write >= 0)
            ::close(write);
        write = -1;
    }
    // Everything written so far (the write end is closed first).
    QByteArray drain()
    {
        closeWrite();
        QByteArray all;
        char buffer[4096];
        for (;;) {
            const ssize_t got = ::read(read, buffer, sizeof(buffer));
            if (got <= 0)
                break;
            all.append(buffer, got);
        }
        return all;
    }
};

// fd 2 into a temporary file while it lives.
class StderrCapture
{
public:
    StderrCapture()
    {
        if (!m_file.open())
            qFatal("no temporary file");
        ::fflush(stderr);
        m_saved = ::dup(STDERR_FILENO);
        ::dup2(m_file.handle(), STDERR_FILENO);
    }
    ~StderrCapture() { restore(); }
    StderrCapture(const StderrCapture &) = delete;
    StderrCapture &operator=(const StderrCapture &) = delete;
    QByteArray take()
    {
        restore();
        m_file.seek(0);
        return m_file.readAll();
    }

private:
    void restore()
    {
        if (m_saved < 0)
            return;
        ::fflush(stderr);
        ::dup2(m_saved, STDERR_FILENO);
        ::close(m_saved);
        m_saved = -1;
    }
    QTemporaryFile m_file;
    int m_saved = -1;
};

std::optional<Askpass::Request> parse(const QList<QByteArray> &words)
{
    std::vector<QByteArray> bytes{QByteArrayLiteral("hearthwire-askpass")};
    for (const QByteArray &word : words)
        bytes.push_back(word);
    std::vector<const char *> argv;
    for (const QByteArray &word : bytes)
        argv.push_back(word.constData());
    argv.push_back(nullptr);
    return Askpass::parseArguments(int(bytes.size()), argv.data());
}

Askpass::Request request(Askpass::Mode mode, const QString &prompt = QString::fromUtf8(kPrompt))
{
    Askpass::Request r;
    r.mode = mode;
    r.title = QString::fromUtf8(kTitle);
    r.prompt = prompt;
    return r;
}

// One window on one engine, torn down with it.
// The binary's engine setup (Askpass::prepareEngine), root as it shows here.
struct Shown {
    std::unique_ptr<UrlGuard> guard;
    std::unique_ptr<QQmlApplicationEngine> engine = std::make_unique<QQmlApplicationEngine>();
    std::unique_ptr<AskpassDialog> dialog;
    QQuickWindow *window = nullptr;

    Shown(const Askpass::Request &r, int fd)
    {
        guard = Askpass::prepareEngine(*engine, HwImportOwners{{rootHere()}, ::getuid()});
        dialog = std::make_unique<AskpassDialog>(r, fd);
        window = dialog->load(*engine);
    }
    ~Shown()
    {
        engine.reset();
        dialog.reset();
        guard.reset();
    }
    QQuickItem *item(const char *name) const { return window ? window->findChild<QQuickItem *>(QLatin1String(name)) : nullptr; }
};

void click(QQuickWindow *window, QQuickItem *item)
{
    const QPointF centre = item->mapToScene(QPointF(item->width() / 2, item->height() / 2));
    QTest::mouseClick(window, Qt::LeftButton, Qt::NoModifier, centre.toPoint());
}

// Types `text` into the focused item, one key press and release per character.
void typeText(QQuickWindow *window, const QString &text)
{
    for (const QChar c : text) {
        const ushort u = c.toUpper().unicode();
        const Qt::Key key = (u >= 0x20 && u < 0x7f) ? Qt::Key(u) : Qt::Key_unknown;
        QTest::sendKeyEvent(QTest::Press, window, key, QString(c), Qt::NoModifier);
        QTest::sendKeyEvent(QTest::Release, window, key, QString(c), Qt::NoModifier);
    }
}

bool exposed(QQuickWindow *window)
{
    if (!window)
        return false;
    window->requestActivate();
    return QTest::qWaitForWindowExposed(window);
}

QString askpassBinary() { return QStringLiteral(HW_ASKPASS_BINARY); }

// The binary's whole environment, built from nothing (never this process's):
// offscreen, `home`, a runtime folder and a dead bus address inside it, a
// fixed PATH, and debug logging on.
QProcessEnvironment binaryEnvironment(const QString &home)
{
    QDir(home).mkdir(QStringLiteral(".hw-runtime"));
    const QString runtime = home + QStringLiteral("/.hw-runtime");
    QFile::setPermissions(runtime, QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner);
    QProcessEnvironment env;
    env.insert(QStringLiteral("HOME"), home);
    env.insert(QStringLiteral("XDG_RUNTIME_DIR"), runtime);
    env.insert(QStringLiteral("DBUS_SESSION_BUS_ADDRESS"), QStringLiteral("unix:path=") + runtime + QStringLiteral("/no-bus"));
    env.insert(QStringLiteral("DBUS_SYSTEM_BUS_ADDRESS"), QStringLiteral("unix:path=") + runtime + QStringLiteral("/no-bus"));
    env.insert(QStringLiteral("PATH"), QStringLiteral("/usr/bin:/bin"));
    env.insert(QStringLiteral("QT_QPA_PLATFORM"), QStringLiteral("offscreen"));
    env.insert(QStringLiteral("QT_QUICK_BACKEND"), QStringLiteral("software"));
    env.insert(QStringLiteral("QT_LOGGING_RULES"), QStringLiteral("*.debug=true"));
    return env;
}

// Runs `child` in a forked copy of this process and returns its wait status
// (killed after 20 s). `during`, if set, runs here while the child lives.
int forked(const std::function<int()> &child, const std::function<void(pid_t)> &during = {})
{
    ::fflush(stdout);
    ::fflush(stderr);
    const pid_t pid = ::fork();
    if (pid == 0)
        ::_exit(child());
    if (pid < 0)
        return -1;
    if (during)
        during(pid);
    int status = 0;
    for (int i = 0; i < 800; ++i) {
        const pid_t got = ::waitpid(pid, &status, WNOHANG);
        if (got == pid)
            return status;
        QTest::qWait(25);
    }
    ::kill(pid, SIGKILL);
    ::waitpid(pid, &status, 0);
    return -2;
}

// Whether `pid` (a child) is still running.
bool running(pid_t pid)
{
    siginfo_t info {};
    return ::waitid(P_PID, id_t(pid), &info, WEXITED | WNOHANG | WNOWAIT) == 0 && info.si_pid == 0;
}

// The accessibility events seen while a recorder lives: the text of every
// text or value event (what a screen reader would get).
struct AccessibleText {
    static inline QStringList texts;
    static void handler(QAccessibleEvent *event)
    {
        switch (event->type()) {
        case QAccessible::TextInserted:
            texts.append(static_cast<QAccessibleTextInsertEvent *>(event)->textInserted());
            break;
        case QAccessible::TextRemoved:
            texts.append(static_cast<QAccessibleTextRemoveEvent *>(event)->textRemoved());
            break;
        case QAccessible::TextUpdated:
            texts.append(static_cast<QAccessibleTextUpdateEvent *>(event)->textInserted());
            texts.append(static_cast<QAccessibleTextUpdateEvent *>(event)->textRemoved());
            break;
        case QAccessible::ValueChanged:
            texts.append(static_cast<QAccessibleValueChangeEvent *>(event)->value().toString());
            break;
        default:
            break;
        }
    }
    AccessibleText()
    {
        texts.clear();
        QAccessible::installUpdateHandler(handler);
        QAccessible::setActive(true);
    }
    ~AccessibleText()
    {
        QAccessible::setActive(false);
        QAccessible::installUpdateHandler(nullptr);
    }
    AccessibleText(const AccessibleText &) = delete;
    AccessibleText &operator=(const AccessibleText &) = delete;
    // The recorded texts that hold any character of `typed`.
    static QStringList carrying(const QString &typed)
    {
        QStringList found;
        for (const QString &text : texts) {
            for (const QChar c : typed) {
                if (text.contains(c)) {
                    found.append(text);
                    break;
                }
            }
        }
        return found;
    }
};

// The text between the '{' at `open` and its matching '}'.
QString blockAt(const QString &text, qsizetype open)
{
    int depth = 0;
    for (qsizetype i = open; i < text.size(); ++i) {
        if (text.at(i) == QLatin1Char('{'))
            ++depth;
        else if (text.at(i) == QLatin1Char('}') && --depth == 0)
            return text.mid(open + 1, i - open - 1);
    }
    return text.mid(open + 1);
}

// Where the window's QML sets a passphrase field's text from code: a text:
// binding, a text assignment or an insert() in the PassphraseField component
// or one of its uses, or <id>.text = / <id>.insert( anywhere for their ids.
// Qt sends such a text to accessibility in clear text (review-4-security
// Low-5); typing, paste and clear() do not. Empty when there is none.
QStringList fieldTextWrites(const QString &qml)
{
    static const QRegularExpression start(QStringLiteral("\\b(?:component\\s+PassphraseField\\s*:\\s*\\w+|PassphraseField)\\s*\\{"));
    static const QRegularExpression idLine(QStringLiteral("^\\s*id\\s*:\\s*(\\w+)"), QRegularExpression::MultilineOption);
    static const QRegularExpression binding(QStringLiteral("(?<![\\w.])text\\s*:"));
    static const QRegularExpression assignment(QStringLiteral("\\btext\\s*(?:=(?!=)|\\+=)"));
    static const QRegularExpression insert(QStringLiteral("\\binsert\\s*\\("));
    QStringList problems;
    QStringList ids;
    int fields = 0;
    for (auto it = start.globalMatch(qml); it.hasNext();) {
        const QRegularExpressionMatch match = it.next();
        const QString body = blockAt(qml, match.capturedEnd() - 1);
        ++fields;
        const QRegularExpressionMatch id = idLine.match(body);
        if (id.hasMatch())
            ids.append(id.captured(1));
        if (body.contains(binding))
            problems.append(QStringLiteral("a text: binding in a PassphraseField"));
        if (body.contains(assignment))
            problems.append(QStringLiteral("a text assignment in a PassphraseField"));
        if (body.contains(insert))
            problems.append(QStringLiteral("an insert() in a PassphraseField"));
    }
    if (fields < 2)
        problems.append(QStringLiteral("no PassphraseField component and use found"));
    for (const QString &id : std::as_const(ids)) {
        const QRegularExpression write(QStringLiteral("\\b%1\\s*\\.\\s*(?:text\\s*(?:=(?!=)|\\+=)|insert\\s*\\()").arg(id));
        if (qml.contains(write))
            problems.append(id + QStringLiteral(".text or .insert() set from code"));
    }
    return problems;
}

QString shippedWindowQml()
{
    QFile file(QStringLiteral(":/qt/qml/Hearthwire/Askpass/AskpassWindow.qml"));
    if (!file.open(QIODevice::ReadOnly))
        return QString();
    return QString::fromUtf8(file.readAll());
}

// Until the child has made itself undumpable: the files in /proc/<pid>
// (status, environ, ...) turn root's.
bool waitHardened(qint64 pid)
{
    const QByteArray path = "/proc/" + QByteArray::number(pid) + "/status";
    for (int i = 0; i < 200; ++i) {
        struct stat info;
        if (::stat(path.constData(), &info) == 0 && info.st_uid != ::getuid())
            return true;
        QTest::qWait(25);
    }
    return false;
}

// Everything under `folder`, apart from the runtime folder binaryEnvironment()
// made there (what is inside it is listed).
QStringList filesUnder(const QString &folder)
{
    const QString runtime = folder + QStringLiteral("/.hw-runtime");
    QStringList found;
    QDirIterator it(folder, QDir::AllEntries | QDir::NoDotAndDotDot | QDir::Hidden | QDir::System,
                    QDirIterator::Subdirectories);
    while (it.hasNext()) {
        const QString path = it.next();
        if (path != runtime)
            found.append(path);
    }
    return found;
}

// What the program wrote under `home`, apart from fontconfig's own font-list
// cache: fontconfig (the system's font library, not askpass or Qt) builds
// ~/.cache/fontconfig when the system cache is missing or stale, as in the
// gate image. Anything else (Qt's qmlcache or qtpipelinecache under
// .cache/hearthwire-askpass, a config or state file) is listed.
QStringList writtenUnder(const QString &home)
{
    static const QRegularExpression fontCache(
        QStringLiteral("^\\.cache(/fontconfig(/(CACHEDIR\\.TAG|[0-9a-f]{32}-[a-z0-9]+\\.cache-[0-9]+))?)?$"));
    QStringList found;
    const QDir root(home);
    for (const QString &path : filesUnder(home)) {
        if (!fontCache.match(root.relativeFilePath(path)).hasMatch())
            found.append(root.relativeFilePath(path));
    }
    found.sort();
    return found;
}

// Qt's TUIO touch plugin (qt6-base): QT_QPA_GENERIC_PLUGINS=tuiotouch makes
// QGuiApplication load it, and it listens on UDP port 3333.
bool tuioPluginInstalled()
{
    return QFileInfo::exists(QLibraryInfo::path(QLibraryInfo::PluginsPath)
                             + QStringLiteral("/generic/libqtuiotouchplugin.so"));
}

} // namespace

class TestAskpass : public QObject
{
    Q_OBJECT

private Q_SLOTS:
    void initTestCase()
    {
        QQuickStyle::setStyle(QStringLiteral("Material"));
        // As the binary does first: SIGPIPE ignored, so a closed pipe is EPIPE.
        Askpass::installSignalHandlers();
    }

    // --- argv
    void arguments_data()
    {
        QTest::addColumn<QList<QByteArray>>("words");
        QTest::addColumn<bool>("ok");
        QTest::addColumn<bool>("newPassword");

        const QByteArray t = kTitle;
        const QByteArray p = kPrompt;
        QTest::newRow("password") << QList<QByteArray>{"--title", t, "--password", p} << true << false;
        QTest::newRow("newpassword") << QList<QByteArray>{"--title", t, "--newpassword", p} << true << true;
        QTest::newRow("200 characters") << QList<QByteArray>{"--title", QByteArray(200, 'T'), "--password", QByteArray(200, 'P')}
                                        << true << false;
        QTest::newRow("200 two-byte characters")
            << QList<QByteArray>{"--title", QByteArray("\xc3\xa9").repeated(200), "--password", p} << true << false;
        QTest::newRow("value starting with a dash") << QList<QByteArray>{"--title", "--password", "--password", p} << true << false;

        QTest::newRow("nothing") << QList<QByteArray>{} << false << false;
        QTest::newRow("title only") << QList<QByteArray>{"--title", t} << false << false;
        QTest::newRow("no prompt") << QList<QByteArray>{"--title", t, "--password"} << false << false;
        QTest::newRow("no title") << QList<QByteArray>{"--password", p} << false << false;
        QTest::newRow("extra word") << QList<QByteArray>{"--title", t, "--password", p, "x"} << false << false;
        QTest::newRow("extra --") << QList<QByteArray>{"--title", t, "--password", p, "--"} << false << false;
        QTest::newRow("reordered") << QList<QByteArray>{"--password", p, "--title", t} << false << false;
        QTest::newRow("--title=T") << QList<QByteArray>{"--title=" + t, "--password", p} << false << false;
        QTest::newRow("--password=P") << QList<QByteArray>{"--title", t, "--password=" + p} << false << false;
        QTest::newRow("single-dash title") << QList<QByteArray>{"-title", t, "--password", p} << false << false;
        QTest::newRow("upper case") << QList<QByteArray>{"--TITLE", t, "--PASSWORD", p} << false << false;
        QTest::newRow("unknown mode") << QList<QByteArray>{"--title", t, "--passwd", p} << false << false;
        QTest::newRow("both modes") << QList<QByteArray>{"--title", t, "--password", "--newpassword", p} << false << false;
        QTest::newRow("empty title") << QList<QByteArray>{"--title", "", "--password", p} << false << false;
        QTest::newRow("empty prompt") << QList<QByteArray>{"--title", t, "--password", ""} << false << false;
        QTest::newRow("201 characters title") << QList<QByteArray>{"--title", QByteArray(201, 'T'), "--password", p} << false << false;
        QTest::newRow("201 characters prompt") << QList<QByteArray>{"--title", t, "--password", QByteArray(201, 'P')} << false << false;
        QTest::newRow("201 two-byte characters")
            << QList<QByteArray>{"--title", QByteArray("\xc3\xa9").repeated(201), "--password", p} << false << false;
        QTest::newRow("newline in prompt") << QList<QByteArray>{"--title", t, "--password", "a\nb"} << false << false;
        QTest::newRow("tab in title") << QList<QByteArray>{"--title", "a\tb", "--password", p} << false << false;
        QTest::newRow("escape in title") << QList<QByteArray>{"--title", "a\x1b[31mb", "--password", p} << false << false;
        QTest::newRow("DEL in prompt") << QList<QByteArray>{"--title", t, "--password", "a\x7f"} << false << false;
        QTest::newRow("C1 NEL in prompt") << QList<QByteArray>{"--title", t, "--password", "a\xc2\x85"} << false << false;
        QTest::newRow("line separator") << QList<QByteArray>{"--title", t, "--password", "a\xe2\x80\xa8"} << false << false;
        QTest::newRow("bidi override") << QList<QByteArray>{"--title", "a\xe2\x80\xae", "--password", p} << false << false;
        QTest::newRow("bidi isolate") << QList<QByteArray>{"--title", t, "--password", "a\xe2\x81\xa6"} << false << false;
        QTest::newRow("not UTF-8") << QList<QByteArray>{"--title", "a\xff", "--password", p} << false << false;
        QTest::newRow("overlong UTF-8") << QList<QByteArray>{"--title", "\xc0\xaf", "--password", p} << false << false;
        QTest::newRow("UTF-8 surrogate") << QList<QByteArray>{"--title", "\xed\xa0\x80", "--password", p} << false << false;
        QTest::newRow("cut UTF-8") << QList<QByteArray>{"--title", t, "--password", "a\xe2\x82"} << false << false;
        QTest::newRow("-platform x") << QList<QByteArray>{"--title", t, "--password", p, "-platform", "x"} << false << false;
        QTest::newRow("-platform first") << QList<QByteArray>{"-platform", "x", "--title", t, "--password", p} << false << false;
        QTest::newRow("-qmljsdebugger") << QList<QByteArray>{"--title", t, "--password", p, "-qmljsdebugger=port:1"} << false << false;
        QTest::newRow("-qmljsdebugger instead") << QList<QByteArray>{"-qmljsdebugger=port:1", t, "--password", p} << false << false;
        QTest::newRow("-platformpluginpath") << QList<QByteArray>{"--title", t, "--password", p, "-platformpluginpath", "/x"}
                                             << false << false;
        QTest::newRow("--help") << QList<QByteArray>{"--help"} << false << false;
    }

    void arguments()
    {
        QFETCH(QList<QByteArray>, words);
        QFETCH(bool, ok);
        QFETCH(bool, newPassword);
        const std::optional<Askpass::Request> parsed = parse(words);
        QCOMPARE(parsed.has_value(), ok);
        if (!ok)
            return;
        QCOMPARE(parsed->mode, newPassword ? Askpass::Mode::NewPassword : Askpass::Mode::Password);
        QCOMPARE(parsed->title.toUtf8(), words.at(1));
        QCOMPARE(parsed->prompt.toUtf8(), words.at(3));
    }

    void nullArgvRefused()
    {
        QVERIFY(!Askpass::parseArguments(0, nullptr));
        const char *argv[] = {"hearthwire-askpass", "--title", nullptr, "--password", "P", nullptr};
        QVERIFY(!Askpass::parseArguments(5, argv));
    }

    // --- task 015 B1 (ledger row 49): --textinputbox LABEL, the prompt
    // library's text box. Same argv shape and TITLE/LABEL rules as the
    // passphrase modes; kdialog's optional initial text is not accepted.
    void textBoxArguments_data()
    {
        QTest::addColumn<QList<QByteArray>>("words");
        QTest::addColumn<bool>("ok");
        const QByteArray t = kTitle;
        const QByteArray l = kLabel;
        QTest::newRow("textinputbox") << QList<QByteArray>{"--title", t, "--textinputbox", l} << true;
        QTest::newRow("200 characters label") << QList<QByteArray>{"--title", t, "--textinputbox", QByteArray(200, 'L')} << true;
        QTest::newRow("kdialog's initial text") << QList<QByteArray>{"--title", t, "--textinputbox", l, "init"} << false;
        QTest::newRow("no label") << QList<QByteArray>{"--title", t, "--textinputbox"} << false;
        QTest::newRow("--textinputbox=L") << QList<QByteArray>{"--title", t, "--textinputbox=" + l} << false;
        QTest::newRow("reordered") << QList<QByteArray>{"--textinputbox", l, "--title", t} << false;
        QTest::newRow("two modes") << QList<QByteArray>{"--title", t, "--textinputbox", "--password", l} << false;
        QTest::newRow("single dash") << QList<QByteArray>{"--title", t, "-textinputbox", l} << false;
        QTest::newRow("--inputbox (kdialog's one-line box)") << QList<QByteArray>{"--title", t, "--inputbox", l} << false;
        QTest::newRow("201 characters label") << QList<QByteArray>{"--title", t, "--textinputbox", QByteArray(201, 'L')} << false;
        QTest::newRow("newline in label") << QList<QByteArray>{"--title", t, "--textinputbox", "a\nb"} << false;
        QTest::newRow("bidi override in label") << QList<QByteArray>{"--title", t, "--textinputbox", "a\xe2\x80\xae"} << false;
        QTest::newRow("empty label") << QList<QByteArray>{"--title", t, "--textinputbox", ""} << false;
        QTest::newRow("-platform after it") << QList<QByteArray>{"--title", t, "--textinputbox", l, "-platform", "x"} << false;
    }

    void textBoxArguments()
    {
        QFETCH(QList<QByteArray>, words);
        QFETCH(bool, ok);
        const std::optional<Askpass::Request> parsed = parse(words);
        QCOMPARE(parsed.has_value(), ok);
        if (!ok)
            return;
        QCOMPARE(parsed->mode, Askpass::Mode::TextBox);
        QCOMPARE(parsed->title.toUtf8(), words.at(1));
        QCOMPARE(parsed->prompt.toUtf8(), words.at(3));
    }

    // The text box's rules (Askpass::checkText, after normalizeText): 1 to
    // 32000 characters (code points, as the helper counts), no NUL and no
    // C0 control character other than LF and TAB; CR LF becomes LF.
    void text_data()
    {
        QTest::addColumn<QString>("text");
        QTest::addColumn<int>("problem");
        QTest::addColumn<QByteArray>("answer");
        const QString emoji = QString::fromUtf8("\xf0\x9f\x94\xa5");
        QTest::newRow("one character") << QStringLiteral("a") << 0 << QByteArray("a");
        QTest::newRow("lines and tabs") << QStringLiteral("a\n\tb\n") << 0 << QByteArray("a\n\tb\n");
        QTest::newRow("CR LF becomes LF") << QStringLiteral("a\r\nb\r\n") << 0 << QByteArray("a\nb\n");
        QTest::newRow("markup is just text") << QStringLiteral("<b>x</b> &amp;") << 0 << QByteArray("<b>x</b> &amp;");
        QTest::newRow("DEL and C1 pass (only C0 is refused)") << QStringLiteral("a\x7f") + QChar(0x85) << 0
                                                              << QByteArray("a\x7f\xc2\x85");
        QTest::newRow("32000 characters") << QString(32000, QLatin1Char('x')) << 0 << QByteArray(32000, 'x');
        QTest::newRow("32000 four-byte characters") << emoji.repeated(32000) << 0 << QByteArray("\xf0\x9f\x94\xa5").repeated(32000);
        QTest::newRow("32000 after CR LF") << QString(31998, QLatin1Char('x')) + QStringLiteral("\r\n\r\n") << 0
                                           << QByteArray(31998, 'x') + "\n\n";
        QTest::newRow("empty") << QString() << 1 << QByteArray();
        QTest::newRow("spaces only") << QStringLiteral("   ") << 1 << QByteArray();
        QTest::newRow("lines and tabs only") << QStringLiteral(" \n\t\r\n ") << 1 << QByteArray();
        QTest::newRow("32001 characters") << QString(32001, QLatin1Char('x')) << 2 << QByteArray();
        QTest::newRow("32001 four-byte characters") << emoji.repeated(32001) << 2 << QByteArray();
        QTest::newRow("NUL") << (QStringLiteral("ab") + QChar(0) + QStringLiteral("cd")) << 3 << QByteArray();
        QTest::newRow("lone CR") << QStringLiteral("ab\rcd") << 3 << QByteArray();
        QTest::newRow("escape") << QStringLiteral("a\x1b[31mb") << 3 << QByteArray();
        QTest::newRow("unit separator") << QStringLiteral("a\x1f") << 3 << QByteArray();
        QTest::newRow("form feed") << QStringLiteral("a\x0c") << 3 << QByteArray();
        QTest::newRow("vertical tab") << QStringLiteral("a\x0b") << 3 << QByteArray();
        QTest::newRow("backspace") << QStringLiteral("a\x08") << 3 << QByteArray();
        QTest::newRow("lone surrogate") << (QStringLiteral("ab") + QChar(0xD800)) << 3 << QByteArray();
    }

    void text()
    {
        QFETCH(QString, text);
        QFETCH(int, problem);
        QFETCH(QByteArray, answer);
        const QString normalized = Askpass::normalizeText(text);
        QCOMPARE(int(Askpass::checkText(normalized)), problem);
        // Through the dialog: the bytes and one LF, or nothing. The longest
        // answer (128001 bytes) is more than a pipe holds by default, and
        // the pipe is read only afterwards.
        Pipe pipe;
        QVERIFY(::fcntl(pipe.write, F_SETPIPE_SZ, 256 * 1024) >= 256 * 1024);
        AskpassDialog dialog(request(Askpass::Mode::TextBox, QString::fromUtf8(kLabel)), pipe.write);
        QCOMPARE(dialog.accept(text, QString()), problem);
        QCOMPARE(dialog.isFinished(), problem == 0);
        QCOMPARE(pipe.drain(), problem == 0 ? answer + "\n" : QByteArray());
    }

    // The passphrase modes keep their own rules: a line break is still refused there.
    void passphraseModesKeepTheirRules()
    {
        Pipe pipe;
        AskpassDialog dialog(request(Askpass::Mode::Password), pipe.write);
        QCOMPARE(dialog.accept(QStringLiteral("a\nb"), QString()), int(Askpass::Problem::BadCharacter));
        QCOMPARE(dialog.accept(QString(1025, QLatin1Char('x')), QString()), int(Askpass::Problem::TooLong));
        QVERIFY(!dialog.isFinished());
        QCOMPARE(pipe.drain(), QByteArray());
    }

    // --- the passphrase rules
    void passphrase_data()
    {
        QTest::addColumn<QString>("text");
        QTest::addColumn<int>("problem");
        QTest::newRow("one byte") << QStringLiteral("a") << 0;
        QTest::newRow("tab and space") << QStringLiteral("a b\tc") << 0;
        QTest::newRow("1024 bytes") << QString(1024, QLatin1Char('x')) << 0;
        QTest::newRow("512 two-byte = 1024 bytes") << QString(512, QChar(0xE9)) << 0;
        QTest::newRow("empty") << QString() << 1;
        QTest::newRow("1025 bytes") << QString(1025, QLatin1Char('x')) << 2;
        QTest::newRow("513 two-byte = 1026 bytes") << QString(513, QChar(0xE9)) << 2;
        QTest::newRow("line feed") << QStringLiteral("ab\ncd") << 3;
        QTest::newRow("carriage return") << QStringLiteral("ab\rcd") << 3;
        QTest::newRow("NUL") << (QStringLiteral("ab") + QChar(0) + QStringLiteral("cd")) << 3;
        QTest::newRow("lone surrogate") << (QStringLiteral("ab") + QChar(0xD800)) << 3;
    }

    void passphrase()
    {
        QFETCH(QString, text);
        QFETCH(int, problem);
        QCOMPARE(int(Askpass::checkPassphrase(text)), problem);
    }

    // --- the writer
    void writerWritesExactBytesAndOneLineFeed()
    {
        Pipe pipe;
        QVERIFY(pipe.read >= 0);
        const QByteArray bytes = QByteArrayLiteral("p\xc3\xa4ss w\xc3\xb6rd \xe2\x9c\x93\t!");
        QVERIFY(Askpass::writeAnswer(pipe.write, bytes));
        QCOMPARE(pipe.drain(), QByteArrayLiteral("p\xc3\xa4ss w\xc3\xb6rd \xe2\x9c\x93\t!\n"));
    }

    void writerReportsAClosedPipe()
    {
        Pipe pipe;
        pipe.closeRead();
        QVERIFY(!Askpass::writeAnswer(pipe.write, QByteArrayLiteral("secret")));
        QVERIFY(!Askpass::writeAnswer(-1, QByteArrayLiteral("secret")));
    }

    void dialogEndsWithTwoOnAClosedPipe()
    {
        Pipe pipe;
        pipe.closeRead();
        AskpassDialog dialog(request(Askpass::Mode::Password), pipe.write);
        QSignalSpy finished(&dialog, &AskpassDialog::finished);
        StderrCapture capture;
        QCOMPARE(dialog.accept(QStringLiteral("hw-secret-closed"), QString()), 0);
        const QByteArray err = capture.take();
        QCOMPARE(finished.count(), 1);
        QCOMPARE(finished.at(0).at(0).toInt(), 2);
        QCOMPARE(dialog.exitCode(), 2);
        QCOMPARE(err, QByteArray(Askpass::kWriteLine.data(), qsizetype(Askpass::kWriteLine.size())));
    }

    void dialogDefaultsToCancelAndFinishesOnce()
    {
        Pipe pipe;
        AskpassDialog dialog(request(Askpass::Mode::Password), pipe.write);
        QCOMPARE(dialog.exitCode(), 1);
        QSignalSpy finished(&dialog, &AskpassDialog::finished);
        dialog.cancel();
        QCOMPARE(dialog.accept(QStringLiteral("late"), QStringLiteral("late")), 0);
        dialog.cancel();
        QCOMPARE(finished.count(), 1);
        QCOMPARE(dialog.exitCode(), 1);
        QCOMPARE(pipe.drain(), QByteArray());
    }

    void zeroOverwritesEveryByteAndKeepsTheSize()
    {
        QByteArray bytes("secret");
        Askpass::zero(bytes);
        QCOMPARE(bytes, QByteArray(6, '\0'));
        QString text(QStringLiteral("secret"));
        Askpass::zero(text);
        QCOMPARE(text, QString(6, QChar(0)));
        // A shared copy is detached first: the other one stays as it was.
        QByteArray shared("shared");
        const QByteArray other = shared;
        Askpass::zero(shared);
        QCOMPARE(shared, QByteArray(6, '\0'));
        QCOMPARE(other, QByteArray("shared"));
    }

    void wipeClearsTheBuffers()
    {
        QByteArray bytes("secret");
        Askpass::wipe(bytes);
        QVERIFY(bytes.isEmpty());
        QString text(QStringLiteral("secret"));
        Askpass::wipe(text);
        QVERIFY(text.isEmpty());
    }

    // accept()'s write: the bytes go out, then its buffer is all zero.
    void sendAnswerZeroesItsBuffer()
    {
        Pipe pipe;
        QByteArray scratch;
        QVERIFY(Askpass::sendAnswer(pipe.write, QStringLiteral("hw-s\u00e9cret"), scratch));
        QCOMPARE(pipe.drain(), QByteArrayLiteral("hw-s\xc3\xa9" "cret\n"));
        QCOMPARE(scratch, QByteArray(10, '\0'));
        Pipe closed;
        closed.closeRead();
        QByteArray failed;
        QVERIFY(!Askpass::sendAnswer(closed.write, QStringLiteral("hw-closed"), failed));
        QCOMPARE(failed, QByteArray(9, '\0'));
    }

    // --- signals around the answer, in a forked child (the binary's handlers)
    void signalAroundTheAnswer_data()
    {
        QTest::addColumn<QString>("before");
        QTest::addColumn<int>("signal");
        QTest::addColumn<int>("code");
        QTest::addColumn<QByteArray>("out");
        QTest::newRow("answered, SIGTERM") << QStringLiteral("accept") << int(SIGTERM) << 0 << QByteArrayLiteral("hw-answer\n");
        QTest::newRow("answered, SIGHUP") << QStringLiteral("accept") << int(SIGHUP) << 0 << QByteArrayLiteral("hw-answer\n");
        QTest::newRow("cancelled, SIGTERM") << QStringLiteral("cancel") << int(SIGTERM) << 1 << QByteArray();
        QTest::newRow("nothing yet, SIGINT") << QStringLiteral("nothing") << int(SIGINT) << 1 << QByteArray();
        QTest::newRow("refused passphrase, SIGTERM") << QStringLiteral("refused") << int(SIGTERM) << 1 << QByteArray();
    }

    void signalAroundTheAnswer()
    {
        QFETCH(QString, before);
        QFETCH(int, signal);
        QFETCH(int, code);
        QFETCH(QByteArray, out);
        Pipe pipe;
        AskpassDialog dialog(request(Askpass::Mode::Password), pipe.write);
        const int status = forked([&] {
            if (before == QLatin1String("accept"))
                dialog.accept(QStringLiteral("hw-answer"), QString());
            else if (before == QLatin1String("cancel"))
                dialog.cancel();
            else if (before == QLatin1String("refused"))
                dialog.accept(QStringLiteral("a\nb"), QString());
            ::raise(signal);
            return 42;
        });
        QVERIFY2(WIFEXITED(status), "the child did not exit");
        QCOMPARE(WEXITSTATUS(status), code);
        QCOMPARE(pipe.drain(), out);
    }

    // A signal while the answer is written: the write ends (the whole answer
    // arrives), then the process exits 0 at once.
    void signalDuringTheWriteLetsItEndThenExits()
    {
        Pipe pipe;
        // A full pipe, so the answer's write blocks until it is read.
        QVERIFY(::fcntl(pipe.write, F_SETFL, O_NONBLOCK) == 0);
        QByteArray filler;
        const QByteArray chunk(4096, 'f');
        for (;;) {
            const ssize_t written = ::write(pipe.write, chunk.constData(), size_t(chunk.size()));
            if (written <= 0)
                break;
            filler.append(chunk.constData(), written);
        }
        QVERIFY(::fcntl(pipe.write, F_SETFL, 0) == 0);
        AskpassDialog dialog(request(Askpass::Mode::Password), pipe.write);
        bool aliveBeforeSignal = false;
        bool aliveAfterSignal = false;
        QByteArray got;
        const int status = forked(
            [&] {
                dialog.accept(QStringLiteral("hw-answer-during"), QString());
                // Only if accept() returned: the signal was swallowed.
                return 42;
            },
            [&](pid_t child) {
                // Until the child is blocked in the answer's write (at most 5 s).
                const QString wchan = QStringLiteral("/proc/%1/wchan").arg(child);
                for (int i = 0; i < 200; ++i) {
                    QFile file(wchan);
                    if (file.open(QIODevice::ReadOnly) && file.readAll().contains("pipe_write"))
                        break;
                    QTest::qWait(25);
                }
                QTest::qWait(100);
                aliveBeforeSignal = running(child);
                ::kill(child, SIGTERM);
                QTest::qWait(300);
                // Still writing: the signal did not cut the answer off.
                aliveAfterSignal = running(child);
                got = pipe.drain();
            });
        QVERIFY(aliveBeforeSignal);
        QVERIFY2(aliveAfterSignal, "the signal ended the process in the middle of the answer");
        QVERIFY2(WIFEXITED(status), "the child did not exit");
        QCOMPARE(WEXITSTATUS(status), 0);
        QCOMPARE(got, filler + QByteArrayLiteral("hw-answer-during\n"));
    }

    // --- the answer channel: fd 1 is /dev/null once it is taken
    void answerChannelIsPrivate()
    {
        Pipe out;
        Pipe err;
        const int status = forked([&] {
            if (::dup2(out.write, STDOUT_FILENO) < 0 || ::dup2(err.write, STDERR_FILENO) < 0)
                return 10;
            const int answer = Askpass::takeAnswerChannel();
            if (answer < 3)
                return 11;
            const int flags = ::fcntl(answer, F_GETFD);
            if (flags < 0 || !(flags & FD_CLOEXEC))
                return 12;
            std::printf("hw-junk-printf\n");
            std::fflush(stdout);
            if (::write(STDOUT_FILENO, "hw-junk-write\n", 14) != 14)
                return 13;
            return Askpass::writeAnswer(answer, QByteArrayLiteral("hw-answer-fd")) ? 0 : 14;
        });
        QVERIFY2(WIFEXITED(status), "the child did not exit");
        QCOMPARE(WEXITSTATUS(status), 0);
        QCOMPARE(out.drain(), QByteArrayLiteral("hw-answer-fd\n"));
        QCOMPARE(err.drain(), QByteArray());
    }

    // --- QT_QPA_PLATFORM
    void platformAllowed_data()
    {
        QTest::addColumn<QByteArray>("value");
        QTest::addColumn<bool>("unset");
        QTest::addColumn<bool>("ok");
        QTest::newRow("unset") << QByteArray() << true << true;
        QTest::newRow("empty (Qt's default, as unset)") << QByteArray("") << false << true;
        for (const char *ok : {"wayland", "wayland-egl", "xcb", "wayland;xcb", "xcb;wayland", "offscreen"})
            QTest::newRow(ok) << QByteArray(ok) << false << true;
        for (const char *bad : {"vnc", "vnc:port=5917", "wayland:x", "xcb:x", "offscreen:x", "eglfs", "linuxfb", "minimal",
                                "minimalegl", "vkkhrdisplay", "wayland;vnc", "vnc;wayland", "wayland;", ";", ";wayland",
                                "wayland;xcb;offscreen", "Wayland", " wayland", "wayland ", "wayland;wayland"})
            QTest::newRow(bad) << QByteArray(bad) << false << false;
    }

    void platformAllowed()
    {
        QFETCH(QByteArray, value);
        QFETCH(bool, unset);
        QFETCH(bool, ok);
        QCOMPARE(Askpass::platformAllowed(unset ? nullptr : value.constData()), ok);
    }

    // --- accessibility never gets what is typed (review-4-security Low-5)
    void accessibilityNeverSeesTheTypedText()
    {
        const QString secret = QStringLiteral("zqxjkv");
        QStringList leaked;
        QStringList control;
        {
            AccessibleText recorder;
            QVERIFY(QAccessible::isActive());
            Pipe pipe;
            Shown shown(request(Askpass::Mode::NewPassword), pipe.write);
            QVERIFY(exposed(shown.window));
            typeText(shown.window, secret);
            QTest::keyClick(shown.window, Qt::Key_Backspace);
            QTest::keyClick(shown.window, Qt::Key_Tab);
            typeText(shown.window, secret);
            QGuiApplication::clipboard()->setText(secret);
            QTest::keySequence(shown.window, QKeySequence::Paste);
            // Undo and redo (still on in Password echo mode) replay the text.
            QTest::keySequence(shown.window, QKeySequence::Undo);
            QTest::keySequence(shown.window, QKeySequence::Undo);
            QTest::keySequence(shown.window, QKeySequence::Redo);
            QTest::keySequence(shown.window, QKeySequence::Redo);
            // A mismatch: the window stays open with the problem line.
            QTest::keyClick(shown.window, Qt::Key_Return);
            QTest::keyClick(shown.window, Qt::Key_Escape);
            leaked = AccessibleText::carrying(secret);
            // The control: setting the text from code does send it, so the
            // recorder works and the rule above is what keeps it out.
            QQmlProperty::write(shown.item("passphrase"), QStringLiteral("text"), secret);
            control = AccessibleText::carrying(secret);
            QCOMPARE(pipe.drain(), QByteArray());
        }
        QGuiApplication::clipboard()->clear();
        QVERIFY2(leaked.isEmpty(), "an accessibility event carried typed characters");
        QVERIFY2(!control.isEmpty(), "the recorder saw nothing (accessibility not active?)");
    }

    // The shipped window sets no passphrase field's text from code, and the
    // check finds each way of doing it.
    void passphraseFieldTextIsNeverSetByCode_data()
    {
        QTest::addColumn<QString>("from");
        QTest::addColumn<QString>("to");
        QTest::addColumn<bool>("found");
        QTest::newRow("the shipped file") << QString() << QString() << false;
        QTest::newRow("a read and a comparison are fine")
            << QStringLiteral("        if (window.done)\n            return\n        const repeat")
            << QStringLiteral("        if (window.done || passphraseField.text === \"\")\n            return\n        const repeat") << false;
        QTest::newRow("text: in the component") << QStringLiteral("persistentSelection: false")
                                                << QStringLiteral("persistentSelection: false\n        text: \"hw\"") << true;
        QTest::newRow("text: on a use") << QStringLiteral("objectName: \"repeat\"")
                                        << QStringLiteral("objectName: \"repeat\"\n            text: window.askpass.prompt") << true;
        QTest::newRow("text = in the component's key handler")
            << QStringLiteral("event.accepted = true") << QStringLiteral("{ text = text + event.text; event.accepted = true }") << true;
        QTest::newRow("text += in the component's key handler")
            << QStringLiteral("event.accepted = true") << QStringLiteral("{ text += event.text; event.accepted = true }") << true;
        QTest::newRow("insert() in the component's key handler")
            << QStringLiteral("event.accepted = true") << QStringLiteral("{ insert(0, event.text); event.accepted = true }") << true;
        QTest::newRow("<id>.text = elsewhere") << QStringLiteral("passphraseField.clear()") << QStringLiteral("passphraseField.text = \"\"")
                                               << true;
        QTest::newRow("<id>.insert() elsewhere") << QStringLiteral("repeatField.clear()") << QStringLiteral("repeatField.insert(0, \"x\")")
                                                 << true;
    }

    void passphraseFieldTextIsNeverSetByCode()
    {
        QFETCH(QString, from);
        QFETCH(QString, to);
        QFETCH(bool, found);
        QString qml = shippedWindowQml();
        QVERIFY(!qml.isEmpty());
        if (!from.isEmpty()) {
            QVERIFY2(qml.count(from) == 1, qPrintable(from));
            qml.replace(from, to);
        }
        const QStringList problems = fieldTextWrites(qml);
        QVERIFY2(problems.isEmpty() != found, qPrintable(problems.join(QLatin1String("; "))));
    }

    // --- the window
    void typeThenOkWritesTheBytes()
    {
        Pipe pipe;
        Shown shown(request(Askpass::Mode::Password), pipe.write);
        QVERIFY(exposed(shown.window));
        QSignalSpy finished(shown.dialog.get(), &AskpassDialog::finished);
        typeText(shown.window, QStringLiteral("correct horse é✓"));
        click(shown.window, shown.item("ok"));
        QCOMPARE(finished.count(), 1);
        QCOMPARE(finished.at(0).at(0).toInt(), 0);
        QCOMPARE(pipe.drain(), QByteArrayLiteral("correct horse \xc3\xa9\xe2\x9c\x93\n"));
        // The field does not keep it.
        QCOMPARE(QQmlProperty::read(shown.item("passphrase"), QStringLiteral("text")).toString(), QString());
    }

    void enterSubmits()
    {
        Pipe pipe;
        Shown shown(request(Askpass::Mode::Password), pipe.write);
        QVERIFY(exposed(shown.window));
        QSignalSpy finished(shown.dialog.get(), &AskpassDialog::finished);
        typeText(shown.window, QStringLiteral("abc"));
        QTest::keyClick(shown.window, Qt::Key_Return);
        QCOMPARE(finished.count(), 1);
        QCOMPARE(finished.at(0).at(0).toInt(), 0);
        QCOMPARE(pipe.drain(), QByteArrayLiteral("abc\n"));
    }

    void escapeCancels()
    {
        Pipe pipe;
        Shown shown(request(Askpass::Mode::Password), pipe.write);
        QVERIFY(exposed(shown.window));
        QSignalSpy finished(shown.dialog.get(), &AskpassDialog::finished);
        typeText(shown.window, QStringLiteral("abc"));
        QTest::keyClick(shown.window, Qt::Key_Escape);
        QCOMPARE(finished.count(), 1);
        QCOMPARE(finished.at(0).at(0).toInt(), 1);
        QCOMPARE(pipe.drain(), QByteArray());
    }

    void cancelButtonCancels()
    {
        Pipe pipe;
        Shown shown(request(Askpass::Mode::NewPassword), pipe.write);
        QVERIFY(exposed(shown.window));
        QSignalSpy finished(shown.dialog.get(), &AskpassDialog::finished);
        typeText(shown.window, QStringLiteral("abc"));
        click(shown.window, shown.item("cancel"));
        QCOMPARE(finished.count(), 1);
        QCOMPARE(finished.at(0).at(0).toInt(), 1);
        QCOMPARE(pipe.drain(), QByteArray());
    }

    void closingTheWindowCancels()
    {
        Pipe pipe;
        Shown shown(request(Askpass::Mode::Password), pipe.write);
        QVERIFY(exposed(shown.window));
        QSignalSpy finished(shown.dialog.get(), &AskpassDialog::finished);
        typeText(shown.window, QStringLiteral("abc"));
        shown.window->close();
        QCOMPARE(finished.count(), 1);
        QCOMPARE(finished.at(0).at(0).toInt(), 1);
        QCOMPARE(pipe.drain(), QByteArray());
    }

    void mismatchedNewPassphraseStaysOpen()
    {
        Pipe pipe;
        Shown shown(request(Askpass::Mode::NewPassword), pipe.write);
        QVERIFY(exposed(shown.window));
        QSignalSpy finished(shown.dialog.get(), &AskpassDialog::finished);
        QQuickItem *repeat = shown.item("repeat");
        QVERIFY(repeat && repeat->isVisible());
        typeText(shown.window, QStringLiteral("first one"));
        QTest::keyClick(shown.window, Qt::Key_Tab);
        QVERIFY(repeat->hasActiveFocus());
        typeText(shown.window, QStringLiteral("first 0ne"));
        click(shown.window, shown.item("ok"));
        QCOMPARE(finished.count(), 0);
        QVERIFY(shown.window->isVisible());
        QQuickItem *problem = shown.item("problem");
        QVERIFY(problem->isVisible());
        QCOMPARE(QQmlProperty::read(problem, QStringLiteral("text")).toString(), QStringLiteral("The two passphrases don't match."));
        // Fixed: the answer is the one passphrase.
        QQmlProperty::write(repeat, QStringLiteral("text"), QStringLiteral("first one"));
        click(shown.window, shown.item("ok"));
        QCOMPARE(finished.count(), 1);
        QCOMPARE(finished.at(0).at(0).toInt(), 0);
        QCOMPARE(pipe.drain(), QByteArrayLiteral("first one\n"));
    }

    void passwordModeHasOneField()
    {
        Pipe pipe;
        Shown shown(request(Askpass::Mode::Password), pipe.write);
        QVERIFY(exposed(shown.window));
        QVERIFY(!shown.item("repeat")->isVisible());
    }

    void refusedPassphraseStaysOpen_data()
    {
        QTest::addColumn<QString>("text");
        QTest::addColumn<QString>("message");
        const QString lineBreak = QStringLiteral("The passphrase can't contain a line break or a NUL character.");
        QTest::newRow("line feed") << QStringLiteral("ab\ncd") << lineBreak;
        QTest::newRow("carriage return") << QStringLiteral("ab\rcd") << lineBreak;
        QTest::newRow("NUL") << (QStringLiteral("ab") + QChar(0) + QStringLiteral("cd")) << lineBreak;
        QTest::newRow("empty") << QString() << QStringLiteral("Enter a passphrase.");
        QTest::newRow("1025 bytes") << QString(1025, QLatin1Char('x')) << QStringLiteral("The passphrase is too long (at most 1024 bytes).");
    }

    void refusedPassphraseStaysOpen()
    {
        QFETCH(QString, text);
        QFETCH(QString, message);
        Pipe pipe;
        Shown shown(request(Askpass::Mode::Password), pipe.write);
        QVERIFY(exposed(shown.window));
        QSignalSpy finished(shown.dialog.get(), &AskpassDialog::finished);
        // As a paste or an input method could put it there.
        QQmlProperty::write(shown.item("passphrase"), QStringLiteral("text"), text);
        click(shown.window, shown.item("ok"));
        QCOMPARE(finished.count(), 0);
        QVERIFY(shown.window->isVisible());
        QCOMPARE(QQmlProperty::read(shown.item("problem"), QStringLiteral("text")).toString(), message);
        QCOMPARE(pipe.drain(), QByteArray());
    }

    void copyAndCutLeaveTheClipboardUnchanged()
    {
        Pipe pipe;
        Shown shown(request(Askpass::Mode::NewPassword), pipe.write);
        QVERIFY(exposed(shown.window));
        QClipboard *clipboard = QGuiApplication::clipboard();
        clipboard->setText(QStringLiteral("hw-clipboard-before"));
        QCOMPARE(clipboard->text(), QStringLiteral("hw-clipboard-before"));
        for (const char *name : {"passphrase", "repeat"}) {
            QQuickItem *field = shown.item(name);
            field->forceActiveFocus();
            typeText(shown.window, QStringLiteral("hw-secret-clip"));
            QMetaObject::invokeMethod(field, "selectAll");
            QMetaObject::invokeMethod(field, "copy");
            QCOMPARE(clipboard->text(), QStringLiteral("hw-clipboard-before"));
            QMetaObject::invokeMethod(field, "cut");
            QCOMPARE(clipboard->text(), QStringLiteral("hw-clipboard-before"));
            for (const QKeySequence &keys : {QKeySequence(QKeySequence::Copy), QKeySequence(QKeySequence::Cut),
                                             QKeySequence(Qt::CTRL | Qt::Key_Insert), QKeySequence(Qt::SHIFT | Qt::Key_Delete)}) {
                QMetaObject::invokeMethod(field, "selectAll");
                QTest::keySequence(shown.window, keys);
                QCOMPARE(clipboard->text(), QStringLiteral("hw-clipboard-before"));
            }
        }
        QCOMPARE(pipe.drain(), QByteArray());
    }

    void pasteIntoTheFieldWorks()
    {
        Pipe pipe;
        Shown shown(request(Askpass::Mode::Password), pipe.write);
        QVERIFY(exposed(shown.window));
        QSignalSpy finished(shown.dialog.get(), &AskpassDialog::finished);
        QGuiApplication::clipboard()->setText(QStringLiteral("pasted-in"));
        QTest::keySequence(shown.window, QKeySequence::Paste);
        QCOMPARE(QQmlProperty::read(shown.item("passphrase"), QStringLiteral("text")).toString(), QStringLiteral("pasted-in"));
        QTest::keyClick(shown.window, Qt::Key_Return);
        QCOMPARE(finished.count(), 1);
        QCOMPARE(pipe.drain(), QByteArrayLiteral("pasted-in\n"));
    }

    // --- the text box window (task 015 B1)
    void textBoxShowsOnlyTheTextArea()
    {
        Pipe pipe;
        Shown shown(request(Askpass::Mode::TextBox, QString::fromUtf8(kLabel)), pipe.write);
        QVERIFY(exposed(shown.window));
        QVERIFY(shown.item("text") && shown.item("text")->isVisible());
        QVERIFY(!shown.item("passphrase")->isVisible());
        QVERIFY(!shown.item("repeat")->isVisible());
        QVERIFY(shown.item("text")->hasActiveFocus());
        QCOMPARE(QQmlProperty::read(shown.item("prompt"), QStringLiteral("text")).toString(), QString::fromUtf8(kLabel));
        // Everything fits: the buttons are inside the window.
        for (const char *name : {"ok", "cancel", "text"}) {
            const QRectF box = shown.item(name)->mapRectToScene(QRectF(0, 0, shown.item(name)->width(), shown.item(name)->height()));
            QVERIFY2(box.bottom() <= shown.window->height() && box.right() <= shown.window->width(), name);
        }
        // Plain text only: the area, the label and the problem line.
        QCOMPARE(QQmlProperty::read(shown.item("text"), QStringLiteral("textFormat")).toInt(), int(Qt::PlainText));
        QCOMPARE(QQmlProperty::read(shown.item("prompt"), QStringLiteral("textFormat")).toInt(), int(Qt::PlainText));
        QCOMPARE(QQmlProperty::read(shown.item("problem"), QStringLiteral("textFormat")).toInt(), int(Qt::PlainText));
        QCOMPARE(pipe.drain(), QByteArray());
    }

    void textBoxOkIsOffWhileEmpty()
    {
        Pipe pipe;
        Shown shown(request(Askpass::Mode::TextBox, QString::fromUtf8(kLabel)), pipe.write);
        QVERIFY(exposed(shown.window));
        QSignalSpy finished(shown.dialog.get(), &AskpassDialog::finished);
        QQuickItem *ok = shown.item("ok");
        QVERIFY(!ok->isEnabled());
        click(shown.window, ok);
        QTest::keyClick(shown.window, Qt::Key_Return, Qt::ControlModifier);
        QCOMPARE(finished.count(), 0);
        typeText(shown.window, QStringLiteral("x"));
        QVERIFY(ok->isEnabled());
        QTest::keyClick(shown.window, Qt::Key_Backspace);
        QVERIFY(!ok->isEnabled());
        // Blank (spaces, a tab, a line break) is no text either.
        typeText(shown.window, QStringLiteral("  \t"));
        QTest::keyClick(shown.window, Qt::Key_Return);
        QVERIFY(!ok->isEnabled());
        click(shown.window, ok);
        QTest::keyClick(shown.window, Qt::Key_Return, Qt::ControlModifier);
        QCOMPARE(finished.count(), 0);
        typeText(shown.window, QStringLiteral("y"));
        QVERIFY(ok->isEnabled());
        QCOMPARE(pipe.drain(), QByteArray());
    }

    // Return is a new line in the text box; OK (or Ctrl+Return) sends.
    void textBoxReturnIsANewLineAndOkSends()
    {
        Pipe pipe;
        Shown shown(request(Askpass::Mode::TextBox, QString::fromUtf8(kLabel)), pipe.write);
        QVERIFY(exposed(shown.window));
        QSignalSpy finished(shown.dialog.get(), &AskpassDialog::finished);
        typeText(shown.window, QStringLiteral("first line"));
        QTest::keyClick(shown.window, Qt::Key_Return);
        QTest::keyClick(shown.window, Qt::Key_Enter);
        typeText(shown.window, QStringLiteral("é✓ third"));
        QCOMPARE(finished.count(), 0);
        click(shown.window, shown.item("ok"));
        QCOMPARE(finished.count(), 1);
        QCOMPARE(finished.at(0).at(0).toInt(), 0);
        QCOMPARE(pipe.drain(), QByteArrayLiteral("first line\n\n\xc3\xa9\xe2\x9c\x93 third\n"));
        // The area does not keep it.
        QCOMPARE(QQmlProperty::read(shown.item("text"), QStringLiteral("text")).toString(), QString());
    }

    void textBoxCtrlReturnSends()
    {
        Pipe pipe;
        Shown shown(request(Askpass::Mode::TextBox, QString::fromUtf8(kLabel)), pipe.write);
        QVERIFY(exposed(shown.window));
        QSignalSpy finished(shown.dialog.get(), &AskpassDialog::finished);
        typeText(shown.window, QStringLiteral("abc"));
        QTest::keyClick(shown.window, Qt::Key_Return, Qt::ControlModifier);
        QCOMPARE(finished.count(), 1);
        QCOMPARE(finished.at(0).at(0).toInt(), 0);
        QCOMPARE(pipe.drain(), QByteArrayLiteral("abc\n"));
    }

    void textBoxCancels_data()
    {
        QTest::addColumn<QString>("how");
        QTest::newRow("Escape") << QStringLiteral("escape");
        QTest::newRow("Cancel") << QStringLiteral("cancel");
        QTest::newRow("close") << QStringLiteral("close");
    }

    void textBoxCancels()
    {
        QFETCH(QString, how);
        Pipe pipe;
        Shown shown(request(Askpass::Mode::TextBox, QString::fromUtf8(kLabel)), pipe.write);
        QVERIFY(exposed(shown.window));
        QSignalSpy finished(shown.dialog.get(), &AskpassDialog::finished);
        typeText(shown.window, QStringLiteral("abc"));
        if (how == QLatin1String("escape"))
            QTest::keyClick(shown.window, Qt::Key_Escape);
        else if (how == QLatin1String("cancel"))
            click(shown.window, shown.item("cancel"));
        else
            shown.window->close();
        QCOMPARE(finished.count(), 1);
        QCOMPARE(finished.at(0).at(0).toInt(), 1);
        QCOMPARE(pipe.drain(), QByteArray());
    }

    // User decision Q6b: paste in and copy out both work in the text box.
    void textBoxPasteInAndCopyOut()
    {
        Pipe pipe;
        Shown shown(request(Askpass::Mode::TextBox, QString::fromUtf8(kLabel)), pipe.write);
        QVERIFY(exposed(shown.window));
        QSignalSpy finished(shown.dialog.get(), &AskpassDialog::finished);
        QClipboard *clipboard = QGuiApplication::clipboard();
        clipboard->setText(QStringLiteral("pasted <i>prompt</i>\r\nline two"));
        QTest::keySequence(shown.window, QKeySequence::Paste);
        QQuickItem *area = shown.item("text");
        const QString shownText = QQmlProperty::read(area, QStringLiteral("text")).toString();
        QVERIFY2(shownText.startsWith(QStringLiteral("pasted <i>prompt</i>")), qPrintable(shownText));
        QMetaObject::invokeMethod(area, "selectAll");
        QTest::keySequence(shown.window, QKeySequence::Copy);
        QCOMPARE(clipboard->text(), shownText);
        click(shown.window, shown.item("ok"));
        QCOMPARE(finished.count(), 1);
        QCOMPARE(pipe.drain(), QByteArrayLiteral("pasted <i>prompt</i>\nline two\n"));
        clipboard->clear();
    }

    void textBoxRefusedTextStaysOpen_data()
    {
        QTest::addColumn<QString>("text");
        QTest::addColumn<QString>("message");
        const QString control = QStringLiteral("The text can't contain control characters (line breaks and tabs are fine).");
        QTest::newRow("NUL") << (QStringLiteral("ab") + QChar(0) + QStringLiteral("cd")) << control;
        QTest::newRow("escape") << QStringLiteral("a\x1b[31mb") << control;
        QTest::newRow("32001 characters") << QString(32001, QLatin1Char('x'))
                                          << QStringLiteral("The text is too long (at most 32000 characters).");
    }

    void textBoxRefusedTextStaysOpen()
    {
        QFETCH(QString, text);
        QFETCH(QString, message);
        Pipe pipe;
        Shown shown(request(Askpass::Mode::TextBox, QString::fromUtf8(kLabel)), pipe.write);
        QVERIFY(exposed(shown.window));
        QSignalSpy finished(shown.dialog.get(), &AskpassDialog::finished);
        // As a paste or an input method could put it there.
        QQmlProperty::write(shown.item("text"), QStringLiteral("text"), text);
        click(shown.window, shown.item("ok"));
        QCOMPARE(finished.count(), 0);
        QVERIFY(shown.window->isVisible());
        QCOMPARE(QQmlProperty::read(shown.item("problem"), QStringLiteral("text")).toString(), message);
        QCOMPARE(pipe.drain(), QByteArray());
    }

    void fieldsAndTextsAreLockedDown()
    {
        Pipe pipe;
        const QString markup = QStringLiteral("<b>bold</b> <a href=\"https://example.org\">link</a> &amp;");
        Shown shown(request(Askpass::Mode::NewPassword, markup), pipe.write);
        QVERIFY(exposed(shown.window));
        QCOMPARE(shown.window->title(), QString::fromUtf8(kTitle));
        // Everything fits: the buttons are inside the window.
        for (const char *name : {"ok", "cancel", "repeat"}) {
            const QRectF box = shown.item(name)->mapRectToScene(QRectF(0, 0, shown.item(name)->width(), shown.item(name)->height()));
            QVERIFY2(box.bottom() <= shown.window->height() && box.right() <= shown.window->width(), name);
        }
        QQuickItem *prompt = shown.item("prompt");
        QCOMPARE(QQmlProperty::read(prompt, QStringLiteral("text")).toString(), markup);
        QCOMPARE(QQmlProperty::read(prompt, QStringLiteral("textFormat")).toInt(), int(Qt::PlainText));
        QCOMPARE(QQmlProperty::read(shown.item("problem"), QStringLiteral("textFormat")).toInt(), int(Qt::PlainText));
        const int hints = Qt::ImhSensitiveData | Qt::ImhHiddenText | Qt::ImhNoPredictiveText | Qt::ImhNoAutoUppercase;
        for (const char *name : {"passphrase", "repeat"}) {
            QQuickItem *field = shown.item(name);
            QVERIFY(field);
            // TextInput.Password
            QCOMPARE(QQmlProperty::read(field, QStringLiteral("echoMode")).toInt(), 2);
            QCOMPARE(QQmlProperty::read(field, QStringLiteral("inputMethodHints")).toInt(), hints);
            QCOMPARE(QQmlProperty::read(field, QStringLiteral("persistentSelection")).toBool(), false);
            const QQmlProperty menu(field, QStringLiteral("ContextMenu.menu"), qmlContext(field));
            QVERIFY(menu.isValid());
            QVERIFY(!menu.read().value<QObject *>());
        }
    }

    // --- logging
    void debugLoggingNeverPrintsThePassphrase()
    {
        const QByteArray secret = QByteArrayLiteral("hw-Secret-7319");
        const QtMessageHandler previous = qInstallMessageHandler(Askpass::messageHandler);
        QLoggingCategory::setFilterRules(QStringLiteral("*.debug=true\n*.info=true"));
        QByteArray err;
        QByteArray out;
        {
            StderrCapture capture;
            {
                Pipe pipe;
                Shown shown(request(Askpass::Mode::NewPassword), pipe.write);
                if (exposed(shown.window)) {
                    typeText(shown.window, QString::fromLatin1(secret));
                    QTest::keyClick(shown.window, Qt::Key_Tab);
                    typeText(shown.window, QString::fromLatin1(secret));
                    // Anything at all that carries the text.
                    qDebug("%s", secret.constData());
                    qInfo("%s", secret.constData());
                    qWarning("%s", secret.constData());
                    qCritical("%s", secret.constData());
                    QTest::keyClick(shown.window, Qt::Key_Return);
                }
                out = pipe.drain();
            }
            err = capture.take();
        }
        QLoggingCategory::setFilterRules(QString());
        qInstallMessageHandler(previous);
        QCOMPARE(out, secret + '\n');
        for (int length = 4; length <= secret.size(); ++length) {
            for (int start = 0; start + length <= secret.size(); ++start)
                QVERIFY2(!err.contains(secret.mid(start, length)), "a piece of the passphrase reached stderr");
        }
        QCOMPARE(err, QByteArray());
    }

    // --- process setup
    void signalsAreHandled()
    {
        for (int signal : {SIGTERM, SIGINT, SIGHUP}) {
            struct sigaction current;
            QCOMPARE(::sigaction(signal, nullptr, &current), 0);
            QVERIFY(current.sa_handler != SIG_DFL && current.sa_handler != SIG_IGN);
        }
        struct sigaction pipe;
        QCOMPARE(::sigaction(SIGPIPE, nullptr, &pipe), 0);
        QVERIFY(pipe.sa_handler == SIG_IGN);
    }

    void dropEnvironmentRemovesTheNames()
    {
        const char *names[] = {"QML_IMPORT_PATH", "QML2_IMPORT_PATH", "QT_PLUGIN_PATH", "QT_QPA_PLATFORM_PLUGIN_PATH",
                               "GTK_PATH", "GIO_EXTRA_MODULES", "QML_XHR_ALLOW_FILE_READ", "WAYLAND_DEBUG",
                               "QML_DEBUG_ARGS", "QML_IMPORT_TRACE", "QT_DEBUG_PLUGINS", "G_MESSAGES_DEBUG",
                               "QT_FATAL_WARNINGS", "QT_FATAL_CRITICALS", "QSG_RHI_PIPELINE_CACHE_SAVE",
                               "QSG_RHI_PIPELINE_CACHE_LOAD",
                               // Qt's generic input plugins (review-5-security N-1): tuiotouch listens on UDP 3333.
                               "QT_QPA_GENERIC_PLUGINS",
                               // And their settings, by prefix (QT_QPA_EVDEV_*, QT_QPA_TSLIB*, QT_QPA_FB_*).
                               "QT_QPA_EVDEV_KEYBOARD_PARAMETERS", "QT_QPA_EVDEV_MOUSE_PARAMETERS",
                               "QT_QPA_EVDEV_TOUCHSCREEN_PARAMETERS", "QT_QPA_EVDEV_TABLET_PARAMETERS",
                               "QT_QPA_EVDEV_FUTURE", "QT_QPA_TSLIB", "QT_QPA_TSLIB_DEVICE", "QT_QPA_TSLIBX",
                               "QT_QPA_FB_DRM", "QT_QPA_FB_HIDECURSOR", "QT_QPA_FB_DISABLE_INPUT"};
        // Names that only look alike: they stay.
        const char *kept[] = {"HW_TEST_KEPT", "XQT_QPA_GENERIC_PLUGINS", "QT_QPA_GENERIC_PLUGINS_X",
                              "qt_qpa_generic_plugins", "QT_QPA_EVDEV", "XQT_QPA_EVDEV_MOUSE_PARAMETERS",
                              "QT_QPA_FB", "QT_QPA_FBX", "QT_QPA_TSLI", "qt_qpa_fb_drm"};
        const QByteArray platform = qgetenv("QT_QPA_PLATFORM");
        for (const char *name : names)
            qputenv(name, "/nonexistent/hw-planted");
        for (const char *name : kept)
            qputenv(name, "kept");
        // A prefixed name twice in environ, put there by hand (as
        // tst_webengineenv: the array lives as long as the process, since
        // environ may still point into it afterwards).
        static char duplicate[] = "QT_QPA_EVDEV_MOUSE_PARAMETERS=/dev/input/event9";
        static std::vector<char *> entries;
        entries.clear();
        for (char **entry = environ; entry && *entry; ++entry)
            entries.push_back(*entry);
        entries.push_back(duplicate);
        entries.push_back(nullptr);
        environ = entries.data();
        Askpass::dropEnvironment();
        std::vector<QByteArray> left;
        for (char **entry = environ; entry && *entry; ++entry)
            left.emplace_back(*entry);
        for (const char *name : names) {
            for (const QByteArray &entry : left)
                QVERIFY2(!entry.startsWith(QByteArray(name) + '='), name);
        }
        for (const char *name : kept) {
            const bool there = std::any_of(left.cbegin(), left.cend(),
                                           [name](const QByteArray &entry) { return entry == QByteArray(name) + "=kept"; });
            QVERIFY2(there, name);
            qunsetenv(name);
        }
        // QT_QPA_PLATFORM itself is not touched (main.cpp checks it first).
        QCOMPARE(qgetenv("QT_QPA_PLATFORM"), platform);
        QCOMPARE(qgetenv("QML_DISABLE_DISK_CACHE"), QByteArray("1"));
        // Qt's shader cache (the env twin of AA_DisableShaderDiskCache) and Mesa's own.
        QCOMPARE(qgetenv("QT_DISABLE_SHADER_DISK_CACHE"), QByteArray("1"));
        QCOMPARE(qgetenv("MESA_SHADER_CACHE_DISABLE"), QByteArray("true"));
    }

    // Last of the in-process ones: this process stays undumpable after it.
    void hardenSetsDumpableCoreAndDeathSignal()
    {
        QVERIFY(Askpass::harden());
        QCOMPARE(::prctl(PR_GET_DUMPABLE, 0, 0, 0, 0), 0);
        struct rlimit core;
        QCOMPARE(::getrlimit(RLIMIT_CORE, &core), 0);
        QCOMPARE(quint64(core.rlim_cur), quint64(0));
        QCOMPARE(quint64(core.rlim_max), quint64(0));
        int death = 0;
        QCOMPARE(::prctl(PR_GET_PDEATHSIG, &death, 0, 0, 0), 0);
        QCOMPARE(death, int(SIGTERM));
        QVERIFY(Askpass::parentAlive(qint64(::getppid())));
        QVERIFY(!Askpass::parentAlive(qint64(::getppid()) + 1));
        ::prctl(PR_SET_PDEATHSIG, 0, 0, 0, 0);
    }

    void writtenUnderLetsOnlyFontconfigsCacheThrough()
    {
        QTemporaryDir home;
        QDir dir(home.path());
        QVERIFY(dir.mkpath(QStringLiteral(".cache/fontconfig")));
        QVERIFY(dir.mkpath(QStringLiteral(".cache/hearthwire-askpass/qmlcache")));
        for (const char *name : {".cache/fontconfig/CACHEDIR.TAG", ".cache/fontconfig/923e285e415b1073c8df160bee08820f-le64.cache-9",
                                 ".cache/fontconfig/notes.txt", ".cache/hearthwire-askpass/qmlcache/x.qmlc"}) {
            QFile file(dir.filePath(QLatin1String(name)));
            QVERIFY(file.open(QIODevice::WriteOnly));
        }
        QCOMPARE(writtenUnder(home.path()),
                 (QStringList{QStringLiteral(".cache/fontconfig/notes.txt"), QStringLiteral(".cache/hearthwire-askpass"),
                              QStringLiteral(".cache/hearthwire-askpass/qmlcache"),
                              QStringLiteral(".cache/hearthwire-askpass/qmlcache/x.qmlc")}));
    }

    // --- the real binary
    void binaryRefusesBadArguments_data()
    {
        QTest::addColumn<QStringList>("arguments");
        const QString t = QString::fromUtf8(kTitle);
        const QString p = QString::fromUtf8(kPrompt);
        QTest::newRow("nothing") << QStringList{};
        QTest::newRow("extra") << QStringList{QStringLiteral("--title"), t, QStringLiteral("--password"), p, QStringLiteral("x")};
        QTest::newRow("reordered") << QStringList{QStringLiteral("--password"), p, QStringLiteral("--title"), t};
        QTest::newRow("-platform x") << QStringList{QStringLiteral("--title"), t, QStringLiteral("--password"), p,
                                                    QStringLiteral("-platform"), QStringLiteral("x")};
        QTest::newRow("-qmljsdebugger") << QStringList{QStringLiteral("--title"), t, QStringLiteral("--password"), p,
                                                       QStringLiteral("-qmljsdebugger=port:1")};
        QTest::newRow("201 characters") << QStringList{QStringLiteral("--title"), QString(201, QLatin1Char('T')),
                                                       QStringLiteral("--password"), p};
        QTest::newRow("control character") << QStringList{QStringLiteral("--title"), t, QStringLiteral("--password"),
                                                          QStringLiteral("a\x1b")};
        QTest::newRow("text box with kdialog's initial text")
            << QStringList{QStringLiteral("--title"), t, QStringLiteral("--textinputbox"), p, QStringLiteral("init")};
    }

    void binaryRefusesBadArguments()
    {
        QFETCH(QStringList, arguments);
        QTemporaryDir home;
        QProcess process;
        QProcessEnvironment env = binaryEnvironment(home.path());
        // No platform at all: a Qt start would end with the no-window line.
        env.insert(QStringLiteral("QT_QPA_PLATFORM"), QStringLiteral("wayland"));
        env.insert(QStringLiteral("WAYLAND_DISPLAY"), QStringLiteral("hw-no-display"));
        process.setProcessEnvironment(env);
        process.start(askpassBinary(), arguments);
        QVERIFY(process.waitForFinished(30000));
        QCOMPARE(process.exitStatus(), QProcess::NormalExit);
        QCOMPARE(process.exitCode(), 2);
        QCOMPARE(process.readAllStandardOutput(), QByteArray());
        QCOMPARE(process.readAllStandardError(), QByteArray(Askpass::kUsageLine.data(), qsizetype(Askpass::kUsageLine.size())));
        const QStringList written = filesUnder(home.path());
        QVERIFY2(written.isEmpty(), qPrintable(written.join(QLatin1Char(' '))));
    }

    void binaryWithoutADisplayExitsTwo()
    {
        QTemporaryDir home;
        QProcess process;
        QProcessEnvironment env = binaryEnvironment(home.path());
        env.insert(QStringLiteral("QT_QPA_PLATFORM"), QStringLiteral("wayland"));
        env.insert(QStringLiteral("WAYLAND_DISPLAY"), QStringLiteral("hw-no-display"));
        process.setProcessEnvironment(env);
        process.start(askpassBinary(), {QStringLiteral("--title"), QString::fromUtf8(kTitle), QStringLiteral("--password"),
                                        QString::fromUtf8(kPrompt)});
        QVERIFY(process.waitForFinished(30000));
        QCOMPARE(process.exitStatus(), QProcess::NormalExit);
        QCOMPARE(process.exitCode(), 2);
        QCOMPARE(process.readAllStandardOutput(), QByteArray());
        QCOMPARE(process.readAllStandardError(), QByteArray(Askpass::kNoWindowLine.data(), qsizetype(Askpass::kNoWindowLine.size())));
    }

    // review-4 M1: vnc would listen on the network, unauthenticated.
    void binaryRefusesAPlatform_data()
    {
        QTest::addColumn<QString>("platform");
        QTest::newRow("vnc") << QStringLiteral("vnc");
        QTest::newRow("vnc:port=5917") << QStringLiteral("vnc:port=5917");
        QTest::newRow("offscreen:options") << QStringLiteral("offscreen:fontengine=freetype");
        QTest::newRow("minimal") << QStringLiteral("minimal");
    }

    void binaryRefusesAPlatform()
    {
        // The premise: the window would start if the platform were allowed
        // (without root mapped it never starts, and the row would be vacuous).
        HW_NEED_ROOT_MAPPED();
        QFETCH(QString, platform);
        QTemporaryDir home;
        QProcess process;
        QProcessEnvironment env = binaryEnvironment(home.path());
        env.insert(QStringLiteral("QT_QPA_PLATFORM"), platform);
        process.setProcessEnvironment(env);
        process.start(askpassBinary(), {QStringLiteral("--title"), QString::fromUtf8(kTitle), QStringLiteral("--password"),
                                        QString::fromUtf8(kPrompt)});
        const bool finished = process.waitForFinished(10000);
        if (!finished)
            process.kill();
        QVERIFY2(finished, "the window started on a refused platform");
        QCOMPARE(process.exitStatus(), QProcess::NormalExit);
        QCOMPARE(process.exitCode(), 2);
        QCOMPARE(process.readAllStandardOutput(), QByteArray());
        QCOMPARE(process.readAllStandardError(), QByteArray(Askpass::kNoWindowLine.data(), qsizetype(Askpass::kNoWindowLine.size())));
        const QStringList written = filesUnder(home.path());
        QVERIFY2(written.isEmpty(), qPrintable(written.join(QLatin1Char(' '))));
    }

    // review-4-security Low-2: a library writing to fd 1 while the window is
    // up (here a preloaded one, from a thread, as GLib's debug writer would)
    // reaches /dev/null, never the stream the answer goes to.
    void binaryStdoutWritesNeverReachTheAnswerStream()
    {
        HW_NEED_ROOT_MAPPED();
        QTemporaryDir home;
        QProcess process;
        QProcessEnvironment env = binaryEnvironment(home.path());
        env.insert(QStringLiteral("LD_PRELOAD"), QStringLiteral(HW_ASKPASS_STDOUT_WRITER));
        process.setProcessEnvironment(env);
        process.start(askpassBinary(), {QStringLiteral("--title"), QString::fromUtf8(kTitle), QStringLiteral("--password"),
                                        QString::fromUtf8(kPrompt)});
        QVERIFY(process.waitForStarted(10000));
        const qint64 pid = process.processId();
        QVERIFY(waitHardened(pid));
        // The writer writes at 1, 1.5 and 2 s.
        QTest::qWait(2500);
        QCOMPARE(process.state(), QProcess::Running);
        QCOMPARE(::kill(pid_t(pid), SIGTERM), 0);
        QVERIFY(process.waitForFinished(10000));
        QCOMPARE(process.exitStatus(), QProcess::NormalExit);
        QCOMPARE(process.exitCode(), 1);
        QCOMPARE(process.readAllStandardOutput(), QByteArray());
        QCOMPARE(process.readAllStandardError(), QByteArray());
    }

    // review-5-security N-1: QT_QPA_GENERIC_PLUGINS=tuiotouch would make Qt
    // load its TUIO touch plugin, which listens on UDP port 3333 (touch
    // events from anyone on the network). With it set, nothing in this
    // network namespace starts listening while the window is up. The binary
    // is not dumpable, so its /proc/<pid>/fd can't be read here: the check
    // is every listening TCP and bound UDP socket of the namespace, before
    // and while the window is up (a socket another test opens meanwhile
    // can only make it red, never green).
    void binaryOpensNoNetworkSocket()
    {
        HW_NEED_ROOT_MAPPED();
        if (!tuioPluginInstalled()) {
            if (qEnvironmentVariable("HW_REQUIRE_BINARY_TESTS") == QLatin1String("1"))
                QFAIL("Qt's tuiotouch plugin is missing, but HW_REQUIRE_BINARY_TESTS=1: this proof must run here");
            QSKIP("Qt's tuiotouch plugin is not installed here");
        }
        // The control: the check sees a bound UDP socket of this process.
        {
            const QList<InetSocket> before = openSockets();
            BoundUdp control;
            QVERIFY(control.fd >= 0);
            QCOMPARE(newSockets(before, openSockets()).size(), 1);
        }
        QTemporaryDir home;
        QProcess process;
        QProcessEnvironment env = binaryEnvironment(home.path());
        env.insert(QStringLiteral("QT_QPA_GENERIC_PLUGINS"), QStringLiteral("tuiotouch"));
        env.insert(QStringLiteral("QT_QPA_EVDEV_TOUCHSCREEN_PARAMETERS"), QStringLiteral("/dev/null"));
        process.setProcessEnvironment(env);
        const QList<InetSocket> before = openSockets();
        process.start(askpassBinary(), {QStringLiteral("--title"), QString::fromUtf8(kTitle), QStringLiteral("--password"),
                                        QString::fromUtf8(kPrompt)});
        QVERIFY(process.waitForStarted(10000));
        const qint64 pid = process.processId();
        QVERIFY(waitHardened(pid));
        // The window is up by then (it ends early otherwise); Qt loads the
        // generic plugins in QGuiApplication's constructor, before it.
        QTest::qWait(1500);
        const QStringList opened = newSockets(before, openSockets());
        QCOMPARE(process.state(), QProcess::Running);
        QCOMPARE(::kill(pid_t(pid), SIGTERM), 0);
        QVERIFY(process.waitForFinished(10000));
        QVERIFY2(opened.isEmpty(), qPrintable(opened.join(QStringLiteral("; "))));
        QCOMPARE(process.exitStatus(), QProcess::NormalExit);
        QCOMPARE(process.exitCode(), 1);
        QCOMPARE(process.readAllStandardOutput(), QByteArray());
        QCOMPARE(process.readAllStandardError(), QByteArray());
    }

    // Started with fd 1 closed: there is no answer channel, so it ends
    // before Qt with the harden line and 2 (nothing shown, nothing written).
    void binaryWithStdoutClosedExitsTwo()
    {
        QTemporaryDir home;
        QProcess shell;
        shell.setProcessEnvironment(binaryEnvironment(home.path()));
        shell.start(QStringLiteral("/bin/sh"),
                    {QStringLiteral("-c"), QStringLiteral("exec \"$0\" --title \"$1\" --password \"$2\" >&-"),
                     askpassBinary(), QString::fromUtf8(kTitle), QString::fromUtf8(kPrompt)});
        const bool finished = shell.waitForFinished(10000);
        if (!finished)
            shell.kill();
        QVERIFY2(finished, "the window started without an answer channel");
        QCOMPARE(shell.exitStatus(), QProcess::NormalExit);
        QCOMPARE(shell.exitCode(), 2);
        QCOMPARE(shell.readAllStandardOutput(), QByteArray());
        QCOMPARE(shell.readAllStandardError(), QByteArray(Askpass::kHardenLine.data(), qsizetype(Askpass::kHardenLine.size())));
        const QStringList written = filesUnder(home.path());
        QVERIFY2(written.isEmpty(), qPrintable(written.join(QLatin1Char(' '))));
    }

    void binarySignalExitsOne_data()
    {
        QTest::addColumn<int>("signal");
        QTest::addColumn<QString>("mode");
        QTest::newRow("SIGTERM") << int(SIGTERM) << QStringLiteral("--password");
        QTest::newRow("SIGINT") << int(SIGINT) << QStringLiteral("--newpassword");
        QTest::newRow("SIGHUP") << int(SIGHUP) << QStringLiteral("--password");
        QTest::newRow("SIGTERM, text box") << int(SIGTERM) << QStringLiteral("--textinputbox");
    }

    void binarySignalExitsOne()
    {
        HW_NEED_ROOT_MAPPED();
        QFETCH(int, signal);
        QFETCH(QString, mode);
        QTemporaryDir home;
        QProcess process;
        process.setProcessEnvironment(binaryEnvironment(home.path()));
        process.start(askpassBinary(), {QStringLiteral("--title"), QString::fromUtf8(kTitle), mode,
                                        QString::fromUtf8(mode == QLatin1String("--textinputbox") ? kLabel : kPrompt)});
        QVERIFY(process.waitForStarted(10000));
        const qint64 pid = process.processId();
        QVERIFY(waitHardened(pid));
        // The window is up by then (it ends early otherwise).
        QTest::qWait(1500);
        QCOMPARE(process.state(), QProcess::Running);
        // Not dumpable: /proc/<pid>/status is root's and the environment can't be read.
        struct stat info;
        QCOMPARE(::stat(QByteArray("/proc/" + QByteArray::number(pid) + "/status").constData(), &info), 0);
        QVERIFY(info.st_uid != ::getuid());
        const int environ = ::open(QByteArray("/proc/" + QByteArray::number(pid) + "/environ").constData(), O_RDONLY | O_CLOEXEC);
        QVERIFY(environ < 0);
        QCOMPARE(::kill(pid_t(pid), signal), 0);
        QVERIFY(process.waitForFinished(10000));
        QCOMPARE(process.exitStatus(), QProcess::NormalExit);
        QCOMPARE(process.exitCode(), 1);
        QCOMPARE(process.readAllStandardOutput(), QByteArray());
        // Debug logging on, still nothing: no message text ever.
        QCOMPARE(process.readAllStandardError(), QByteArray());
        // No cache, config or state file of its own.
        const QStringList written = writtenUnder(home.path());
        QVERIFY2(written.isEmpty(), qPrintable(written.join(QLatin1Char(' '))));
    }

    void binaryParentDeathExitsOne()
    {
        HW_NEED_ROOT_MAPPED();
        // Orphans come to this process (as tst_webengineenv), so the exit
        // status of askpass after its parent (sh) died can be read here.
        QCOMPARE(::prctl(PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0), 0);
        QTemporaryDir home;
        QProcess shell;
        shell.setProcessEnvironment(binaryEnvironment(home.path()));
        shell.start(QStringLiteral("/bin/sh"),
                    {QStringLiteral("-c"), QStringLiteral("\"$0\" --title \"$1\" --password \"$2\" & echo $!; sleep 3"),
                     askpassBinary(), QString::fromUtf8(kTitle), QString::fromUtf8(kPrompt)});
        QVERIFY(shell.waitForReadyRead(10000));
        const QByteArray line = shell.readLine().trimmed();
        bool number = false;
        const pid_t pid = pid_t(line.toInt(&number));
        QVERIFY(number && pid > 0);
        QVERIFY(waitHardened(pid));
        QVERIFY(shell.waitForFinished(20000));
        int status = 0;
        pid_t got = 0;
        for (int i = 0; i < 400 && got == 0; ++i) {
            got = ::waitpid(pid, &status, WNOHANG);
            if (got == 0)
                QTest::qWait(25);
        }
        if (got == 0)
            ::kill(pid, SIGKILL);
        ::prctl(PR_SET_CHILD_SUBREAPER, 0, 0, 0, 0);
        QCOMPARE(got, pid);
        QVERIFY(WIFEXITED(status));
        QCOMPARE(WEXITSTATUS(status), 1);
        // Only the pid line: askpass printed nothing.
        QCOMPARE(shell.readAllStandardOutput(), QByteArray());
        QCOMPARE(shell.readAllStandardError(), QByteArray());
    }
};

QTEST_MAIN(TestAskpass)
#include "tst_askpass.moc"
