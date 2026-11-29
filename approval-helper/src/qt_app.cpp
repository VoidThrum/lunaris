#include "qt_app.h"
#include <QAction>
#include <QApplication>
#include <QCursor>
#include <QIcon>
#include <QLocale>
#include <QMenu>
#include <QSystemTrayIcon>
#include <QTimer>

// tray.rs
extern "C" {
bool lunaris_helper_connected();
void lunaris_helper_restart();
void lunaris_helper_show();
void lunaris_helper_disconnect();
}

namespace {
// QApplication keeps references to argc/argv for its whole lifetime.
int g_argc = 1;
char g_arg0[] = "lunaris-mini-helper";
char *g_argv[] = {g_arg0, nullptr};
QApplication *g_app = nullptr;
QSystemTrayIcon *g_tray = nullptr;

// The texts of client-qml/qml/I18n.qml; Vietnamese when the system is.
QString text(const char *en, const char *vi) {
    return QString::fromUtf8(QLocale::system().name().startsWith(QLatin1String("vi")) ? vi : en);
}

} // namespace

void create_widgets_application() {
    if (!g_app) {
        g_app = new QApplication(g_argc, g_argv);
        // Only a tray and a window that hides: keep running.
        QApplication::setQuitOnLastWindowClosed(false);
    }
}

void create_tray() {
    if (g_tray || !g_app)
        return;
    // A QMenu and QSystemTrayIcon of Qt Widgets: the Qt.labs.platform menu
    // showed nothing on right-click (Windows, and Linux trays).
    auto *menu = new QMenu();
    QAction *open = menu->addAction(text("Open Lunaris Mini", "Mở Lunaris Mini"));
    QAction *cut = menu->addAction(text("Disconnect whoever is in control", "Ngắt người đang điều khiển"));
    QAction *restart = menu->addAction(text("Restart", "Khởi động lại"));
    menu->addSeparator();
    QAction *quit = menu->addAction(text("Exit this icon", "Tắt biểu tượng này"));

    QObject::connect(open, &QAction::triggered, [] { lunaris_helper_show(); });
    QObject::connect(cut, &QAction::triggered, [] { lunaris_helper_disconnect(); });
    QObject::connect(restart, &QAction::triggered, [] { lunaris_helper_restart(); });
    QObject::connect(quit, &QAction::triggered, [] { QApplication::quit(); });

    g_tray = new QSystemTrayIcon(QIcon(QStringLiteral(":/icons/icon.png")));
    g_tray->setToolTip(QStringLiteral("Lunaris Mini"));
    g_tray->setContextMenu(menu);
    QObject::connect(g_tray, &QSystemTrayIcon::activated, [](QSystemTrayIcon::ActivationReason reason) {
        if (reason == QSystemTrayIcon::Trigger)
            lunaris_helper_show();
    });

    // Shown while an agent lets this helper answer; what it offers follows.
    auto refresh = [open, cut, restart] {
        const bool connected = lunaris_helper_connected();
        open->setEnabled(connected);
        cut->setEnabled(connected);
        restart->setEnabled(connected);
        if (g_tray->isVisible() != connected)
            g_tray->setVisible(connected);
    };
    auto *timer = new QTimer(g_tray);
    QObject::connect(timer, &QTimer::timeout, refresh);
    timer->start(1000);
    // The menu is up to date when it opens, not up to a second late.
    QObject::connect(menu, &QMenu::aboutToShow, refresh);
    refresh();
}

void tray_show_message(const QString &title, const QString &message, int timeout_ms) {
    if (g_tray && g_tray->isVisible() && QSystemTrayIcon::supportsMessages())
        g_tray->showMessage(title, message, QSystemTrayIcon::Information, timeout_ms);
}

int exec_widgets_application() {
    return QApplication::exec();
}
