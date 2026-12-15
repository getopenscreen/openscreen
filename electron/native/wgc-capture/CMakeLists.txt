cmake_minimum_required(VERSION 3.20)

# The local Windows SDK image used by some contributors can miss gdi32.lib,
# while CMake's default MSVC console template links it unconditionally. This
# helper does not use GDI, so keep the standard library set minimal and explicit.
set(CMAKE_CXX_STANDARD_LIBRARIES
  "kernel32.lib user32.lib shell32.lib ole32.lib oleaut32.lib uuid.lib comdlg32.lib advapi32.lib"
  CACHE STRING "" FORCE)

project(openscreen-wgc-capture LANGUAGES CXX)

# Static CRT (/MT), not CMake's default /MD. With /MD both helpers import
# VCRUNTIME140.dll, VCRUNTIME140_1.dll and MSVCP140.dll, which are NOT part of
# Windows — they come from the Visual C++ Redistributable. Every machine that has
# ever built this repo, or installed almost any other desktop app, already has
# them in System32, so the dependency is invisible in local testing and in CI.
#
# On a clean Windows image it is fatal: the loader kills the process before main()
# and the parent only sees an exit code. Store certification runs on exactly such
# an image and rejected 1.9.1 for it, reporting
#
#   Error: Native Windows capture exited before recording started (code=3221225781)
#
# 3221225781 is 0xC0000135, STATUS_DLL_NOT_FOUND. Recording was impossible on the
# test device while the app itself started fine, because Electron already links
# the CRT statically.
#
# These are standalone processes that share no CRT state with anything, so /MT is
# free: it costs ~100 KB each and removes the dependency instead of obliging us to
# redistribute Microsoft's DLLs beside them. scripts/before-pack.cjs fails the
# build if it ever comes back.
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

add_executable(wgc-capture
  src/audio_sample_utils.cpp
  src/audio_sample_utils.h
  src/capture_session.h
  src/desktop_icon_cover.cpp
  src/desktop_icon_cover.h
  src/dpi_awareness.h
  src/frame_slot_clock.h
  src/realtime_scheduling.h
  src/frame_visibility.cpp
  src/frame_visibility.h
  src/dshow_webcam_capture.cpp
  src/dshow_webcam_capture.h
  src/dxgi_duplication_session.cpp
  src/dxgi_duplication_session.h
  src/main.cpp
  src/mf_encoder.cpp
  src/mf_encoder.h
  src/monitor_utils.cpp
  src/monitor_utils.h
  src/wasapi_device_watcher.cpp
  src/wasapi_device_watcher.h
  src/wasapi_loopback_capture.cpp
  src/wasapi_loopback_capture.h
  src/wasapi_packet_gap.h
  src/wasapi_render_keepalive.cpp
  src/wasapi_render_keepalive.h
  src/webcam_capture.cpp
  src/webcam_format.cpp
  src/webcam_format.h
  src/webcam_capture.h
  src/webcam_preview.h
  src/webcam_preview_bitmap.h
  src/webcam_preview_shm.h
  src/wgc_session.cpp
  src/wgc_session.h
)

target_compile_definitions(wgc-capture PRIVATE
  NOMINMAX
  WIN32_LEAN_AND_MEAN
  _WIN32_WINNT=0x0A00
)

target_compile_options(wgc-capture PRIVATE /EHsc /W4 /utf-8)

target_link_libraries(wgc-capture PRIVATE
  avrt
  d3d11
  dxgi
  gdi32
  mf
  mfplat
  mfreadwrite
  mfuuid
  runtimeobject
  windowsapp
  winmm
)

add_executable(cursor-sampler
  src/cursor-sampler.cpp
  src/dpi_awareness.h
  src/realtime_scheduling.h
)

target_compile_definitions(cursor-sampler PRIVATE
  NOMINMAX
  _WIN32_WINNT=0x0A00
)

target_compile_options(cursor-sampler PRIVATE /EHsc /W4 /utf-8)

target_link_libraries(cursor-sampler PRIVATE
  avrt
  gdi32
  gdiplus
  winmm
)

add_executable(audio_sample_utils_test
  src/audio_sample_utils.cpp
  src/audio_sample_utils.h
  src/audio_sample_utils_test.cpp
)

target_compile_definitions(audio_sample_utils_test PRIVATE
  NOMINMAX
  WIN32_LEAN_AND_MEAN
  _WIN32_WINNT=0x0A00
)

target_compile_options(audio_sample_utils_test PRIVATE /EHsc /W4 /utf-8)

target_link_libraries(audio_sample_utils_test PRIVATE
  avrt
  mf
  mfplat
  mfreadwrite
  mfuuid
  ole32
  winmm
)

add_executable(webcam_format_test
  src/webcam_format.cpp
  src/webcam_format.h
  src/webcam_format_test.cpp
)

target_compile_definitions(webcam_format_test PRIVATE
  NOMINMAX
  WIN32_LEAN_AND_MEAN
  _WIN32_WINNT=0x0A00
)

target_compile_options(webcam_format_test PRIVATE /EHsc /W4 /utf-8)
target_link_libraries(webcam_format_test PRIVATE strmiids)

add_executable(frame_visibility_test
  src/frame_visibility.cpp
  src/frame_visibility.h
  src/frame_visibility_test.cpp
)

target_compile_definitions(frame_visibility_test PRIVATE
  NOMINMAX
  WIN32_LEAN_AND_MEAN
  _WIN32_WINNT=0x0A00
)

target_compile_options(frame_visibility_test PRIVATE /EHsc /W4 /utf-8)

add_executable(frame_slot_clock_test
  src/frame_slot_clock.h
  src/frame_slot_clock_test.cpp
)

target_compile_definitions(frame_slot_clock_test PRIVATE
  NOMINMAX
  WIN32_LEAN_AND_MEAN
  _WIN32_WINNT=0x0A00
)

target_compile_options(frame_slot_clock_test PRIVATE /EHsc /W4 /utf-8)

add_executable(wasapi_packet_gap_test
  src/wasapi_packet_gap.h
  src/wasapi_packet_gap_test.cpp
)

target_compile_definitions(wasapi_packet_gap_test PRIVATE
  NOMINMAX
  WIN32_LEAN_AND_MEAN
  _WIN32_WINNT=0x0A00
)

target_compile_options(wasapi_packet_gap_test PRIVATE /EHsc /W4 /utf-8)

add_executable(webcam_snapshot_test
  src/dshow_webcam_capture.h
  src/webcam_snapshot_test.cpp
)

target_compile_definitions(webcam_snapshot_test PRIVATE
  NOMINMAX
  WIN32_LEAN_AND_MEAN
  _WIN32_WINNT=0x0A00
)

target_compile_options(webcam_snapshot_test PRIVATE /EHsc /W4 /utf-8)

add_executable(mf_encoder_color_test
  src/audio_sample_utils.cpp
  src/audio_sample_utils.h
  src/mf_encoder.cpp
  src/mf_encoder.h
  src/mf_encoder_color_test.cpp
)

target_compile_definitions(mf_encoder_color_test PRIVATE
  NOMINMAX
  WIN32_LEAN_AND_MEAN
  _WIN32_WINNT=0x0A00
)

target_compile_options(mf_encoder_color_test PRIVATE /EHsc /W4 /utf-8)

target_link_libraries(mf_encoder_color_test PRIVATE
  avrt
  d3d11
  dxgi
  mf
  mfplat
  mfreadwrite
  mfuuid
  ole32
  propsys
)

add_executable(webcam_preview_bitmap_test
  src/webcam_preview_bitmap.h
  src/webcam_preview_bitmap_test.cpp
)
target_compile_options(webcam_preview_bitmap_test PRIVATE /EHsc /W4 /utf-8)

add_executable(webcam_preview_shm_test
  src/webcam_preview_shm.h
  src/webcam_preview_shm_test.cpp
)
target_compile_definitions(webcam_preview_shm_test PRIVATE
  NOMINMAX
  WIN32_LEAN_AND_MEAN
  _WIN32_WINNT=0x0A00
)
target_compile_options(webcam_preview_shm_test PRIVATE /EHsc /W4 /utf-8)
