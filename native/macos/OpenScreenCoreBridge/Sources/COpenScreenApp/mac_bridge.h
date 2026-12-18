#pragma once
#include "openscreen_core.h"

typedef struct OsMacCursor OsMacCursor;
OsMacCursor *os_mac_cursor_create(void);
void os_mac_cursor_destroy(OsMacCursor *);
OsStatus os_mac_narration_step(OsDocument *, OsMacCursor *, const char *, size_t, OsOwnedStr *);

typedef struct OsMacExport OsMacExport;
OsMacExport *os_mac_export_create(void);
void os_mac_export_cancel(const OsMacExport *);
void os_mac_export_destroy(OsMacExport *);
OsStatus os_mac_export_run(const OsMacExport *, const OsDocument *, const char *, size_t, bool, void *, void (*)(void *, uint64_t));
OsStatus os_mac_narration_media(OsDocument *, const char *, const char *, bool, OsOwnedStr *);
double os_mac_programme_time(const OsDocument *, double);
