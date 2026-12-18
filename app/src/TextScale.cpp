#include "TextScale.h"

#include <QDBusError>
#include <QDBusMessage>
#include <QDBusVariant>
#include <QDir>
#include <QFileInfo>
#include <QGuiApplication>
#include <QProcess>
#include <QQmlEngine>
#include <QTimer>

#include <cmath>
#include <csignal>
#include <sys/prctl.h>
#include <unistd.h>

namespace {
bool isDigit(char c)
{
    return c >= '0' && c <= '9';
}

// The program never changes in the app; only a test build (the define is
// set only in app/tests/CMakeLists.txt) has the seam that changes it.
#ifdef HW_TEST_SEAMS
QString s_fallbackProgram = QString::fromLatin1(TextScale::GsettingsProgram);
#else
const QString s_fallbackProgram = QString::fromLatin1(TextScale::GsettingsProgram);
#endif
}

TextScale::TextScale(QObject *parent)
    : QObject(parent)
    , m_base(QGuiApplication::font())
{
}

TextScale::~TextScale()
{
    stopFallback();
    if (m_bus)
        m_bus->disconnect(QString::fromLatin1(PortalService), QString::fromLatin1(PortalPath),
                          QString::fromLatin1(PortalInterface), QStringLiteral("SettingChanged"), this,
                          SLOT(portalChanged(QString, QString, QDBusVariant)));
}

TextScale *TextScale::instance()
{
    static TextScale *shared = new TextScale(nullptr);
    return shared;
}

TextScale *TextScale::create(QQmlEngine *, QJSEngine *)
{
    TextScale *shared = instance();
    QQmlEngine::setObjectOwnership(shared, QQmlEngine::CppOwnership);
    return shared;
}

std::optional<double> TextScale::parseText(QByteArrayView text)
{
    if (text.size() > MaxText)
        return std::nullopt;
    const QByteArrayView number = text.trimmed();
    // digits [ '.' digits ], as gsettings prints a double.
    qsizetype i = 0;
    while (i < number.size() && isDigit(number[i]))
        ++i;
    if (i == 0)
        return std::nullopt;
    if (i < number.size()) {
        if (number[i] != '.')
            return std::nullopt;
        const qsizetype fraction = ++i;
        while (i < number.size() && isDigit(number[i]))
            ++i;
        if (i == fraction || i != number.size())
            return std::nullopt;
    }
    bool ok = false;
    const double value = number.toDouble(&ok);   // always C locale
    if (!ok)
        return std::nullopt;
    return value;
}

std::optional<double> TextScale::fromVariant(const QVariant &value)
{
    if (value.metaType() != QMetaType::fromType<double>())
        return std::nullopt;
    return value.toDouble();
}

double TextScale::accepted(std::optional<double> value)
{
    if (!value || !std::isfinite(*value) || *value < MinFactor || *value > MaxFactor)
        return 1.0;
    return *value;
}

QFont TextScale::scaled(const QFont &base, double factor)
{
    if (factor == 1.0)
        return base;
    QFont font = base;
    if (base.pointSizeF() > 0)
        font.setPointSizeF(base.pointSizeF() * factor);
    else if (base.pixelSize() > 0)
        font.setPixelSize(qMax(1, int(std::lround(base.pixelSize() * factor))));
    return font;
}

void TextScale::setFactor(double factor)
{
    const double value = accepted(factor);
    if (value == m_factor)
        return;
    m_factor = value;
    QGuiApplication::setFont(scaled(m_base, m_factor));
    Q_EMIT factorChanged();
}

void TextScale::start(const QDBusConnection &bus)
{
    if (m_started)
        return;
    m_started = true;
    if (const auto answer = readPortal(bus)) {
        m_source = Source::Portal;
        setFactor(accepted(*answer));
    } else {
        startFallback();
    }
    // Followed even when the portal did not answer now: one that starts
    // later is heard too. Qt passes on only signals from the name's owner.
    if (bus.isConnected()) {
        m_bus = bus;
        m_bus->connect(QString::fromLatin1(PortalService), QString::fromLatin1(PortalPath),
                       QString::fromLatin1(PortalInterface), QStringLiteral("SettingChanged"), this,
                       SLOT(portalChanged(QString, QString, QDBusVariant)));
    }
}

void TextScale::portalChanged(const QString &nameSpace, const QString &key, const QDBusVariant &value)
{
    if (nameSpace != QLatin1String(Namespace) || key != QLatin1String(Key))
        return;
    // The portal is the live source: a fallback still running is not needed.
    m_portalHeard = true;
    m_source = Source::Portal;
    stopFallback();
    setFactor(accepted(fromVariant(value.variant())));
}

QProcessEnvironment TextScale::fallbackEnvironment(const QProcessEnvironment &app)
{
    static const char *const kept[] = {"HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_DATA_DIRS", "XDG_RUNTIME_DIR"};
    QProcessEnvironment environment;
    for (const char *name : kept) {
        const QString variable = QString::fromLatin1(name);
        if (app.contains(variable))
            environment.insert(variable, app.value(variable));
    }
    // Never empty (an empty one would mean "inherit the app's").
    environment.insert(QStringLiteral("LC_ALL"), QStringLiteral("C"));
    return environment;
}

#ifdef HW_TEST_SEAMS
void TextScale::setFallbackProgram(const QString &absolutePath)
{
    s_fallbackProgram = absolutePath;
}

QString TextScale::fallbackProgram()
{
    return s_fallbackProgram;
}
#endif

// The one program TextScale starts (task 026 decision-1 Q1); see TextScale.h.
void TextScale::startFallback()
{
    const QFileInfo program(s_fallbackProgram);
    if (m_fallback || !program.isAbsolute() || !program.isFile() || !program.isExecutable())
        return;
    auto *process = new QProcess(this);
    m_fallback = process;
    m_fallbackOut.clear();
    process->setProgram(program.absoluteFilePath());
    process->setArguments({QStringLiteral("get"), QString::fromLatin1(Namespace), QString::fromLatin1(Key)});
    process->setProcessEnvironment(fallbackEnvironment(QProcessEnvironment::systemEnvironment()));
    process->setWorkingDirectory(QDir::rootPath());
    process->setStandardInputFile(QProcess::nullDevice());
    process->setStandardErrorFile(QProcess::nullDevice());
    QProcess::UnixProcessParameters parameters;
    parameters.flags = QProcess::UnixProcessFlag::CloseFileDescriptors | QProcess::UnixProcessFlag::ResetSignalHandlers;
    process->setUnixProcessParameters(parameters);
    // It ends with the app, even when the app crashes (as ProcessRunner's).
    const pid_t parent = ::getpid();
    process->setChildProcessModifier([parent] {
        ::prctl(PR_SET_PDEATHSIG, SIGKILL);
        if (::getppid() != parent)
            ::_exit(127);
    });
    auto *timer = new QTimer(process);
    timer->setSingleShot(true);
    timer->setInterval(FallbackTimeoutMs);
    connect(timer, &QTimer::timeout, this, [this] { fallbackFinished(false); });
    connect(process, &QProcess::readyReadStandardOutput, this, [this, process] {
        m_fallbackOut += process->readAllStandardOutput();
        if (m_fallbackOut.size() > MaxText)
            fallbackFinished(false);
    });
    connect(process, &QProcess::finished, this, [this, process](int code, QProcess::ExitStatus status) {
        m_fallbackOut += process->readAllStandardOutput();
        fallbackFinished(status == QProcess::NormalExit && code == 0);
    });
    // Queued: a start failure may be reported from inside start().
    connect(
        process, &QProcess::errorOccurred, this,
        [this, process](QProcess::ProcessError error) {
            if (error == QProcess::FailedToStart && m_fallback == process)
                fallbackFinished(false);
        },
        Qt::QueuedConnection);
    process->setReadChannel(QProcess::StandardOutput);
    timer->start();
    process->start(QIODevice::ReadOnly);
}

// The fallback is done: a clean exit with a number sets the factor (unless
// the portal has spoken since); anything else leaves it.
void TextScale::fallbackFinished(bool cleanExit)
{
    if (!m_fallback)
        return;
    const QByteArray out = m_fallbackOut;
    stopFallback();
    if (!cleanExit || m_portalHeard)
        return;
    const std::optional<double> value = parseText(out);
    if (!value)
        return;
    m_source = Source::Gsettings;
    setFactor(accepted(value));
}

// Kills the fallback if it still runs and drops it and its output. Never
// waits (audit-1 L2): this runs on the GUI thread, and a child stuck in the
// kernel (a hung mount) would freeze the app. A process still running is let
// go of (no parent, so this TextScale going away doesn't destroy a running
// process object, whose destructor waits) and deletes itself once Qt has
// reaped it.
void TextScale::stopFallback()
{
    QObject *running = m_fallback.data();
    m_fallback.clear();
    m_fallbackOut.clear();
    auto *process = qobject_cast<QProcess *>(running);
    if (!process)
        return;
    process->disconnect(this);
    if (process->state() == QProcess::NotRunning) {
        process->deleteLater();
        return;
    }
    process->setParent(nullptr);
    connect(process, &QProcess::stateChanged, process, [process](QProcess::ProcessState state) {
        if (state == QProcess::NotRunning)
            process->deleteLater();
    });
    process->kill();
}

std::optional<std::optional<double>> TextScale::readPortal(const QDBusConnection &bus) const
{
    if (!bus.isConnected())
        return std::nullopt;
    const auto ask = [&bus](const QString &method) {
        QDBusMessage call = QDBusMessage::createMethodCall(QString::fromLatin1(PortalService), QString::fromLatin1(PortalPath),
                                                           QString::fromLatin1(PortalInterface), method);
        call << QString::fromLatin1(Namespace) << QString::fromLatin1(Key);
        return bus.call(call, QDBus::Block, ReadTimeoutMs);
    };
    const auto value = [](const QDBusMessage &reply) -> std::optional<QVariant> {
        if (reply.type() != QDBusMessage::ReplyMessage || reply.arguments().size() != 1
            || reply.arguments().constFirst().metaType() != QMetaType::fromType<QDBusVariant>())
            return std::nullopt;
        return reply.arguments().constFirst().value<QDBusVariant>().variant();
    };
    QDBusMessage reply = ask(QStringLiteral("ReadOne"));
    if (reply.type() == QDBusMessage::ErrorMessage && reply.errorName() == QDBusError::errorString(QDBusError::UnknownMethod)) {
        // A version 1 portal: Read wraps the value in one more variant.
        reply = ask(QStringLiteral("Read"));
        const std::optional<QVariant> outer = value(reply);
        if (!outer)
            return std::nullopt;
        if (outer->metaType() != QMetaType::fromType<QDBusVariant>())
            return std::optional<double>();
        return fromVariant(outer->value<QDBusVariant>().variant());
    }
    const std::optional<QVariant> answer = value(reply);
    if (!answer)
        return std::nullopt;
    return fromVariant(*answer);
}
