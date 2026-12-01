#include "qt_app.h"
#include <QAction>
#include <QApplication>
#include <QCursor>
#include <QGuiApplication>
#include <QIcon>
#include <QImage>
#include <QLocale>
#include <QMenu>
#include <QPainter>
#include <QPixmap>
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
bool lunaris_helper_controller(unsigned char *text, size_t room);
bool lunaris_helper_terminal(unsigned char *text, size_t room);
void lunaris_helper_restart();
void lunaris_helper_renew();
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

// The icon without its waves, which go and come while somebody is in control.
// They are what is above the bowl (of 256: the rim begins at 150).
QIcon still_icon() {
    QImage picture = QImage(QStringLiteral(":/icons/icon.png")).convertToFormat(QImage::Format_ARGB32);
    const qreal one = picture.width() / 256.0;
    const QColor ground = picture.pixelColor(qRound(30 * one), qRound(128 * one));
    QPainter p(&picture);
    p.fillRect(QRectF(48 * one, 50 * one, 160 * one, 98 * one).toRect(), ground);
    p.end();
    return QIcon(QPixmap::fromImage(picture));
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
        // For the task bar; on Wayland it looks for pholink.desktop.
        QApplication::setWindowIcon(QIcon(QStringLiteral(":/icons/icon.png")));
        QGuiApplication::setDesktopFileName(QStringLiteral("pholink"));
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
    QObject::connect(restart, &QAction::triggered, [] {
        lunaris_helper_restart();
        // The window and this icon, too (once the agent was told).
        QTimer::singleShot(800, [] { lunaris_helper_renew(); });
    });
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
    // It blinks as long as somebody is in control or a terminal is open,
    // whatever the desktop does with notifications.
    const QIcon calm = g_tray->icon(), still = still_icon();
    auto blink = [calm, still, on = false]() mutable {
        unsigned char who[256];
        const bool controlled = lunaris_helper_connected() && lunaris_helper_controller(who, sizeof who);
        unsigned char whose[256];
        const bool terminal = lunaris_helper_connected() && lunaris_helper_terminal(whose, sizeof whose);
        // (Not only after a blink: the first one may have gone already.)
        if (!controlled && !terminal && !on && g_tray->toolTip() == QLatin1String("PhoLink"))
            return;
        on = (controlled || terminal) && !on;
        g_tray->setIcon(on ? still : calm);
        QString tip = controlled ? text("PhoLink: controlled by ", "PhoLink: đang bị điều khiển bởi ") + QString::fromUtf8(reinterpret_cast<const char *>(who))
                                       : QStringLiteral("PhoLink");
        if (terminal) {
            const QString open = text("A terminal is open: ", "Đang có terminal mở: ") + QString::fromUtf8(reinterpret_cast<const char *>(whose));
            tip = controlled ? tip + QLatin1Char('\n') + open : QStringLiteral("PhoLink: ") + open;
        }
        if (g_tray->toolTip() != tip)
            g_tray->setToolTip(tip);
    };
    auto *blinker = new QTimer(g_tray);
    QObject::connect(blinker, &QTimer::timeout, blink);
    blinker->start(700);

    auto *timer = new QTimer(g_tray);
    QObject::connect(timer, &QTimer::timeout, refresh);
    timer->start(1000);
    // The menu is up to date when it opens, not up to a second late.
    QObject::connect(menu, &QMenu::aboutToShow, refresh);
    refresh();
}

bool tray_show_message(const QString &title, const QString &message, int timeout_ms) {
    // (No tray: GNOME without its extension.)
    if (!g_tray || !g_tray->isVisible() || !QSystemTrayIcon::isSystemTrayAvailable() || !QSystemTrayIcon::supportsMessages())
        return false;
    g_tray->showMessage(title, message, QSystemTrayIcon::Information, timeout_ms);
    return true;
}

int exec_widgets_application() {
    return QApplication::exec();
}
