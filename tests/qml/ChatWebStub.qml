import QtQuick

// Stands in for ChatWebView.qml in tst_chat_view.qml: same properties ChatView
// reads, no Qt WebEngine.
Item {
    property bool staySignedIn: false
    property string runtimeDir: ""
    property double storageApplet: -1
    property int storageGeneration: -1
    property var preparedSites: []
    property var siteIds: []
    property string siteId: ""
    property string siteIdB: ""
    property bool splitActive: false
    property bool splitShown: splitActive && width >= 600
    property string activeSiteId: siteId
    property var customUrls: ({})
    property var userSites: []
    property var zoomMap: ({})
    property bool dialogOpen: false
    property bool canGoBack: false
    property bool canOpenExternally: false
    property bool loading: false
    property real loadProgress: 0
    property string pendingDownloadName: ""
    property string pendingDownloadSite: ""
    property bool passkeyNotice: false
    property bool pageCrashed: false
    property bool pageFailed: false
    property double appletId: 0
    property var offSite: ({off: false, host: ""})
    property string activeSiteName: ""
    property string localOwnerProblem: ""
    property int localOwnerPort: 0
    property bool localOwnerChecking: false
    property string externalUrl: ""
    property string externalHost: ""
    property bool externalInsecure: false
    property var httpWarnedSites: []
    signal httpSiteAcknowledged(string origin)
    property int retries: 0
    property int rechecks: 0
    property int homes: 0
    property int dismissals: 0
    property int opened: 0
    property int cancelled: 0
    // Every clearSite(siteId) call, in order.
    property var clearedSites: []

    function goBack() {}
    function reload() {}
    function home() { homes++ }
    function retryLocalOwner() { retries++ }
    function recheckLocalOwners() { rechecks++ }
    function dismissLocalOwner() { dismissals++; localOwnerProblem = "" }
    function acceptExternal() { opened++; externalUrl = ""; externalHost = ""; externalInsecure = false }
    function clearExternal() { cancelled++; externalUrl = ""; externalHost = ""; externalInsecure = false }
    function openExternally() {}
    function focusView() {}
    function cancelDownload() {}
    function closeOverlay() {}
    function saveDownload() {}
    // Called with the site id at teardown, if a test sets it.
    property var clearHook: null
    // As the real view: siteReleased a moment after clearSite, unless a
    // test holds it to send it itself.
    property bool holdRelease: false
    signal siteWanted(string siteId)
    signal siteReleased(string siteId)
    function clearSite(siteId) {
        clearedSites = clearedSites.concat([siteId])
        if (clearHook)
            clearHook(siteId)
        if (!holdRelease)
            Qt.callLater(function () { siteReleased(siteId) })
    }
}
