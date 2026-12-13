#include "webcam_preview_shm.h"

#include <atomic>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <string>
#include <vector>

int main() {
    int failures = 0;
    const auto check = [&](const char* label, bool ok) {
        if (!ok) {
            std::printf("FAIL: %s\n", label);
            ++failures;
        }
    };

    // 1. Verify layout constants match the cross-process Rust contract.
    check("header-size-128", sizeof(WebcamPreviewShmHeader) == 128);
    check("slot-meta-size-32", sizeof(WebcamPreviewSlotMeta) == 32);
    check("total-bytes-1843328", kWebcamPreviewShmTotalBytes == 1843328u);
    check("slot0-offset-128", kWebcamPreviewShmSlot0Offset == 128u);
    check("slot1-offset-921728", kWebcamPreviewShmSlot1Offset == 921728u);

    // 2. Verify aspect-preserving downscale sizing rules.
    uint32_t outW = 0, outH = 0;
    check("size-1080p", computeWebcamPreviewShmSize(1920, 1080, outW, outH) && outW == 640 && outH == 360);
    check("size-4k", computeWebcamPreviewShmSize(3840, 2160, outW, outH) && outW == 640 && outH == 360);
    check("size-4x3", computeWebcamPreviewShmSize(640, 480, outW, outH) && outW == 480 && outH == 360);
    check("size-portrait", computeWebcamPreviewShmSize(720, 1280, outW, outH) && outW == 203 && outH == 360);
    check("size-small-no-upscale", computeWebcamPreviewShmSize(320, 240, outW, outH) && outW == 320 && outH == 240);
    check("size-invalid-reject", !computeWebcamPreviewShmSize(0, 100, outW, outH));

    // 3. Open Win32 SHM mapping + auto-reset Event and attach a reader view.
    const DWORD pid = GetCurrentProcessId();
    const std::wstring shmName = L"Local\\openscreen-cam-shm-test-" + std::to_wstring(pid);
    const std::wstring evtName = L"Local\\openscreen-cam-evt-test-" + std::to_wstring(pid);

    // Simulate Rust pre-creating the zero-initialized section and event before writer attaches.
    HANDLE readerMap = CreateFileMappingW(
        INVALID_HANDLE_VALUE, nullptr, PAGE_READWRITE, 0, kWebcamPreviewShmTotalBytes, shmName.c_str());
    check("reader-create-mapping", readerMap != nullptr);
    HANDLE readerEvt = CreateEventW(nullptr, FALSE, FALSE, evtName.c_str());
    check("reader-create-event", readerEvt != nullptr);
    const auto* readerView = static_cast<const uint8_t*>(
        MapViewOfFile(readerMap, FILE_MAP_READ, 0, 0, kWebcamPreviewShmTotalBytes));
    check("reader-map-view", readerView != nullptr);

    WebcamPreviewShmWriter writer;
    check("writer-open", writer.open(shmName, evtName));

    const auto* header = reinterpret_cast<const WebcamPreviewShmHeader*>(readerView);
    check("header-magic", header->magic == kWebcamPreviewShmMagic);
    check("header-version", header->version == kWebcamPreviewShmVersion);
    check("header-slot-bytes", header->slot_bytes == kWebcamPreviewShmSlotBytes);
    check("header-slot0-offset", header->slot0_offset == kWebcamPreviewShmSlot0Offset);
    check("header-slot1-offset", header->slot1_offset == kWebcamPreviewShmSlot1Offset);
    check("header-max-dims", header->max_width == 640 && header->max_height == 360);
    check("header-initial-seq-0", header->seq == 0);

    // 4. Publish Frame 1 (NV12 BT.709 solid red: Y=63, Cb=102, Cr=240) -> slot 0, seq 1.
    constexpr int w1 = 1280, h1 = 720;
    std::vector<uint8_t> nv12Red(static_cast<size_t>(w1) * h1 * 3 / 2);
    std::memset(nv12Red.data(), 63, static_cast<size_t>(w1) * h1);
    for (size_t i = static_cast<size_t>(w1) * h1; i + 1 < nv12Red.size(); i += 2) {
        nv12Red[i] = 102;      // U / Cb
        nv12Red[i + 1] = 240;  // V / Cr
    }
    check("publish-frame-1", writer.publishFrame(nv12Red, w1, h1, true, 123456ULL));
    check("event-signaled-1", WaitForSingleObject(readerEvt, 100) == WAIT_OBJECT_0);
    check("event-auto-reset", WaitForSingleObject(readerEvt, 0) == WAIT_TIMEOUT);

    const uint64_t seq1 = std::atomic_ref<const uint64_t>(header->seq).load(std::memory_order_acquire);
    check("seq-is-1", seq1 == 1);
    check("active-slot-is-0", header->active_slot == 0 && ((seq1 - 1) & 1u) == 0);
    check("slot0-meta",
          header->slots[0].width == 640 && header->slots[0].height == 360 &&
              header->slots[0].stride == 640 * 4 && header->slots[0].format == kWebcamPreviewShmFormatBgra8 &&
              header->slots[0].timestamp_us == 123456ULL && header->slots[0].seq == 1);
    const uint8_t* slot0Px = readerView + header->slot0_offset;
    check("slot0-bt709-red-bgra",
          slot0Px[0] <= 3 && slot0Px[1] <= 3 && slot0Px[2] >= 252 && slot0Px[3] == 255);

    // 5. Publish Frame 2 (BGRA 640x480 blue, scales to 480x360) -> slot 1, seq 2.
    constexpr int w2 = 640, h2 = 480;
    std::vector<uint8_t> bgraBlue(static_cast<size_t>(w2) * h2 * 4, 0);
    for (size_t i = 0; i < bgraBlue.size(); i += 4) {
        bgraBlue[i + 0] = 240;  // B
        bgraBlue[i + 1] = 20;   // G
        bgraBlue[i + 2] = 10;   // R
        bgraBlue[i + 3] = 0;    // Alpha must be forced to 255
    }
    check("publish-frame-2", writer.publishFrame(bgraBlue, w2, h2, false, 234567ULL));
    check("event-signaled-2", WaitForSingleObject(readerEvt, 100) == WAIT_OBJECT_0);

    const uint64_t seq2 = std::atomic_ref<const uint64_t>(header->seq).load(std::memory_order_acquire);
    check("seq-is-2", seq2 == 2);
    check("active-slot-is-1", header->active_slot == 1 && ((seq2 - 1) & 1u) == 1);
    check("slot1-meta",
          header->slots[1].width == 480 && header->slots[1].height == 360 &&
              header->slots[1].stride == 480 * 4 && header->slots[1].timestamp_us == 234567ULL &&
              header->slots[1].seq == 2);
    // Double-buffer isolation: slot 0 pixels & metadata remained intact!
    check("slot0-preserved-during-slot1",
          header->slots[0].seq == 1 && header->slots[0].width == 640 &&
              slot0Px[2] >= 252 && slot0Px[3] == 255);
    const uint8_t* slot1Px = readerView + header->slot1_offset;
    check("slot1-blue-bgra-alpha-opaque",
          slot1Px[0] == 240 && slot1Px[1] == 20 && slot1Px[2] == 10 && slot1Px[3] == 255);

    // 6. Publish Frame 3 via publishBgraWithStride (padded row pitch) -> wraps back to slot 0, seq 3.
    constexpr uint32_t w3 = 320, h3 = 180;
    constexpr int paddedStride = w3 * 4 + 64;
    std::vector<uint8_t> stridedGreen(static_cast<size_t>(paddedStride) * h3, 0);
    for (uint32_t y = 0; y < h3; ++y) {
        uint8_t* row = stridedGreen.data() + static_cast<size_t>(y) * paddedStride;
        for (uint32_t x = 0; x < w3; ++x) {
            row[x * 4 + 0] = 5;
            row[x * 4 + 1] = 250;
            row[x * 4 + 2] = 7;
            row[x * 4 + 3] = 0;
        }
    }
    check("publish-frame-3-strided",
          writer.publishBgraWithStride(stridedGreen.data(), paddedStride, w3, h3, 345678ULL));
    check("event-signaled-3", WaitForSingleObject(readerEvt, 100) == WAIT_OBJECT_0);
    const uint64_t seq3 = std::atomic_ref<const uint64_t>(header->seq).load(std::memory_order_acquire);
    check("seq-is-3-slot-0", seq3 == 3 && header->active_slot == 0 && header->slots[0].seq == 3);
    const uint8_t* lastRowPx = slot0Px + static_cast<size_t>(h3 - 1) * (w3 * 4);
    check("slot0-strided-green",
          lastRowPx[0] == 5 && lastRowPx[1] == 250 && lastRowPx[2] == 7 && lastRowPx[3] == 255);

    writer.close();
    UnmapViewOfFile(readerView);
    CloseHandle(readerEvt);
    CloseHandle(readerMap);

    std::printf("webcam preview shm: %d failures\n", failures);
    return failures ? 1 : 0;
}
