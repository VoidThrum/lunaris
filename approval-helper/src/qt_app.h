#ifndef LUNARIS_APPROVAL_QT_APP_H
#define LUNARIS_APPROVAL_QT_APP_H

#include <QString>

// Creates the process-wide QApplication: a QWidgets one, for the tray's
// QSystemTrayIcon and its QMenu.
void create_widgets_application();

// Before create_widgets_application, in the administrator's window: no
// plugins, modules or caches from where the environment or the user's folders
// say.
void trust_only_the_program();

// The tray icon and its menu (shown while an agent is connected): the
// agent's web page, restarting the agent, and leaving this helper.
void create_tray();

// A notification from the tray icon. False where the system shows none.
bool tray_show_message(const QString &title, const QString &text, int timeout_ms);

// Runs the Qt event loop of the application created above.
int exec_widgets_application();

#endif
