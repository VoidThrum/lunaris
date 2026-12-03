import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.lunaris.approval 1.0

// pholink-helper (src/main.rs): what the person at this computer sees of
// PhoLink. Where it is reached, which devices may connect, who is in
// control now (and Disconnect). It also asks before a second device takes
// over (ApprovalDialog.qml). The agent does everything; this only asks it.
ApplicationWindow {
    id: window
    width: 480
    height: 640
    minimumWidth: 380
    minimumHeight: 420
    visible: false
    title: "PhoLink"
    color: Theme.bg
    flags: Qt.Window

    property string lang: ""
    readonly property bool vi: lang === "vi" || (lang === "" && Qt.locale().name.indexOf("vi") === 0)
    function t(en, viet) { return vi ? viet : en }

    readonly property string appVersion: bridge.appVersion()
    property var updateInfo: ({ current: appVersion, checking: false, checked: false, available: false, version: "", notes: "", url: "", error: "" })
    property string updateDismissed: ""
    property var expandedDevices: ({})
    function isExpanded(id) { return !!expandedDevices[id] }
    function toggleExpanded(id) { var next = Object.assign({}, expandedDevices); next[id] = !next[id]; expandedDevices = next }
    function deviceSummary(d) {
        if (d.view) return t("View only", "Chỉ xem");
        var parts = [];
        if (d.files === true) parts.push(t("Files", "Gửi file"));
        if (passkeyOf(d).state !== "off") parts.push(t("Fingerprint", "Vân tay"));
        var term = terminalOf(d);
        if (term === "ask") parts.push(t("Terminal (ask)", "Terminal (hỏi)"));
        else if (term === "always") parts.push(t("Terminal (always)", "Terminal (luôn)"));
        return parts.length > 0 ? parts.join(" · ") : t("Standard control", "Điều khiển cơ bản");
    }
    function openRelease(url) {
        if (typeof url === "string" && url.indexOf("https://github.com/VoidThrum/pholink/") === 0) openFolder(url);
    }
    function openLocalDir(dir) {
        if (typeof dir !== "string" || dir === "") return;
        if (dir.indexOf("/") === 0) openFolder("file://" + dir.split("/").map(encodeURIComponent).join("/"));
        else openFolder("file:///" + dir.replace(/\\/g, "/"));
    }
    function downloadErrorText(code) {
        if (code === "verify") return t("Checksum mismatch: file was not kept.", "File tải về không khớp SHA-256 nên đã hủy.");
        if (code === "write") return t("Could not save to the Downloads folder.", "Không lưu được vào thư mục Downloads.");
        if (code === "unavailable") return t("No package for this system in this release.", "Bản phát hành này chưa có gói cho máy này.");
        return t("Download failed. Try again or open the release page.", "Tải về thất bại. Thử lại hoặc mở trang tải về.");
    }
    function installErrorText(code) {
        if (code === "cancelled") return t("Installation cancelled.", "Đã hủy cài đặt.");
        if (code === "verify") return t("Signature or checksum check failed; not installed.", "Kiểm tra chữ ký hoặc SHA-256 thất bại; không cài đặt.");
        return t("Installation failed. Open Downloads to install it manually.", "Cài đặt thất bại. Mở thư mục tải về để cài thủ công.");
    }

    property var state: ({})
    /// "", "invite", "added", "confirm", "other", "fingerprint", "code", "password"
    property string step: ""
    property string link: ""
    property var links: []
    property string copied: ""
    property string shown: ""          // the code
    property string secret: ""         // a password just made
    property string problem: ""
    property string waitingFor: ""     // the request an answer is awaited for
    property bool inviteNext: false
    property bool firstLook: true
    property bool firewall: false
    property int chatSeen: 0
    property bool chatAsked: false
    ListModel { id: chatLines }
    readonly property int chatCount: chatLines.count
    readonly property bool managing: bridge.managing()
    readonly property bool answered: !!state.addresses
    /// Windows: the service is managed by an administrator, in a window of its own.
    readonly property bool onlyLooks: answered && !state.devices

    /// Terminals (agent web/terminal.rs): only where the agent has them.
    readonly property bool terminals: answered && !onlyLooks && state.terminal_supported === true
    readonly property var terminal: terminals && state.terminal ? state.terminal : null
    onTerminalChanged: if (!terminal) screenView.close()
    /// What a device is about to be allowed, until that is confirmed. (Not in
    /// its row: the rows are made anew when the agent says something new.)
    property string raising: ""
    property string raisingTo: ""
    property string problemAt: ""      // the device the problem is of
    readonly property var terminalView: screenView
    property bool screenAsked: false
    property string screenText: ""
    property bool screenEmpty: false
    readonly property var approval: dialog
    function terminalOf(d) { return d.terminal === "ask" || d.terminal === "always" ? d.terminal : "off" }
    function allowTerminal(id, mode) { raising = ""; ask({ cmd: "terminal_allow", id: id, mode: mode }); problemAt = id }
    /// Less than before is done at once, more is confirmed first.
    function chooseTerminal(d, mode) {
        var rank = ["off", "ask", "always"];
        raising = ""; problemAt = "";
        if (mode === terminalOf(d)) return;
        if (rank.indexOf(mode) < rank.indexOf(terminalOf(d))) allowTerminal(d.id, mode);
        else { raisingTo = mode; raising = d.id }
    }
    /// The device about to be allowed a passkey, until that is confirmed.
    property string allowingPasskey: ""
    /// The device about to be let look only, until that is confirmed.
    property string lowering: ""
    function passkeyOf(d) { return d.passkey && ["allowed", "ready", "expired"].indexOf(d.passkey.state) >= 0 ? d.passkey : { state: "off", until: 0 } }
    function allowPasskey(id, on) { allowingPasskey = ""; ask({ cmd: "passkey_allow", id: id, on: on }); problemAt = "passkey " + id }
    function choosePasskey(d, on) {
        allowingPasskey = ""; problemAt = "";
        if (on === (passkeyOf(d).state !== "off")) return;
        if (on) allowingPasskey = d.id;
        else allowPasskey(d.id, false);
    }
    readonly property var logView: logPopup
    property var logLines: []
    /// What a line of the log says (agent web/log.rs).
    function logWhat(e) {
        var says = { paired: t("added", "được thêm"), refused: t("refused when it wanted to be added", "bị từ chối khi xin thêm"), removed: t("removed", "bị xóa"),
            signed_in: t("signed in", "đăng nhập"), wrong: t("wrong password or fingerprint", "sai mật khẩu hoặc vân tay"), stranger: t("a device that is not paired tried", "thiết bị chưa ghép thử vào"),
            file: t("sent a file: ", "gửi file: "), woke_other: t("woke another computer", "bật máy khác"), watch: t("looks at the screen", "xem màn hình"), watch_end: t("stopped looking", "hết xem"), control: t("took control", "bắt đầu điều khiển"), control_end: t("control ended", "hết điều khiển"), terminal: t("opened a terminal", "mở terminal"), terminal_end: t("the terminal ended", "terminal đóng"),
            woke: t("lit up the screen", "làm sáng màn hình"), password: t("the password was changed", "đổi mật khẩu"), allowed: t("allowed: ", "quyền: "), lost: t("events that could not be written: ", "sự kiện không ghi được: ") };
        var text = says[e.what] || String(e.what || "");
        if (e.what === "allowed" || e.what === "file") text += String(e.detail || "");
        if (e.what === "lost") return text + (e.times || 0);
        if (e.secs > 0) text += t(", after ", ", sau ") + (e.secs < 90 ? e.secs + " s" : Math.round(e.secs / 60) + t(" min", " phút"));
        if (e.times > 0) text += t(", " + e.times + " more times", ", thêm " + e.times + " lần");
        return text;
    }
    property var openFolder: url => Qt.openUrlExternally(url)
    function logWho(e) { return [e.name, e.address ? "IP " + e.address : "", e.device ? String(e.device).slice(0, 8) : ""].filter(x => !!x).join(", ") }
    function terminalWho() { return terminal ? terminal.name + " (" + terminal.address + ")" : "" }
    function minutesOpen() { var n = terminal ? terminal.minutes || 0 : 0; return t("Open for " + n + " min.", "Đã mở " + n + " phút.") }
    /// The terminal's screen is asked for past waitingFor, one answer at a time.
    function askScreen() {
        if (screenAsked) return;
        screenAsked = true;
        bridge.control(JSON.stringify({ cmd: "terminal_screen" }));
    }
    function gotScreen(r) {
        screenAsked = false;
        if (!screenView.shown) return;
        screenProblem = r.error ? window.said(String(r.error)) : "";
        screenEmpty = !r.error && !r.open;
        // (Hostile text: no control characters, none that turn its order around.)
        screenText = r.open && typeof r.text === "string"
            ? r.text.slice(0, 100000).replace(/[\u0000-\u0009\u000b-\u001f\u007f-\u009f\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]/g, " ") : "";
    }
    property string screenProblem: ""

    ApprovalBridge { id: bridge }
    readonly property var agent: bridge

    function ask(request) {
        problem = "";
        problemAt = "";
        waitingFor = request.cmd;
        bridge.control(JSON.stringify(request));
    }
    function parse(text) { try { return JSON.parse(text) } catch (e) { return null } }
    function date(secs) { return secs ? Qt.formatDateTime(new Date(secs * 1000), "yyyy-MM-dd hh:mm") : "-" }
    /// Whether a paired device is here now, or when it was.
    function whenSeen(d) {
        if (d.control) return t("Controlling now", "Đang điều khiển");
        if (d.connected) return t("Connected now", "Đang kết nối");
        return d.last_used ? t("Last connected: ", "Kết nối lần cuối: ") + date(d.last_used) : t("Not connected yet", "Chưa kết nối lần nào");
    }
    /// Who is in control, and from where.
    function controlling() {
        var who = state.controlled_by || "";
        return who !== "" && state.controlled_from ? who + ", IP " + state.controlled_from : who;
    }
    /// What the agent has to say of who is in control (remind.rs): when it
    /// begins, also when it is over again, and every quarter of an hour. Shown
    /// by a banner of our own: a desktop whose notifications are off throws them
    /// away and says nothing. The agent is told once the banner was drawn.
    property string noticesOf: ""
    property var noticesSeen: ({})
    property var noticesDrawing: []
    function remind(s) {
        if (managing || !s.notices_of) return;
        if (s.notices_of !== noticesOf) { noticesOf = s.notices_of; noticesSeen = ({}); noticesDrawing = [] }
        var list = s.notices || [];
        if (list.length === 0) { noticesSeen = ({}); noticesTold = false; return }
        var fresh = list.filter(n => !noticesSeen[n.seq] && noticesDrawing.indexOf(n.seq) < 0);
        for (var n of fresh) bannerLines.append({ line: noticeText(n) });
        if (fresh.some(n => n.terminal === true && terminals)) banner.terminal = true;
        if (fresh.some(n => n.woke_other !== true)) banner.came = true;
        if (fresh.some(n => n.watches !== true && n.woke_other !== true)) banner.acted = true;
        if (fresh.length > 0) {
            noticesDrawing = noticesDrawing.concat(fresh.map(n => n.seq));
            banner.say();
        }
        var seqs = list.map(n => n.seq).filter(q => noticesSeen[q]);
        if (!noticesTold && seqs.length > 0) { noticesTold = true; bridge.control(JSON.stringify({ cmd: "notices_shown", run: noticesOf, seqs: seqs })) }
    }
    function bannerDrawn() {
        for (var q of noticesDrawing) noticesSeen[q] = true;
        if (noticesDrawing.length > 0) noticesTold = false;
        noticesDrawing = [];
    }
    function noticeText(n) { return noticeWho(n) + (n.minutes > 0 ? t(", for " + n.minutes + " minutes", ", đã " + n.minutes + " phút") : "")
        + (n.terminal === true && terminals ? t(", with a terminal", ", có mở terminal") : "")
        + (n.watches === true ? t(", only looking", ", chỉ xem") : "")
        + (n.woke_other === true ? t(": had another computer turned on", ": nhờ bật máy khác") : "")
        + (n.woke === true ? t(": only lit up the screen", ": chỉ bật sáng màn hình") : "") }
    ListModel { id: bannerLines }
    readonly property var warning: banner   // (not "alert": that is the window's own)
    property bool noticesTold: false
    function noticeWho(n) { return n.name + ", IP " + n.address + (n.more > 0 ? t(", and " + n.more + " more times", ", và " + n.more + " lần nữa") : "")
        // (Shown late: it may be over.)
        + (n.age >= 120 ? t(" (" + Math.floor(n.age / 60) + " minutes ago)", " (" + Math.floor(n.age / 60) + " phút trước)") : "") }
    /// The addresses other devices reach this computer at, IPv4 first.
    function here() {
        var ips = (state.addresses || []).map(a => a.replace(/^https:\/\//, "").replace(/:\d+$/, "").replace(/^\[|\]$/g, ""));
        return ips.filter(a => a.indexOf(":") < 0).concat(ips.filter(a => a.indexOf(":") >= 0));
    }
    /// Lines of the chat. (A notification says only whom they are from: some
    /// desktops take its text for markup.) New ones of the other side bring the window up, but
    /// do not take the keyboard from whoever types elsewhere.
    function gotLines(lines) {
        var news = "";
        for (var i = 0; i < lines.length; i++) {
            chatLines.append({ here: lines[i].here, from: lines[i].from, said: lines[i].text });
            chatSeen = Math.max(chatSeen, lines[i].seq);
            if (!lines[i].here) news = lines[i].from;
        }
        while (chatLines.count > 200) chatLines.remove(0);
        if (news !== "") { if (!visible) show(); raise(); bridge.notify(t("New message", "Tin nhắn mới"), news, 6000) }
    }
    /// Nothing is under way here that starting again would lose.
    function idle() {
        return step === "" && secret === "" && waitingFor === "" && !state.pending && !banner.visible && !dialog.opened && !screenView.opened && !logPopup.opened && raising === "" && allowingPasskey === "" && lowering === "" && chatText.text === "" && own.text === "";
    }
    function bringUp() { show(); raise(); requestActivate() }
    function copy(text, what) { clipText.text = text; clipText.selectAll(); clipText.copy(); clipText.text = ""; copied = what }
    function leave() { step = ""; link = ""; links = []; shown = ""; copied = "" }
    /// A password there must be; made here when there is none.
    function invite() {
        problem = "";
        if (!state.password) { inviteNext = true; ask({ cmd: "new_password" }) } else ask({ cmd: "invite" });
    }
    function said(error) {
        if (!vi) return error;
        if (error.indexOf("that is not this computer's certificate") === 0)
            return "Vân tay không khớp. Nếu không gõ nhầm thì có thể có người chen giữa: đừng bấm qua cảnh báo ở máy kia.";
        if (error.indexOf("the password needs") === 0) return "Mật khẩu cần ít nhất 12 ký tự.";
        if (error.indexOf("too many paired devices") === 0) return "Đã đủ số thiết bị. Xóa bớt rồi thêm.";
        if (error.indexOf("this computer has no address") === 0) return "Máy này chưa có mạng LAN hoặc VPN.";
        if (error === "not connected any more") return "Chưa gửi: thiết bị đó không còn điều khiển nữa. Bấm Gửi lần nữa nếu muốn nhắn cho thiết bị đang điều khiển.";
        if (error.indexOf("nothing to send") === 0) return "Tin nhắn trống hoặc dài quá.";
        if (error.indexOf("links do not work") === 0) return "Link chưa dùng được trên máy này. Dùng \"Cách khác\".";
        if (error.indexOf("somebody is in control now") === 0) return "Đang có người điều khiển: bấm Ngắt trước.";
        if (error === "not running" || error === "not served") return "PhoLink chưa chạy trên máy này.";
        return error;
    }

    Timer {
        interval: 500
        running: true
        repeat: true
        triggeredOnStart: true
        onTriggered: {
            if (bridge.showWanted()) window.bringUp();
            if (window.idle() && bridge.replaced()) bridge.startAgain(window.visible);
            window.firewall = bridge.firewallWanted();
            var u = window.parse(bridge.updateStatus());
            if (u) window.updateInfo = u;
            var s = window.parse(bridge.status());
            if (s) {
                window.state = s;
                window.remind(s);
                // (A number lower than before: the agent started again.)
                if ((s.chat || 0) < window.chatSeen) { window.chatSeen = 0; chatLines.clear() }
                if ((s.chat || 0) > window.chatSeen && !window.chatAsked && !window.managing) { window.chatAsked = true; bridge.control(JSON.stringify({ cmd: "chat_lines", after: window.chatSeen })) }
                // The first time there is something to do: add a device.
                if (window.firstLook && s.devices && s.devices.length === 0) window.bringUp();
                if (s.devices) window.firstLook = false;
                if (["code", "invite"].indexOf(window.step) >= 0 && window.waitingFor === "" && !s.open && !s.pending) window.leave();
                if (s.pending && !window.visible) window.bringUp();
            } else if (window.answered) {
                // The agent went away: nothing of it is true any more, and
                // what it was asked is not answered.
                window.state = ({});
                window.waitingFor = "";
                window.screenAsked = false;
                window.raising = ""; window.allowingPasskey = ""; window.lowering = "";
                window.inviteNext = false;
                // (Its lines are asked for anew: the numbers may begin again.)
                window.chatAsked = false;
                window.chatSeen = 0;
                chatLines.clear();
                window.leave();
            }
            var r = window.parse(bridge.takeReply());
            // (Looked for again at once: nothing else has to wait behind it.)
            if (r && r.asked === "terminal_screen") { window.gotScreen(r.answer || {}); r = window.parse(bridge.takeReply()) }
            if (r) {
                var asked = r.asked;
                r = r.answer;
                if (asked === window.waitingFor) window.waitingFor = "";
                // (Told again when the agent did not take it.)
                if (asked === "notices_shown") { if (r.error) window.noticesTold = false; return }
                if (asked === "chat_lines") { window.chatAsked = false; window.gotLines(r.lines || []); return }
                if (r.error && asked === "chat") chatText.to = window.state.chat_with || 0;
                if (r.error) { window.problem = window.said(r.error); if (asked === "new_password") window.inviteNext = false }
                else if (asked === "answer") { window.leave(); if (window.secret !== "") window.step = "added" }
                else if (asked === "invite") { window.step = "invite"; window.link = r.link; window.copy(r.link, "link") }
                else if (asked === "chat") chatText.text = ""
                else if (asked === "address") window.copy(r.link, "address")
                else if (asked === "log") { window.logLines = Array.isArray(r.log) ? r.log : []; logPopup.open() }
                else if (asked === "pair") { window.step = "code"; window.shown = r.code; typed.text = "" }
                else if (asked === "link") { lanProof.text = ""; window.step = "other"; window.links = r.links; window.copied = "" }
                else if (asked === "new_password") {
                    window.secret = r.password;
                    if (window.inviteNext) { window.inviteNext = false; window.ask({ cmd: "invite" }) } else window.step = "password";
                }
                else if (asked === "password") { own.text = ""; window.leave() }
            }
        }
    }

    onClosing: (close) => {
        if (managing) { Qt.quit(); return }
        close.accepted = false;
        if (step === "invite" || step === "code" || step === "other") ask({ cmd: "close_pairing" });
        leave(); secret = ""; problem = ""; own.text = ""; raising = ""; allowingPasskey = ""; lowering = "";
        screenView.close(); logPopup.close();
        window.hide();
    }

    component Label: Text {
        color: Theme.text
        font.pixelSize: 13
        wrapMode: Text.WordWrap
        // (Names come from other computers.)
        textFormat: Text.PlainText
        Layout.fillWidth: true
    }
    component Title: Label { color: Theme.textStrong; font.pixelSize: 15; font.weight: Font.DemiBold; Layout.topMargin: 8 }
    component Press: Button {
        id: press
        property bool main: false
        property bool bad: false
        property color on: main ? Theme.ink : bad ? "#ffffff" : Theme.textStrong
        implicitHeight: 36
        font.pixelSize: 13
        leftPadding: 16; rightPadding: 16
        background: Rectangle {
            radius: Theme.radius
            color: press.bad ? Theme.chili : press.main ? (press.hovered ? Theme.brothDeep : Theme.broth) : (press.hovered ? Theme.surface3 : "transparent")
            border.width: press.visualFocus ? 2 : press.main || press.bad ? 0 : 1
            border.color: press.visualFocus ? Theme.accentFg : Theme.borderStrong
            opacity: press.enabled ? 1 : 0.5
        }
        contentItem: Text { text: press.text; color: press.on; font.pixelSize: press.font.pixelSize; font.weight: Font.DemiBold; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
    }
    /// What only takes something away: a word, not a button beside others.
    component Quiet: Button {
        id: quiet
        property bool sure: false
        implicitHeight: 32
        font.pixelSize: 13
        leftPadding: sure ? 12 : 4; rightPadding: sure ? 12 : 4
        background: Rectangle { radius: Theme.radius; color: quiet.sure ? Theme.chili : "transparent"; border.width: quiet.visualFocus ? 2 : 0; border.color: Theme.accentFg }
        contentItem: Text { text: quiet.text; color: quiet.sure ? "#ffffff" : Theme.dark ? "#ff8a7d" : "#b5372b"; font.pixelSize: 13; font.underline: quiet.hovered && !quiet.sure; verticalAlignment: Text.AlignVCenter }
    }

    /// One of a few, of which one is so: as wide as each of the others.
    component Choice: Button {
        id: choice
        property bool on: false
        property bool bad: false
        Layout.fillWidth: true
        Layout.preferredWidth: 1
        implicitHeight: 30
        leftPadding: 4; rightPadding: 4
        Accessible.role: Accessible.RadioButton
        Accessible.name: text
        Accessible.checked: on
        background: Rectangle {
            radius: Theme.radiusSm
            color: choice.on ? (choice.bad ? Theme.chili : Theme.accent) : choice.hovered ? Theme.surface3 : "transparent"
            border.width: choice.visualFocus ? 2 : 0
            border.color: Theme.accentFg
            opacity: choice.enabled ? 1 : 0.6
        }
        contentItem: Text { text: choice.text; color: choice.on ? "#ffffff" : Theme.text; font.pixelSize: 13; font.weight: choice.on ? Font.DemiBold : Font.Normal; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter; elide: Text.ElideRight }
    }
    /// What the choices lie in.
    component Choices: Rectangle {
        default property alias content: several.data
        Layout.fillWidth: true
        implicitHeight: several.implicitHeight + 6
        radius: Theme.radius
        color: Theme.bg
        border.width: 1; border.color: Theme.border
        RowLayout { id: several; spacing: 2; anchors { fill: parent; margins: 3 } }
    }
    /// What a row of the settings is about, beside what changes it.
    component Said: ColumnLayout {
        id: about
        property string name: ""
        property string more: ""
        property string moreName: ""
        Layout.fillWidth: true
        Layout.alignment: Qt.AlignVCenter
        spacing: 2
        Label { text: about.name; color: Theme.textStrong; font.pixelSize: 14 }
        Label { objectName: about.moreName; visible: about.more !== ""; text: about.more; color: Theme.textMuted; font.pixelSize: 12 }
    }
    component Setting: RowLayout { Layout.fillWidth: true; Layout.minimumHeight: 40; spacing: 16 }
    /// The buttons at the end of the settings' rows, all of one width.
    component Act: Press { Layout.preferredWidth: 112; Layout.fillWidth: false; Layout.alignment: Qt.AlignVCenter; leftPadding: 8; rightPadding: 8 }
    /// Buttons side by side, each as wide as the others.
    component Share: Press { Layout.fillWidth: true; Layout.preferredWidth: 1; leftPadding: 8; rightPadding: 8 }
    /// A line of a card, from edge to edge.
    component Rule: Rectangle { Layout.fillWidth: true; Layout.leftMargin: -16; Layout.rightMargin: -16; implicitHeight: 1; color: Theme.border }

    component Card: Rectangle {
        default property alias content: inside.data
        property color tint: Theme.surface
        Layout.fillWidth: true
        implicitHeight: inside.implicitHeight + 32
        radius: Theme.radius
        color: tint
        ColumnLayout { id: inside; spacing: 10; anchors { left: parent.left; right: parent.right; top: parent.top; margins: 16 } }
    }
    /// What simply is there, on the ground itself.
    component Plain: ColumnLayout { Layout.fillWidth: true; Layout.topMargin: 6; spacing: 8 }
    /// A phone, or a screen on its foot.
    component Glyph: Item {
        property bool phone: false
        implicitWidth: 30; implicitHeight: 30
        Rectangle { visible: parent.phone; x: 7; y: 1; width: 16; height: 28; radius: 2; color: "transparent"; border.width: 2; border.color: Theme.accentFg }
        Rectangle { visible: parent.phone; x: 12; y: 23; width: 6; height: 2; radius: 1; color: Theme.chili }
        Rectangle { visible: !parent.phone; x: 1; y: 4; width: 28; height: 18; radius: 1; color: "transparent"; border.width: 2; border.color: Theme.accentFg }
        Rectangle { visible: !parent.phone; x: 9; y: 25; width: 12; height: 2; radius: 1; color: Theme.chili }
    }
    component Big: Press { main: true; implicitHeight: 52; Layout.fillWidth: true; font.pixelSize: 15 }
    /// A password just made, until the window is closed.
    component Secret: ColumnLayout {
        visible: window.secret !== ""
        Layout.fillWidth: true
        Label { color: Theme.textMuted; text: window.t("Password, for the next times. Write it down: it is not shown again.", "Mật khẩu cho các lần sau. Ghi lại, sẽ không hiện lần nữa.") }
        RowLayout {
            TextEdit { text: window.secret; readOnly: true; selectByMouse: true; color: Theme.textStrong; font.pixelSize: 18; font.family: "monospace"; Layout.fillWidth: true }
            Press { text: window.copied === "password" ? window.t("Copied", "Đã copy") : window.t("Copy", "Copy"); onClicked: window.copy(window.secret, "password") }
        }
    }

    component Field: TextField {
        id: field
        color: Theme.textStrong
        placeholderTextColor: Theme.textMuted
        selectionColor: Theme.accent
        selectedTextColor: "#ffffff"
        font.pixelSize: 13
        implicitHeight: 34
        leftPadding: 10; rightPadding: 10
        verticalAlignment: TextInput.AlignVCenter
        background: Rectangle { radius: Theme.radiusSm; color: Theme.bg; border.width: field.activeFocus ? 2 : 1; border.color: field.activeFocus ? Theme.accentFg : Theme.borderStrong }
    }
    component Toggle: Switch {
        id: toggle
        padding: 0
        implicitWidth: 40; implicitHeight: 32
        Layout.alignment: Qt.AlignVCenter
        indicator: Rectangle {
            implicitWidth: 40; implicitHeight: 22; radius: 11
            x: toggle.leftPadding; anchors.verticalCenter: parent.verticalCenter
            color: toggle.checked ? Theme.accent : Theme.surface3
            border.width: toggle.activeFocus ? 2 : 1
            border.color: toggle.activeFocus ? Theme.accentFg : Theme.borderStrong
            Rectangle { width: 16; height: 16; radius: 8; y: 3; x: toggle.checked ? 21 : 3; color: toggle.checked ? "#ffffff" : Theme.textMuted }
        }
    }
    component Check: CheckBox {
        id: check
        leftPadding: 0
        indicator: Rectangle {
            implicitWidth: 18; implicitHeight: 18; radius: 2
            x: check.leftPadding; anchors.verticalCenter: parent.verticalCenter
            color: check.checked ? Theme.accent : Theme.bg
            border.width: check.activeFocus ? 2 : 1
            border.color: check.activeFocus ? Theme.accentFg : Theme.borderStrong
            Text { anchors.centerIn: parent; visible: check.checked; text: "\u2713"; color: "#ffffff"; font.pixelSize: 13; font.bold: true }
        }
        contentItem: Text { text: check.text; color: Theme.text; font.pixelSize: 13; leftPadding: check.indicator.width + 8; verticalAlignment: Text.AlignVCenter }
    }

    header: Rectangle {
        id: top
        implicitHeight: said.implicitHeight + 28
        color: Theme.glaze
        clip: true
        // The bowl, set down on its red rim.
        Image { source: "qrc:/icons/icon.png"; width: 140; height: 140; x: parent.width - 138; y: parent.height - 126; fillMode: Image.PreserveAspectFit; smooth: true; mipmap: true }
        ColumnLayout {
            id: said
            x: 20; y: 12
            width: parent.width - 156
            spacing: 1
            RowLayout {
                Layout.fillWidth: true
                spacing: 8
                Text { text: "PhoLink"; color: Theme.cream; font.pixelSize: 23; font.weight: Font.Bold; font.letterSpacing: -0.5 }
                Text {
                    objectName: "versionLabel"
                    text: "v" + window.appVersion
                    color: "#c2ddd3"
                    font.pixelSize: 11
                    font.weight: Font.DemiBold
                    Layout.alignment: Qt.AlignBottom
                    Layout.bottomMargin: 3
                }
                Item { Layout.fillWidth: true }
                Button {
                    objectName: "langToggle"
                    implicitHeight: 22
                    leftPadding: 7; rightPadding: 7
                    Layout.alignment: Qt.AlignVCenter
                    Accessible.name: window.t("Switch language", "Đổi ngôn ngữ")
                    onClicked: window.lang = window.vi ? "en" : "vi"
                    background: Rectangle { radius: Theme.radiusSm; color: parent.hovered ? Qt.rgba(1, 1, 1, 0.18) : Qt.rgba(1, 1, 1, 0.08); border.width: parent.visualFocus ? 2 : 0; border.color: Theme.broth }
                    contentItem: Text { text: window.vi ? "EN" : "VI"; color: Theme.cream; font.pixelSize: 11; font.weight: Font.DemiBold; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                }
            }
            Text {
                objectName: "ready"
                Layout.fillWidth: true
                Layout.topMargin: 2
                wrapMode: Text.WordWrap
                text: !window.answered ? window.t("PhoLink is not running", "PhoLink chưa chạy")
                    : window.here().length === 0 ? window.t("No LAN or VPN yet: nobody can reach this computer", "Chưa có mạng LAN hoặc VPN: chưa máy nào kết nối được")
                    : window.t("Ready. Other devices reach this computer at", "Sẵn sàng. Máy khác kết nối tới máy này qua")
                color: "#dcebe5"; font.pixelSize: 12
            }
            Repeater {
                model: window.here().slice(0, 4)
                Rectangle {
                    id: ipRow
                    required property string modelData
                    readonly property bool isCopied: window.copied === "ip:" + modelData
                    Layout.fillWidth: true
                    Layout.leftMargin: -6
                    implicitHeight: 21
                    radius: Theme.radiusSm
                    color: ipHover.containsMouse ? Qt.rgba(1, 1, 1, 0.10) : "transparent"
                    RowLayout {
                        anchors { fill: parent; leftMargin: 6; rightMargin: 6 }
                        spacing: 8
                        Text { objectName: "ip"; text: ipRow.modelData; color: Theme.broth; font.pixelSize: 15; font.weight: Font.DemiBold; elide: Text.ElideRight }
                        Text { text: ipRow.modelData.indexOf("100.") === 0 ? "Tailscale" : "LAN"; color: "#a8cfc1"; font.pixelSize: 11 }
                        Item { Layout.fillWidth: true }
                        Text {
                            visible: ipHover.containsMouse || ipRow.isCopied
                            text: ipRow.isCopied ? window.t("Copied", "Đã copy") : window.t("Copy", "Copy")
                            color: ipRow.isCopied ? Theme.broth : Theme.cream
                            font.pixelSize: 11
                            font.weight: Font.DemiBold
                        }
                    }
                    MouseArea {
                        id: ipHover
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: window.copy(ipRow.modelData, "ip:" + ipRow.modelData)
                    }
                }
            }
            Text { visible: window.here().length > 4; text: window.t("and " + (window.here().length - 4) + " more", "và " + (window.here().length - 4) + " địa chỉ nữa"); color: "#dcebe5"; font.pixelSize: 12 }
        }
        Rectangle { anchors { left: parent.left; right: parent.right; bottom: parent.bottom } height: 5; color: Theme.chili }
    }

    TextEdit { id: clipText; visible: false }

    ScrollView {
        id: page
        anchors.fill: parent
        anchors.topMargin: 16
        contentWidth: availableWidth
        ColumnLayout {
            x: Math.round((page.availableWidth - width) / 2)
            width: Math.min(page.availableWidth - 32, 560)
            spacing: 12

            Card {
                objectName: "terminalStrip"
                visible: window.terminal !== null
                tint: Theme.chili
                Label { objectName: "terminalWho"; color: "#ffffff"; font.pixelSize: 15; font.weight: Font.Bold; wrapMode: Text.Wrap; text: window.t("A terminal is open: ", "Đang có terminal mở: ") + window.terminalWho() }
                Label {
                    objectName: "terminalHow"
                    color: "#ffffff"
                    font.weight: Font.DemiBold
                    text: (!window.terminal ? "" : window.terminal.attached ? window.t("Connected. ", "Đang kết nối. ")
                        : window.t("Connection lost, ends in at most 2 minutes. ", "Mất kết nối, tự đóng sau tối đa 2 phút. ")) + window.minutesOpen()
                }
                RowLayout {
                    spacing: 8
                    Share { objectName: "terminalSee"; on: Theme.ink; text: window.t("See it", "Xem"); onClicked: { window.problem = ""; screenView.open() }
                        background: Rectangle { radius: Theme.radius; color: parent.hovered ? "#f3e6cc" : Theme.cream; border.width: parent.visualFocus ? 2 : 0; border.color: Theme.ink } }
                    Share { objectName: "terminalClose"; on: "#ffffff"; text: window.t("Close it", "Đóng terminal"); onClicked: window.ask({ cmd: "terminal_close" })
                        background: Rectangle { radius: Theme.radius; color: parent.hovered ? Theme.danger : "transparent"; border.width: parent.visualFocus ? 2 : 1; border.color: Theme.cream } }
                }
            }

            Card {
                visible: !!window.state.controlled_by
                tint: Theme.broth
                RowLayout {
                    Layout.fillWidth: true
                    spacing: 12
                    ColumnLayout {
                        spacing: 0
                        Label { font.pixelSize: 17; font.weight: Font.Bold; color: Theme.ink; text: window.state.watched ? window.t("Being watched now", "Đang bị xem màn hình") : window.t("Being controlled now", "Đang bị điều khiển") }
                        Label { objectName: "controlling"; color: Theme.ink; text: window.controlling() }
                    }
                    Press { text: window.t("Disconnect", "Ngắt"); bad: true; onClicked: window.ask({ cmd: "disconnect" }) }
                }
            }

            Card {
                visible: window.firewall
                tint: Theme.surface2
                Label { text: window.t("The firewall of this computer may keep other devices out.", "Tường lửa của máy này có thể chặn máy khác.") }
                Share { Layout.preferredWidth: -1; text: window.t("Open it for PhoLink", "Mở tường lửa cho PhoLink"); onClicked: bridge.openFirewall() }
            }

            Card {
                objectName: "updateCard"
                visible: !window.managing && window.updateInfo.available === true && window.updateDismissed !== window.updateInfo.version
                tint: Theme.surface2
                Title { Layout.topMargin: 0; text: window.t("New version available: PhoLink v" + window.updateInfo.version, "Có bản mới: PhoLink v" + window.updateInfo.version) }
                Label { visible: !!window.updateInfo.notes && !window.updateInfo.downloading && !window.updateInfo.downloaded_path; color: Theme.textMuted; maximumLineCount: 4; elide: Text.ElideRight; text: window.updateInfo.notes || "" }
                ColumnLayout {
                    visible: window.updateInfo.downloading === true
                    Layout.fillWidth: true
                    spacing: 6
                    Label { objectName: "updateProgressText"; color: Theme.textStrong; text: window.t("Downloading " + (window.updateInfo.asset_name || "") + ": " + (window.updateInfo.progress || 0) + "%", "Đang tải " + (window.updateInfo.asset_name || "") + ": " + (window.updateInfo.progress || 0) + "%") }
                    Rectangle {
                        Layout.fillWidth: true
                        implicitHeight: 6
                        radius: 3
                        color: Theme.surface3
                        Rectangle {
                            width: parent.width * Math.max(0, Math.min(100, window.updateInfo.progress || 0)) / 100
                            height: parent.height
                            radius: 3
                            color: Theme.accent
                        }
                    }
                }
                Label {
                    objectName: "updateDoneText"
                    visible: !!(window.updateInfo.downloaded_path)
                    color: Theme.accentFg
                    text: window.updateInfo.can_install
                        ? window.t("Downloaded & verified (Ed25519 + SHA-256): ", "Đã tải và xác thực (Ed25519 + SHA-256): ") + (window.updateInfo.downloaded_path || "")
                        : window.t("Downloaded (SHA-256 verified): ", "Đã tải xong (đã kiểm tra SHA-256): ") + (window.updateInfo.downloaded_path || "")
                }
                Label {
                    objectName: "updateErrorText"
                    visible: !!(window.updateInfo.download_error) || !!(window.updateInfo.install_error)
                    color: Theme.dark ? "#ff8a7d" : "#b5372b"
                    text: window.updateInfo.install_error
                        ? window.installErrorText(window.updateInfo.install_error)
                        : window.downloadErrorText(window.updateInfo.download_error || "")
                }
                RowLayout {
                    spacing: 8
                    Share {
                        objectName: "updateInstall"
                        visible: window.updateInfo.can_install === true
                        enabled: !window.updateInfo.installing
                        main: true
                        text: window.updateInfo.installing ? window.t("Installing…", "Đang cài đặt…") : window.t("Install now", "Cài đặt ngay")
                        onClicked: bridge.installUpdate()
                    }
                    Share {
                        objectName: "updateOpenFolder"
                        visible: !!(window.updateInfo.downloaded_dir)
                        enabled: !window.updateInfo.installing
                        main: !window.updateInfo.can_install
                        text: window.t("Open Downloads", "Mở thư mục tải về")
                        onClicked: window.openLocalDir(window.updateInfo.downloaded_dir)
                    }
                    Share {
                        objectName: "updateDownload"
                        visible: !window.updateInfo.downloaded_path
                        enabled: !window.updateInfo.downloading
                        main: true
                        text: window.updateInfo.downloading ? window.t("Downloading…", "Đang tải…") : window.t("Download", "Tải bản mới")
                        onClicked: { if (window.updateInfo.can_download) bridge.downloadUpdate(); else window.openRelease(window.updateInfo.url) }
                    }
                    Share {
                        objectName: "updateOpenPage"
                        visible: !!(window.updateInfo.download_error)
                        text: window.t("Release page", "Trang tải về")
                        onClicked: window.openRelease(window.updateInfo.url)
                    }
                    Share { objectName: "updateDismiss"; enabled: !window.updateInfo.downloading && !window.updateInfo.installing; text: window.t("Later", "Để sau"); onClicked: window.updateDismissed = window.updateInfo.version }
                }
            }

            Label { visible: window.problem !== ""; color: Theme.dark ? "#ff8a7d" : "#b5372b"; text: window.problem }

            Plain {
                visible: !window.managing && (chatLines.count > 0 || !!window.state.controlled_by)
                Title { Layout.topMargin: 0; text: window.t("Chat", "Trò chuyện") }
                ListView {
                    id: chatList
                    visible: chatLines.count > 0
                    Layout.fillWidth: true
                    implicitHeight: Math.min(220, contentHeight)
                    clip: true
                    spacing: 4
                    model: chatLines
                    delegate: Label {
                        required property bool here
                        required property string from
                        required property string said
                        width: chatList.width
                        text: (here ? window.t("You", "Bạn") : from) + ": " + said
                        color: here ? Theme.textMuted : Theme.textStrong
                    }
                    onCountChanged: Qt.callLater(positionViewAtEnd)
                }
                RowLayout {
                    visible: !!window.state.controlled_by
                    Layout.fillWidth: true
                    Field { id: chatText; objectName: "chatText"; Layout.fillWidth: true; maximumLength: 1000; placeholderText: window.t("Write a message", "Viết tin nhắn"); property int to: 0
                        // Whom it is for: who is there when it is begun.
                        onTextChanged: if (text === "") to = 0; else if (to === 0) to = window.state.chat_with || 0
                        onAccepted: if (text.trim() !== "") window.ask({ cmd: "chat", text: text, to: to }) }
                    Press { objectName: "chatSend"; text: window.t("Send", "Gửi"); enabled: chatText.text.trim() !== ""; onClicked: window.ask({ cmd: "chat", text: chatText.text, to: chatText.to }) }
                }
            }

            // ---- What is being done ----

            Card {
                visible: !!window.state.pending
                tint: Theme.cream
                Label { color: Theme.ink; font.pixelSize: 15; text: window.t("A device wants to control this computer:", "Có thiết bị muốn điều khiển máy này:") }
                Title { color: Theme.ink; Layout.topMargin: 0; text: (window.state.pending || {}).name + ", IP " + (window.state.pending || {}).address }
                Label { color: Theme.ink; text: window.t("Allow it only when it shows this number:", "Chỉ cho phép khi máy kia hiện đúng số này:") }
                Text { text: (window.state.pending || {}).check || ""; color: Theme.chili; font.pixelSize: 44; font.weight: Font.Bold; font.letterSpacing: 6 }
                RowLayout {
                    spacing: 8
                    Big { Layout.preferredWidth: 1; text: window.t("Allow", "Cho phép"); on: "#ffffff"; onClicked: window.ask({ cmd: "answer", check: window.state.pending.check, accept: true })
                        background: Rectangle { radius: Theme.radius; color: parent.hovered ? "#0c4c3f" : Theme.glaze } }
                    Share { implicitHeight: 52; font.pixelSize: 15; on: Theme.ink; text: window.t("Refuse", "Từ chối"); onClicked: window.ask({ cmd: "answer", check: window.state.pending.check, accept: false })
                        background: Rectangle { radius: Theme.radius; color: parent.hovered ? "#f3e6cc" : "transparent"; border.width: 1; border.color: "#b9a988" } }
                }
                Share { objectName: "letLook"; visible: window.state.look_only === true; Layout.preferredWidth: -1; on: Theme.ink; text: window.t("Allow, only to look", "Cho phép, chỉ xem"); onClicked: window.ask({ cmd: "let_look", check: window.state.pending.check })
                    background: Rectangle { radius: Theme.radius; color: parent.hovered ? "#f3e6cc" : "transparent"; border.width: 1; border.color: "#b9a988" } }
            }

            Big {
                visible: window.step === "" && !window.state.pending && !!window.state.devices
                enabled: window.waitingFor === ""
                objectName: "invite"
                text: window.t("Let another device control this computer", "Cho máy khác điều khiển")
                onClicked: window.invite()
            }
            Big { visible: window.onlyLooks; text: window.t("Add or remove devices (administrator)", "Thêm hoặc xóa thiết bị (cần quyền quản trị)"); onClicked: bridge.openManager() }

            Card {
                visible: window.step === "invite" && !window.state.pending
                Title { Layout.topMargin: 0; text: window.t("The link is copied", "Đã copy link") }
                Label { font.pixelSize: 14; text: window.t("1. Send it to the other device (chat, mail, ...).\n2. Open it there, in Chrome or Edge.\n3. Click Allow here.", "1. Gửi sang máy kia (Zalo, Messenger, email...).\n2. Mở ở đó bằng Chrome hoặc Edge.\n3. Bấm Cho phép ở đây.") }
                Label {
                    visible: Qt.platform.os === "windows"
                    color: Theme.textMuted
                    text: window.t("The other device cannot find this one? In Windows' Settings, Network, set this Wi-Fi or cable to Private.", "Máy kia không tìm thấy máy này? Vào Cài đặt Windows, mục Mạng, đặt Wi-Fi hoặc dây mạng này là Riêng tư (Private).")
                }
                Label { color: Theme.textMuted; text: window.t("Same Wi-Fi or VPN. Works once, for ten minutes: send it to nobody else.", "Hai máy chung Wi-Fi hoặc VPN. Link dùng một lần trong 10 phút, đừng gửi cho người khác.") }
                RowLayout {
                    spacing: 8
                    BusyIndicator { palette { dark: Theme.accentFg; text: Theme.accentFg } implicitWidth: 24; implicitHeight: 24; running: window.step === "invite" && window.visible }
                    Label { color: Theme.textMuted; text: window.t("Waiting for the other device...", "Đang chờ máy kia...") }
                    Press { text: window.t("Copy again", "Copy lại"); onClicked: window.copy(window.link, "link") }
                }
                Secret {}
                RowLayout {
                    spacing: 8
                    Share { objectName: "cancel"; text: window.t("Cancel", "Thôi"); onClicked: { window.ask({ cmd: "close_pairing" }); window.leave() } }
                    Share { text: window.t("Other ways", "Cách khác"); onClicked: window.ask({ cmd: "link" }) }
                }
            }

            Card {
                visible: window.step === "added"
                Title { Layout.topMargin: 0; text: window.t("Done: the device is added", "Xong, đã thêm thiết bị") }
                Secret {}
                Share { Layout.preferredWidth: -1; main: true; text: window.t("I wrote it down", "Đã ghi"); onClicked: { window.secret = ""; window.leave() } }
            }

            Card {
                visible: window.step === "confirm"
                Title { Layout.topMargin: 0; text: window.t("Change the password", "Đổi mật khẩu") }
                Label { text: window.t("Every device is asked for the new one.", "Mọi thiết bị sẽ phải nhập mật khẩu mới.") }
                Field { id: own; Layout.fillWidth: true; echoMode: see.checked ? TextInput.Normal : TextInput.Password; placeholderText: window.t("Your own, 12 characters or more", "Tự đặt, từ 12 ký tự"); onAccepted: if (save.enabled) save.clicked() }
                Check { id: see; text: window.t("Show", "Hiện") }
                RowLayout {
                    spacing: 8
                    Share { id: save; main: true; enabled: own.text.length >= 12; text: window.t("Save", "Lưu"); onClicked: window.ask({ cmd: "password", password: own.text }) }
                    Share { text: window.t("Cancel", "Thôi"); onClicked: { own.text = ""; window.leave() } }
                }
                Share { Layout.preferredWidth: -1; text: window.t("Make a strong one", "Tạo mật khẩu mạnh"); onClicked: window.ask({ cmd: "new_password" }) }
            }

            Card {
                visible: window.step === "password"
                Secret {}
                Share { Layout.preferredWidth: -1; main: true; text: window.t("I wrote it down", "Đã ghi"); onClicked: { window.secret = ""; window.leave() } }
            }

            // ---- Other ways: the page this computer serves itself ----

            Card {
                visible: window.step === "other" && !window.state.pending
                Title { Layout.topMargin: 0; text: window.t("For other browsers (Firefox, Safari)", "Cho trình duyệt khác (Firefox, Safari)") }
                Repeater {
                    model: window.links
                    RowLayout {
                        id: one
                        required property var modelData
                        Layout.fillWidth: true
                        Label { text: one.modelData.address + (one.modelData.address.indexOf("100.") === 0 ? "  (Tailscale)" : "  (LAN)"); font.pixelSize: 15 }
                        Press {
                            Layout.preferredWidth: 132
                            leftPadding: 8; rightPadding: 8
                            main: one.modelData.ready
                            text: window.copied === one.modelData.address ? window.t("Copied", "Đã copy")
                                : one.modelData.ready ? window.t("Copy link", "Copy link") : window.t("Copy address", "Copy địa chỉ")
                            onClicked: window.copy(one.modelData.link, one.modelData.address)
                        }
                    }
                }
                Label {
                    visible: window.links.some(l => !l.ready)
                    color: Theme.textMuted
                    text: window.t("Tailscale (100.x): copy and open the link right away.\nLAN (do once):\n1. Open the address on the other device and view the certificate from the browser warning (not from the page).\n2. Copy its SHA-256 fingerprint and paste it below to get a link.\n3. If the browser warns again later, stop.",
                                   "Tailscale (100.x): copy và mở link ngay.\nQua mạng LAN (làm 1 lần):\n1. Mở địa chỉ ở máy kia, xem chứng chỉ từ cảnh báo của trình duyệt (không lấy từ nội dung trang).\n2. Copy dòng SHA-256 rồi dán vào ô dưới để lấy link.\n3. Sau đó nếu trình duyệt cảnh báo lần nữa thì dừng lại.")
                }
                RowLayout {
                    visible: window.links.some(l => !l.ready)
                    Layout.fillWidth: true
                    Field { id: lanProof; Layout.fillWidth: true; font.family: "monospace"; placeholderText: "SHA-256: AB:12:CD:…"; onAccepted: lanGo.clicked() }
                    Press { id: lanGo; main: true; enabled: lanProof.text.replace(/[\s:]/g, "").length >= 16; text: window.t("Get the link", "Lấy link"); onClicked: window.ask({ cmd: "link", fingerprint: lanProof.text }) }
                }
                RowLayout {
                    spacing: 8
                    Share { text: window.t("Type a code instead", "Gõ mã thay vì link"); onClicked: { window.links = []; window.ask({ cmd: "close_pairing" }); window.step = "fingerprint" } }
                    Share { text: window.t("Cancel", "Thôi"); onClicked: { window.ask({ cmd: "close_pairing" }); window.leave() } }
                }
            }

            Card {
                visible: window.step === "fingerprint" && !window.state.pending
                Label { text: window.t("1. Open the address above in the other computer's browser. It warns about the certificate.\n2. Before going on, show the certificate there and type the first 16 characters of its SHA-256 fingerprint here. It proves nobody sits in between.",
                                       "1. Mở địa chỉ của máy này bằng trình duyệt máy kia. Trình duyệt sẽ cảnh báo chứng chỉ.\n2. Trước khi bấm qua, xem chứng chỉ ở đó rồi gõ 16 ký tự đầu của vân tay SHA-256 vào đây. Bước này chứng minh không có ai chen giữa.") }
                Repeater {
                    model: window.state.addresses || []
                    TextEdit { required property string modelData; text: modelData; readOnly: true; selectByMouse: true; color: Theme.accentFg; font.pixelSize: 14; Layout.fillWidth: true }
                }
                Field { id: typed; Layout.fillWidth: true; font.family: "monospace"; placeholderText: "AB:12:CD:…"; onAccepted: next.clicked() }
                RowLayout {
                    spacing: 8
                    Share { id: next; main: true; enabled: window.waitingFor === ""; text: window.t("Get the code", "Lấy mã"); onClicked: window.ask({ cmd: "pair", fingerprint: typed.text }) }
                    Share { text: window.t("Cancel", "Thôi"); onClicked: window.leave() }
                }
            }

            Card {
                visible: window.step === "code" && !window.state.pending
                Label { text: window.t("Type this code and the password in the browser (two minutes):", "Gõ mã này và mật khẩu vào trình duyệt (trong 2 phút):") }
                Text { text: window.step === "code" ? window.shown : ""; color: Theme.textStrong; font.pixelSize: 30; font.family: "monospace"; font.weight: Font.Bold }
                Press { text: window.t("Cancel", "Thôi"); onClicked: { window.ask({ cmd: "close_pairing" }); window.leave() } }
            }

            // ---- What there is ----

            Plain {
                visible: !!window.state.devices
                spacing: 10
                Title { text: window.t("Devices that may control it", "Thiết bị được phép điều khiển") }
                Label { visible: (window.state.devices || []).length === 0; color: Theme.textMuted; text: window.t("None yet: nobody can connect.", "Chưa có: chưa ai kết nối được.") }
                Repeater {
                    model: window.state.devices || []
                    Card {
                        id: device
                        required property var modelData
                        property bool sure: false
                        readonly property bool hasOptions: (window.state.look_only === true && !window.onlyLooks)
                            || (window.state.files_supported === true && !window.onlyLooks && !device.modelData.view)
                            || (!!device.modelData.passkey && !window.onlyLooks && !device.modelData.view)
                            || (window.terminals && !device.modelData.view)
                        readonly property bool optionsOpen: window.isExpanded(device.modelData.id)
                            || window.raising === device.modelData.id
                            || window.allowingPasskey === device.modelData.id
                            || window.lowering === device.modelData.id
                            || window.problemAt === device.modelData.id
                            || window.problemAt === "passkey " + device.modelData.id
                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 14
                            Glyph { phone: /Android|iOS/.test(device.modelData.name); Layout.alignment: Qt.AlignTop }
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 2
                                RowLayout {
                                    Layout.fillWidth: true
                                    Label { objectName: "deviceName"; text: device.modelData.name; color: Theme.textStrong; font.pixelSize: 15; font.weight: Font.DemiBold }
                                    Quiet {
                                        Layout.alignment: Qt.AlignTop
                                        Layout.topMargin: -7; Layout.bottomMargin: -7
                                        Layout.rightMargin: sure ? 0 : -4
                                        sure: device.sure
                                        text: device.sure ? window.t("Really remove?", "Xóa thật?") : window.t("Remove", "Xóa")
                                        onClicked: { if (device.sure) window.ask({ cmd: "revoke", id: device.modelData.id }); device.sure = !device.sure }
                                    }
                                }
                                Label { objectName: "deviceNow"; text: window.whenSeen(device.modelData); color: device.modelData.connected ? (Theme.dark ? Theme.broth : Theme.accentFg) : Theme.textMuted }
                                Label { objectName: "deviceAddress"; color: Theme.textMuted; text: "IP: " + (device.modelData.address || window.t("shown after its next connection", "hiện sau lần kết nối tới")) }
                                Label { text: window.t("Added ", "Thêm lúc ") + window.date(device.modelData.added) + window.t(", ID ", ", mã ") + String(device.modelData.id).slice(0, 8); color: Theme.textMuted; font.pixelSize: 12 }
                            }
                        }
                        Rule { visible: device.hasOptions }
                        RowLayout {
                            visible: device.hasOptions
                            Layout.fillWidth: true
                            spacing: 8
                            Label { color: Theme.textMuted; font.pixelSize: 12; text: window.deviceSummary(device.modelData) }
                            Button {
                                objectName: "deviceMoreToggle"
                                implicitHeight: 28
                                leftPadding: 10; rightPadding: 10
                                onClicked: window.toggleExpanded(device.modelData.id)
                                background: Rectangle { radius: Theme.radiusSm; color: parent.hovered ? Theme.surface3 : "transparent"; border.width: parent.visualFocus ? 2 : 1; border.color: parent.visualFocus ? Theme.accentFg : Theme.borderStrong }
                                contentItem: Text { text: device.optionsOpen ? window.t("Hide options ▴", "Thu gọn ▴") : window.t("Permissions ▾", "Quyền & tùy chọn ▾"); color: Theme.textStrong; font.pixelSize: 12; font.weight: Font.DemiBold; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                            }
                        }
                        ColumnLayout {
                            id: devicePermissions
                            visible: device.hasOptions && device.optionsOpen
                            Layout.fillWidth: true
                            spacing: 10
                        Rule { visible: looking.visible }
                        ColumnLayout {
                            id: looking
                            objectName: "lookChoice"
                            readonly property bool sure: window.lowering === device.modelData.id && !device.modelData.view
                            visible: window.state.look_only === true && !window.onlyLooks
                            Layout.fillWidth: true
                            spacing: 8
                            Setting {
                                Said {
                                    name: device.modelData.view ? window.t("May only look", "Chỉ được xem") : window.t("May control this computer", "Được điều khiển máy này")
                                    more: device.modelData.view ? window.t("No mouse, keys, clipboard, sound or terminal. Pair it again to let it control.", "Không chuột, phím, clipboard, tiếng hay terminal. Muốn cho điều khiển thì ghép lại.") : ""
                                }
                                Act { objectName: "lookOnly"; visible: !device.modelData.view && !looking.sure; enabled: window.waitingFor === ""; text: window.t("Only look", "Chỉ cho xem"); onClicked: window.lowering = device.modelData.id }
                            }
                            Label { objectName: "lookWarning"; visible: looking.sure; color: Theme.textStrong; text: window.t("What it has open ends now. To let it control again, you have to remove it and pair it anew.", "Phiên đang mở của nó bị ngắt ngay. Muốn cho điều khiển lại thì phải xóa rồi ghép mới.") }
                            RowLayout {
                                visible: looking.sure
                                spacing: 8
                                Share { objectName: "lookSure"; enabled: window.waitingFor === ""; text: window.t("Only look", "Chỉ cho xem"); onClicked: { window.ask({ cmd: "look_only", id: device.modelData.id }); window.lowering = "" } }
                                Share { objectName: "lookNot"; text: window.t("Cancel", "Thôi"); onClicked: window.lowering = "" }
                            }
                        }
                        Rule { visible: fileRow.visible }
                        Setting {
                            id: fileRow
                            objectName: "fileChoice"
                            visible: window.state.files_supported === true && !window.onlyLooks && !device.modelData.view
                            Said { name: window.t("May send files", "Được gửi file vào máy này"); more: window.t("You are asked about each file here. It goes to Downloads/PhoLink, up to 50 MB.", "Mỗi file đều được hỏi ở đây. File vào Downloads/PhoLink, tối đa 50 MB.") }
                            Toggle { objectName: "filesOn"; Accessible.name: window.t("May send files", "Được gửi file vào máy này"); checked: device.modelData.files === true; onToggled: { window.ask({ cmd: "files_allow", id: device.modelData.id, on: checked }); checked = Qt.binding(() => device.modelData.files === true) } }
                        }
                        Rule { visible: finger.visible }
                        ColumnLayout {
                            id: finger
                            objectName: "passkeyChoice"
                            // (An agent before 0.9.6 says nothing of it.)
                            readonly property var now: window.passkeyOf(device.modelData)
                            readonly property bool sure: window.allowingPasskey === device.modelData.id && now.state === "off"
                            visible: !!device.modelData.passkey && !window.onlyLooks && !device.modelData.view
                            Layout.fillWidth: true
                            spacing: 8
                            Setting {
                                Said {
                                    name: window.t("Fingerprint in place of the password", "Vân tay thay mật khẩu")
                                    moreName: "passkeyState"
                                    more: finger.now.state === "off" ? "" : finger.now.state === "ready" ? window.t("Until ", "Đến ") + window.date(finger.now.until)
                                                : finger.now.state === "expired" ? window.t("The password is asked for next time.", "Lần tới phải nhập mật khẩu.")
                                                : window.t("On that device, type the password and tick \"Remember this device\".", "Ở thiết bị đó, nhập mật khẩu và chọn “Nhớ thiết bị này”.")
                                }
                                Toggle {
                                    objectName: "passkeySwitch"
                                    Accessible.name: window.t("Fingerprint in place of the password", "Vân tay thay mật khẩu")
                                    checked: finger.now.state !== "off"
                                    // (It shows what the agent says, not what was pressed.)
                                    onClicked: { window.choosePasskey(device.modelData, finger.now.state === "off" && !finger.sure); checked = Qt.binding(() => finger.now.state !== "off") }
                                }
                            }
                            Label {
                                objectName: "passkeyWarning"
                                visible: finger.sure
                                Layout.fillWidth: true; wrapMode: Text.Wrap; color: Theme.textStrong; font.pixelSize: 13
                                text: window.t("After the password was typed once, the fingerprint, face or screen lock of that device is enough for 30 days. Whoever knows its screen lock gets in, too.",
                                               "Sau một lần nhập mật khẩu, vân tay, khuôn mặt hoặc khóa màn hình của thiết bị đó là đủ để vào trong 30 ngày. Ai biết khóa màn hình của nó cũng vào được.")
                            }
                            RowLayout {
                                visible: finger.sure
                                spacing: 8
                                Share { objectName: "passkeySure"; enabled: window.waitingFor === ""; text: window.t("Allow", "Cho phép"); onClicked: window.allowPasskey(device.modelData.id, true) }
                                Share { objectName: "passkeyNot"; text: window.t("Cancel", "Thôi"); onClicked: window.allowingPasskey = "" }
                            }
                            Label { objectName: "passkeyProblem"; visible: window.problem !== "" && window.problemAt === "passkey " + device.modelData.id; Layout.fillWidth: true; wrapMode: Text.Wrap; color: Theme.dark ? "#ff8a7d" : "#b5372b"; text: window.problem }
                        }
                        Rule { visible: allows.visible }
                        ColumnLayout {
                            id: allows
                            objectName: "terminalChoice"
                            readonly property string now: window.terminalOf(device.modelData)
                            readonly property bool raising: window.raising === device.modelData.id && window.raisingTo !== now
                            visible: window.terminals && !device.modelData.view
                            Layout.fillWidth: true
                            spacing: 8
                            Label { text: "Terminal"; color: Theme.textStrong; font.pixelSize: 14 }
                            Choices {
                                Choice { objectName: "terminalOff"; on: allows.now === "off"; text: window.t("Off", "Tắt"); onClicked: window.chooseTerminal(device.modelData, "off") }
                                Choice { objectName: "terminalAsk"; on: allows.now === "ask"; text: window.t("Ask each time", "Hỏi mỗi lần"); onClicked: window.chooseTerminal(device.modelData, "ask") }
                                Choice { objectName: "terminalAlways"; on: allows.now === "always"; bad: true; text: window.t("Always", "Luôn cho"); onClicked: window.chooseTerminal(device.modelData, "always") }
                            }
                            Label {
                                objectName: "terminalWarning"
                                visible: allows.raising
                                color: Theme.textStrong
                                text: window.raisingTo === "always"
                                    ? window.t("This device may then run any command as you on this computer, also when nobody is here. You will not be asked. What it runs there does not show on this computer's screen.",
                                               "Thiết bị này sẽ chạy được mọi lệnh trên máy này với quyền của bạn, kể cả khi không có ai ở đây, và không hỏi lại. Lệnh chạy trong terminal không hiện trên màn hình máy này.")
                                    : window.t("This device may then run any command as you, each time after you accept it here.",
                                               "Thiết bị này sẽ chạy được mọi lệnh với quyền của bạn, sau khi bạn chấp nhận từng lần ở đây.")
                            }
                            Share { Layout.preferredWidth: -1; objectName: "terminalSure"; visible: allows.raising; bad: true; enabled: window.waitingFor === ""; text: window.raisingTo === "always" ? window.t("Always allow it", "Luôn cho phép") : window.t("Allow, asking each time", "Cho phép, hỏi mỗi lần"); onClicked: window.allowTerminal(device.modelData.id, window.raisingTo) }
                            Share { Layout.preferredWidth: -1; objectName: "terminalNot"; visible: allows.raising; text: window.t("Cancel", "Thôi"); onClicked: window.raising = "" }
                            Label { objectName: "terminalProblem"; visible: window.problem !== "" && window.problemAt === device.modelData.id; color: Theme.dark ? "#ff8a7d" : "#b5372b"; text: window.problem }
                        }
                        }
                    }
                }
            }

            Plain {
                visible: !!window.state.devices
                Layout.bottomMargin: 16
                spacing: 10
                Title { text: window.t("Settings", "Cài đặt") }
                Card {
                    Setting {
                        Said { name: window.t("Copy and paste between the two computers", "Copy và dán giữa hai máy"); more: window.t("On: from the next connection. Off: at once.", "Bật: dùng từ lần kết nối sau. Tắt: có hiệu lực ngay.") }
                        Toggle { Accessible.name: window.t("Copy and paste between the two computers", "Copy và dán giữa hai máy"); checked: !!window.state.clipboard; onToggled: { window.ask({ cmd: "clipboard", on: checked }); checked = Qt.binding(() => !!window.state.clipboard) } }
                    }
                    Rule { visible: received.visible }
                    Setting {
                        id: received
                        objectName: "received"
                        visible: typeof window.state.files_dir === "string" && window.state.files_dir.indexOf("/") === 0
                        Said { name: window.t("Received files", "File đã nhận"); more: visible ? window.state.files_dir : "" }
                        Act { objectName: "openReceived"; text: window.t("Open the folder", "Mở thư mục"); onClicked: window.openFolder("file://" + window.state.files_dir.split("/").map(encodeURIComponent).join("/")) }
                    }
                    Rule { visible: wakeOthers.visible }
                    Setting {
                        id: wakeOthers
                        objectName: "wakeOthers"
                        visible: window.state.wake_others !== undefined && window.state.wake_others !== null
                        Said { name: window.t("Wake other computers", "Bật giúp máy khác"); more: window.t("Devices that may control this computer can have it turn on others on its network (Wake-on-LAN).", "Thiết bị được điều khiển máy này có thể nhờ nó bật máy khác cùng mạng (Wake-on-LAN).") }
                        Toggle { objectName: "wakeOthersOn"; Accessible.name: window.t("Wake other computers", "Bật giúp máy khác"); checked: window.state.wake_others === true; onToggled: { window.ask({ cmd: "wake_others", on: checked }); checked = Qt.binding(() => window.state.wake_others === true) } }
                    }
                    Rule { visible: !!window.state.password }
                    Setting {
                        visible: !!window.state.password
                        Said { name: window.t("Change password", "Đổi mật khẩu"); more: window.t("A new one signs every device out.", "Đổi xong, mọi thiết bị phải nhập lại.") }
                        Act { objectName: "change"; enabled: window.step === "" && !window.state.pending; text: window.t("Change", "Đổi"); Accessible.name: window.t("Change password", "Đổi mật khẩu"); onClicked: window.step = "confirm" }
                    }
                    Rule { visible: (window.state.devices || []).length > 0 }
                    Setting {
                        visible: (window.state.devices || []).length > 0
                        Said { name: window.t("Copy link to new address", "Copy link địa chỉ mới"); more: window.t("For a device that no longer finds this computer. It still asks for the password.", "Cho thiết bị không còn tìm thấy máy này. Vẫn phải nhập mật khẩu.") }
                        Act { objectName: "address"; text: window.copied === "address" ? window.t("Copied", "Đã copy") : window.t("Copy", "Copy"); Accessible.name: window.t("Copy link to new address", "Copy link địa chỉ mới"); onClicked: window.ask({ cmd: "address" }) }
                    }
                    Rule { visible: window.state.log === true }
                    Setting {
                        visible: window.state.log === true
                        Said { name: window.t("Log", "Nhật ký"); more: window.t("Who was here, when and for how long. Kept on this computer for 90 days.", "Ai đã vào, lúc nào, bao lâu. Chỉ giữ ở máy này, 90 ngày.") }
                        Act { objectName: "log"; enabled: window.waitingFor === ""; text: window.t("See it", "Xem"); onClicked: window.ask({ cmd: "log" }) }
                    }
                    Rule {}
                    Setting {
                        objectName: "versionRow"
                        Said {
                            name: "PhoLink v" + window.appVersion
                            moreName: "updateStateText"
                            more: window.updateInfo.checking ? window.t("Checking for updates…", "Đang kiểm tra cập nhật…")
                                : window.updateInfo.available ? window.t("New version available: v" + window.updateInfo.version, "Có bản mới: v" + window.updateInfo.version)
                                : window.updateInfo.error !== "" ? window.t("Could not check for updates right now.", "Không kiểm tra được lúc này. Thử lại sau.")
                                : window.updateInfo.checked ? window.t("You are on the latest version.", "Bạn đang dùng bản mới nhất.")
                                : window.t("Checks GitHub Releases for new versions.", "Kiểm tra bản mới trên GitHub Releases.")
                        }
                        Act {
                            objectName: "checkUpdate"
                            enabled: !window.updateInfo.checking && !window.updateInfo.downloading && !window.updateInfo.installing
                            main: window.updateInfo.available === true
                            text: window.updateInfo.can_install ? window.t("Install", "Cài đặt")
                                : window.updateInfo.downloaded_dir ? window.t("Open", "Mở")
                                : window.updateInfo.available ? window.t("Download", "Tải về")
                                : window.t("Check", "Kiểm tra")
                            onClicked: {
                                if (window.updateInfo.can_install) { window.updateDismissed = ""; bridge.installUpdate() }
                                else if (window.updateInfo.downloaded_dir) window.openLocalDir(window.updateInfo.downloaded_dir);
                                else if (window.updateInfo.available && window.updateInfo.can_download) { window.updateDismissed = ""; bridge.downloadUpdate() }
                                else if (window.updateInfo.available) window.openRelease(window.updateInfo.url);
                                else bridge.checkUpdate();
                            }
                        }
                    }
                }
            }
        }
    }

    // Top left, for 15 seconds, over everything, without taking the keyboard.
    // It can be closed; the tray's icon goes on blinking (qt_app.cpp).
    Window {
        id: banner
        objectName: "banner"
        property int lasts: 15000
        property int frames: 0
        property bool counting: true
        property bool terminal: false      // one of its notices is of a terminal
        property bool came: false          // one of its notices is of more than waking another
        property bool acted: false         // one of its notices is of more than looking
        // (Not hidden with the window, which mostly is. Not as a binding: Qt puts
        // the window around it there afterwards.)
        Component.onCompleted: transientParent = null
        // (Over full screen programs too, where the platform has a way.)
        flags: (Qt.platform.pluginName.indexOf("wayland") === 0 ? Qt.Window : Qt.ToolTip) | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint | Qt.WindowDoesNotAcceptFocus
        title: "PhoLink"
        x: Screen.virtualX + 16
        y: Screen.virtualY + 16
        width: Math.min(440, Screen.width - 32)
        height: lines.implicitHeight + 34
        visible: false
        color: Theme.broth
        function say() { frames = 0; show(); raise(); hideTimer.restart(); left.restart() }
        // (The second one: the first may be of before.)
        onFrameSwapped: if (visible && counting && window.noticesDrawing.length > 0) { if (++frames >= 2) window.bannerDrawn() }
        onVisibleChanged: if (!visible) { bannerLines.clear(); terminal = false; acted = false; came = false }
        Timer { id: hideTimer; interval: banner.lasts; onTriggered: banner.hide() }
        Rectangle { width: 8; height: parent.height; color: Theme.chili }
        // What is left of its time.
        Rectangle {
            id: bar
            anchors { left: parent.left; bottom: parent.bottom }
            height: 4; color: Theme.chili
            NumberAnimation { id: left; target: bar; property: "width"; from: banner.width; to: 0; duration: banner.lasts }
        }
        ColumnLayout {
            id: lines
            x: 22; y: 14
            width: parent.width - 34
            spacing: 8
            RowLayout {
                Layout.fillWidth: true
                Label { objectName: "bannerTitle"; text: window.terminal ? window.t("PhoLink: a terminal is open on this computer", "PhoLink: đang có terminal mở trên máy này")
                    : banner.terminal ? window.t("PhoLink: a terminal was opened on this computer", "PhoLink: vừa có terminal mở trên máy này") : window.state.controlled_by ? (window.state.watched ? window.t("PhoLink: this computer's screen is being watched", "PhoLink: màn hình máy này đang bị xem") : window.t("PhoLink: this computer is being controlled", "PhoLink: máy này đang bị điều khiển")) : !banner.came ? window.t("PhoLink: another computer was woken from this one", "PhoLink: vừa có thiết bị nhờ máy này bật máy khác") : !banner.acted ? window.t("PhoLink: this computer's screen was watched", "PhoLink: màn hình máy này vừa bị xem") : window.t("PhoLink: this computer was controlled", "PhoLink: máy này vừa bị điều khiển"); color: Theme.ink; font.pixelSize: 15; font.weight: Font.Bold }
                Button {
                    objectName: "bannerClose"
                    implicitWidth: 30; implicitHeight: 28
                    onClicked: banner.hide()
                    background: Rectangle { radius: Theme.radius; color: parent.hovered ? Theme.brothDeep : "transparent" }
                    contentItem: Text { text: "\u2715"; color: Theme.ink; font.pixelSize: 15; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                }
            }
            Repeater {
                model: bannerLines
                Label { required property int index; required property string line; visible: index >= bannerLines.count - 4; text: line; color: Theme.ink; font.pixelSize: 14 }
            }
            Label { visible: bannerLines.count > 4; text: window.t("and " + (bannerLines.count - 4) + " more", "và " + (bannerLines.count - 4) + " lần nữa"); color: Theme.ink }
            RowLayout {
                Press { objectName: "bannerCut"; visible: !!window.state.controlled_by || window.terminal !== null; bad: true; text: window.t("Disconnect", "Ngắt")
                    // (Its connection may be lost: then only the terminal is left.)
                    onClicked: window.ask({ cmd: window.state.controlled_by ? "disconnect" : "terminal_close" }) }
                Label { visible: !window.state.controlled_by && window.terminal === null; text: window.t("It is over now.", "Hiện đã ngắt."); color: Theme.ink }
            }
        }
    }

    // What is on the terminal's screen: to be looked at only, and asked for
    // only while it is.
    Popup {
        id: screenView
        readonly property bool shown: opened && window.visible && window.visibility !== Window.Minimized
        parent: Overlay.overlay
        anchors.centerIn: parent
        width: parent ? parent.width - 24 : 0
        height: parent ? parent.height - 24 : 0
        modal: true
        focus: true
        padding: 12
        closePolicy: Popup.CloseOnEscape
        onClosed: { window.screenText = ""; window.screenProblem = ""; window.screenEmpty = false; lookedAt.end = true }
        background: Rectangle { color: Theme.surface; radius: Theme.radiusLg; border.width: 1; border.color: Theme.chili }
        Timer { interval: 1000; repeat: true; triggeredOnStart: true; running: screenView.shown; onTriggered: window.askScreen() }
        // (What has to be answered is not hidden behind it.)
        Connections { target: window; function onStateChanged() { if (window.state.pending) screenView.close() } }
        contentItem: ColumnLayout {
            spacing: 8
            Label { color: Theme.textStrong; font.weight: Font.DemiBold; wrapMode: Text.Wrap; text: "Terminal: " + window.terminalWho() }
            Rectangle {
                Layout.fillWidth: true
                Layout.fillHeight: true
                radius: Theme.radiusSm
                color: "#0c1613"
                border.width: 1
                border.color: Theme.borderStrong
                Flickable {
                    id: lookedAt
                    objectName: "screenScroll"
                    // It stays at the end, unless it was scrolled.
                    property bool end: true
                    anchors { fill: parent; margins: 8 }
                    clip: true
                    boundsBehavior: Flickable.StopAtBounds
                    contentWidth: screenLines.implicitWidth
                    contentHeight: screenLines.implicitHeight
                    onMovementEnded: end = contentY >= contentHeight - height - 4
                    onContentHeightChanged: if (end) contentY = Math.max(0, contentHeight - height); else returnToBounds()
                    onHeightChanged: if (end) contentY = Math.max(0, contentHeight - height)
                    onContentWidthChanged: contentX = Math.max(0, Math.min(contentX, contentWidth - width))
                    ScrollBar.vertical: ScrollBar { onPressedChanged: if (!pressed) lookedAt.end = lookedAt.contentY >= lookedAt.contentHeight - lookedAt.height - 4 }
                    ScrollBar.horizontal: ScrollBar {}
                    Text { id: screenLines; objectName: "screenText"; textFormat: Text.PlainText; wrapMode: Text.NoWrap; font.family: "monospace"; font.pixelSize: 12; color: "#f0e9dc"; text: window.screenText }
                }
                Label { objectName: "screenNothing"; visible: window.screenEmpty || window.screenProblem !== ""; anchors.centerIn: parent; width: parent.width - 24; horizontalAlignment: Text.AlignHCenter; color: "#dcebe5"; text: window.screenProblem !== "" ? window.screenProblem : window.t("No terminal is open now.", "Hiện không có terminal nào mở.") }
            }
            Label { visible: window.problem !== ""; color: Theme.dark ? "#ff8a7d" : "#b5372b"; text: window.problem }
            RowLayout {
                Layout.fillWidth: true
                spacing: 8
                Label { color: Theme.textMuted; text: window.minutesOpen() }
                Press { objectName: "screenCut"; bad: true; text: window.t("Close it", "Đóng terminal"); onClicked: window.ask({ cmd: "terminal_close" }) }
                Press { objectName: "screenBack"; text: window.t("Back", "Quay lại"); onClicked: screenView.close() }
            }
        }
    }

    Popup {
        id: logPopup
        parent: Overlay.overlay
        anchors.centerIn: parent
        width: parent ? Math.min(parent.width - 24, 620) : 0
        height: parent ? parent.height - 24 : 0
        modal: true
        focus: true
        padding: 16
        closePolicy: Popup.CloseOnEscape
        onClosed: window.logLines = []
        background: Rectangle { color: Theme.surface; radius: Theme.radiusLg; border.width: 1; border.color: Theme.borderStrong }
        Connections { target: window; function onStateChanged() { if (window.state.pending || window.state.log !== true) logPopup.close() } }
        contentItem: ColumnLayout {
            spacing: 10
            Title { Layout.topMargin: 0; text: window.t("Log", "Nhật ký") }
            Label { color: Theme.textMuted; font.pixelSize: 12; text: window.t("The newest first. It proves nothing: whoever controls this computer can change it.", "Mới nhất ở trên. Không phải bằng chứng: ai điều khiển được máy này thì sửa được nó.") }
            ListView {
                id: logList
                objectName: "logList"
                Layout.fillWidth: true
                Layout.fillHeight: true
                clip: true
                spacing: 10
                boundsBehavior: Flickable.StopAtBounds
                ScrollBar.vertical: ScrollBar {}
                model: window.logLines
                delegate: ColumnLayout {
                    required property var modelData
                    width: logList.width - 12
                    spacing: 1
                    Label { objectName: "logLine"; color: modelData.what === "wrong" || modelData.what === "stranger" ? (Theme.dark ? "#ff8a7d" : "#b5372b") : Theme.textStrong; text: window.date(modelData.at) + "  " + window.logWhat(modelData) }
                    Label { visible: text !== ""; color: Theme.textMuted; font.pixelSize: 12; text: window.logWho(modelData) }
                }
                Label { visible: logList.count === 0; anchors.centerIn: parent; width: parent.width; horizontalAlignment: Text.AlignHCenter; color: Theme.textMuted; text: window.t("Nothing yet.", "Chưa có gì.") }
            }
            Share { Layout.preferredWidth: -1; objectName: "logBack"; text: window.t("Back", "Quay lại"); onClicked: logPopup.close() }
        }
    }

    ApprovalDialog {
        id: dialog
        z: 10
        agentBridge: bridge
        hostWindow: window
    }
}
