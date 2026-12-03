import QtQuick

// What the window asks of the agent, made up: the test looks at `asked` and
// puts answers into `replies` and `state`.
QtObject {
    property var asked: []
    property var replies: []
    property string state: ""
    property bool firewall: false

    function control(request) { asked = asked.concat([JSON.parse(request)]) }
    function takeReply() { if (replies.length === 0) return ""; var r = replies[0]; replies = replies.slice(1); return r }
    function answer(cmd, what) { replies = replies.concat([JSON.stringify({ asked: cmd, answer: what })]) }
    function status() { return state }
    function showWanted() { return false }
    property string questions: "[]"
    property var approved: []
    function approvals() { return questions }
    function answerApproval(id, accept) { approved = approved.concat([[id, accept]]); questions = "[]" }
    function connected() { return state !== "" }
    function managing() { return false }
    function openManager() {}
    function firewallWanted() { return firewall }
    function openFirewall() {}
    property string notified: ""
    property bool tray: true
    property bool isReplaced: false
    property var startedAgain: []
    function replaced() { return isReplaced }
    function startAgain(show) { startedAgain = startedAgain.concat([show]); isReplaced = false }
    function notify(title, text, ms) { if (tray) notified = title + " " + text; return tray }
    property string versionText: "0.9.8"
    property string updateJson: '{"current":"0.9.8","checking":false,"checked":false,"available":false,"version":"","notes":"","url":"","error":"","can_download":false,"asset_name":"","downloading":false,"progress":0,"downloaded_path":"","downloaded_dir":"","can_install":false,"installing":false,"download_error":"","install_error":""}'
    property int updateChecks: 0
    property int updateDownloads: 0
    property int updateInstalls: 0
    function appVersion() { return versionText }
    function updateStatus() { return updateJson }
    function checkUpdate() { updateChecks += 1 }
    function downloadUpdate() { updateDownloads += 1 }
    function installUpdate() { updateInstalls += 1 }
}
