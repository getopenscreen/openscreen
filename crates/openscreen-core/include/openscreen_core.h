#ifndef OPENSCREEN_CORE_H
#define OPENSCREEN_CORE_H

/* Generated contract matching crates/openscreen-core/src/ffi_abi.rs and cbindgen.toml */

#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef enum OsGpuBackend {
    D3D11 = 1,
    Metal = 2,
    VulkanDmabuf = 3,
} OsGpuBackend;

typedef enum OsStatusCode {
    Ok = 0,
    InvalidArgument = 1,
    SchemaMismatch = 2,
    ValidationError = 3,
    IoError = 4,
    NotFound = 5,
    Internal = 6,
} OsStatusCode;

typedef struct OsEngine OsEngine;
typedef struct OsDocument OsDocument;
typedef struct OsStore OsStore;
typedef struct OsHistory OsHistory;
typedef struct OsPerfTelemetry OsPerfTelemetry;
typedef struct OsPlaybackClock OsPlaybackClock;

typedef struct OsGpuSurfaceDesc {
    enum OsGpuBackend backend;
    uint32_t width;
    uint32_t height;
    float scale_factor;
    void *native_handle;
    void *device_handle;
} OsGpuSurfaceDesc;

typedef struct OsViewportRect {
    float x;
    float y;
    float width;
    float height;
    float scale;
} OsViewportRect;

typedef struct OsOwnedStr {
    char *ptr;
    size_t len;
    size_t cap;
} OsOwnedStr;

typedef struct OsOwnedBytes {
    uint8_t *ptr;
    size_t len;
    size_t cap;
} OsOwnedBytes;

typedef struct OsStatus {
    enum OsStatusCode code;
    struct OsOwnedStr message;
} OsStatus;

const char *os_core_version(void);

struct OsEngine *os_engine_create(void);
void os_engine_destroy(struct OsEngine *engine);

void os_str_free(struct OsOwnedStr s);
void os_bytes_free(struct OsOwnedBytes b);

struct OsStatus os_document_parse(
    const char *json_ptr,
    size_t json_len,
    struct OsDocument **out_doc);
void os_document_destroy(struct OsDocument *doc);
struct OsStatus os_document_to_json(
    const struct OsDocument *doc,
    struct OsOwnedStr *out_json);
struct OsStatus os_document_build_scene_json(
    const struct OsDocument *doc,
    uint32_t width,
    uint32_t height,
    double fps,
    struct OsOwnedStr *out_json);
struct OsStatus os_document_resolve_native_position(
    const struct OsDocument *doc,
    double raw_sec,
    int32_t *out_clip_index,
    double *out_source_sec);

struct OsStatus os_store_open(
    const char *dir_ptr,
    size_t dir_len,
    struct OsStore **out_store);
void os_store_destroy(struct OsStore *store);
struct OsStatus os_store_list_projects_json(
    const struct OsStore *store,
    struct OsOwnedStr *out_json);
struct OsStatus os_store_create_project(
    const struct OsStore *store,
    const char *title_ptr,
    size_t title_len,
    struct OsDocument **out_doc);
struct OsStatus os_store_load_project(
    const struct OsStore *store,
    const char *id_ptr,
    size_t id_len,
    struct OsDocument **out_doc);
struct OsStatus os_store_save_document(
    const struct OsStore *store,
    struct OsDocument *doc);
struct OsStatus os_store_checkpoint_create_json(
    const struct OsStore *store,
    const struct OsDocument *doc,
    struct OsOwnedStr *out_json);

struct OsStatus os_stt_model_manifest_json(struct OsOwnedStr *out_json);
struct OsStatus os_migrate_safestorage_json(
    const char *user_data_ptr,
    size_t user_data_len,
    const char *handoff_ptr,
    size_t handoff_len,
    bool dry_run,
    struct OsOwnedStr *out_report_json);

struct OsStatus os_audio_resolve_mix_json(
    const struct OsDocument *doc,
    double timeline_sec,
    bool mute_recording,
    struct OsOwnedStr *out_json);
struct OsStatus os_surface_compute_viewport(
    float container_w,
    float container_h,
    float scene_w,
    float scene_h,
    float padding_px,
    struct OsViewportRect *out_rect);
struct OsStatus os_surface_validate_zero_copy(const struct OsGpuSurfaceDesc *desc);

struct OsHistory *os_history_create(void);
void os_history_destroy(struct OsHistory *history);
struct OsStatus os_command_apply_json(
    struct OsDocument *doc,
    struct OsHistory *history,
    const char *cmd_json_ptr,
    size_t cmd_json_len,
    struct OsOwnedStr *out_result_json);
struct OsStatus os_undo(
    struct OsDocument *doc,
    struct OsHistory *history,
    struct OsOwnedStr *out_label);
struct OsStatus os_redo(
    struct OsDocument *doc,
    struct OsHistory *history,
    struct OsOwnedStr *out_label);
struct OsStatus os_stt_transcribe_json(
    const char *req_json_ptr,
    size_t req_json_len,
    struct OsOwnedStr *out_result_json);
struct OsStatus os_export_plan_json(
    const struct OsDocument *doc,
    const char *cfg_json_ptr,
    size_t cfg_json_len,
    struct OsOwnedStr *out_plan_json);

struct OsPerfTelemetry *os_perf_create_from_env(void);
struct OsPerfTelemetry *os_perf_create_with_path(
    const char *path_ptr,
    size_t path_len);
void os_perf_destroy(struct OsPerfTelemetry *perf);
bool os_perf_is_enabled(const struct OsPerfTelemetry *perf);
void os_perf_record_ui_frame(
    const struct OsPerfTelemetry *perf,
    double frame_ms,
    bool playing,
    bool scrubbing,
    double timeline_sec,
    double mouse_to_present_ms);
void os_perf_record_a11y_sync(
    const struct OsPerfTelemetry *perf,
    bool during_scrub);
void os_perf_record_video_decode(
    const struct OsPerfTelemetry *perf,
    double decode_ms,
    bool cache_hit,
    bool keyframe_preview,
    int8_t is_hw,
    const char *backend_ptr,
    size_t backend_len);
void os_perf_flush(const struct OsPerfTelemetry *perf);
struct OsStatus os_perf_report_json(
    const struct OsPerfTelemetry *perf,
    struct OsOwnedStr *out_json);

struct OsPlaybackClock *os_clock_create(void);
void os_clock_destroy(struct OsPlaybackClock *clock);
void os_clock_set_audio_active(
    const struct OsPlaybackClock *clock,
    bool active);
bool os_clock_is_audio_active(const struct OsPlaybackClock *clock);
void os_clock_request_seek(
    const struct OsPlaybackClock *clock,
    double sec);
void os_clock_set_playing(
    const struct OsPlaybackClock *clock,
    bool playing,
    double current_sec);
void os_clock_publish_audio_state(
    const struct OsPlaybackClock *clock,
    double heard_sec,
    double written_sec,
    double effective_rate,
    bool playing);
struct OsStatus os_clock_read_heard_state(
    const struct OsPlaybackClock *clock,
    double *out_heard_sec,
    bool *out_playing);

void os_audio_voice_enhance_constants(
    float *out_hpf_hz,
    float *out_boost);

typedef struct OsVoiceEnhanceHandle OsVoiceEnhanceHandle;
struct OsVoiceEnhanceHandle *os_voice_enhance_create(float sample_rate_hz);
void os_voice_enhance_warm_up(struct OsVoiceEnhanceHandle *handle, uint32_t channels);
void os_voice_enhance_reset(struct OsVoiceEnhanceHandle *handle);
void os_voice_enhance_process_mono(
    struct OsVoiceEnhanceHandle *handle,
    float *samples,
    size_t sample_count);
void os_voice_enhance_process_interleaved_stereo(
    struct OsVoiceEnhanceHandle *handle,
    float *samples,
    size_t sample_count);
void os_voice_enhance_process_planar_stereo(
    struct OsVoiceEnhanceHandle *handle,
    float *left,
    float *right,
    size_t frame_count);
void os_voice_enhance_destroy(struct OsVoiceEnhanceHandle *handle);
void os_audio_mix_planar_stereo_to_mono(
    float *left,
    float *right,
    size_t frame_count);
void os_audio_mix_interleaved_stereo_to_mono(
    float *samples,
    size_t sample_count);
bool os_document_mix_to_mono(const struct OsDocument *doc);
struct OsStatus os_document_loudness_preset_json(
    const struct OsDocument *doc,
    struct OsOwnedStr *out_json);
struct OsStatus os_audio_process_echo_cancellation(
    const char *voice_ptr,
    size_t voice_len,
    const char *system_ptr,
    size_t system_len,
    const char *out_ptr,
    size_t out_len,
    struct OsOwnedStr *out_report_json);
bool os_document_has_aec_reference(const struct OsDocument *doc);
struct OsStatus os_style_one_color_gradient(
    const char *hex_ptr,
    size_t hex_len,
    struct OsOwnedStr *out_css);
struct OsStatus os_style_gradient_seed_color(
    const char *css_ptr,
    size_t css_len,
    struct OsOwnedStr *out_hex);
struct OsStatus os_style_parse_gradient_json(
    const char *css_ptr,
    size_t css_len,
    struct OsOwnedStr *out_json);
struct OsStatus os_document_output_format_info_json(
    const struct OsDocument *doc,
    struct OsOwnedStr *out_json);
double os_style_resolve_webcam_roundness(
    const char *old_shape_ptr,
    size_t old_shape_len,
    const char *new_shape_ptr,
    size_t new_shape_len,
    double current);
struct OsStatus os_document_timeline_pills_json(
    const struct OsDocument *doc,
    struct OsOwnedStr *out_json);
/* Percent of the box the annotation is measured against, see ffi_abi.rs. */
typedef struct OsAnnotationGeometry {
    double x;
    double y;
    double width;
    double height;
    double font_size;
} OsAnnotationGeometry;
struct OsStatus os_annotation_drawn_rect(
    const struct OsDocument *doc,
    const char *id_ptr,
    size_t id_len,
    double aspect,
    struct OsAnnotationGeometry *out);
struct OsStatus os_annotation_drag(
    const struct OsDocument *doc,
    const char *id_ptr,
    size_t id_len,
    const struct OsAnnotationGeometry *start,
    int8_t handle_x,
    int8_t handle_y,
    double dx,
    double dy,
    double aspect,
    struct OsAnnotationGeometry *out);
struct OsStatus os_document_transport_clock_json(
    const struct OsDocument *doc,
    double raw_sec,
    bool output_mode,
    struct OsOwnedStr *out_json);
size_t os_document_transcript_silence_count(const struct OsDocument *doc);
struct OsStatus os_document_clone_with_made_with_credit(
    const struct OsDocument *doc,
    struct OsDocument **out_doc);
struct OsStatus os_export_made_with_share_url(struct OsOwnedStr *out_url);
struct OsStatus os_lut_list_builtins_json(struct OsOwnedStr *out_json);
struct OsStatus os_lut_validate_cube_file(
    const char *path_ptr,
    size_t path_len,
    struct OsOwnedStr *out_summary_json);

#ifdef __cplusplus
}
#endif

#endif /* OPENSCREEN_CORE_H */
