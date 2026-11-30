#include "qt_app.h"
#include <QAction>
#include <QApplication>
#include <QCursor>
#include <QIcon>
#include <QLocale>
#include <QMenu>
#include <QProcess>
#include <QProcessEnvironment>
#include <QSystemTrayIcon>
#include <QTimer>
#ifdef Q_OS_WIN
#include <QFileInfo>
#include <windows.h>
#endif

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
char g_arg0[] = "pholink-helper";
char *g_argv[] = {g_arg0, nullptr};
QApplication *g_app = nullptr;
QSystemTrayIcon *g_tray = nullptr;
bool g_only_the_program = false;

// Vietnamese when the system is.
QString text(const char *en, const char *vi) {
    return QString::fromUtf8(QLocale::system().name().startsWith(QLatin1String("vi")) ? vi : en);
}

} // namespace

void create_widgets_application() {
    if (!g_app) {
#ifdef Q_OS_WIN
        // Known only once there is an application: set before it, it decides
        // where the platform plugin comes from.
        if (g_only_the_program) {
            wchar_t path[32768];
            const DWORD n = GetModuleFileNameW(nullptr, path, 32768);
            QCoreApplication::setLibraryPaths({QFileInfo(QString::fromWCharArray(path, int(n))).absolutePath()});
        }
#endif
        g_app = new QApplication(g_argc, g_argv);
        // Only a tray and a window that hides: keep running.
        QApplication::setQuitOnLastWindowClosed(false);
    }
}

void trust_only_the_program() {
    const QStringList names = QProcessEnvironment::systemEnvironment().keys();
    for (const QString &name : names) {
        if (name.startsWith(QLatin1String("QT"), Qt::CaseInsensitive) || name.startsWith(QLatin1String("QML"), Qt::CaseInsensitive)
            || name.startsWith(QLatin1String("QSG"), Qt::CaseInsensitive))
            qunsetenv(name.toLocal8Bit().constData());
    }
    // Compiled QML and shaders are kept in the user's folders.
    qputenv("QML_DISABLE_DISK_CACHE", "1");
    qputenv("QSG_RHI_DISABLE_DISK_CACHE", "1");
    QCoreApplication::setAttribute(Qt::AA_DisableShaderDiskCache);
    g_only_the_program = true;
}

void create_tray() {
    if (g_tray || !g_app)
        return;
    // A QMenu and QSystemTrayIcon of Qt Widgets: the Qt.labs.platform menu
    // showed nothing on right-click (Windows, and Linux trays).
    auto *menu = new QMenu();
    QAction *open = menu->addAction(text("Open PhoLink", "Mở PhoLink"));
    QAction *cut = menu->addAction(text("Disconnect whoever is in control", "Ngắt người đang điều khiển"));
    QAction *restart = menu->addAction(text("Restart", "Khởi động lại"));
    menu->addSeparator();
    QAction *quit = menu->addAction(text("Exit this icon", "Tắt biểu tượng này"));

    QObject::connect(open, &QAction::triggered, [] { lunaris_helper_show(); });
    QObject::connect(cut, &QAction::triggered, [] { lunaris_helper_disconnect(); });
    QObject::connect(restart, &QAction::triggered, [] { lunaris_helper_restart(); });
    QObject::connect(quit, &QAction::triggered, [] { QApplication::quit(); });

    g_tray = new QSystemTrayIcon(QIcon(QStringLiteral(":/icons/icon.png")));
    g_tray->setToolTip(QStringLiteral("PhoLink"));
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
    if (g_tray && g_tray->isVisible() && QSystemTrayIcon::isSystemTrayAvailable() && QSystemTrayIcon::supportsMessages()) {
        g_tray->showMessage(title, message, QSystemTrayIcon::Information, timeout_ms);
        return;
    }
#ifdef Q_OS_LINUX
    // No tray here (GNOME without its extension): the desktop still shows
    // notifications. (As arguments, no shell.)
    QProcess::startDetached(QStringLiteral("/usr/bin/notify-send"),
                            {QStringLiteral("--app-name=PhoLink"), QStringLiteral("--icon=pholink"), QStringLiteral("--"), title, message});
#endif
}

int exec_widgets_application() {
    return QApplication::exec();
}
