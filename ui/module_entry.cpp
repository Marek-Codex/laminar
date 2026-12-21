#include "ProgramOutputDialog.hpp"
#include "obs_laminar_bridge.h"

#include <obs.h>
#include <obs-frontend-api.h>
#include <obs-hotkey.h>
#include <obs-module.h>
#include <util/platform.h>

#include <QAction>
#include <QMetaObject>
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
obs_hotkey_pair_id g_program_hotkey_pair = OBS_INVALID_HOTKEY_PAIR_ID;

void notify_dialog_reload()
{
    if (g_dialog) {
        QMetaObject::invokeMethod(g_dialog, [dlg = g_dialog] {
            if (dlg) {
                dlg->reload_from_backend();
            }
        }, Qt::QueuedConnection);
    }
}

bool hotkey_start_program(void *, obs_hotkey_pair_id, obs_hotkey_t *, bool pressed)
{
    if (!pressed || obs_laminar_program_is_enabled()) {
        return false;
    }
    obs_laminar_program_set_enabled(true);
    notify_dialog_reload();
    return true;
}

bool hotkey_stop_program(void *, obs_hotkey_pair_id, obs_hotkey_t *, bool pressed)
{
    if (!pressed || !obs_laminar_program_is_enabled()) {
        return false;
    }
    obs_laminar_program_set_enabled(false);
    notify_dialog_reload();
    return true;
}

void on_save_event(obs_data_t *save_data, bool saving, void *)
{
    if (g_program_hotkey_pair == OBS_INVALID_HOTKEY_PAIR_ID || !save_data) {
        return;
    }
    if (saving) {
        obs_data_array_t *d0 = nullptr;
        obs_data_array_t *d1 = nullptr;
        obs_hotkey_pair_save(g_program_hotkey_pair, &d0, &d1);
        obs_data_t *obj = obs_data_create();
        obs_data_set_array(obj, "start", d0);
        obs_data_set_array(obj, "stop", d1);
        obs_data_set_obj(save_data, "laminar_program_output_hotkey", obj);
        obs_data_array_release(d0);
        obs_data_array_release(d1);
        obs_data_release(obj);
    } else {
        obs_data_t *obj = obs_data_get_obj(save_data, "laminar_program_output_hotkey");
        if (obj) {
            obs_data_array_t *d0 = obs_data_get_array(obj, "start");
            obs_data_array_t *d1 = obs_data_get_array(obj, "stop");
            obs_hotkey_pair_load(g_program_hotkey_pair, d0, d1);
            obs_data_array_release(d0);
            obs_data_array_release(d1);
            obs_data_release(obj);
        }
    }
}

void unregister_hotkeys()
{
    if (g_program_hotkey_pair != OBS_INVALID_HOTKEY_PAIR_ID) {
        obs_hotkey_pair_unregister(g_program_hotkey_pair);
        g_program_hotkey_pair = OBS_INVALID_HOTKEY_PAIR_ID;
    }
}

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
        if (g_program_hotkey_pair == OBS_INVALID_HOTKEY_PAIR_ID) {
            g_program_hotkey_pair = obs_hotkey_pair_register_frontend(
                "laminar.program_output.start",
                obs_module_text("HotkeyStartProgram"),
                "laminar.program_output.stop",
                obs_module_text("HotkeyStopProgram"),
                hotkey_start_program,
                hotkey_stop_program,
                nullptr,
                nullptr);
        }
        if (auto *act = static_cast<QAction *>(
                obs_frontend_add_tools_menu_qaction(obs_module_text("LaminarProgramOutput")))) {
            QObject::connect(act, &QAction::triggered, open_program_output_dialog);
        }
    } else if (event == OBS_FRONTEND_EVENT_EXIT) {
        g_shutting_down = true;
        unregister_hotkeys();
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
    obs_frontend_add_save_callback(on_save_event, nullptr);
    obs_frontend_add_event_callback(on_frontend_event, nullptr);
    return true;
}

void obs_module_unload(void)
{
    g_shutting_down = true;
    obs_frontend_remove_save_callback(on_save_event, nullptr);
    obs_frontend_remove_event_callback(on_frontend_event, nullptr);
    unregister_hotkeys();
    if (g_dialog) {
        g_dialog->close();
        g_dialog = nullptr;
    }
    obs_laminar_rust_shutdown();
}
