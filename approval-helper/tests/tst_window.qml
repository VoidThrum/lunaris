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
        window.warning.counting = false;
        ready({ notices: [one], notices_of: "r1" });
        wait(1200);
        compare(told().length, 0);
        window.warning.counting = true; window.warning.say();
        tryVerify(() => told().length === 1);
        compare(JSON.stringify(last()), JSON.stringify({ cmd: "notices_shown", run: "r1", seqs: [1] }));
        // Nothing of it goes through the desktop's notifications.
        compare(bridge.notified, "");
        ready({ notices: [one, two], notices_of: "r1" });
        tryVerify(() => last().seqs.join() === "1,2");
        // Shown once, and told once while the answer is awaited.
        window.warning.hide(); bridge.asked = [];
        wait(1200); verify(!window.warning.visible); compare(told().length, 0);
        // The agent did not take it: told again, not shown again.
        bridge.answer("notices_shown", { error: "not running" });
        tryVerify(() => told().length === 1);
        verify(!window.warning.visible); compare(window.problem, "");
        const text = window.noticeText(two);
        verify(text.indexOf("10.0.0.7, ") > 0 && text.indexOf("3") > 0 && text.indexOf("15") > 0);
        verify(window.noticeWho(one).indexOf("(") === window.noticeWho(one).lastIndexOf("("));
        verify(window.noticeWho({ name: "x", address: "y", age: 720, more: 0 }).indexOf("(12 ") > 0);
        // The agent started again: its numbers begin anew.
        ready({ notices: [one], notices_of: "r2" });
        tryVerify(() => window.warning.visible);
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
        window.secret = ""; window.warning.say();
        wait(1200); compare(bridge.startedAgain.length, 1);
        window.warning.hide();
        tryVerify(() => bridge.startedAgain.length === 2);
        compare(bridge.startedAgain[1], false);
    }

    function test_theBanner() {
        const one = { seq: 1, name: "Chrome (Android)", address: "100.64.0.9", minutes: 0, age: 0 };
        verify(!window.warning.visible);
        // Also while the window itself is hidden.
        window.hide();
        ready({ controlled_by: "Chrome (Android)", notices: [one], notices_of: "r1" });
        tryVerify(() => window.warning.visible && !window.visible);
        compare(window.warning.lasts, 15000);
        // (A child of the window would be hidden with it.)
        compare(window.warning.transientParent, null);
        const b = name => find(window.warning.contentItem, name);
        tryVerify(() => b("bannerCut").visible);
        b("bannerCut").clicked();
        compare(last().cmd, "disconnect");
        const during = b("bannerTitle").text;
        ready({ notices: [one], notices_of: "r1" });
        tryVerify(() => b("bannerTitle").text !== during && !b("bannerCut").visible);
        // It can be closed, and is there again at the next notice.
        b("bannerClose").clicked();
        verify(!window.warning.visible);
        wait(1200); verify(!window.warning.visible);
        ready({ notices: [one, { seq: 2, name: "x", address: "y", minutes: 15, age: 0 }], notices_of: "r1" });
        tryVerify(() => window.warning.visible);
        // And goes by itself.
        window.warning.lasts = 300; window.warning.say();
        tryVerify(() => !window.warning.visible, 2000);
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

    // ---- Terminals ----

    readonly property var phone: ({ id: "16e0a72ae54f91ae", name: "Chrome (Android)", address: "100.64.0.9", added: 1796000000, last_used: 1796000100, connected: false, control: false, terminal: "off" })
    readonly property var laptop: Object.assign({}, phone, { id: "c51abced0b358c6a", name: "Edge (Windows)", terminal: "always" })
    readonly property var shell: ({ name: "Chrome (Android)", address: "100.64.0.9", attached: true, minutes: 3 })
    function withShell(more) { ready(Object.assign({ terminal_supported: true, devices: [phone, laptop], terminal: shell }, more || {})) }
    function asks(cmd) { return bridge.asked.filter(a => a.cmd === cmd) }
    function rows(item, out) {
        if (item.objectName === "terminalChoice") out.push(item);
        for (var i = 0; i < (item.children || []).length; i++) rows(item.children[i], out);
        return out;
    }
    function row(n) { return rows(window.contentItem, [])[n] }
    function inRow(n, name) { return find(row(n), name) }
    function seen(name) { return find(window.terminalView.contentItem, name) }

    function test_theTerminalChoiceFollowsTheAgent() {
        ready({ terminal_supported: true, devices: [phone, laptop], terminal: null });
        window.expandedDevices = ({ [phone.id]: true, [laptop.id]: true });
        tryVerify(() => row(1) && row(1).visible && inRow(1, "terminalAlways").on);
        verify(inRow(0, "terminalOff").on && !inRow(0, "terminalAlways").on);
        // More than before: said first what it means, and nothing is asked yet.
        inRow(0, "terminalAlways").clicked();
        inRow(0, "terminalAlways").clicked();
        tryVerify(() => inRow(0, "terminalWarning").visible);
        verify(!inRow(1, "terminalWarning").visible);
        const always = inRow(0, "terminalWarning").text;
        compare(asks("terminal_allow").length, 0);
        // It stays through what the agent goes on saying.
        ready({ terminal_supported: true, devices: [Object.assign({}, phone, { last_used: 1796000200 }), laptop], terminal: null });
        wait(1100);
        verify(inRow(0, "terminalWarning").visible);
        inRow(0, "terminalNot").clicked();
        verify(!inRow(0, "terminalWarning").visible);
        // Choosing what it is takes it back, too.
        inRow(0, "terminalAlways").clicked();
        inRow(0, "terminalOff").clicked();
        verify(!inRow(0, "terminalWarning").visible);
        compare(asks("terminal_allow").length, 0);
        inRow(0, "terminalAsk").clicked();
        verify(inRow(0, "terminalWarning").visible);
        verify(inRow(0, "terminalWarning").text.length < always.length);
        compare(asks("terminal_allow").length, 0);
        inRow(0, "terminalAlways").clicked();
        inRow(0, "terminalSure").clicked();
        compare(JSON.stringify(last()), JSON.stringify({ cmd: "terminal_allow", id: phone.id, mode: "always" }));
        compare(asks("terminal_allow").length, 1);
        // Not shown before the agent says so, and not when it refuses.
        verify(inRow(0, "terminalOff").on && !inRow(0, "terminalAlways").on);
        bridge.answer("terminal_allow", { error: "somebody is in control now" });
        tryVerify(() => inRow(0, "terminalProblem").visible);
        compare(inRow(0, "terminalProblem").text, "somebody is in control now");
        verify(!inRow(1, "terminalProblem").visible);
        verify(inRow(0, "terminalOff").on);
        // Less: at once, and shown once the agent says it.
        inRow(1, "terminalAsk").clicked();
        compare(JSON.stringify(last()), JSON.stringify({ cmd: "terminal_allow", id: laptop.id, mode: "ask" }));
        verify(!inRow(0, "terminalProblem").visible);
        verify(inRow(1, "terminalAlways").on);
        ready({ terminal_supported: true, devices: [phone, Object.assign({}, laptop, { terminal: "ask" })], terminal: null });
        tryVerify(() => inRow(1, "terminalAsk").on && !inRow(1, "terminalAlways").on);
        // What it is already is nothing to ask; what it never heard of is off.
        bridge.asked = [];
        inRow(1, "terminalAsk").clicked();
        compare(bridge.asked.length, 0);
        compare(window.terminalOf({ terminal: "sometimes" }), "off");
        compare(window.terminalOf({}), "off");
        // Not left behind when the window is closed, nor in the middle of an upgrade.
        inRow(0, "terminalAlways").clicked();
        verify(!window.idle());
        window.close();
        compare(window.raising, "");
    }

    function passkeyRow(n) { var out = []; (function walk(item) { if (item.objectName === "passkeyChoice") out.push(item); for (var i = 0; i < (item.children || []).length; i++) walk(item.children[i]) })(window.contentItem); return out[n] }
    function test_thePasskeyChoiceFollowsTheAgent() {
        const off = Object.assign({}, phone, { passkey: { state: "off", until: 0 } });
        const on = Object.assign({}, laptop, { passkey: { state: "ready", until: 1798000000 } });
        ready({ devices: [off, on] });
        window.expandedDevices = ({ [off.id]: true, [on.id]: true });
        tryVerify(() => passkeyRow(1) && passkeyRow(1).visible && find(passkeyRow(1), "passkeySwitch").checked);
        verify(!find(passkeyRow(0), "passkeySwitch").checked && !find(passkeyRow(0), "passkeyState").visible);
        verify(find(passkeyRow(1), "passkeyState").text.indexOf("2026") >= 0);
        // Said first what it means; nothing is asked yet.
        find(passkeyRow(0), "passkeySwitch").clicked();
        tryVerify(() => find(passkeyRow(0), "passkeyWarning").visible);
        verify(!find(passkeyRow(1), "passkeyWarning").visible && !window.idle());
        compare(asks("passkey_allow").length, 0);
        find(passkeyRow(0), "passkeyNot").clicked();
        verify(!find(passkeyRow(0), "passkeyWarning").visible);
        find(passkeyRow(0), "passkeySwitch").clicked();
        find(passkeyRow(0), "passkeySure").clicked();
        compare(JSON.stringify(last()), JSON.stringify({ cmd: "passkey_allow", id: phone.id, on: true }));
        verify(!find(passkeyRow(0), "passkeySwitch").checked, "what the agent says counts");
        bridge.answer("passkey_allow", { error: "somebody is in control now" });
        tryVerify(() => find(passkeyRow(0), "passkeyProblem").visible);
        verify(!find(passkeyRow(1), "passkeyProblem").visible);
        // Less: at once.
        find(passkeyRow(1), "passkeySwitch").clicked();
        compare(JSON.stringify(last()), JSON.stringify({ cmd: "passkey_allow", id: laptop.id, on: false }));
        for (const state of ["allowed", "expired"]) {
            ready({ devices: [Object.assign({}, off, { passkey: { state: state, until: 0 } })] });
            tryVerify(() => passkeyRow(0) && find(passkeyRow(0), "passkeySwitch").checked && find(passkeyRow(0), "passkeyState").visible);
        }
        // Not left behind, and nothing of it with an older agent.
        ready({ devices: [off] });
        tryVerify(() => !find(passkeyRow(0), "passkeySwitch").checked);
        find(passkeyRow(0), "passkeySwitch").clicked();
        window.close();
        compare(window.allowingPasskey, "");
        ready({ devices: [phone] });
        tryVerify(() => passkeyRow(0) && !passkeyRow(0).visible);
    }

    function lookRow(n) { var out = []; (function walk(item) { if (item.objectName === "lookChoice") out.push(item); for (var i = 0; i < (item.children || []).length; i++) walk(item.children[i]) })(window.contentItem); return out[n] }
    function test_onlyLooking() {
        const look = Object.assign({}, laptop, { view: true, terminal: "off", passkey: { state: "off", until: 0 } });
        const act = Object.assign({}, phone, { view: false, passkey: { state: "off", until: 0 } });
        ready({ devices: [act, look], terminal_supported: true });
        window.expandedDevices = ({ [act.id]: true, [look.id]: true });
        tryVerify(() => lookRow(1));
        verify(!lookRow(0).visible, "an agent that does not know it");
        ready({ devices: [act, look], terminal_supported: true, look_only: true });
        tryVerify(() => lookRow(1) && lookRow(1).visible);
        verify(passkeyRow(0).visible && row(0).visible);
        verify(!passkeyRow(1).visible && !row(1).visible && !find(lookRow(1), "lookOnly").visible);
        // Said first what it means.
        find(lookRow(0), "lookOnly").clicked();
        tryVerify(() => find(lookRow(0), "lookWarning").visible && !window.idle());
        compare(asks("look_only").length, 0);
        find(lookRow(0), "lookNot").clicked();
        verify(!find(lookRow(0), "lookWarning").visible);
        find(lookRow(0), "lookOnly").clicked();
        find(lookRow(0), "lookSure").clicked();
        compare(JSON.stringify(last()), JSON.stringify({ cmd: "look_only", id: phone.id }));
        bridge.answer("look_only", { ok: true });
        // A new one can be let in so from the beginning.
        ready({ devices: [], look_only: true, pending: { name: "x", address: "y", check: "123456" } });
        tryVerify(() => button("letLook").visible && window.waitingFor === "");
        button("letLook").clicked();
        compare(JSON.stringify(last()), JSON.stringify({ cmd: "let_look", check: "123456" }));
        ready({ devices: [], pending: { name: "x", address: "y", check: "123456" } });
        tryVerify(() => !button("letLook").visible);
        // The banner says which it was. More than looking is never said to be looking.
        const seen = { seq: 5, name: "x", address: "y", minutes: 0, age: 0, watches: true };
        const title = () => find(window.warning.contentItem, "bannerTitle").text;
        window.warning.counting = false;
        ready({ devices: [act], controlled_by: "x", watched: true, notices: [seen], notices_of: "r1" });
        tryVerify(() => window.warning.visible && title().indexOf("watched") > 0);
        verify(window.noticeText(seen).indexOf("only looking") > 0);
        ready({ devices: [act], notices: [seen], notices_of: "r1" });
        tryVerify(() => title().indexOf("was watched") > 0);
        ready({ devices: [act], controlled_by: "x", notices: [seen, Object.assign({}, seen, { seq: 6, watches: false })], notices_of: "r1" });
        tryVerify(() => title().indexOf("controlled") > 0);
        ready({ devices: [act], notices: [seen, Object.assign({}, seen, { seq: 6, watches: false })], notices_of: "r1" });
        tryVerify(() => title().indexOf("was controlled") > 0);
        window.warning.hide();
        window.warning.counting = true;
        window.warning.hide();
        window.warning.counting = false;
        const woke = Object.assign({}, seen, { seq: 9, watches: false, woke_other: true });
        ready({ devices: [act], notices: [woke], notices_of: "r1" });
        tryVerify(() => window.warning.visible && title().indexOf("another computer was woken") > 0);
        verify(window.noticeText(woke).indexOf("turned on") > 0);
        window.warning.hide();
        window.warning.counting = true;
        // Whether it wakes others: only where the agent can.
        for (const none of [undefined, null]) { ready({ devices: [act], wake_others: none }); verify(!button("wakeOthers").visible) }
        ready({ devices: [act], wake_others: false });
        tryVerify(() => button("wakeOthers").visible && !button("wakeOthersOn").checked);
        button("wakeOthersOn").checked = true;
        button("wakeOthersOn").toggled();
        compare(JSON.stringify(last()), JSON.stringify({ cmd: "wake_others", on: true }));
        verify(!button("wakeOthersOn").checked, "what the agent says");
        bridge.answer("wake_others", { ok: true });
        // Not left behind.
        ready({ devices: [act], look_only: true });
        tryVerify(() => lookRow(0) && lookRow(0).visible);
        find(lookRow(0), "lookOnly").clicked();
        window.close();
        compare(window.lowering, "");
    }

    function fileRow(n) { var out = []; (function walk(item) { if (item.objectName === "fileChoice") out.push(item); for (var i = 0; i < (item.children || []).length; i++) walk(item.children[i]) })(window.contentItem); return out[n] }
    function test_files() {
        const on = Object.assign({}, laptop, { files: true }), off = Object.assign({}, phone, { files: false }), look = Object.assign({}, phone, { id: "x", view: true });
        ready({ devices: [on, off, look] });
        window.expandedDevices = ({ [on.id]: true, [off.id]: true, [look.id]: true });
        tryVerify(() => fileRow(2));
        for (const n of [0, 1, 2]) verify(!fileRow(n).visible, "an agent that does not know it");
        verify(!button("received").visible);
        ready({ devices: [on, off, look], files_supported: true, files_dir: "/home/a b/#1/Downloads/PhoLink" });
        tryVerify(() => fileRow(0) && fileRow(0).visible && fileRow(1).visible && !fileRow(2).visible);
        verify(find(fileRow(0), "filesOn").checked && !find(fileRow(1), "filesOn").checked);
        find(fileRow(1), "filesOn").checked = true;
        find(fileRow(1), "filesOn").toggled();
        compare(JSON.stringify(last()), JSON.stringify({ cmd: "files_allow", id: phone.id, on: true }));
        verify(!find(fileRow(1), "filesOn").checked, "what the agent says");
        bridge.answer("files_allow", { ok: true });
        const opened = [];
        window.openFolder = url => opened.push(url);
        button("openReceived").clicked();
        compare(JSON.stringify(opened), JSON.stringify(["file:///home/a%20b/%231/Downloads/PhoLink"]));
        for (const dir of [null, undefined, "", 7, "relative"]) { ready({ devices: [on], files_supported: true, files_dir: dir }); tryVerify(() => !button("received").visible) }
        compare(window.logWhat({ what: "file", detail: "a.txt (1 B)" }), "sent a file: a.txt (1 B)");
        const mine = Object.assign({}, laptop);
        ready({ devices: [mine], files_supported: true });
    }

    function test_theLog() {
        ready({ devices: [phone] });
        tryVerify(() => button("log"));
        verify(!button("log").visible, "an agent that keeps none");
        ready({ devices: [phone], log: true });
        tryVerify(() => button("log").visible);
        button("log").clicked();
        compare(JSON.stringify(last()), JSON.stringify({ cmd: "log" }));
        bridge.answer("log", { log: [
            { at: 1796000200, what: "control_end", name: "<b>x</b>", device: "16e0a72ae54f91ae", address: "100.64.0.9", secs: 600 },
            { at: 1796000100, what: "wrong", name: "Chrome", times: 4 }, { at: 1, what: "never heard of" }, {} ] });
        tryVerify(() => window.logView.opened);
        verify(!window.idle(), "no restart while it is read");
        compare(window.logLines.length, 4);
        const line = find(find(window.logView.contentItem, "logList").contentItem, "logLine");
        compare(line.textFormat, Text.PlainText);
        verify(line.text.indexOf("10") > 0 && line.text.indexOf("2026") >= 0);
        verify(window.logWhat({ what: "wrong", times: 4 }).indexOf("4") > 0);
        compare(window.logWhat({ what: "never heard of" }), "never heard of");
        compare(window.logWhat({}), "");
        compare(window.logWho({ name: "<b>x</b>", address: "100.64.0.9", device: "16e0a72ae54f91ae" }), "<b>x</b>, IP 100.64.0.9, 16e0a72a");
        // What has to be answered is not hidden behind it.
        ready({ devices: [phone], log: true, pending: { name: "x", address: "y", check: "123456" } });
        tryVerify(() => !window.logView.opened);
        compare(window.logLines.length, 0);
        // What is no list.
        ready({ devices: [phone], log: true });
        tryVerify(() => !window.state.pending);
        button("log").clicked();
        bridge.answer("log", { log: "x" });
        tryVerify(() => window.logView.opened && window.logLines.length === 0);
        find(window.logView.contentItem, "logBack").clicked();
        tryVerify(() => !window.logView.opened);
    }

    function test_anAgentWithoutTerminals() {
        // An older one, and the service of Windows (no devices).
        var run = 0;
        for (const s of [{ devices: [phone], terminal: shell }, { devices: [phone], terminal: shell, terminal_supported: false }, { devices: undefined, terminal: shell, terminal_supported: true }]) {
            ready(Object.assign({ controlled_by: "x", notices_of: "r" + ++run, notices: [{ seq: 1, name: "x", address: "y", minutes: 0, age: 0, terminal: true }] }, s));
            wait(700);
            verify(!button("terminalStrip").visible);
            if (row(0)) verify(!row(0).visible);
            compare(window.noticeText(window.state.notices[0]), "x, IP y");
            tryVerify(() => window.warning.visible);
            verify(find(window.warning.contentItem, "bannerTitle").text.indexOf("terminal") < 0);
            window.warning.hide();
        }
        // Nothing open.
        ready({ devices: [phone], terminal_supported: true, terminal: null });
        window.expandedDevices = ({ [phone.id]: true });
        tryVerify(() => row(0) && row(0).visible);
        verify(!button("terminalStrip").visible);
    }

    function test_aTerminalIsOpen() {
        withShell();
        tryVerify(() => button("terminalStrip").visible);
        verify(button("terminalWho").text.indexOf("Chrome (Android) (100.64.0.9)") > 0);
        compare(button("terminalWho").textFormat, Text.PlainText);
        const attached = button("terminalHow").text;
        verify(attached.indexOf("3") > 0 && attached.indexOf("2 min") < 0);
        withShell({ terminal: Object.assign({}, shell, { attached: false, minutes: 9 }) });
        tryVerify(() => button("terminalHow").text.indexOf("2") > 0 && button("terminalHow").text.indexOf("9") > 0);
        button("terminalClose").clicked();
        compare(JSON.stringify(last()), JSON.stringify({ cmd: "terminal_close" }));
        bridge.answer("terminal_close", { ok: true });
        withShell({ terminal: null });
        tryVerify(() => !button("terminalStrip").visible);
        withShell();
        tryVerify(() => button("terminalStrip").visible);
        bridge.state = "";
        tryVerify(() => !button("terminalStrip").visible);
    }

    function test_theScreenIsTextOnly() {
        withShell();
        tryVerify(() => button("terminalStrip").visible);
        button("terminalSee").clicked();
        tryVerify(() => window.terminalView.opened && asks("terminal_screen").length === 1);
        compare(JSON.stringify(last()), JSON.stringify({ cmd: "terminal_screen" }));
        const text = seen("screenText");
        compare(text.textFormat, Text.PlainText);
        const hostile = "<b>bold</b><img src='http://192.0.2.1/x'>\nsecond\n‮olleh\u0000\u001b]0;x\u0007 end";
        bridge.answer("terminal_screen", { open: true, text: hostile });
        tryVerify(() => text.text !== "");
        compare(text.text, "<b>bold</b><img src='http://192.0.2.1/x'>\nsecond\n olleh  ]0;x  end");
        compare(text.lineCount, 3);
        // Wide and tall: scrolled, not wrapped, and no bigger than the window.
        bridge.answer("terminal_screen", { open: true, text: ("W".repeat(400) + "\n").repeat(200) });
        tryVerify(() => text.text.length > 50000);
        const scroll = seen("screenScroll");
        verify(scroll.contentWidth > scroll.width && scroll.contentHeight > scroll.height);
        verify(scroll.width <= window.width && scroll.height <= window.height);
        tryVerify(() => scroll.contentY > 0);
        bridge.answer("terminal_screen", { open: true, text: "x".repeat(3000000) });
        tryVerify(() => text.text.length === 100000);
        // What is no text.
        for (const bad of [{ open: true }, { open: true, text: 7 }, { open: true, text: { toString: 1 } }, {}]) {
            window.screenText = "before";
            window.gotScreen(bad);
            compare(window.screenText, "");
        }
        window.gotScreen({ error: "not running" });
        verify(seen("screenNothing").visible);
        compare(window.problem, "");
    }

    function test_theScreenIsAskedForOnlyWhileItIsSeen() {
        withShell();
        tryVerify(() => button("terminalStrip").visible);
        wait(1300);
        compare(asks("terminal_screen").length, 0);
        const answered = () => { const n = asks("terminal_screen").length; bridge.answer("terminal_screen", { open: true, text: "line " + n }); tryVerify(() => asks("terminal_screen").length > n, 3000) };
        const quiet = () => { bridge.answer("terminal_screen", { open: true, text: "late" }); wait(700); bridge.asked = []; wait(2300); compare(asks("terminal_screen").length, 0); compare(window.screenText, "") };
        // One at a time: none while the answer is awaited.
        button("terminalSee").clicked();
        tryVerify(() => asks("terminal_screen").length === 1);
        wait(2300);
        compare(asks("terminal_screen").length, 1);
        answered(); answered();
        // Back.
        seen("screenBack").clicked();
        tryVerify(() => !window.terminalView.visible);
        quiet();
        // The window is closed (and hides).
        button("terminalSee").clicked();
        tryVerify(() => asks("terminal_screen").length === 1);
        window.close();
        tryVerify(() => !window.visible);
        quiet();
        // Hidden without being closed.
        window.show(); button("terminalSee").clicked();
        tryVerify(() => asks("terminal_screen").length === 1);
        window.hide();
        bridge.answer("terminal_screen", { open: true, text: "late" }); wait(700);
        bridge.asked = []; wait(1500);
        compare(asks("terminal_screen").length, 0);
        window.show(); window.terminalView.close();
        tryVerify(() => !window.terminalView.visible);
        // The terminal is over.
        button("terminalSee").clicked();
        tryVerify(() => asks("terminal_screen").length === 1);
        withShell({ terminal: null });
        tryVerify(() => !window.terminalView.visible);
        quiet();
        // The agent is gone, and what it was asked is not answered.
        withShell();
        tryVerify(() => button("terminalStrip").visible);
        button("terminalSee").clicked();
        tryVerify(() => asks("terminal_screen").length === 1);
        bridge.state = "";
        tryVerify(() => !window.terminalView.visible && !window.screenAsked);
        withShell();
        tryVerify(() => button("terminalStrip").visible);
        bridge.asked = [];
        button("terminalSee").clicked();
        tryVerify(() => asks("terminal_screen").length === 1);
        // Something to be answered is not hidden behind it.
        withShell({ pending: { name: "x", address: "y", check: "12" } });
        tryVerify(() => !window.terminalView.visible);
    }

    function test_theScreenTakesNoOthersAnswer() {
        withShell({ open: true });
        tryVerify(() => button("terminalStrip").visible);
        button("invite").clicked();
        compare(window.waitingFor, "invite");
        button("terminalSee").clicked();
        tryVerify(() => asks("terminal_screen").length === 1);
        // Asking for it does not touch what is awaited, nor does its answer.
        compare(window.waitingFor, "invite");
        bridge.answer("terminal_screen", { open: true, text: "$ ", link: "#hostile", code: "x", error: undefined });
        tryCompare(window, "screenText", "$ ");
        compare(window.waitingFor, "invite");
        compare(window.step, ""); compare(window.link, "");
        // Others' answers are not the screen, and what is behind a screen waits no longer.
        bridge.answer("terminal_screen", { open: true, text: "$ ls" });
        bridge.answer("invite", { link: "#x", open: true, text: "not the screen" });
        tryCompare(window, "link", "#x", 400 + 500);
        compare(window.screenText, "$ ls");
        compare(window.waitingFor, "");
        // An error of the screen is the screen's.
        bridge.answer("terminal_screen", { error: "odd" });
        tryVerify(() => seen("screenNothing").visible);
        compare(window.problem, "");
        compare(window.step, "invite");
        // Closing from here; what goes wrong is said here, too.
        seen("screenCut").clicked();
        compare(last().cmd, "terminal_close");
        compare(window.waitingFor, "terminal_close");
        wait(1200);
        compare(window.waitingFor, "terminal_close");
        bridge.answer("terminal_close", { ok: true });
        tryCompare(window, "waitingFor", "");
        verify(!window.idle());
    }

    function test_theBannerSaysTerminal() {
        const told = () => asks("notices_shown");
        const one = { seq: 1, name: "Chrome (Android)", address: "100.64.0.9", minutes: 0, age: 0, terminal: true };
        const b = name => find(window.warning.contentItem, name);
        window.hide();
        window.warning.counting = false;
        withShell({ controlled_by: "Chrome (Android)", notices: [one], notices_of: "r1" });
        tryVerify(() => window.warning.visible && !window.visible);
        compare(window.warning.lasts, 15000);
        const open = b("bannerTitle").text;
        verify(open.indexOf("terminal") > 0);
        verify(window.noticeText(one).indexOf("terminal") > 0);
        verify(window.noticeText(Object.assign({}, one, { terminal: false })).indexOf("terminal") < 0);
        // Acknowledged as any other: once it was drawn.
        wait(1200); compare(told().length, 0);
        window.warning.counting = true; window.warning.say();
        tryVerify(() => told().length === 1);
        compare(JSON.stringify(told()[0].seqs), "[1]");
        b("bannerCut").clicked();
        compare(last().cmd, "disconnect");
        // The connection is lost, the terminal is not over yet.
        withShell({ terminal: Object.assign({}, shell, { attached: false }), notices: [one], notices_of: "r1" });
        tryVerify(() => !window.state.controlled_by);
        verify(b("bannerCut").visible);
        b("bannerCut").clicked();
        compare(last().cmd, "terminal_close");
        compare(b("bannerTitle").text, open);
        // Over: said so, still of a terminal.
        withShell({ terminal: null, notices: [one], notices_of: "r1" });
        tryVerify(() => !b("bannerCut").visible);
        verify(b("bannerTitle").text.indexOf("terminal") > 0 && b("bannerTitle").text !== open);
        b("bannerClose").clicked();
        verify(!window.warning.visible);
        // The next one is of no terminal.
        withShell({ terminal: null, notices: [one, { seq: 2, name: "x", address: "y", minutes: 0, age: 0 }], notices_of: "r1" });
        tryVerify(() => window.warning.visible);
        verify(b("bannerTitle").text.indexOf("terminal") < 0);
    }

    function question(id, kind) { return JSON.stringify([{ id: id, requester: "<b>Chrome</b> (100.64.0.9)", kind: kind, timeout_s: 30 }]) }
    function asked(name) { return find(window.approval.contentItem, name) }

    function test_aTerminalIsAcceptedWithTheMouseOnly() {
        bridge.questions = question(1, "control");
        tryVerify(() => window.approval.opened);
        const control = asked("approvalTitle").text + asked("approvalWarning").text;
        // (As before: at once.)
        verify(asked("approvalAccept").enabled);
        mouseClick(asked("approvalAccept"));
        compare(JSON.stringify(bridge.approved), "[[1,true]]");
        tryVerify(() => !window.approval.visible);

        bridge.approved = [];
        bridge.questions = question(2, "terminal");
        tryVerify(() => window.approval.opened);
        verify(asked("approvalTitle").text.indexOf("terminal") > 0 && control.indexOf("terminal") < 0);
        verify(asked("approvalWarning").text.indexOf("terminal") > 0);
        verify(asked("approvalDecline").activeFocus);
        tryVerify(() => window.approval.read, 4000);
        verify(asked("approvalAccept").enabled);
        // Keys do not get to Accept, by whatever way.
        for (const key of [Qt.Key_Tab, Qt.Key_Right, Qt.Key_Left, Qt.Key_Down, Qt.Key_Up, Qt.Key_Backtab, Qt.Key_A, Qt.Key_Y, Qt.Key_C]) {
            keyClick(key); keyClick(key, Qt.AltModifier); keyClick(key, Qt.ControlModifier);
            verify(asked("approvalDecline").activeFocus);
            compare(bridge.approved.length, 0);
        }
        keyClick(Qt.Key_Return);
        compare(JSON.stringify(bridge.approved), "[[2,false]]");
        tryVerify(() => !window.approval.visible);
        for (const key of [Qt.Key_Space, Qt.Key_Enter, Qt.Key_Escape]) {
            bridge.approved = [];
            bridge.questions = question(key, "terminal");
            tryVerify(() => window.approval.opened && window.approval.read, 4000);
            keyClick(key);
            compare(JSON.stringify(bridge.approved), JSON.stringify([[key, false]]));
            tryVerify(() => !window.approval.visible);
        }
        // Nothing offered in a notification but the title and who.
        verify(bridge.notified.indexOf("terminal") > 0);
        // A file: the same. What it is called is all there, and only text.
        bridge.approved = [];
        bridge.questions = question(8, "files");
        tryVerify(() => window.approval.opened);
        verify(!asked("approvalAccept").enabled && asked("approvalDecline").activeFocus);
        tryVerify(() => window.approval.read, 4000);
        for (const key of [Qt.Key_Tab, Qt.Key_A, Qt.Key_Y]) { keyClick(key); keyClick(key, Qt.AltModifier); compare(bridge.approved.length, 0) }
        keyClick(Qt.Key_Return);
        compare(JSON.stringify(bridge.approved), "[[8,false]]");
        tryVerify(() => !window.approval.visible);
        bridge.approved = [];
        bridge.questions = JSON.stringify([{ id: 7, requester: "Chrome (Android) (10.0.0.9)\n" + "ế".repeat(100) + "<b>.pdf\n2.0 MB", kind: "files", timeout_s: 30 }]);
        tryVerify(() => window.approval.opened);
        verify(asked("approvalWho").lineCount >= 4 && !asked("approvalWho").truncated && asked("approvalWho").textFormat === Text.PlainText);
        verify(asked("approvalTitle").text.indexOf("file") > 0 && asked("approvalWarning").text.indexOf("Downloads/PhoLink") > 0);
        tryVerify(() => asked("approvalAccept").enabled, 4000);
        mouseClick(asked("approvalAccept"));
        compare(JSON.stringify(bridge.approved), "[[7,true]]");
        tryVerify(() => !window.approval.visible);
        bridge.approved = [];
        bridge.questions = question(9, "files");
        tryVerify(() => window.approval.opened);
        mouseClick(asked("approvalDecline"));
        compare(JSON.stringify(bridge.approved), "[[9,false]]");
    }

    function test_aTerminalIsAcceptedOnlyOnceItWasRead() {
        const accept = () => mouseClick(asked("approvalAccept"));
        // Never drawn: never accepted.
        window.approval.counting = false;
        bridge.questions = question(1, "terminal");
        tryVerify(() => window.approval.opened);
        wait(2200);
        verify(!asked("approvalAccept").enabled);
        accept(); window.approval.answer(true);
        compare(bridge.approved.length, 0);
        // Drawn: 1.5 s later.
        window.approval.counting = true;
        tryVerify(() => window.approval.frames === 2, 3000);
        const since = Date.now();
        wait(1000);
        accept(); window.approval.answer(true);
        compare(bridge.approved.length, 0);
        tryVerify(() => asked("approvalAccept").enabled, 2000);
        verify(Date.now() - since >= 1350);
        // Another question in its place begins anew, also under a press.
        const a = asked("approvalAccept");
        mousePress(a);
        bridge.questions = question(2, "terminal");
        tryVerify(() => window.approval.question && window.approval.question.id === 2);
        verify(!a.enabled);
        mouseRelease(a);
        compare(bridge.approved.length, 0);
        tryVerify(() => a.enabled, 4000);
        // So does a window that was hidden.
        window.hide();
        tryVerify(() => !window.approval.read);
        window.show();
        wait(500); accept();
        compare(bridge.approved.length, 0);
        tryVerify(() => a.enabled, 5000);
        accept();
        compare(JSON.stringify(bridge.approved), "[[2,true]]");
        // It is asked over the terminal's screen, not under it.
        tryVerify(() => !window.approval.visible);
        withShell();
        tryVerify(() => button("terminalStrip").visible);
        bridge.questions = question(3, "terminal");
        tryVerify(() => window.approval.opened);
        window.terminalView.open();
        tryVerify(() => window.terminalView.opened);
        tryVerify(() => a.enabled, 4000);
        accept();
        compare(JSON.stringify(bridge.approved), "[[2,true],[3,true]]");
    }

    function test_versionUpdateAndLanguage() {
        ready({ devices: [phone], files_supported: true, look_only: true, terminal_supported: true });
        // Version label and beginner-friendly collapsed permissions.
        tryVerify(() => find(window.header, "versionLabel").text === "v0.9.8");
        tryVerify(() => fileRow(0));
        verify(!fileRow(0).visible, "permissions start collapsed for beginners");
        button("deviceMoreToggle").clicked();
        tryVerify(() => fileRow(0).visible);
        // Language switch toggles between EN and VI.
        const before = window.vi;
        find(window.header, "langToggle").clicked();
        compare(window.vi, !before);
        find(window.header, "langToggle").clicked();
        compare(window.vi, before);
        // Manual check triggers bridge.checkUpdate().
        const checksBefore = bridge.updateChecks;
        button("checkUpdate").clicked();
        compare(bridge.updateChecks, checksBefore + 1);
        // Update banner appears when a newer release is reported.
        verify(!button("updateCard").visible);
        bridge.updateJson = JSON.stringify({
            current: "0.9.8",
            checking: false,
            checked: true,
            available: true,
            version: "0.9.9",
            notes: "Easier UI",
            url: "https://github.com/VoidThrum/pholink/releases/tag/v0.9.9",
            error: "",
            can_download: true,
            asset_name: "pholink_0.9.9_amd64.deb",
            downloading: false,
            progress: 0,
            downloaded_path: "",
            downloaded_dir: "",
            download_error: ""
        });
        tryVerify(() => button("updateCard").visible);
        const downloadsBefore = bridge.updateDownloads;
        button("updateDownload").clicked();
        compare(bridge.updateDownloads, downloadsBefore + 1);
        // Once downloaded & signed, Install now calls bridge.installUpdate() and Open Downloads opens the folder.
        bridge.updateJson = JSON.stringify({
            current: "0.9.8",
            checking: false,
            checked: true,
            available: true,
            version: "0.9.9",
            notes: "Easier UI",
            url: "https://github.com/VoidThrum/pholink/releases/tag/v0.9.9",
            error: "",
            can_download: true,
            asset_name: "pholink_0.9.9_amd64.deb",
            downloading: false,
            progress: 100,
            downloaded_path: "/home/u/Downloads/pholink_0.9.9_amd64.deb",
            downloaded_dir: "/home/u/Downloads",
            can_install: true,
            installing: false,
            download_error: "",
            install_error: ""
        });
        tryVerify(() => button("updateInstall").visible && button("updateOpenFolder").visible);
        const installsBefore = bridge.updateInstalls;
        button("updateInstall").clicked();
        compare(bridge.updateInstalls, installsBefore + 1);
        const opened = [];
        window.openFolder = url => opened.push(url);
        button("updateOpenFolder").clicked();
        compare(JSON.stringify(opened), JSON.stringify(["file:///home/u/Downloads"]));
        // Untrusted URLs are ignored.
        window.openRelease("https://evil.example/pholink");
        compare(opened.length, 1);
        // Dismissing hides the banner for that version.
        button("updateDismiss").clicked();
        verify(!button("updateCard").visible);
    }
}
