// The app's Plasmoid.configuration: the plasmoid's main.xml keys and
// defaults in a QQmlPropertyMap, kept in settings.json. It copies what
// Plasma 6's KConfigPropertyMap does that the plasmoid depends on:
// - a QML write is stored at once (Plasma's applet config autosaves);
// - after each write or writeConfig() every key emits valueChanged again,
//   changed or not, backupAutoExport last (the lab log of task 007).
// - every key also has a read-only "<key>Default" entry, which is how the
//   settings dialog fills the pages' cfg_<key>Default properties.
//
// The file (plan-v1 §2.4/§5; read by the helper's core/appconfig.py for a
// backup, which refuses anything more open than 0700/0600):
//   $XDG_CONFIG_HOME (absolute, else ~/.config)/hearthwire-hyprland/settings.json
//   {"format":"hearthwire-app-settings","version":1,
//    "settings":{"<main.xml key>": <Bool|Int|String>, ...},
//    "app":{"background":false,"agentsPanel":false,"tray":false,"omarchyBar":false,
//           "agentsPanelProviders":{"<catalog id>":<Bool>, ...},
//           "keybind":"<canonical key>"}}
// Task 015 B3: the "app" object holds the app's own settings, never main.xml
// keys and never in a backup: the four booleans (appFlag()),
// agentsPanelProviders (unknown ids and values that are not booleans are
// dropped one by one; missing ids read as off) and keybind (only a value of
// OmarchyGrammar.h's grammar; written only once set, absent reads as
// SUPER+CTRL+ALT+U). Every setter checks its input, saves at once and emits
// appFlagsChanged(); a refused value changes nothing.
// Task 016: "tray" is never true while "background" is false: setting it
// true then is refused, setting background false writes tray false too, and
// a file holding tray true with background off reads as tray false. The format version
// stays 1: older builds ignore the new keys.
// Writing: the folder is created 0700 (and set to exactly 0700 whatever the
// umask), opened without following a link, must be ours and have no
// permission bit beyond 0700 (an existing folder is never loosened or
// tightened unless it passed that check); the
// file is written to a new 0600 temp file in that folder, synced, and
// renamed over settings.json (then the folder is synced), so a reader sees
// the old file or the new one, never a part. More than MaxFileBytes is not
// saved.
// Reading: the file is untrusted. A link, a file or folder that is not
// ours, a folder with a permission bit beyond 0700 or a file with one beyond
// 0600 (as the helper's appconfig; set-id and sticky bits ignored), a
// config base folder ($XDG_CONFIG_HOME or ~/.config; a link to it is fine)
// that is not ours, not a regular file, or larger than MaxFileBytes is
// "unreadable":
// defaults, and nothing is ever saved over it. A file that is not the
// format (bad JSON included) is "damaged": defaults, and it is kept as
// settings.json.damaged before the next save. Unknown keys are dropped,
// values of the wrong JSON type (a Bool must be true/false, an Int a 32-bit
// integer, a String a string) keep the default and are counted.
// Task 017 H2a (review-h1 L3): why settings can't be saved, for the app's
// window (App.settingsProblem): problem() after open() and after every
// save(), problemText() one English sentence naming the folder or file and
// the fix (a chmod command with the path quoted as sh reads it), never a
// value; "" when saving works. problemChanged() on every change.
// Ledger 81: a store that was unreadable at open() checks again on every
// save attempt (an Apply, an app setter). While the folder or file is still
// unreadable nothing is written and the problem stays (no signal). Once it
// reads (the user fixed it), its values come back, the user's writes since
// open() are put on top, recovered() is emitted, the save goes ahead and the
// problem clears, without a restart. The user's writes (028 review L1) are
// the app setters' and the main.xml keys written while setUserWrites(true)
// (the Settings dialog's Apply/OK), with the value written then. Every other
// write (the widget's own: a migration, a list or map built from the
// defaults it was shown) loses to the file it could not read, as it did
// when only a restart read the file again.
// 028 review L-A (privacy): chatPendingSiteClears and usageHistoryClearOwed
// record a deletion still owed (a site profile, the usage history); dropping
// either could open a cleared site profile again or keep history the user
// asked to delete. Their writes are kept whoever made them (the widget
// writes them itself, outside the dialog), and at recovery neither side's
// debt is dropped: the file's sites then the session's, each once, and the
// flag true if the file or the session holds it. The cost (028 audit-lows-3
// Info-B), in the delete direction only: a debt the file still holds but
// this session already paid (a stale file debt) comes back, and its delete
// runs once more; for a site the user signed in to again after that delete,
// it deletes that new sign-in (for the history, what was recorded since).
// Side effect of the user-write window: setUserWrites(true) to (false) is
// synchronous, so a main.qml handler the dialog's writes trigger (an
// on<Key>Changed that writes another key) runs inside it, and its writes
// count as the user's too.
#pragma once

#include <QHash>
#include <QJsonValue>
#include <QSet>
#include <QQmlPropertyMap>
#include <QStringList>
#include <QVariant>

class ConfigStore : public QQmlPropertyMap
{
    Q_OBJECT
    // Full re-emit passes so far (tests and the fixture checks read it).
    Q_PROPERTY(int reemitCount READ reemitCount NOTIFY reemitted)
    // 028 review L-B: problemText() for the widget, which reads it as
    // Plasmoid.configuration.settingsProblem (ChatStorage.settingsProblem):
    // a property, read-only, never a key or saved.
    Q_PROPERTY(QString settingsProblem READ problemText NOTIFY problemChanged)

public:
    enum class Status { Missing, Ok, Damaged, Unreadable };
    Q_ENUM(Status)
    // Why saving doesn't work: the settings folder or file is open to other
    // users (a group or other permission bit), a path is a link, not ours,
    // not a folder or normal file, or too large; or the OS refused a write.
    enum class Problem { None, FolderOpen, FileOpen, NotPrivate, Failed };
    Q_ENUM(Problem)

    static constexpr qint64 MaxFileBytes = 1024 * 1024;
    // A StringList key (chatHttpWarnedSites): at most this many entries of
    // at most this many characters; a stored list beyond that is dropped
    // whole (the default stays), a QML write beyond it is refused.
    static constexpr qsizetype MaxListEntries = 1000;
    static constexpr qsizetype MaxListEntryChars = 512;

    explicit ConfigStore(QObject *parent = nullptr);

    // <XDG config home>/hearthwire-hyprland/settings.json, as the helper finds it.
    static QString defaultFile();

    // main.xml as KConfigXT reads it: entries with String, Int, Bool or StringList type.
    bool loadSchema(const QString &path);
    // Reads `file` (missing = all defaults) and saves there from now on
    // unless it was unreadable. True unless unreadable or damaged.
    bool open(const QString &file);
    Status status() const { return m_status; }
    Problem problem() const { return m_problem; }
    QString problemText() const;
    // Values of the wrong type found by open().
    int dropped() const { return m_dropped; }
    // The "app" object's flags (not main.xml keys; never in a backup):
    // background, agentsPanel, tray, omarchyBar.
    static const QStringList &appFlagNames();
    bool appFlag(const QString &name) const { return m_app.value(name, false).toBool(); }
    // Task 015 B3. Each returns false for a refused value (nothing changes)
    // or when the file could not be saved (the value is kept in memory).
    bool setAppFlag(const QString &name, bool value);
    // {<catalog id>: bool} as stored (only explicit entries).
    QVariantMap agentsPanelProviders() const;
    // The ids switched on, in catalog order.
    QStringList agentsPanelOn() const;
    bool setAgentsPanelProvider(const QString &id, bool on);
    // The stored key, or the default SUPER+CTRL+ALT+U.
    QString keybind() const;
    bool setKeybind(const QString &key);

    // Each key's "<key>Default" entry, then the key, in main.xml order.
    Q_INVOKABLE QStringList keys() const;
    Q_INVOKABLE void writeConfig();
    Q_INVOKABLE QVariant defaultValue(const QString &key) const { return m_defaults.value(key); }
    // Ledger 81: the main.xml writes from now on are the user's (see above).
    Q_INVOKABLE void setUserWrites(bool on) { m_userWrites = on; }

    // Saves now; false when not saved (unreadable file, unsafe folder, too
    // large, or an OS error).
    bool save();

    int reemitCount() const { return m_reemits; }

Q_SIGNALS:
    void reemitted();
    // An "app" value changed (setAppFlag, setAgentsPanelProvider, setKeybind).
    void appFlagsChanged();
    void problemChanged();
    // Ledger 81 (028 review H1): a save read the file again after it had
    // been unreadable; the values are the file's (plus the user's writes).
    // A settings page opened before shows stale values: reload it.
    void recovered();

protected:
    QVariant updateValue(const QString &key, const QVariant &input) override;

private:
    QVariant coerce(const QString &key, const QVariant &value, bool *ok) const;
    bool fromFile(const QString &key, const QJsonValue &value, QVariant *out) const;
    QByteArray document() const;
    // open() without its first "no problem" (a re-check that still fails
    // must not flicker the notice).
    bool read(const QString &path);
    // Ledger 81: reads the file again; true when it now reads, with this
    // session's writes put back on top.
    bool reread();
    void scheduleSave();
    void reemitAll();
    // Sets the problem and the path it names; problemChanged() if it changed.
    void setProblem(Problem problem, const QString &path = QString());

    QStringList m_order;
    QHash<QString, QString> m_types;
    QHash<QString, QVariant> m_defaults;
    QVariantHash m_app;
    QHash<QString, bool> m_providers;
    QString m_keybind;
    QString m_file;
    Status m_status = Status::Missing;
    Problem m_problem = Problem::None;
    QString m_problemPath;
    bool m_writable = false;
    bool m_moveDamaged = false;
    bool m_pending = false;
    // The user's writes since open(), for reread(): main.xml key -> value.
    QHash<QString, QVariant> m_written;
    bool m_userWrites = false;
    QSet<QString> m_appWritten;
    QSet<QString> m_providersWritten;
    bool m_keybindWritten = false;
    int m_dropped = 0;
    int m_reemits = 0;
};
