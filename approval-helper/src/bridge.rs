//! What Main.qml and ApprovalDialog.qml see: the questions waiting, the
//! answer, and whether an agent lets this helper answer now.

use std::pin::Pin;
use std::sync::atomic::Ordering;

use cxx_qt_lib::QString;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        include!("qt_app.h");
        type QString = cxx_qt_lib::QString;

        #[rust_name = "create_widgets_application"]
        unsafe fn create_widgets_application();
        #[rust_name = "trust_only_the_program"]
        fn trust_only_the_program();
        #[rust_name = "create_tray"]
        unsafe fn create_tray();
        #[rust_name = "tray_show_message"]
        fn tray_show_message(title: &QString, text: &QString, timeout_ms: i32) -> bool;
        #[rust_name = "exec_widgets_application"]
        unsafe fn exec_widgets_application() -> i32;
    }

    unsafe extern "RustQt" {
        #[qobject]
        #[qml_element]
        type ApprovalBridge = super::ApprovalBridgeRust;

        /// The questions waiting, as JSON (pending.rs).
        #[qinvokable]
        fn approvals(self: &ApprovalBridge) -> QString;

        /// Answers question `id` (pending.rs).
        #[qinvokable]
        fn answer_approval(self: Pin<&mut ApprovalBridge>, id: i32, accept: bool);

        /// Whether an agent lets this helper answer now.
        #[qinvokable]
        fn connected(self: &ApprovalBridge) -> bool;

        /// The agent's state as JSON (pending.rs `status`).
        #[qinvokable]
        fn status(self: &ApprovalBridge) -> QString;

        /// Asks the agent for something (JSON, agent web/control.rs); the
        /// answer comes with `take_reply`.
        #[qinvokable]
        fn control(self: &ApprovalBridge, request: &QString);

        #[qinvokable]
        fn take_reply(self: &ApprovalBridge) -> QString;

        /// Whether the window was asked for since the last call.
        #[qinvokable]
        fn show_wanted(self: &ApprovalBridge) -> bool;

        /// Whether this window manages a Windows service (manage.rs).
        #[qinvokable]
        fn managing(self: &ApprovalBridge) -> bool;

        /// Starts it, asking Windows for an administrator.
        #[qinvokable]
        fn open_manager(self: &ApprovalBridge);

        /// Whether a firewall is on that may keep other devices out (firewall.rs).
        #[qinvokable]
        fn firewall_wanted(self: &ApprovalBridge) -> bool;

        #[qinvokable]
        fn open_firewall(self: &ApprovalBridge);

        /// Whether this program was replaced by an upgrade (renew.rs).
        #[qinvokable]
        fn replaced(self: &ApprovalBridge) -> bool;

        #[qinvokable]
        fn start_again(self: &ApprovalBridge, show: bool);

        /// A notification from the tray icon (qt_app.cpp); false: there is none.
        #[qinvokable]
        fn notify(self: &ApprovalBridge, title: &QString, text: &QString, timeout_ms: i32) -> bool;

        /// This build's version (workspace Cargo.toml).
        #[qinvokable]
        fn app_version(self: &ApprovalBridge) -> QString;

        /// Latest update check state as JSON (update.rs).
        #[qinvokable]
        fn update_status(self: &ApprovalBridge) -> QString;

        /// Starts a background check for a newer GitHub release.
        #[qinvokable]
        fn check_update(self: &ApprovalBridge);

        /// Downloads the latest release package into Downloads and checks SHA-256.
        #[qinvokable]
        fn download_update(self: &ApprovalBridge);

        /// Installs a downloaded, Ed25519-verified release package.
        #[qinvokable]
        fn install_update(self: &ApprovalBridge);
    }
}

#[derive(Default)]
pub struct ApprovalBridgeRust;

impl qobject::ApprovalBridge {
    pub fn approvals(&self) -> QString {
        QString::from(&crate::pending::pending_json())
    }

    pub fn answer_approval(self: Pin<&mut Self>, id: i32, accept: bool) {
        crate::pending::answer(id.max(0) as u64, accept);
    }

    pub fn connected(&self) -> bool {
        crate::helper::CONNECTED.load(Ordering::SeqCst)
    }

    pub fn status(&self) -> QString {
        QString::from(&crate::pending::status())
    }

    pub fn control(&self, request: &QString) {
        crate::pending::control(&request.to_string());
    }

    pub fn take_reply(&self) -> QString {
        QString::from(&crate::pending::take_reply())
    }

    pub fn show_wanted(&self) -> bool {
        crate::tray::show_wanted()
    }

    pub fn managing(&self) -> bool {
        crate::manage::managing()
    }

    pub fn open_manager(&self) {
        crate::manage::open();
    }

    pub fn firewall_wanted(&self) -> bool {
        crate::firewall::wanted()
    }

    pub fn open_firewall(&self) {
        crate::firewall::open();
    }

    pub fn replaced(&self) -> bool {
        crate::renew::replaced()
    }

    pub fn start_again(&self, show: bool) {
        crate::renew::start_again(show);
    }

    pub fn notify(&self, title: &QString, text: &QString, timeout_ms: i32) -> bool {
        qobject::tray_show_message(title, text, timeout_ms)
    }

    pub fn app_version(&self) -> QString {
        QString::from(crate::update::current_version())
    }

    pub fn update_status(&self) -> QString {
        QString::from(&crate::update::status_json())
    }

    pub fn check_update(&self) {
        crate::update::check_now();
    }

    pub fn download_update(&self) {
        crate::update::download_now();
    }

    pub fn install_update(&self) {
        crate::update::install_now();
    }
}
