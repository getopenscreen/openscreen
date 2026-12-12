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
struct OsStatus os_ai_providers_json(struct OsOwnedStr *out_json);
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
struct OsStatus os_ai_chat_turn_json(
    struct OsDocument *doc,
    const char *req_json_ptr,
    size_t req_json_len,
    struct OsOwnedStr *out_result_json);
struct OsStatus os_stt_transcribe_json(
    const char *req_json_ptr,
    size_t req_json_len,
    struct OsOwnedStr *out_result_json);
struct OsStatus os_export_plan_json(
    const struct OsDocument *doc,
    const char *cfg_json_ptr,
    size_t cfg_json_len,
    struct OsOwnedStr *out_plan_json);

#ifdef __cplusplus
}
#endif

#endif /* OPENSCREEN_CORE_H */
