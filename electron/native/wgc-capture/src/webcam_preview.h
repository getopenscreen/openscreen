#pragma once

#include "webcam_capture.h"
#include "webcam_preview_bitmap.h"
#include "webcam_preview_shm.h"

#include <condition_variable>
#include <filesystem>
#include <fstream>

// Live webcam preview publisher:
// - High-FPS path (`shmName` non-empty): publishes EVERY camera frame (30-60 FPS,
//   zero disk I/O) into double-buffered Win32 shared memory and signals `eventName`
//   from both Media Foundation and DirectShow capture paths.
// - Legacy path (`path` non-empty): atomic BMP mailbox updated every 200 ms for
//   Electron v2.5.0 compatibility.
class WebcamPreview {
public:
    WebcamPreview(
        WebcamCapture& capture,
        const std::wstring& path,
        const std::wstring& shmName = {},
        const std::wstring& eventName = {})
        : capture_(capture) {
        if (!shmName.empty()) {
            if (shmWriter_.open(shmName, eventName)) {
                capture_.setShmPreviewWriter(&shmWriter_);
                shmAttached_ = true;
            }
        }
        if (path.empty()) return;
        thread_ = std::thread([this, &capture, path] {
            const std::filesystem::path target(path);
            const std::filesystem::path pending(path + L".tmp");
            uint64_t sequence = 0;
            std::unique_lock lock(mutex_);
            while (!stopped_) {
                lock.unlock();
                WebcamFrameSnapshot frame;
                if (capture.copyLatestFrame(frame, sequence)) {
                    sequence = frame.sequence;
                    const auto bmp = webcamPreviewBitmap(frame.data, frame.width, frame.height, capture.deliversNv12());
                    if (!bmp.empty()) {
                        std::ofstream out(pending, std::ios::binary | std::ios::trunc);
                        out.write(reinterpret_cast<const char*>(bmp.data()), static_cast<std::streamsize>(bmp.size()));
                        out.close();
                        if (out) MoveFileExW(pending.c_str(), target.c_str(), MOVEFILE_REPLACE_EXISTING);
                    }
                }
                lock.lock();
                cv_.wait_for(lock, std::chrono::milliseconds(200), [this] { return stopped_; });
            }
            lock.unlock();
            std::error_code ignored;
            std::filesystem::remove(pending, ignored);
            std::filesystem::remove(target, ignored);
        });
    }
    ~WebcamPreview() {
        // Detach the SHM writer under WebcamCapture's preview mutex BEFORE
        // closing the mapping so no capture thread can write into unmapped RAM.
        if (shmAttached_) {
            capture_.setShmPreviewWriter(nullptr);
            shmAttached_ = false;
        }
        { std::lock_guard lock(mutex_); stopped_ = true; }
        cv_.notify_all();
        if (thread_.joinable()) thread_.join();
        shmWriter_.close();
    }
    WebcamPreview(const WebcamPreview&) = delete;
    WebcamPreview& operator=(const WebcamPreview&) = delete;
private:
    WebcamCapture& capture_;
    WebcamPreviewShmWriter shmWriter_;
    bool shmAttached_ = false;
    std::mutex mutex_;
    std::condition_variable cv_;
    bool stopped_ = false;
    std::thread thread_;
};
