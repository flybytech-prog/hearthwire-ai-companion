#include "Askpass.h"

#include <QGuiApplication>
#include <QQmlApplicationEngine>
#include <QQuickWindow>
#include <QStyleHints>

#include <atomic>
#include <cerrno>
#include <csignal>
#include <cstring>
#include <string>
#include <vector>

#include <fcntl.h>
#include <sys/prctl.h>
#include <sys/resource.h>
#include <unistd.h>

#include "ImportPaths.h"
#include "QpaPolicy.h"
#include "ThemeWatcher.h"
#include "UrlGuard.h"

namespace Askpass {

namespace {

// Where the answer is, for the signal handlers (one dialog at a time).
// Waiting: nothing written (exit 1). Answering: the write is running; a
// signal only marks it (Signalled) and endAnswer() exits once the write has
// ended, so the answer is never cut off and the signal never lost. Answered:
// the whole answer is out (exit 0).
enum AnswerState : int { Waiting = 0, Answering, Signalled, Answered };
std::atomic<int> g_state{Waiting};
static_assert(std::atomic<int>::is_always_lock_free);

void onSignal(int)
{
    int state = Answering;
    // Answering -> Signalled, atomically; otherwise `state` is what it was.
    if (g_state.compare_exchange_strong(state, Signalled) || state == Signalled)
        return;
    ::_exit(state == Answered ? 0 : 1);
}

void beginAnswer() { g_state.store(Answering); }

// After the write: Answered or back to Waiting; if a signal came during it,
// the process ends here (0 written, 2 not, with kWriteLine).
void endAnswer(bool written)
{
    if (g_state.exchange(written ? Answered : Waiting) != Signalled)
        return;
    if (!written)
        writeLine(kWriteLine);
    ::_exit(written ? 0 : 2);
}

// One code point from `text` at `i` (strict UTF-8: no overlong forms, no
// surrogates, at most U+10FFFF). -1 when the bytes are not UTF-8.
long decode(std::string_view text, size_t &i)
{
    const auto byte = [&](size_t at) { return static_cast<unsigned char>(text[at]); };
    const unsigned char lead = byte(i);
    if (lead < 0x80) {
        ++i;
        return lead;
    }
    size_t length = 0;
    long cp = 0;
    long minimum = 0;
    if (lead >= 0xC2 && lead <= 0xDF) {
        length = 2;
        cp = lead & 0x1F;
        minimum = 0x80;
    } else if (lead >= 0xE0 && lead <= 0xEF) {
        length = 3;
        cp = lead & 0x0F;
        minimum = 0x800;
    } else if (lead >= 0xF0 && lead <= 0xF4) {
        length = 4;
        cp = lead & 0x07;
        minimum = 0x10000;
    } else {
        return -1;
    }
    if (text.size() - i < length)
        return -1;
    for (size_t k = 1; k < length; ++k) {
        const unsigned char next = byte(i + k);
        if ((next & 0xC0) != 0x80)
            return -1;
        cp = (cp << 6) | (next & 0x3F);
    }
    if (cp < minimum || cp > 0x10FFFF || (cp >= 0xD800 && cp <= 0xDFFF))
        return -1;
    i += length;
    return cp;
}

// Control characters and the invisible ones that change how text reads.
bool refusedCodePoint(long cp)
{
    if (cp < 0x20 || cp == 0x7F || (cp >= 0x80 && cp <= 0x9F))
        return true;
    if (cp == 0x2028 || cp == 0x2029)
        return true;
    // Bidi controls: ALM, LRM, RLM, LRE..RLO, LRI..PDI.
    return cp == 0x061C || cp == 0x200E || cp == 0x200F || (cp >= 0x202A && cp <= 0x202E)
        || (cp >= 0x2066 && cp <= 0x2069);
}

} // namespace

bool validText(std::string_view utf8)
{
    int count = 0;
    for (size_t i = 0; i < utf8.size();) {
        const long cp = decode(utf8, i);
        if (cp < 0 || refusedCodePoint(cp))
            return false;
        if (++count > kMaxTextCharacters)
            return false;
    }
    return count >= 1;
}

std::optional<Request> parseArguments(int argc, const char *const *argv)
{
    // argv[0] --title TITLE <mode word> PROMPT, nothing else.
    if (argc != 5 || !argv)
        return std::nullopt;
    for (int i = 0; i < argc; ++i) {
        if (!argv[i])
            return std::nullopt;
    }
    if (std::string_view(argv[1]) != "--title")
        return std::nullopt;
    const ModeWord *mode = nullptr;
    for (const ModeWord &candidate : kModes) {
        if (std::string_view(argv[3]) == candidate.word)
            mode = &candidate;
    }
    if (!mode)
        return std::nullopt;
    const std::string_view title(argv[2]);
    const std::string_view prompt(argv[4]);
    if (!validText(title) || !validText(prompt))
        return std::nullopt;
    Request request;
    request.mode = mode->mode;
    request.title = QString::fromUtf8(title.data(), qsizetype(title.size()));
    request.prompt = QString::fromUtf8(prompt.data(), qsizetype(prompt.size()));
    return request;
}

Problem checkPassphrase(const QString &passphrase)
{
    if (passphrase.isEmpty())
        return Problem::Empty;
    // A lone surrogate has no UTF-8 form.
    if (!passphrase.isValidUtf16())
        return Problem::BadCharacter;
    if (passphrase.contains(QLatin1Char('\n')) || passphrase.contains(QLatin1Char('\r'))
        || passphrase.contains(QChar(0)))
        return Problem::BadCharacter;
    QByteArray bytes = passphrase.toUtf8();
    const bool tooLong = bytes.size() > kMaxPassphraseBytes;
    wipe(bytes);
    return tooLong ? Problem::TooLong : Problem::None;
}

QString normalizeText(const QString &text)
{
    QString normalized = text;
    normalized.replace(QStringLiteral("\r\n"), QStringLiteral("\n"));
    return normalized;
}

Problem checkText(const QString &text)
{
    // Nothing but white space (spaces, tabs, line breaks) is no text.
    if (text.trimmed().isEmpty())
        return Problem::Empty;
    // A lone surrogate has no UTF-8 form.
    if (!text.isValidUtf16())
        return Problem::BadCharacter;
    qsizetype characters = 0;
    for (qsizetype i = 0; i < text.size(); ++i) {
        const char16_t unit = text.at(i).unicode();
        if (unit < 0x20 && unit != u'\n' && unit != u'\t')
            return Problem::BadCharacter;
        // A surrogate pair is one character (one code point).
        if (!QChar::isLowSurrogate(unit))
            ++characters;
    }
    return characters > kMaxTextBoxCharacters ? Problem::TooLong : Problem::None;
}

bool writeAnswer(int fd, const QByteArray &bytes)
{
    const auto writeAll = [fd](const char *data, size_t size) {
        while (size > 0) {
            const ssize_t written = ::write(fd, data, size);
            if (written < 0) {
                if (errno == EINTR)
                    continue;
                return false;
            }
            if (written == 0)
                return false;
            data += written;
            size -= size_t(written);
        }
        return true;
    };
    return writeAll(bytes.constData(), size_t(bytes.size())) && writeAll("\n", 1);
}

bool sendAnswer(int fd, const QString &passphrase, QByteArray &scratch)
{
    scratch = passphrase.toUtf8();
    const bool written = writeAnswer(fd, scratch);
    zero(scratch);
    return written;
}

void zero(QByteArray &bytes)
{
    if (bytes.isEmpty())
        return;
    // data() detaches a shared copy; this one is then ours to overwrite.
    volatile char *data = bytes.data();
    for (qsizetype i = 0; i < bytes.size(); ++i)
        data[i] = 0;
}

void zero(QString &text)
{
    if (text.isEmpty())
        return;
    volatile char16_t *data = reinterpret_cast<char16_t *>(text.data());
    for (qsizetype i = 0; i < text.size(); ++i)
        data[i] = 0;
}

void wipe(QByteArray &bytes)
{
    zero(bytes);
    bytes.clear();
}

void wipe(QString &text)
{
    zero(text);
    text.clear();
}

int takeAnswerChannel()
{
    const int answer = ::fcntl(STDOUT_FILENO, F_DUPFD_CLOEXEC, 3);
    if (answer < 0)
        return -1;
    const int null = ::open("/dev/null", O_WRONLY | O_CLOEXEC);
    if (null < 0) {
        ::close(answer);
        return -1;
    }
    int moved;
    do {
        moved = ::dup2(null, STDOUT_FILENO);
    } while (moved < 0 && errno == EINTR);
    ::close(null);
    if (moved < 0) {
        ::close(answer);
        return -1;
    }
    return answer;
}

bool platformAllowed(const char *value)
{
    return hwPlatformAllowed(value);
}

void installSignalHandlers()
{
    struct sigaction action;
    std::memset(&action, 0, sizeof(action));
    action.sa_handler = onSignal;
    sigemptyset(&action.sa_mask);
    for (int signal : {SIGTERM, SIGINT, SIGHUP})
        ::sigaction(signal, &action, nullptr);
    struct sigaction ignore;
    std::memset(&ignore, 0, sizeof(ignore));
    ignore.sa_handler = SIG_IGN;
    sigemptyset(&ignore.sa_mask);
    ::sigaction(SIGPIPE, &ignore, nullptr);
}

bool harden()
{
    bool ok = ::prctl(PR_SET_DUMPABLE, 0, 0, 0, 0) == 0;
    const struct rlimit none = {0, 0};
    ok = ::setrlimit(RLIMIT_CORE, &none) == 0 && ok;
    ok = ::prctl(PR_SET_PDEATHSIG, SIGTERM, 0, 0, 0) == 0 && ok;
    return ok;
}

bool parentAlive(qint64 parent)
{
    return qint64(::getppid()) == parent;
}

void dropEnvironment()
{
    hwDropEnvironmentImportPaths();
    hwDropEnvironmentPluginPaths();
    hwDropEnvironmentModulePaths();
    for (const char *name : kDroppedVariables)
        qunsetenv(name);
    // Qt's input plugin variables (by name and prefix): the names first,
    // then unset (unsetenv changes environ under the loop and removes every
    // entry of a name).
    std::vector<std::string> names;
    for (char **entry = environ; entry && *entry; ++entry) {
        const std::string_view text(*entry);
        const std::string_view name = text.substr(0, text.find('='));
        if (hwInputVariable(name))
            names.emplace_back(name);
    }
    for (const std::string &name : names)
        qunsetenv(name.c_str());
    qputenv("QML_DISABLE_DISK_CACHE", "1");
    qputenv("QT_DISABLE_SHADER_DISK_CACHE", "1");
    qputenv("MESA_SHADER_CACHE_DISABLE", "true");
}

void writeLine(std::string_view line)
{
    const char *data = line.data();
    size_t size = line.size();
    while (size > 0) {
        const ssize_t written = ::write(STDERR_FILENO, data, size);
        if (written < 0 && errno == EINTR)
            continue;
        if (written <= 0)
            return;
        data += written;
        size -= size_t(written);
    }
}

std::unique_ptr<UrlGuard> prepareEngine(QQmlApplicationEngine &engine, const HwImportOwners &owners)
{
    // The three-argument form: it prints nothing (stderr has only fixed lines).
    engine.setImportPathList(hwTrustedImportPaths(hwImportPaths(engine.importPathList()), owners));
    auto guard = std::make_unique<UrlGuard>(engine.importPathList());
    engine.addUrlInterceptor(guard.get());
    return guard;
}

void messageHandler(QtMsgType type, const QMessageLogContext &, const QString &)
{
    // Never the text: a debug category could carry key events or the field.
    if (type == QtFatalMsg) {
        writeLine(kNoWindowLine);
        ::_exit(2);
    }
}

} // namespace Askpass

AskpassDialog::AskpassDialog(const Askpass::Request &request, int fd, QObject *parent)
    : QObject(parent), m_request(request), m_fd(fd)
{
    Askpass::g_state.store(Askpass::Waiting);
    useTheme(QString());
}

void AskpassDialog::useTheme(const QString &themeDir)
{
    std::optional<HwTheme::Source> source;
    if (!themeDir.isEmpty()) {
        QByteArray text;
        if (HwTheme::readColorsFile(themeDir, &text) == HwTheme::ReadStatus::Ok)
            source = HwTheme::parse(text);
    }
    if (!source) {
        const bool dark = !QGuiApplication::instance()
            || QGuiApplication::styleHints()->colorScheme() != Qt::ColorScheme::Light;
        source = HwTheme::builtIn(dark);
    }
    const HwTheme::Palette palette = HwTheme::derive(*source);
    m_dark = palette.dark;
    m_accent = palette.color(HwTheme::Window, HwTheme::HighlightColor);
    m_background = palette.color(HwTheme::Window, HwTheme::BackgroundColor);
    m_foreground = palette.color(HwTheme::Window, HwTheme::TextColor);
}

int AskpassDialog::accept(const QString &passphrase, const QString &repeat)
{
    if (isFinished())
        return int(Askpass::Problem::None);
    // The text box answers its normalized text; a passphrase is never changed.
    QString text = textBox() ? Askpass::normalizeText(passphrase) : QString();
    const QString &answer = textBox() ? text : passphrase;
    Askpass::Problem problem = textBox() ? Askpass::checkText(answer) : Askpass::checkPassphrase(answer);
    if (problem == Askpass::Problem::None && newPassword() && passphrase != repeat)
        problem = Askpass::Problem::Mismatch;
    if (problem != Askpass::Problem::None) {
        Askpass::wipe(text);
        return int(problem);
    }
    QByteArray scratch;
    Askpass::beginAnswer();
    const bool written = Askpass::sendAnswer(m_fd, answer, scratch);
    scratch.clear();
    Askpass::wipe(text);
    // Exits here if a signal came during the write.
    Askpass::endAnswer(written);
    if (!written) {
        Askpass::writeLine(Askpass::kWriteLine);
        finish(2);
    } else {
        finish(0);
    }
    return int(Askpass::Problem::None);
}

void AskpassDialog::cancel()
{
    if (!isFinished())
        finish(1);
}

void AskpassDialog::finish(int code)
{
    m_code = code;
    Q_EMIT finished(code);
}

QQuickWindow *AskpassDialog::load(QQmlApplicationEngine &engine)
{
    engine.setInitialProperties({{QStringLiteral("askpass"), QVariant::fromValue<QObject *>(this)}});
    engine.loadFromModule("Hearthwire.Askpass", "AskpassWindow");
    const QList<QObject *> roots = engine.rootObjects();
    return roots.isEmpty() ? nullptr : qobject_cast<QQuickWindow *>(roots.last());
}
