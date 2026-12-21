#pragma once

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef const char *(*ObsModuleTextFn)(const char *lookup_val);

bool obs_laminar_rust_init(
    void *obs_module,
    const char *config_path_utf8,
    ObsModuleTextFn text_fn);
void obs_laminar_rust_on_finished_loading(void);
void obs_laminar_rust_on_exit(void);
void obs_laminar_rust_shutdown(void);

bool obs_laminar_program_is_enabled(void);
bool obs_laminar_program_set_enabled(bool enabled);
char *obs_laminar_program_get_state_json(void);
bool obs_laminar_program_apply_config_json(const char *json_utf8);
uint32_t obs_laminar_clean_orphans(void);
void obs_laminar_free_string(char *ptr);

#ifdef __cplusplus
}
#endif
