#ifndef OPENSCREEN_APP_H
#define OPENSCREEN_APP_H

/* Generated contract matching crates/openscreen-app/src/ffi.rs and cbindgen.toml */

#include "openscreen_core.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct OsMcpRuntime OsMcpRuntime;
typedef struct OsAcpController OsAcpController;
typedef struct OsShareJob OsShareJob;

const char *os_app_version(void);

struct OsStatus os_app_default_config_dir(struct OsOwnedStr *out_path);
struct OsStatus os_app_default_recordings_dir(
    const char *config_dir_ptr,
    size_t config_dir_len,
    struct OsOwnedStr *out_path);

struct OsStatus os_app_theme_tokens_json(
    bool dark_mode,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_design_profile_json(
    const char *platform_ptr,
    size_t platform_len,
    bool dark_mode,
    bool reduce_transparency,
    bool high_contrast,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_supported_locales_json(struct OsOwnedStr *out_json);
struct OsStatus os_app_locale_bundle_json(
    const char *locales_dir_ptr,
    size_t locales_dir_len,
    const char *locale_ptr,
    size_t locale_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_lucide_icon_shapes_json(
    const char *icon_name_ptr,
    size_t icon_name_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_studio_presets_json(struct OsOwnedStr *out_json);

struct OsStatus os_app_presets_list_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_presets_create_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    const char *name_ptr,
    size_t name_len,
    const char *appearance_json_ptr,
    size_t appearance_json_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_presets_rename_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    const char *id_ptr,
    size_t id_len,
    const char *new_name_ptr,
    size_t new_name_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_presets_update_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    const char *id_ptr,
    size_t id_len,
    const char *appearance_json_ptr,
    size_t appearance_json_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_presets_delete(
    const char *config_dir_ptr,
    size_t config_dir_len,
    const char *id_ptr,
    size_t id_len);
struct OsStatus os_app_presets_set_default(
    const char *config_dir_ptr,
    size_t config_dir_len,
    const char *id_ptr,
    size_t id_len);

struct OsStatus os_app_shortcuts_load_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_shortcuts_save_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    const char *shortcuts_json_ptr,
    size_t shortcuts_json_len);
struct OsStatus os_app_shortcuts_rebind_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    const char *action_json_ptr,
    size_t action_json_len,
    const char *binding_json_ptr,
    size_t binding_json_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_shortcuts_reset_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    struct OsOwnedStr *out_json);

struct OsStatus os_app_settings_load_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_settings_save_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    const char *settings_json_ptr,
    size_t settings_json_len);
struct OsStatus os_app_probe_stt_json(
    const char *models_dir_ptr,
    size_t models_dir_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_curated_models_json(
    const char *provider_ptr,
    size_t provider_len,
    struct OsOwnedStr *out_json);

struct OsStatus os_app_chat_load_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    const char *project_id_ptr,
    size_t project_id_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_chat_save_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    const char *project_id_ptr,
    size_t project_id_len,
    const char *store_json_ptr,
    size_t store_json_len);
struct OsStatus os_app_chat_compact_json(
    const char *store_json_ptr,
    size_t store_json_len,
    struct OsOwnedStr *out_json);

struct OsStatus os_app_copy_region_json(
    const struct OsDocument *doc,
    const char *id_ptr,
    size_t id_len,
    struct OsOwnedStr *out_json);

struct OsStatus os_app_transcript_words_json(
    const struct OsDocument *doc,
    const char *lane_ptr,
    size_t lane_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_transcript_set_word(
    struct OsDocument *doc,
    const char *asset_id_ptr,
    size_t asset_id_len,
    const char *word_id_ptr,
    size_t word_id_len,
    const char *text_ptr,
    size_t text_len);
struct OsStatus os_app_transcript_revert_word(
    struct OsDocument *doc,
    const char *asset_id_ptr,
    size_t asset_id_len,
    const char *word_id_ptr,
    size_t word_id_len);
struct OsStatus os_app_transcript_toggle_trim_span(
    struct OsDocument *doc,
    const char *asset_id_ptr,
    size_t asset_id_len,
    double start_sec,
    double end_sec,
    const char *reason_ptr,
    size_t reason_len);
struct OsStatus os_app_transcript_cut_fillers(
    struct OsDocument *doc,
    size_t *out_added);
struct OsStatus os_app_transcript_cut_silences(
    struct OsDocument *doc,
    double min_gap_sec,
    size_t *out_added);

typedef char *(*OsMcpSnapshotCb)(void *ctx);
typedef char *(*OsMcpApplyCb)(
    void *ctx,
    uint64_t expected_revision,
    const char *next_doc_json,
    const char *summary);
typedef char *(*OsMcpCaptureCb)(void *ctx, const char *op_json);
typedef void (*OsMcpFreeStrCb)(char *ptr);

struct OsMcpRuntime *os_app_mcp_create(
    const char *projects_dir_ptr,
    size_t projects_dir_len);
void os_app_mcp_destroy(struct OsMcpRuntime *rt);
struct OsStatus os_app_mcp_apply_json(
    struct OsMcpRuntime *rt,
    const char *settings_json_ptr,
    size_t settings_json_len,
    const char *token_ptr,
    size_t token_len,
    struct OsOwnedStr *out_status_json);
struct OsStatus os_app_mcp_status_json(
    const struct OsMcpRuntime *rt,
    struct OsOwnedStr *out_status_json);
void os_app_mcp_stop(struct OsMcpRuntime *rt);
struct OsStatus os_app_mcp_set_live_host(
    struct OsMcpRuntime *rt,
    void *ctx,
    OsMcpSnapshotCb snapshot_cb,
    OsMcpApplyCb apply_cb,
    OsMcpCaptureCb capture_cb,
    OsMcpFreeStrCb free_str_cb);
struct OsStatus os_app_mcp_start_app_channel(
    struct OsMcpRuntime *rt,
    const char *config_dir_ptr,
    size_t config_dir_len);
void os_app_mcp_stop_app_channel(struct OsMcpRuntime *rt);

struct OsStatus os_app_recordings_scan_json(
    const char *dir_ptr,
    size_t dir_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_managed_recordings_json(
    const char *recordings_dir_ptr,
    size_t recordings_dir_len,
    const char *projects_dir_ptr,
    size_t projects_dir_len,
    const struct OsDocument *open_doc,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_open_projects_json(
    const char *recordings_dir_ptr,
    size_t recordings_dir_len,
    const char *projects_dir_ptr,
    size_t projects_dir_len,
    const char *open_path_ptr,
    size_t open_path_len,
    const struct OsDocument *open_doc,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_delete_project_chat(
    const char *config_dir_ptr,
    size_t config_dir_len,
    const char *project_id_ptr,
    size_t project_id_len);
int64_t os_app_low_recording_space_mib(uint64_t free_bytes);
struct OsStatus os_app_diagnostics_zip(
    const char *snapshot_json_ptr,
    size_t snapshot_json_len,
    struct OsOwnedBytes *out_zip_bytes);
struct OsStatus os_app_resolve_scene_assets_json(
    const char *scene_json_ptr,
    size_t scene_json_len,
    struct OsOwnedStr *out_scene_json);
struct OsStatus os_app_cursor_themes_json(struct OsOwnedStr *out_json);
struct OsStatus os_app_resolve_bundled_asset(
    const char *rel_ptr,
    size_t rel_len,
    struct OsOwnedStr *out_path);
struct OsStatus os_app_plan_auto_zooms_json(
    const char *cursor_json_ptr,
    size_t cursor_json_len,
    double clip_duration_ms,
    const char *clip_id_ptr,
    size_t clip_id_len,
    double clip_timeline_start_sec,
    double clip_source_start_sec,
    struct OsOwnedStr *out_zooms_json);

struct OsStatus os_app_ui_catalogs_json(struct OsOwnedStr *out_json);
struct OsStatus os_app_shortcuts_defaults_json(struct OsOwnedStr *out_json);
struct OsStatus os_app_shortcuts_fixed_conflict_json(
    const char *binding_json_ptr,
    size_t binding_json_len,
    struct OsOwnedStr *out_label);
struct OsStatus os_app_shortcuts_validate_rebind_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    const char *action_json_ptr,
    size_t action_json_len,
    const char *binding_json_ptr,
    size_t binding_json_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_hud_default_bounds_macos_json(
    float win_w,
    float win_h,
    float vis_x,
    float vis_y,
    float vis_w,
    float vis_h,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_marquee_ring_sample_json(
    uint64_t elapsed_ms,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_markers_read_json(
    const char *video_path_ptr,
    size_t video_path_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_markers_write_json(
    const char *video_path_ptr,
    size_t video_path_len,
    const char *entries_json_ptr,
    size_t entries_json_len);
struct OsStatus os_app_markers_project_json(
    const struct OsDocument *doc,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_keystroke_sanitize_json(
    uint64_t t_ms,
    uint16_t raw_vk,
    uint8_t modifiers,
    bool is_secure_input,
    bool is_paused,
    bool is_macos,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_keystrokes_write_json(
    const char *video_path_ptr,
    size_t video_path_len,
    const char *track_json_ptr,
    size_t track_json_len);
struct OsStatus os_app_hotkey_notice_json(
    const char *kind_json_ptr,
    size_t kind_json_len,
    const char *shortcut_ptr,
    size_t shortcut_len,
    const char *locale_ptr,
    size_t locale_len,
    struct OsOwnedStr *out_json);

struct OsStatus os_app_acp_detect_harnesses_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    bool has_fal_key,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_acp_load_config_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_acp_save_config_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    const char *json_ptr,
    size_t json_len);
struct OsStatus os_app_acp_fetch_registry_json(struct OsOwnedStr *out_json);
struct OsStatus os_app_acp_install_opencode(
    const char *config_dir_ptr,
    size_t config_dir_len,
    struct OsOwnedStr *out_path);
struct OsAcpController *os_app_acp_create(
    struct OsMcpRuntime *mcp_rt,
    const char *config_dir_ptr,
    size_t config_dir_len);
void os_app_acp_destroy(struct OsAcpController *acp);
struct OsStatus os_app_acp_connect_json(
    struct OsAcpController *acp,
    const char *req_json_ptr,
    size_t req_json_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_acp_prompt_json(
    struct OsAcpController *acp,
    const char *req_json_ptr,
    size_t req_json_len);
struct OsStatus os_app_acp_cancel(struct OsAcpController *acp);
struct OsStatus os_app_acp_respond_permission_json(
    struct OsAcpController *acp,
    const char *req_json_ptr,
    size_t req_json_len);
struct OsStatus os_app_acp_set_model_json(
    struct OsAcpController *acp,
    const char *model_ptr,
    size_t model_len);
struct OsStatus os_app_acp_set_mode_json(
    struct OsAcpController *acp,
    const char *mode_ptr,
    size_t mode_len);
struct OsStatus os_app_acp_poll_events_json(
    struct OsAcpController *acp,
    struct OsOwnedStr *out_json);
void os_app_acp_disconnect(struct OsAcpController *acp);
struct OsStatus os_app_aec_poll_doc_json(
    const struct OsDocument *doc,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_aec_ensure_doc_json(
    const struct OsDocument *doc,
    struct OsOwnedStr *out_json);

struct OsStatus os_app_detect_audio_silences_json(
    const struct OsDocument *doc,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_clip_waves_viewport_json(
    const struct OsDocument *doc,
    double px_per_sec,
    double visible_start_sec,
    double visible_end_sec,
    bool include_added,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_save_raw_copy(
    const char *src_ptr,
    size_t src_len,
    const char *dst_ptr,
    size_t dst_len);
struct OsStatus os_app_latest_recording_path(
    const char *recordings_dir_ptr,
    size_t recordings_dir_len,
    struct OsOwnedStr *out_path);

struct OsStatus os_app_share_status_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    const char *vault_json_ptr,
    size_t vault_json_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_share_default_quick_export_path(
    const char *exports_root_ptr,
    size_t exports_root_len,
    const char *title_ptr,
    size_t title_len,
    const char *format_ptr,
    size_t format_len,
    struct OsOwnedStr *out_path);
struct OsStatus os_app_share_youtube_description(
    const struct OsDocument *doc,
    struct OsOwnedStr *out_desc);
struct OsStatus os_app_share_import_oauth_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    const char *src_path_ptr,
    size_t src_path_len,
    struct OsOwnedStr *out_client_id);
struct OsStatus os_app_share_history_json(
    const char *config_dir_ptr,
    size_t config_dir_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_share_revoke_json(
    const char *vault_json_ptr,
    size_t vault_json_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_app_share_job_start(
    const char *config_dir_ptr,
    size_t config_dir_len,
    const char *vault_json_ptr,
    size_t vault_json_len,
    const char *req_json_ptr,
    size_t req_json_len,
    struct OsShareJob **out_job);
struct OsStatus os_app_share_job_poll_json(
    const struct OsShareJob *job,
    struct OsOwnedStr *out_json);
void os_app_share_job_cancel(const struct OsShareJob *job);
void os_app_share_job_destroy(struct OsShareJob *job);

#ifdef __cplusplus
}
#endif

#endif /* OPENSCREEN_APP_H */
