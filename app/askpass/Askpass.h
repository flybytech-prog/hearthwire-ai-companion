// hearthwire-askpass (task 013 P2): the app-mode passphrase window the
// helper's vault runs instead of kdialog (docs/provider-contracts.md, "App
// mode"; src/hearthwire/core/frontend.py ASKPASS_PATH). Installed only at
// /usr/lib/hearthwire-hyprland/hearthwire-askpass, root-owned, 0755.
//
// Command line, checked on the raw argv before QGuiApplication exists
// (parseArguments): exactly
//   hearthwire-askpass --title TITLE --password PROMPT
//   hearthwire-askpass --title TITLE --newpassword PROMPT
//   hearthwire-askpass --title TITLE --textinputbox LABEL
// in that order. TITLE and PROMPT are 1..200 characters of valid UTF-8
// without control characters (C0, DEL, C1, line/paragraph separators, bidi
// controls) and are shown as plain text. Anything else (a missing or extra
// word, another order, --title=T, a Qt option such as -platform or
// -qmljsdebugger) is a usage error. Qt itself gets argc = 1, so it never
// parses an option. The mode table (kModes) holds the three mode words;
// --textinputbox (task 015 B1, ledger row 49) is the prompt library's text
// box: kdialog's optional initial text is not accepted.
//
// Answer: OK writes the passphrase's UTF-8 bytes and one LF to the answer
// channel with a write(2) loop and exits 0. The answer channel is the stdout
// the program was started with, moved to a private close-on-exec fd before
// Qt exists (takeAnswerChannel); fd 1 itself is /dev/null from then on, so
// a library that prints to stdout (GLib's debug writer, a stray printf) can
// never put a line in front of the answer. Cancel, Escape, closing the
// window, SIGTERM, SIGINT, SIGHUP or the parent's death (PR_SET_PDEATHSIG)
// write nothing and exit 1. A signal while the answer is written lets the
// write end and then exits (0 written, 2 not); one after the answer exits 0.
// A usage error, no display (a Qt fatal message), a platform outside
// hwPlatforms or a failed write exit 2 with one fixed line on stderr
// (kUsageLine, kNoWindowLine, kWriteLine; kHardenLine if the process can't
// be hardened).
//
// The passphrase: 1..1024 bytes of UTF-8, never \n, \r or NUL (refused in
// the window, which stays open); --newpassword shows two fields that must
// match. Its UTF-8 buffer is zeroed after the write (sendAnswer), best effort
// (QString and the QML engine's copies can't all be reached; core dumps off
// is the control).
// The text box (--textinputbox): an empty multi-line plain-text area; OK is
// off while it is empty. CR LF becomes LF (normalizeText), then the text
// must be 1..kMaxTextBoxCharacters code points (as the helper counts) with
// no NUL and no C0 control character but LF and TAB (checkText; refused in
// the window, which stays open). Paste in and copy out work (user decision
// Q6b: it holds a prompt, not a secret); Return is a new line, OK or
// Ctrl+Return sends. The answer is the text's UTF-8 and one LF, as for a
// passphrase, and its buffers are zeroed the same way. Every hardening
// below is the same for all three modes.
//
// Hardening (harden(), takeAnswerChannel(), platformAllowed(),
// dropEnvironment(), messageHandler()):
// - PR_SET_DUMPABLE 0 (no ptrace by other same-user processes, /proc/<pid>
//   is root's), RLIMIT_CORE 0, PR_SET_PDEATHSIG SIGTERM;
// - QT_QPA_PLATFORM only unset or one of hwPlatforms (QpaPolicy.h, shared
//   with the app), without options: vnc
//   would listen on the network with no authentication, offscreen-like
//   platforms would show a window nobody sees (offscreen stays: it opens
//   nothing and the tests use it);
// - the environment's QML import, Qt plugin and GTK/GIO module paths are
//   dropped (ImportPaths.h), and the variables that would make Wayland, GLib
//   or the QML debugger print or listen, Qt abort on a warning, Qt load an
//   input plugin (tuiotouch would listen on UDP 3333), or the RHI pipeline
//   cache read or write a file (kDroppedVariables, QpaPolicy.h); the
//   QML disk cache and the shader disk caches of Qt and Mesa are off, so
//   nothing is written;
// - QML only from the binary's resources and Qt's own trusted folders
//   (ImportTrust.h, UrlGuard.h);
// - a message handler that never prints a message's text: every debug,
//   info, warning and critical message is dropped, a fatal one prints
//   kNoWindowLine and exits 2. So QT_LOGGING_RULES="*.debug=true" can't log
//   key events or text;
// - no D-Bus, network, QSettings or file writes of its own;
// - built with -z now, _FORTIFY_SOURCE=3 (optimized builds) and the QML
//   debugger off (app/CMakeLists.txt).
#pragma once

#include <QByteArray>
#include <QColor>
#include <QObject>
#include <QString>
#include <QtGlobal>
#include <QtQml/qqmlregistration.h>

#include <memory>
#include <optional>
#include <string_view>

#include "ImportTrust.h"

class QQmlApplicationEngine;
class QQuickWindow;
class UrlGuard;

namespace Askpass {

inline constexpr std::string_view kUsageLine =
    "hearthwire-askpass: usage: hearthwire-askpass --title TITLE --password|--newpassword|--textinputbox PROMPT\n";
inline constexpr std::string_view kNoWindowLine = "hearthwire-askpass: the window can't be shown (no display?)\n";
inline constexpr std::string_view kWriteLine = "hearthwire-askpass: the answer could not be written\n";
inline constexpr std::string_view kHardenLine = "hearthwire-askpass: the process could not be protected\n";

inline constexpr int kMaxTextCharacters = 200;
inline constexpr int kMaxPassphraseBytes = 1024;
// The helper's longest prompt (promptstore.MAX_CHARS["prompt"]).
inline constexpr int kMaxTextBoxCharacters = 32000;

enum class Mode { Password, NewPassword, TextBox };

// The mode words, in the one position they may take (argv[3]).
struct ModeWord {
    std::string_view word;
    Mode mode;
};
inline constexpr ModeWord kModes[] = {
    {"--password", Mode::Password},
    {"--newpassword", Mode::NewPassword},
    {"--textinputbox", Mode::TextBox},
};

struct Request {
    Mode mode = Mode::Password;
    QString title;
    QString prompt;
};

// The raw argv as main() got it; nullopt for a usage error.
std::optional<Request> parseArguments(int argc, const char *const *argv);
// Whether a TITLE or PROMPT value is allowed (see the top of this file).
bool validText(std::string_view utf8);

// Why a passphrase is refused (0 = taken). The window shows the text.
enum class Problem : int { None = 0, Empty, TooLong, BadCharacter, Mismatch };
// The passphrase rules (not the match of the two fields).
Problem checkPassphrase(const QString &passphrase);
// The text box: CR LF becomes LF (nothing else changes).
QString normalizeText(const QString &text);
// The text box's rules, on normalized text (see the top of this file).
Problem checkText(const QString &text);

// Writes `bytes` and one LF to `fd` (a write(2) loop, EINTR retried).
// False when not every byte was written.
bool writeAnswer(int fd, const QByteArray &bytes);
// The passphrase's UTF-8 into `scratch`, written with writeAnswer(), then
// `scratch` zeroed (its size kept, so the caller can still see it is zero).
bool sendAnswer(int fd, const QString &passphrase, QByteArray &scratch);
// Overwrites every byte or code unit with 0 and keeps the size (best effort;
// a shared copy is detached first and stays as it was).
void zero(QByteArray &bytes);
void zero(QString &text);
// zero(), then the buffer is emptied.
void wipe(QByteArray &bytes);
void wipe(QString &text);

// Before Qt: the stdout the program was started with moves to a new
// close-on-exec fd (>= 3, returned) and fd 1 becomes /dev/null. -1 when
// either step fails (fd 1 is then unchanged or already /dev/null).
int takeAnswerChannel();

// Whether `value` (QT_QPA_PLATFORM, nullptr when unset) is allowed: unset,
// empty (Qt then picks its default, as when unset) or one of hwPlatforms
// (QpaPolicy.h, the list the app uses too).
bool platformAllowed(const char *value);

// SIGTERM, SIGINT and SIGHUP end the process: with 1 before the answer (or
// after a cancel), with 0 once the answer is written. One that comes while
// the answer is being written waits for the write to end, which then exits
// (0 written, 2 not). SIGPIPE is ignored, so a closed pipe is a failed
// write (exit 2).
void installSignalHandlers();
// PR_SET_DUMPABLE 0, RLIMIT_CORE 0, PR_SET_PDEATHSIG SIGTERM. False if one fails.
bool harden();
// Whether `parent` (getppid() at start) is still the parent: false when it
// died before PR_SET_PDEATHSIG was set.
bool parentAlive(qint64 parent);
// Variables dropped by dropEnvironment() beyond ImportPaths.h's. Qt's
// generic input plugin variables (QpaPolicy.h hwInputVariable: tuiotouch
// would listen on UDP 3333; review-5-security N-1) are dropped too.
inline constexpr const char *kDroppedVariables[] = {
    "WAYLAND_DEBUG", "QML_DEBUG_ARGS", "QML_IMPORT_TRACE", "QT_DEBUG_PLUGINS", "G_MESSAGES_DEBUG",
    "QT_FATAL_WARNINGS", "QT_FATAL_CRITICALS", "QSG_RHI_PIPELINE_CACHE_SAVE", "QSG_RHI_PIPELINE_CACHE_LOAD",
};
// Before QGuiApplication: drops the paths and variables above, turns the
// QML, Qt shader and Mesa shader disk caches off (QML_DISABLE_DISK_CACHE,
// QT_DISABLE_SHADER_DISK_CACHE, MESA_SHADER_CACHE_DISABLE; main.cpp also
// sets Qt::AA_DisableShaderDiskCache).
void dropEnvironment();
// qInstallMessageHandler(messageHandler): never a message's text.
void messageHandler(QtMsgType type, const QMessageLogContext &context, const QString &message);
// Writes the whole line to fd 2 (no stdio).
void writeLine(std::string_view line);

// The engine's import folders cut to the trusted ones (ImportTrust.h; the
// binary: root = 0, user = getuid()), silently, and a UrlGuard on what is
// left. The guard must outlive the engine. Before anything is loaded.
std::unique_ptr<UrlGuard> prepareEngine(QQmlApplicationEngine &engine, const HwImportOwners &owners);

} // namespace Askpass

// What the window (AskpassWindow.qml) talks to: the request, the colours,
// and accept()/cancel(). finished(code) comes once: 0 written, 1 cancelled,
// 2 the write failed (kWriteLine is on stderr then).
class AskpassDialog : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("AskpassDialog is made by the program and handed to the window")
    Q_PROPERTY(QString title READ title CONSTANT)
    Q_PROPERTY(QString prompt READ prompt CONSTANT)
    Q_PROPERTY(bool newPassword READ newPassword CONSTANT)
    Q_PROPERTY(bool textBox READ textBox CONSTANT)
    Q_PROPERTY(bool dark READ dark CONSTANT)
    Q_PROPERTY(QColor accent READ accent CONSTANT)
    Q_PROPERTY(QColor background READ background CONSTANT)
    Q_PROPERTY(QColor foreground READ foreground CONSTANT)

public:
    // `fd`: where the answer goes (takeAnswerChannel()'s fd in the binary).
    // Only one dialog lives at a time: it owns the signal handlers' state.
    AskpassDialog(const Askpass::Request &request, int fd, QObject *parent = nullptr);

    QString title() const { return m_request.title; }
    QString prompt() const { return m_request.prompt; }
    bool newPassword() const { return m_request.mode == Askpass::Mode::NewPassword; }
    bool textBox() const { return m_request.mode == Askpass::Mode::TextBox; }
    bool dark() const { return m_dark; }
    QColor accent() const { return m_accent; }
    QColor background() const { return m_background; }
    QColor foreground() const { return m_foreground; }

    // The Omarchy theme's colours (ThemeWatcher.h), or the built-in ones.
    void useTheme(const QString &themeDir);

    // The passphrase (and its repeat; the same text in --password mode),
    // or in the text box the text (normalized here; `repeat` unused).
    // Returns the Problem; on None the answer is written and finished()
    // follows. Ignored (None) once finished.
    Q_INVOKABLE int accept(const QString &passphrase, const QString &repeat);
    Q_INVOKABLE void cancel();

    bool isFinished() const { return m_code >= 0; }
    // 1 until finished (a run that ends any other way is a cancel).
    int exitCode() const { return m_code < 0 ? 1 : m_code; }

    // Loads AskpassWindow into `engine` (trusted import folders, UrlGuard
    // installed by the caller). Null when it could not be made.
    QQuickWindow *load(QQmlApplicationEngine &engine);

Q_SIGNALS:
    void finished(int code);

private:
    void finish(int code);

    Askpass::Request m_request;
    int m_fd;
    int m_code = -1;
    bool m_dark = true;
    QColor m_accent;
    QColor m_background;
    QColor m_foreground;
};
