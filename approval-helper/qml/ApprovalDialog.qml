import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

// Someone connected without the password: let them in? (the agent running
// as a daemon asks over its channel, see approval-helper/src/pending.rs and
// agent approval.rs). The window comes up with
// Accept/Decline, declined by the agent when nobody answers in time.
Popup {
    id: dialog
    // The ApprovalBridge (also the tray's notification, when the window
    // cannot be raised over other windows) and the window to bring up.
    required property var agentBridge
    required property var hostWindow

    property var question: null
    property int secondsLeft: 30

    parent: Overlay.overlay
    anchors.centerIn: parent
    width: Math.min(440, (parent ? parent.width : 440) - 32)
    modal: true
    focus: true
    closePolicy: Popup.NoAutoClose
    padding: 20

    // Vietnamese when the system is.
    readonly property bool vi: Qt.locale().name.indexOf("vi") === 0
    readonly property var viText: ({
        "Someone wants to send you a file": "Có người muốn gửi file cho bạn",
        "Someone wants to control this computer": "Có người muốn điều khiển máy này",
        "It is put into Downloads/PhoLink and is not opened. They cannot see your files. Only accept a file you expect.": "File được cất vào Downloads/PhoLink và không được mở. Họ không xem được file của bạn. Chỉ nhận file bạn đang chờ.",
        "They will see your screen and can use the keyboard and mouse. Only accept people you know.": "Họ sẽ thấy màn hình và dùng được bàn phím, chuột của bạn. Chỉ chấp nhận người bạn biết.",
        "Someone wants to open a terminal": "Có người muốn mở terminal",
        "They want to open a terminal: run any command as you on this computer. Only accept when you expect it.": "Họ muốn mở terminal: chạy mọi lệnh trên máy này với quyền của bạn. Chỉ chấp nhận khi bạn biết trước việc này.",
        "Declined automatically in %1 s": "Tự động từ chối sau %1 giây",
        "Decline": "Từ chối",
        "Accept": "Chấp nhận"
    })
    function t(text) {
        if (vi && viText[text] !== undefined) return viText[text];
        return text;
    }

    readonly property bool files: question !== null && question.kind === "files"
    readonly property bool terminal: question !== null && question.kind === "terminal"
    readonly property string heading: terminal ? t("Someone wants to open a terminal")
        : files ? t("Someone wants to send you a file") : t("Someone wants to control this computer")

    /// What must not be accepted by a key, or before it could be read.
    readonly property bool careful: terminal || files

    // A terminal, or a file, is accepted with the mouse only, and only after the question
    // could be read: 1.5 s after it was drawn (the second frame: the first may
    // be of before). Anew for each question, and when the window was hidden.
    readonly property bool onScreen: opened && question !== null && hostWindow.visible && hostWindow.visibility !== Window.Minimized
    property bool counting: true
    property int frames: 0
    property bool read: false
    readonly property bool mayAccept: question !== null && (!careful || read)
    function unread() { frames = 0; read = false; reading.stop() }
    onOnScreenChanged: unread()
    onQuestionChanged: { unread(); if (opened) decline.forceActiveFocus() }
    onOpened: decline.forceActiveFocus()
    Connections {
        target: dialog.hostWindow
        enabled: dialog.onScreen && dialog.careful && dialog.counting && dialog.frames < 2
        function onFrameSwapped() { if (++dialog.frames === 2) reading.start(); }
    }
    Timer { id: reading; interval: 1500; onTriggered: dialog.read = dialog.onScreen }

    function answer(accept) {
        if (accept && !mayAccept) return;
        if (question) agentBridge.answerApproval(question.id, accept);
        question = null;
        close();
    }

    // The questions waiting (oldest first): show the first one.
    Timer {
        interval: 600
        running: true
        repeat: true
        onTriggered: {
            var list = [];
            try { list = JSON.parse(dialog.agentBridge.approvals()); } catch (e) { list = []; }
            if (list.length === 0) {
                if (dialog.opened) dialog.close();
                dialog.question = null;
                return;
            }
            var q = list[0];
            if (!dialog.question || dialog.question.id !== q.id) {
                dialog.question = q;
                dialog.secondsLeft = q.timeout_s || 30;
                var w = dialog.hostWindow;
                if (!w.visible) w.show();
                if (w.visibility === Window.Minimized) w.showNormal();
                w.raise();
                w.requestActivate();
                w.alert(0);
                dialog.agentBridge.notify(dialog.heading, q.requester, (q.timeout_s || 30) * 1000);
                dialog.open();
            }
        }
    }

    Timer {
        interval: 1000
        repeat: true
        running: dialog.opened
        onTriggered: if (dialog.secondsLeft > 0) dialog.secondsLeft--
    }

    background: Rectangle {
        color: Theme.surface
        radius: Theme.radiusLg
        border.width: 1
        border.color: Theme.borderStrong
    }

    contentItem: ColumnLayout {
        spacing: 12
        RowLayout {
            spacing: 12
            Rectangle {
                Layout.preferredWidth: 40; Layout.preferredHeight: 40; radius: 4
                color: Theme.accentA(0.15)
                Image { anchors.centerIn: parent; source: "qrc:/icons/icon.png"; width: 22; height: 22; fillMode: Image.PreserveAspectFit; smooth: true }
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 2
                Text {
                    Layout.fillWidth: true
                    objectName: "approvalTitle"
                    text: dialog.heading
                    color: Theme.textStrong
                    font.pixelSize: 16
                    font.weight: Font.DemiBold
                    wrapMode: Text.WordWrap
                }
                Text {
                    Layout.fillWidth: true
                    // (Who asks is what the other side says of itself.)
                    textFormat: Text.PlainText
                    text: dialog.question ? dialog.question.requester : ""
                    color: Theme.text
                    font.pixelSize: 13
                    objectName: "approvalWho"
                    maximumLineCount: dialog.files ? 8 : 1
                    wrapMode: dialog.files ? Text.WrapAnywhere : Text.NoWrap
                    elide: Text.ElideRight
                }
            }
        }
        Text {
            Layout.fillWidth: true
            objectName: "approvalWarning"
            text: dialog.terminal
                ? dialog.t("They want to open a terminal: run any command as you on this computer. Only accept when you expect it.")
                : dialog.files
                ? dialog.t("It is put into Downloads/PhoLink and is not opened. They cannot see your files. Only accept a file you expect.")
                : dialog.t("They will see your screen and can use the keyboard and mouse. Only accept people you know.")
            color: dialog.terminal ? Theme.textStrong : Theme.textMuted
            font.pixelSize: dialog.terminal ? 13 : 12
            wrapMode: Text.WordWrap
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: 8
            Text {
                Layout.fillWidth: true
                text: dialog.t("Declined automatically in %1 s").arg(dialog.secondsLeft)
                color: Theme.textMuted
                font.pixelSize: 11
                wrapMode: Text.WordWrap
            }
            Rectangle {
                id: decline
                objectName: "approvalDecline"
                // A terminal's question: keys reach this one only, and decline.
                activeFocusOnTab: false
                Keys.onPressed: (e) => {
                    if (!dialog.careful) return;
                    e.accepted = true;
                    if (!e.isAutoRepeat && [Qt.Key_Return, Qt.Key_Enter, Qt.Key_Space, Qt.Key_Escape].indexOf(e.key) >= 0) dialog.answer(false);
                }
                implicitHeight: 34
                implicitWidth: declineLabel.implicitWidth + 28
                radius: Theme.radius
                color: declineMa.containsMouse ? Theme.surface2 : Theme.surface
                border.width: dialog.careful && activeFocus ? 2 : 1
                border.color: dialog.careful && activeFocus ? Theme.accentFg : Theme.borderStrong
                Text { id: declineLabel; anchors.centerIn: parent; text: dialog.t("Decline"); color: Theme.textStrong; font.pixelSize: 13; font.weight: Font.DemiBold }
                MouseArea { id: declineMa; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; onClicked: dialog.answer(false) }
            }
            Rectangle {
                objectName: "approvalAccept"
                implicitHeight: 34
                implicitWidth: acceptLabel.implicitWidth + 28
                radius: Theme.radius
                enabled: dialog.mayAccept
                opacity: enabled ? 1 : 0.5
                color: acceptMa.containsMouse ? Theme.brothDeep : Theme.broth
                Text { id: acceptLabel; anchors.centerIn: parent; text: dialog.t("Accept"); color: Theme.ink; font.pixelSize: 13; font.weight: Font.DemiBold }
                MouseArea { id: acceptMa; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; onClicked: dialog.answer(true) }
            }
        }
    }
}
