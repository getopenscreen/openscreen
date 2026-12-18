#pragma once
#include "openscreen_core.h"

OsStatus os_mac_migrate_v2(const char *, size_t, const char *, OsOwnedStr *);

typedef struct OsMacCursor OsMacCursor;
OsMacCursor *os_mac_cursor_create(void);
void os_mac_cursor_destroy(OsMacCursor *);
OsStatus os_mac_narration_step(OsDocument *, OsMacCursor *, const char *, size_t, OsOwnedStr *);

typedef struct OsMacExport OsMacExport;
OsMacExport *os_mac_export_create(void);
void os_mac_export_cancel(const OsMacExport *);
void os_mac_export_destroy(OsMacExport *);
OsStatus os_mac_export_run(const OsMacExport *, const OsDocument *, const char *, size_t, bool, void *, void (*)(void *, uint64_t));
typedef struct OsMacBatch OsMacBatch;
OsMacBatch *os_mac_batch_create(void);
void os_mac_batch_cancel(const OsMacBatch *);
void os_mac_batch_destroy(OsMacBatch *);
OsStatus os_mac_narration_media(OsDocument *, const char *, const char *, bool, bool, const OsMacBatch *, void *, void (*)(void *, const char *), OsOwnedStr *);
OsStatus os_mac_narration_apply(const OsMacBatch *, OsDocument *, OsOwnedStr *);
OsStatus os_mac_presenter(const char *, const char *, OsOwnedStr *);
double os_mac_programme_time(const OsDocument *, double);

typedef struct OsMacSegmenter OsMacSegmenter;
uint32_t os_mac_segmenter_mask_width(void);
uint32_t os_mac_segmenter_mask_height(void);
OsStatus os_mac_segmenter_create(const char *, const char *, OsMacSegmenter **);
void os_mac_segmenter_destroy(OsMacSegmenter *);
OsStatus os_mac_segmenter_segment_bgra(const OsMacSegmenter *, const uint8_t *, uint32_t, uint32_t, size_t, uint8_t *, size_t);
