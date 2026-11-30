import QtQuick
import QtTest
import "../qml"

// The window with an agent that is made up (com/lunaris/approval). Run:
//   approval-helper/tests/run.sh
TestCase {
    id: test
    name: "Window"
    when: windowShown

    Component { id: made; Main {} }
    property var window
    property var bridge

    function find(item, name) {
        if (!item) return null;
        if (item.objectName === name) return item;
        for (var i = 0; i < (item.children || []).length; i++) { var f = find(item.children[i], name); if (f) return f }
        return null;
    }
    function button(name) { return find(window.contentItem, name) }
    function ready(more) { bridge.state = JSON.stringify(Object.assign({ password: true, controlled_by: null, addresses: ["https://192.168.1.5:6868"], devices: [], pending: null, open: false, clipboard: false }, more || {})) }
    function last() { return bridge.asked[bridge.asked.length - 1] }

    function init() {
        window = made.createObject(test);
        verify(window);
        bridge = window.agent;
        ready();
        window.show();
        tryVerify(() => window.answered);
        bridge.asked = [];
    }
    function cleanup() { window.destroy(); window = null }

    function test_anAgentThatIsGone() {
        button("invite").clicked();
        compare(window.waitingFor, "invite");
        verify(!button("invite").enabled);
        bridge.state = "";
        tryVerify(() => !window.answered);
        compare(window.waitingFor, "");
        verify(!button("invite").visible);
        // Back again: the button works.
        ready();
        tryVerify(() => button("invite").visible && button("invite").enabled);
    }

    function test_anAnswerIsTakenForItsOwnRequestOnly() {
        button("invite").clicked();
        // Asked meanwhile by the tray.
        bridge.answer("disconnect", { ok: true });
        wait(1100);
        compare(window.step, "");
        compare(window.waitingFor, "invite");
        bridge.answer("invite", { link: "https://voidthrum.github.io/pholink/#x" });
        tryCompare(window, "step", "invite");
        compare(window.link, "https://voidthrum.github.io/pholink/#x");
        compare(window.copied, "link");
    }

    function test_cancelThenInviteAgain() {
        button("invite").clicked();
        ready({ open: true });
        bridge.answer("invite", { link: "#first" });
        tryCompare(window, "step", "invite");
        button("cancel").clicked();
        button("invite").clicked();
        bridge.answer("close_pairing", { ok: true });
        wait(1100);
        compare(window.step, "");
        bridge.answer("invite", { link: "#second" });
        tryCompare(window, "link", "#second");
    }

    function test_aPasswordIsMadeFirst() {
        ready({ password: false });
        tryVerify(() => !window.state.password);
        button("invite").clicked();
        compare(last().cmd, "new_password");
        bridge.answer("new_password", { password: "abcd-efgh-jkmn" });
        tryVerify(() => last().cmd === "invite");
        compare(window.secret, "abcd-efgh-jkmn");
    }

    function test_whatWentWrongIsSaid() {
        button("invite").clicked();
        bridge.answer("invite", { error: "too many paired devices: revoke one first" });
        tryVerify(() => window.problem !== "");
        compare(window.step, "");
        tryVerify(() => button("invite").enabled);
    }

    function test_theLinkToANewAddress() {
        verify(!button("address").visible);
        ready({ devices: [{ id: "1", name: "Chrome", last_used: 0 }] });
        tryVerify(() => button("address").visible);
        button("address").clicked();
        compare(last().cmd, "address");
        bridge.answer("address", { link: "#where" });
        tryCompare(window, "copied", "address");
        compare(window.step, "");
    }

    function test_theDevices() {
        ready({ controlled_by: "Chrome (Android)", controlled_from: "100.64.0.9", devices: [
            { id: "16e0a72ae54f91ae", name: "Chrome (Android)", address: "100.64.0.9", added: 1796000000, last_used: 1796000100, connected: true, control: true },
            { id: "c51abced0b358c6a", name: "Chrome (Linux)", address: "", added: 1796000000, last_used: 1796000100, connected: false, control: false }] });
        tryVerify(() => button("deviceAddress") !== null);
        compare(button("deviceAddress").text, "IP: 100.64.0.9");
        compare(button("deviceNow").text, window.t("Controlling now", "Đang điều khiển"));
        compare(window.controlling(), "Chrome (Android), IP 100.64.0.9");
        const other = window.state.devices[1];
        verify(window.whenSeen(other).indexOf(window.date(1796000100)) > 0);
        verify(window.date(1796000100).length === 16);
        // (A service does not tell the screen's user who there is.)
        ready({ controlled_by: "x", devices: undefined });
        tryVerify(() => window.controlling() === "x");
    }

    function test_nobodyIsControlledWithoutKnowing() {
        const one = { seq: 1, name: "Chrome (Android)", address: "100.64.0.9", minutes: 0, age: 0 };
        const two = { seq: 2, name: "Chrome (Linux)", address: "10.0.0.7", minutes: 15, age: 0, more: 3 };
        const told = () => bridge.asked.filter(a => a.cmd === "notices_shown");
        // Not drawn: not said to be shown.
        window.alert.counting = false;
        ready({ notices: [one], notices_of: "r1" });
        wait(1200);
        compare(told().length, 0);
        window.alert.counting = true; window.alert.say();
        tryVerify(() => told().length === 1);
        compare(JSON.stringify(last()), JSON.stringify({ cmd: "notices_shown", run: "r1", seqs: [1] }));
        // Nothing of it goes through the desktop's notifications.
        compare(bridge.notified, "");
        ready({ notices: [one, two], notices_of: "r1" });
        tryVerify(() => last().seqs.join() === "1,2");
        // Shown once, and told once while the answer is awaited.
        window.alert.hide(); bridge.asked = [];
        wait(1200); verify(!window.alert.visible); compare(told().length, 0);
        // The agent did not take it: told again, not shown again.
        bridge.answer("notices_shown", { error: "not running" });
        tryVerify(() => told().length === 1);
        verify(!window.alert.visible); compare(window.problem, "");
        const text = window.noticeText(two);
        verify(text.indexOf("10.0.0.7, ") > 0 && text.indexOf("3") > 0 && text.indexOf("15") > 0);
        verify(window.noticeWho(one).indexOf("(") === window.noticeWho(one).lastIndexOf("("));
        verify(window.noticeWho({ name: "x", address: "y", age: 720, more: 0 }).indexOf("(12 ") > 0);
        // The agent started again: its numbers begin anew.
        ready({ notices: [one], notices_of: "r2" });
        tryVerify(() => window.alert.visible);
        tryVerify(() => last().run === "r2");
        compare(bridge.notified, "");
    }

    function test_anUpgrade() {
        // Not in the middle of something.
        window.step = "confirm"; bridge.isReplaced = true;
        wait(1200); compare(bridge.startedAgain.length, 0);
        window.step = "";
        tryVerify(() => bridge.startedAgain.length === 1);
        compare(bridge.startedAgain[0], true);
        // Nor while the warning is there, or a password to be written down.
        window.hide();
        window.secret = "made"; bridge.isReplaced = true;
        wait(1200); compare(bridge.startedAgain.length, 1);
        window.secret = ""; window.alert.say();
        wait(1200); compare(bridge.startedAgain.length, 1);
        window.alert.hide();
        tryVerify(() => bridge.startedAgain.length === 2);
        compare(bridge.startedAgain[1], false);
    }

    function test_theBanner() {
        const one = { seq: 1, name: "Chrome (Android)", address: "100.64.0.9", minutes: 0, age: 0 };
        verify(!window.alert.visible);
        // Also while the window itself is hidden.
        window.hide();
        ready({ controlled_by: "Chrome (Android)", notices: [one], notices_of: "r1" });
        tryVerify(() => window.alert.visible && !window.visible);
        compare(window.alert.lasts, 15000);
        // (A child of the window would be hidden with it.)
        compare(window.alert.transientParent, null);
        const b = name => find(window.alert.contentItem, name);
        tryVerify(() => b("bannerCut").visible);
        b("bannerCut").clicked();
        compare(last().cmd, "disconnect");
        const during = b("bannerTitle").text;
        ready({ notices: [one], notices_of: "r1" });
        tryVerify(() => b("bannerTitle").text !== during && !b("bannerCut").visible);
        // It can be closed, and is there again at the next notice.
        b("bannerClose").clicked();
        verify(!window.alert.visible);
        wait(1200); verify(!window.alert.visible);
        ready({ notices: [one, { seq: 2, name: "x", address: "y", minutes: 15, age: 0 }], notices_of: "r1" });
        tryVerify(() => window.alert.visible);
        // And goes by itself.
        window.alert.lasts = 300; window.alert.say();
        tryVerify(() => !window.alert.visible, 2000);
    }

    function test_whereItIsReached() {
        ready({ addresses: ["https://[fd00::5]:6868", "https://192.168.1.5:6868", "https://100.64.0.2:6868"] });
        tryVerify(() => window.here().length === 3);
        compare(window.here().join(" "), "192.168.1.5 100.64.0.2 fd00::5");
        ready({ addresses: [] });
        tryVerify(() => window.here().length === 0);
        verify(window.header !== null);
    }

    function test_theChat() {
        verify(!button("chatText") || !button("chatText").visible);
        ready({ controlled_by: "Chrome (Android)", chat: 1, chat_with: 7 });
        tryVerify(() => last() && last().cmd === "chat_lines" && last().after === 0);
        bridge.answer("chat_lines", { lines: [{ seq: 1, here: false, from: "Chrome (Android)", text: "<b>hi</b>" }] });
        tryCompare(window, "chatCount", 1);
        compare(window.chatSeen, 1);
        verify(bridge.notified.indexOf("Chrome (Android)") >= 0 && bridge.notified.indexOf("<b>") < 0);
        tryVerify(() => button("chatText").visible);
        button("chatText").text = "hello";
        button("chatSend").clicked();
        compare(last().cmd, "chat"); compare(last().text, "hello"); compare(last().to, 7);
        // Another device has control by then: not sent to it, and not lost.
        ready({ controlled_by: "Edge", chat: 1, chat_with: 8 });
        tryVerify(() => window.state.chat_with === 8);
        button("chatSend").clicked();
        compare(last().to, 7);
        bridge.answer("chat", { error: "not connected any more" });
        tryVerify(() => window.problem !== "");
        compare(button("chatText").text, "hello");
        button("chatSend").clicked();
        compare(last().to, 8);
        bridge.answer("chat", { ok: true });
        tryCompare(button("chatText"), "text", "");
        // As wide as a number gets.
        ready({ controlled_by: "x", chat: 1, chat_with: 2147483647 });
        tryVerify(() => window.state.chat_with === 2147483647);
        button("chatText").text = "wide"; button("chatSend").clicked();
        compare(last().to, 2147483647);
        // The agent went away and came back: its lines are asked for anew.
        bridge.state = "";
        tryCompare(window, "chatCount", 0);
        ready({ controlled_by: "x", chat: 5, chat_with: 9 });
        tryVerify(() => last().cmd === "chat_lines" && last().after === 0);
        bridge.answer("chat_lines", { lines: [{ seq: 5, here: false, from: "x", text: "new" }] });
        tryCompare(window, "chatCount", 1);
        // The agent started again: its numbers begin anew.
        ready({ controlled_by: "x", chat: 0 });
        tryCompare(window, "chatCount", 0);
    }

    function test_closingTheWindowEndsTheInvitation() {
        button("invite").clicked();
        ready({ open: true });
        bridge.answer("invite", { link: "#x" });
        tryCompare(window, "step", "invite");
        window.close();
        compare(last().cmd, "close_pairing");
        compare(window.secret, "");
    }
}
