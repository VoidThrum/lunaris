#include "qt_app.h"
#include <QAction>
#include <QApplication>
#include <QByteArray>
#include <QCursor>
#include <QDateTime>
#include <QDesktopServices>
#include <QDir>
#include <QFileDialog>
#include <QFileInfo>
#include <QHBoxLayout>
#include <QIcon>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QLineEdit>
#include <QListWidget>
#include <QLocale>
#include <QMenu>
#include <QPushButton>
#include <QSet>
#include <QSystemTrayIcon>
#include <QTimer>
#include <QUrl>
#include <QVBoxLayout>
#include <QWidget>
#include <cstddef>

// tray.rs
extern "C" {
bool lunaris_helper_connected();
std::size_t lunaris_helper_web_url(unsigned char *buf, std::size_t len);
void lunaris_helper_restart();
bool lunaris_helper_chat_available();
char *lunaris_helper_chat_take();
void lunaris_helper_string_free(char *s);
void lunaris_helper_chat_send(const char *text, const char *file_path);
}

namespace {
// QApplication keeps references to argc/argv for its whole lifetime.
int g_argc = 1;
char g_arg0[] = "lunaris-approval-helper";
char *g_argv[] = {g_arg0, nullptr};
QApplication *g_app = nullptr;
QSystemTrayIcon *g_tray = nullptr;

// The texts of client-qml/qml/I18n.qml; Vietnamese when the system is.
QString text(const char *en, const char *vi) {
    return QString::fromUtf8(QLocale::system().name().startsWith(QLatin1String("vi")) ? vi : en);
}

QString web_url() {
    QByteArray buf(2048, '\0');
    std::size_t n = lunaris_helper_web_url(reinterpret_cast<unsigned char *>(buf.data()), buf.size());
    if (n == 0 || n > static_cast<std::size_t>(buf.size()))
        return QString();
    return QString::fromUtf8(buf.constData(), static_cast<int>(n));
}

// ---- The chat of this computer's sessions (agent/src/chat.rs) ----
// The people watching this computer and the person here write to each
// other. Lines are shown as plain text, never as markup: they come from
// the other side.
QWidget *g_chat = nullptr;
QListWidget *g_chat_lines = nullptr;
QLineEdit *g_chat_input = nullptr;
QPushButton *g_chat_send = nullptr;
QPushButton *g_chat_file = nullptr;
QSet<QString> g_chat_seen;

QString human_size(double bytes) {
    const char *units[] = {"B", "KB", "MB", "GB", "TB"};
    int unit = 0;
    while (bytes >= 1024.0 && unit < 4) {
        bytes /= 1024.0;
        unit += 1;
    }
    return QString::number(bytes, 'f', unit == 0 ? 0 : 1) + QLatin1Char(' ') + QLatin1String(units[unit]);
}

// A path of this computer's own disks. A line names its file by a path the
// other side wrote: one that points at another machine (\\server\share,
// //server/share) is never opened, nor looked at, from here.
bool is_local_path(const QString &path) {
#ifdef Q_OS_WIN
    return path.size() >= 3 && path.at(0).isLetter() && path.at(1) == QLatin1Char(':') &&
           (path.at(2) == QLatin1Char('\\') || path.at(2) == QLatin1Char('/'));
#else
    return path.startsWith(QLatin1Char('/')) && !path.startsWith(QLatin1String("//"));
#endif
}

void chat_submit() {
    const QString line = g_chat_input->text().trimmed();
    if (line.isEmpty() || !lunaris_helper_chat_available())
        return;
    lunaris_helper_chat_send(line.toUtf8().constData(), nullptr);
    g_chat_input->clear();
}

void chat_pick_file() {
    if (!lunaris_helper_chat_available())
        return;
    const QStringList paths = QFileDialog::getOpenFileNames(
        g_chat, text("Send files to the people watching this computer", "Gửi file cho những người đang xem máy này"));
    for (const QString &path : paths)
        lunaris_helper_chat_send(nullptr, QDir::toNativeSeparators(path).toUtf8().constData());
}

void create_chat_window() {
    if (g_chat)
        return;
    g_chat = new QWidget();
    g_chat->setWindowTitle(text("Lunaris chat", "Trò chuyện Lunaris"));
    g_chat->setWindowIcon(QIcon(QStringLiteral(":/icons/icon.png")));
    g_chat->resize(380, 460);
    // A new line brings the window up without taking the keyboard from
    // what the person here is doing.
    g_chat->setAttribute(Qt::WA_ShowWithoutActivating);

    g_chat_lines = new QListWidget(g_chat);
    g_chat_lines->setWordWrap(true);
    g_chat_lines->setTextElideMode(Qt::ElideNone);
    g_chat_lines->setSelectionMode(QAbstractItemView::SingleSelection);
    g_chat_lines->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    g_chat_lines->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);

    g_chat_input = new QLineEdit(g_chat);
    g_chat_input->setMaxLength(1000);
    g_chat_input->setPlaceholderText(text("Write a message", "Nhập tin nhắn"));
    g_chat_send = new QPushButton(text("Send", "Gửi"), g_chat);
    g_chat_send->setDefault(true);
    g_chat_file = new QPushButton(text("File…", "File…"), g_chat);
    g_chat_file->setToolTip(text("Send files to the people watching this computer (from your home folder)",
                                 "Gửi file cho những người đang xem máy này (file trong thư mục cá nhân)"));

    auto *row = new QHBoxLayout();
    row->addWidget(g_chat_file);
    row->addWidget(g_chat_input, 1);
    row->addWidget(g_chat_send);
    auto *layout = new QVBoxLayout(g_chat);
    layout->addWidget(g_chat_lines, 1);
    layout->addLayout(row);

    QObject::connect(g_chat_send, &QPushButton::clicked, [] { chat_submit(); });
    QObject::connect(g_chat_input, &QLineEdit::returnPressed, [] { chat_submit(); });
    QObject::connect(g_chat_file, &QPushButton::clicked, [] { chat_pick_file(); });
    // A file line, double-clicked: its folder (never the file itself).
    QObject::connect(g_chat_lines, &QListWidget::itemActivated, [](QListWidgetItem *item) {
        const QString path = item->data(Qt::UserRole).toString();
        if (path.isEmpty() || !is_local_path(path))
            return;
        const QFileInfo info(path);
        if (info.exists())
            QDesktopServices::openUrl(QUrl::fromLocalFile(info.absolutePath()));
    });
}

void show_chat_window(bool activate) {
    create_chat_window();
    if (!g_chat->isVisible())
        g_chat->show();
    if (activate) {
        g_chat->raise();
        g_chat->activateWindow();
        g_chat_input->setFocus();
    }
}

// Shows the lines that came since the last look; a line from someone else
// brings the window up.
void chat_poll() {
    const bool available = lunaris_helper_chat_available();
    if (g_chat) {
        g_chat_input->setEnabled(available);
        g_chat_send->setEnabled(available);
        g_chat_file->setEnabled(available);
    }
    char *raw = lunaris_helper_chat_take();
    if (!raw)
        return;
    const QJsonDocument doc = QJsonDocument::fromJson(QByteArray(raw));
    lunaris_helper_string_free(raw);
    if (!doc.isArray())
        return;
    create_chat_window();
    bool from_others = false;
    QString last_from;
    QString last_text;
    const QJsonArray lines = doc.array();
    for (const QJsonValue &value : lines) {
        const QJsonObject line = value.toObject();
        const bool mine = line.value(QStringLiteral("from_host")).toBool();
        const QString id = line.value(QStringLiteral("id")).toString();
        const QString from = line.value(QStringLiteral("from")).toString();
        // The agent shows the last lines again to a helper that starts.
        const QString key = (mine ? QStringLiteral("h:") : QStringLiteral("c:")) + from + QLatin1Char(':') + id;
        if (id.isEmpty() || g_chat_seen.contains(key))
            continue;
        g_chat_seen.insert(key);

        const QString who = mine ? text("You", "Bạn") : (from.isEmpty() ? text("Someone", "Ai đó") : from);
        const qint64 sent_at = static_cast<qint64>(line.value(QStringLiteral("sent_at")).toDouble());
        const QString time = (sent_at > 0 ? QDateTime::fromMSecsSinceEpoch(sent_at) : QDateTime::currentDateTime())
                                 .toString(QStringLiteral("HH:mm"));
        QString body = line.value(QStringLiteral("text")).toString();
        QString path;
        const QJsonObject file = line.value(QStringLiteral("file")).toObject();
        const QString file_name = file.value(QStringLiteral("name")).toString();
        if (!file_name.isEmpty()) {
            path = file.value(QStringLiteral("path")).toString();
            if (!body.isEmpty())
                body += QLatin1Char('\n');
            body += text("File: ", "File: ") + file_name + QStringLiteral(" (") + human_size(file.value(QStringLiteral("size")).toDouble()) + QLatin1Char(')');
            if (!path.isEmpty() && is_local_path(path))
                body += QLatin1Char('\n') + text("Double-click to open its folder", "Nhấp đúp để mở thư mục chứa file");
        }
        auto *item = new QListWidgetItem(who + QStringLiteral("  ") + time + QLatin1Char('\n') + body, g_chat_lines);
        item->setData(Qt::UserRole, path);
        item->setTextAlignment(mine ? Qt::AlignRight : Qt::AlignLeft);
        if (!mine) {
            from_others = true;
            last_from = who;
            last_text = body;
        }
    }
    // What the list keeps is bounded, like what it has seen.
    while (g_chat_lines->count() > 500)
        delete g_chat_lines->takeItem(0);
    if (g_chat_seen.size() > 5000)
        g_chat_seen.clear();
    g_chat_lines->scrollToBottom();
    if (from_others) {
        const bool was_hidden = !g_chat->isVisible();
        show_chat_window(false);
        if (was_hidden || !g_chat->isActiveWindow())
            tray_show_message(last_from, last_text.left(200), 6000);
    }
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
    QAction *status = menu->addAction(text("You are asked before anyone connects without the password",
                                           "Bạn sẽ được hỏi trước khi ai đó kết nối mà không có mật khẩu"));
    status->setEnabled(false);
    menu->addSeparator();
    QAction *chat = menu->addAction(text("Chat with the people watching this computer", "Trò chuyện với người đang xem máy này"));
    QAction *open = menu->addAction(text("Open the Lunaris web page", "Mở trang web Lunaris"));
    QAction *restart = menu->addAction(text("Restart the agent", "Khởi động lại agent"));
    menu->addSeparator();
    QAction *quit = menu->addAction(text("Exit", "Thoát"));

    QObject::connect(open, &QAction::triggered, [] {
        const QString url = web_url();
        if (!url.isEmpty())
            QDesktopServices::openUrl(QUrl(url));
    });
    QObject::connect(chat, &QAction::triggered, [] { show_chat_window(true); });
    QObject::connect(restart, &QAction::triggered, [] { lunaris_helper_restart(); });
    QObject::connect(quit, &QAction::triggered, [] { QApplication::quit(); });

    g_tray = new QSystemTrayIcon(QIcon(QStringLiteral(":/icons/icon.png")));
    g_tray->setToolTip(QStringLiteral("Lunaris Agent"));
    g_tray->setContextMenu(menu);
    // A left click shows the same menu (Windows gives it only the right).
    QObject::connect(g_tray, &QSystemTrayIcon::activated, [menu](QSystemTrayIcon::ActivationReason reason) {
        if (reason == QSystemTrayIcon::Trigger)
            menu->popup(QCursor::pos());
    });

    // Shown while an agent lets this helper answer; what it offers follows.
    auto refresh = [open, restart, chat] {
        const bool connected = lunaris_helper_connected();
        chat->setEnabled(connected && lunaris_helper_chat_available());
        open->setEnabled(connected && !web_url().isEmpty());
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

    // The chat's lines, as they come.
    auto *chat_timer = new QTimer(g_tray);
    QObject::connect(chat_timer, &QTimer::timeout, [] { chat_poll(); });
    chat_timer->start(300);
}

void tray_show_message(const QString &title, const QString &message, int timeout_ms) {
    if (g_tray && g_tray->isVisible() && QSystemTrayIcon::supportsMessages())
        g_tray->showMessage(title, message, QSystemTrayIcon::Information, timeout_ms);
}

int exec_widgets_application() {
    return QApplication::exec();
}
