import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.lunaris.approval 1.0

// lunaris-mini-helper (src/main.rs): what the person at this computer sees of
// Lunaris Mini. Where it is reached, which devices may connect, who is in
// control now (and Disconnect). It also asks before a second device takes
// over (ApprovalDialog.qml). The agent does everything; this only asks it.
ApplicationWindow {
    id: window
    width: 480
    height: 560
    minimumWidth: 380
    minimumHeight: 420
    visible: false
    title: "Lunaris Mini"
    color: Theme.bg
    flags: Qt.Window

    readonly property bool vi: Qt.locale().name.indexOf("vi") === 0
    function t(en, viet) { return vi ? viet : en }

    property var state: ({})
    property string wasControlledBy: ""
    property string step: ""           // "", "fingerprint", "code", "password"
    property var links: []
    property string copied: ""
    property string shown: ""          // the code or the new password
    property string problem: ""
    property var waitingFor: ""        // the request an answer is awaited for
    property bool firstLook: true
    readonly property bool admin: problem === "administrator"

    ApprovalBridge { id: bridge }

    function ask(request) {
        problem = "";
        waitingFor = request.cmd;
        bridge.control(JSON.stringify(request));
    }
    function parse(text) { try { return JSON.parse(text) } catch (e) { return null } }
    function bringUp() { show(); raise(); requestActivate() }

    Timer {
        interval: 500
        running: true
        repeat: true
        triggeredOnStart: true
        onTriggered: {
            if (bridge.showWanted()) window.bringUp();
            var s = window.parse(bridge.status());
            if (s) {
                window.state = s;
                var who = s.controlled_by || "";
                if (who !== "" && who !== window.wasControlledBy)
                    bridge.notify(window.t("This computer is being controlled", "Máy này đang được điều khiển"), who, 6000);
                window.wasControlledBy = who;
                // The first time there is something to do: add a device.
                if (window.firstLook && s.devices && s.devices.length === 0) window.bringUp();
                if (s.devices) window.firstLook = false;
                if ((window.step === "code" || window.step === "link") && !s.open && !s.pending) { window.step = ""; window.shown = ""; window.links = [] }
                if (s.pending && !window.visible) window.bringUp();
            }
            var r = window.parse(bridge.takeReply());
            if (r) {
                var asked = window.waitingFor;
                window.waitingFor = "";
                if (r.error) window.problem = r.error.indexOf("that is not this computer's certificate") === 0 && window.vi
                    ? "Vân tay không khớp. Nếu không gõ nhầm thì có thể có người chen giữa: đừng bấm qua cảnh báo ở máy kia." : r.error;
                else if (asked === "answer") { window.step = ""; window.shown = ""; window.links = [] }
                else if (asked === "pair") { window.step = "code"; window.shown = r.code; typed.text = "" }
                else if (asked === "link") { lanProof.text = ""; window.step = "link"; window.links = r.links; window.copied = "" }
                else if (asked === "new_password") { window.step = "password"; window.shown = r.password }
            }
        }
    }

    onClosing: (close) => {
        close.accepted = false;
        step = ""; shown = ""; problem = ""; links = [];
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
        implicitHeight: 34
        leftPadding: 14; rightPadding: 14
        background: Rectangle {
            radius: Theme.radius
            color: press.bad ? Theme.danger : press.main ? (press.hovered ? Theme.accentHover : Theme.accent) : (press.hovered ? Theme.surface3 : Theme.surface2)
            border.width: press.main || press.bad ? 0 : 1
            border.color: Theme.borderStrong
            opacity: press.enabled ? 1 : 0.5
        }
        contentItem: Text { text: press.text; color: press.main || press.bad ? "#ffffff" : Theme.textStrong; font.pixelSize: 13; font.weight: Font.DemiBold; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
    }

    ScrollView {
        anchors.fill: parent
        anchors.margins: 20
        contentWidth: availableWidth
        ColumnLayout {
            width: parent.width
            spacing: 8

            Rectangle {
                visible: !!window.state.controlled_by
                Layout.fillWidth: true
                implicitHeight: cut.implicitHeight + 20
                radius: Theme.radius
                color: Theme.accentA(0.15)
                RowLayout {
                    id: cut
                    anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; margins: 10 }
                    Label { text: window.t("Controlled now by: ", "Đang bị điều khiển bởi: ") + (window.state.controlled_by || "") }
                    Press { text: window.t("Disconnect", "Ngắt"); bad: true; onClicked: window.ask({ cmd: "disconnect" }) }
                }
            }

            Title { text: window.t("Open in a browser on the same network", "Mở trên trình duyệt cùng mạng LAN/VPN") }
            Repeater {
                model: window.state.addresses || []
                TextEdit { required property string modelData; text: modelData; readOnly: true; selectByMouse: true; color: Theme.accentFg; font.pixelSize: 15; Layout.fillWidth: true }
            }

            Title { visible: !!window.state.devices; text: window.t("Devices", "Thiết bị được phép") }
            Label { visible: !!window.state.devices && window.state.devices.length === 0; color: Theme.textMuted; text: window.t("None yet: nobody can connect.", "Chưa có: chưa ai kết nối được.") }
            Repeater {
                model: window.state.devices || []
                RowLayout {
                    id: device
                    required property var modelData
                    property bool sure: false
                    Layout.fillWidth: true
                    Label { text: device.modelData.name }
                    Press {
                        text: device.sure ? window.t("Really remove?", "Xóa thật?") : window.t("Remove", "Xóa")
                        bad: device.sure
                        onClicked: { if (device.sure) window.ask({ cmd: "revoke", id: device.modelData.id }); device.sure = !device.sure }
                    }
                }
            }

            RowLayout {
                visible: window.step === "" && !window.state.pending
                Layout.topMargin: 8
                Press {
                    main: true
                    text: window.t("Add a device", "Thêm thiết bị")
                    onClicked: { window.problem = ""; if (!window.state.password) window.ask({ cmd: "new_password" }); else window.ask({ cmd: "link" }) }
                }
                Press { text: window.t("New password", "Đổi mật khẩu"); onClicked: window.step = "confirm" }
            }

            ColumnLayout {
                visible: window.step === "confirm"
                Layout.fillWidth: true
                Label { text: window.t("A new password signs every device out. Go on?", "Đổi mật khẩu sẽ đăng xuất mọi thiết bị. Tiếp tục?") }
                RowLayout {
                    Press { main: true; text: window.t("New password", "Đổi"); onClicked: { window.step = ""; window.ask({ cmd: "new_password" }) } }
                    Press { text: window.t("Cancel", "Thôi"); onClicked: window.step = "" }
                }
            }

            ColumnLayout {
                visible: window.step === "password"
                Layout.fillWidth: true
                Label { text: window.t("The password. Write it down: it is not shown again.", "Mật khẩu. Ghi lại, sẽ không hiện lần nữa.") }
                TextEdit { text: window.step === "password" ? window.shown : ""; readOnly: true; selectByMouse: true; color: Theme.textStrong; font.pixelSize: 22; font.family: "monospace" }
                Press { main: true; text: window.t("I wrote it down", "Đã ghi"); onClicked: { window.shown = ""; window.step = ""; if ((window.state.devices || []).length === 0) window.ask({ cmd: "link" }) } }
            }

            ColumnLayout {
                visible: window.step === "link" && !window.state.pending
                Layout.fillWidth: true
                readonly property bool someWait: window.links.some(l => !l.ready)
                Label { text: window.t("Copy the link, send it to yourself, open it in the other computer's browser. Ten minutes, for one use; send it to nobody else.",
                                       "Copy link, gửi cho chính mình, mở bằng trình duyệt máy kia. Link sống 10 phút, dùng một lần, đừng gửi cho người khác.") }
                Repeater {
                    model: window.links
                    RowLayout {
                        id: one
                        required property var modelData
                        Layout.fillWidth: true
                        Label { text: one.modelData.address; font.pixelSize: 15 }
                        Press {
                            main: one.modelData.ready
                            text: window.copied === one.modelData.address ? window.t("Copied", "Đã copy")
                                : one.modelData.ready ? window.t("Copy link", "Copy link") : window.t("Copy address", "Copy địa chỉ")
                            onClicked: { clipText.text = one.modelData.link; clipText.selectAll(); clipText.copy(); clipText.text = ""; window.copied = one.modelData.address }
                        }
                    }
                }
                Label {
                    visible: parent.someWait
                    color: Theme.textMuted
                    text: window.t("Tailscale, both computers yours: the 100.x link, at once. On a LAN, once: open the address there, show the certificate from the browser's warning (not from what a page says), copy its SHA-256 and paste it here. Then there is a link. If the browser warns again after that, stop.",
                                   "Hai máy cùng tài khoản Tailscale: dùng link 100.x ngay. Qua LAN: mở địa chỉ ở máy kia, xem chứng chỉ từ cảnh báo của trình duyệt (không lấy từ nội dung trang), copy dòng SHA-256 rồi dán vào đây để có link. Sau đó nếu trình duyệt cảnh báo lần nữa thì dừng lại.")
                }
                RowLayout {
                    visible: parent.someWait
                    Layout.fillWidth: true
                    TextField { id: lanProof; Layout.fillWidth: true; font.family: "monospace"; placeholderText: "SHA-256: AB:12:CD:…"; onAccepted: lanGo.clicked() }
                    Press { id: lanGo; main: true; enabled: lanProof.text.replace(/[\s:]/g, "").length >= 16; text: window.t("Get the link", "Lấy link"); onClicked: window.ask({ cmd: "link", fingerprint: lanProof.text }) }
                }
                TextEdit { id: clipText; visible: false }
                RowLayout {
                    Press { text: window.t("Type a code instead", "Gõ mã thay vì link"); onClicked: { window.links = []; window.ask({ cmd: "close_pairing" }); window.step = "fingerprint" } }
                    Press { text: window.t("Cancel", "Thôi"); onClicked: { window.step = ""; window.links = []; window.ask({ cmd: "close_pairing" }) } }
                }
            }

            ColumnLayout {
                visible: window.step === "fingerprint" && !window.state.pending
                Layout.fillWidth: true
                Label { text: window.t("1. Open the address above in the other computer's browser. It warns about the certificate.\n2. Before going on, show the certificate there and type the first 16 characters of its SHA-256 fingerprint here. It proves nobody sits in between.",
                                       "1. Mở địa chỉ ở trên bằng trình duyệt máy kia. Trình duyệt sẽ cảnh báo chứng chỉ.\n2. Trước khi bấm qua, xem chứng chỉ ở đó rồi gõ 16 ký tự đầu của vân tay SHA-256 vào đây. Bước này chứng minh không có ai chen giữa.") }
                TextField { id: typed; Layout.fillWidth: true; font.family: "monospace"; placeholderText: "AB:12:CD:…"; onAccepted: next.clicked() }
                RowLayout {
                    Press { id: next; main: true; enabled: window.waitingFor === ""; text: window.t("Get the code", "Lấy mã"); onClicked: window.ask({ cmd: "pair", fingerprint: typed.text }) }
                    Press { text: window.t("Cancel", "Thôi"); onClicked: { window.step = ""; window.problem = "" } }
                }
            }

            ColumnLayout {
                visible: window.step === "code" && !window.state.pending
                Layout.fillWidth: true
                Label { text: window.t("Type this code and the password in the browser (two minutes):", "Gõ mã này và mật khẩu vào trình duyệt (trong 2 phút):") }
                Text { text: window.step === "code" ? window.shown : ""; color: Theme.textStrong; font.pixelSize: 30; font.family: "monospace"; font.weight: Font.Bold }
                Press { text: window.t("Cancel", "Thôi"); onClicked: { window.step = ""; window.shown = ""; window.ask({ cmd: "close_pairing" }) } }
            }

            ColumnLayout {
                visible: !!window.state.pending
                Layout.fillWidth: true
                readonly property var p: window.state.pending || ({})
                Label { text: (parent.p.name || "") + "  (" + (parent.p.address || "") + ") " + window.t("wants to be added. The browser must show the same number:", "muốn được thêm. Trình duyệt phải hiện đúng số này:") }
                Text { text: parent.p.check || ""; color: Theme.textStrong; font.pixelSize: 30; font.family: "monospace"; font.weight: Font.Bold }
                RowLayout {
                    Press {
                        main: true
                        text: window.t("The same: allow", "Đúng số: Cho phép")
                        onClicked: window.ask({ cmd: "answer", check: window.state.pending.check, accept: true })
                    }
                    Press { text: window.t("Refuse", "Từ chối"); onClicked: window.ask({ cmd: "answer", check: window.state.pending.check, accept: false }) }
                }
            }

            Label {
                visible: window.problem !== ""
                color: Theme.danger
                text: window.admin
                    ? window.t("On this computer an administrator does that: open PowerShell as administrator and run\n    lunaris-mini pair --system\n(also: devices, revoke, password)",
                               "Trên máy này việc đó cần quyền quản trị: mở PowerShell bằng quyền Administrator rồi chạy\n    lunaris-mini pair --system\n(tương tự: devices, revoke, password)")
                    : window.problem
            }
        }
    }

    ApprovalDialog {
        id: dialog
        agentBridge: bridge
        hostWindow: window
    }
}
