#include "ProgramOutputDialog.hpp"
#include "obs_laminar_bridge.h"

#include <obs.h>
#include <obs-frontend-api.h>
#include <obs-module.h>
#include <util/platform.h>

#include <QAction>
#include <QPointer>
#include <QString>

OBS_DECLARE_MODULE()
OBS_MODULE_USE_DEFAULT_LOCALE("obs-laminar", "en-US")

MODULE_EXPORT const char *obs_module_name(void)
{
    return "Laminar (Zero-Copy GPU & Audio)";
}

MODULE_EXPORT const char *obs_module_description(void)
{
    return obs_module_text("Description");
}

MODULE_EXPORT const char *obs_module_author(void)
{
    return "Plexus Forge (MarekCodex)";
}

namespace {

bool g_shutting_down = false;
QPointer<ProgramOutputDialog> g_dialog;

void open_program_output_dialog()
{
    if (g_shutting_down) {
        return;
    }
    if (!g_dialog) {
        auto *mw = static_cast<QWidget *>(obs_frontend_get_main_window());
        g_dialog = new ProgramOutputDialog(mw);
        g_dialog->setAttribute(Qt::WA_DeleteOnClose, true);
        QObject::connect(g_dialog, &QObject::destroyed, [] { g_dialog = nullptr; });
    }
    g_dialog->show();
    g_dialog->raise();
    g_dialog->activateWindow();
}

void on_frontend_event(obs_frontend_event event, void *)
{
    if (event == OBS_FRONTEND_EVENT_FINISHED_LOADING) {
        obs_laminar_rust_on_finished_loading();
        if (auto *act = static_cast<QAction *>(
                obs_frontend_add_tools_menu_qaction(obs_module_text("LaminarProgramOutput")))) {
            QObject::connect(act, &QAction::triggered, open_program_output_dialog);
        }
    } else if (event == OBS_FRONTEND_EVENT_EXIT) {
        g_shutting_down = true;
        if (g_dialog) {
            g_dialog->close();
            g_dialog = nullptr;
        }
        obs_laminar_rust_on_exit();
    }
}

} // namespace

bool obs_module_load(void)
{
    g_shutting_down = false;
    QString cfg_path;
    if (char *dir = obs_module_config_path("")) {
        os_mkdirs(dir);
        cfg_path = QString::fromUtf8(dir) + "program-output.json";
        bfree(dir);
    }
    const QByteArray cfg_utf8 = cfg_path.toUtf8();
    if (!obs_laminar_rust_init(obs_current_module(), cfg_utf8.constData(), obs_module_text)) {
        return false;
    }
    obs_frontend_add_event_callback(on_frontend_event, nullptr);
    return true;
}

void obs_module_unload(void)
{
    g_shutting_down = true;
    obs_frontend_remove_event_callback(on_frontend_event, nullptr);
    if (g_dialog) {
        g_dialog->close();
        g_dialog = nullptr;
    }
    obs_laminar_rust_shutdown();
}
