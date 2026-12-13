#pragma once

#include <Windows.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <iostream>
#include <span>
#include <string>
#include <vector>

// Double-buffered Win32 shared-memory live webcam preview transport.
// Layout matches the Round 10 Option A contract shared with `openscreen-win`.
constexpr uint32_t kWebcamPreviewShmMagic = 0x4D43534Fu;  // "OSCM" little-endian
constexpr uint32_t kWebcamPreviewShmVersion = 1u;
constexpr uint32_t kWebcamPreviewShmFormatBgra8 = 1u;  // Top-down, unmirrored BGRA8 (B,G,R,A; A=255)
constexpr uint32_t kWebcamPreviewShmMaxWidth = 640u;
constexpr uint32_t kWebcamPreviewShmMaxHeight = 360u;
constexpr uint32_t kWebcamPreviewShmSlotBytes =
    kWebcamPreviewShmMaxWidth * kWebcamPreviewShmMaxHeight * 4u;  // 921,600 bytes
constexpr uint32_t kWebcamPreviewShmHeaderBytes = 128u;
constexpr uint32_t kWebcamPreviewShmSlot0Offset = kWebcamPreviewShmHeaderBytes;
constexpr uint32_t kWebcamPreviewShmSlot1Offset =
    kWebcamPreviewShmHeaderBytes + kWebcamPreviewShmSlotBytes;  // 921,728 bytes
constexpr uint32_t kWebcamPreviewShmTotalBytes =
    kWebcamPreviewShmHeaderBytes + 2u * kWebcamPreviewShmSlotBytes;  // 1,843,328 bytes

struct WebcamPreviewSlotMeta {
    uint32_t width;         // +0  (1..=640)
    uint32_t height;        // +4  (1..=360)
    uint32_t stride;        // +8  (width * 4)
    uint32_t format;        // +12 (1 = BGRA8)
    uint64_t timestamp_us;  // +16 (monotonic steady_clock microseconds)
    uint64_t seq;           // +24 (sequence number of frame in this slot)
};

struct WebcamPreviewShmHeader {
    uint32_t magic;                  // +0  = 0x4D43534F
    uint32_t version;                // +4  = 1
    uint32_t active_slot;            // +8  = 0 or 1 (always == (seq - 1) & 1 when seq > 0)
    uint32_t format;                 // +12 = 1 (BGRA8)
    uint64_t seq;                    // +16 = Atomic monotonic frame counter (0 = no frame yet)
    uint64_t timestamp_us;           // +24 = mirror of active slot timestamp_us
    uint32_t width;                  // +32 = mirror of active slot width
    uint32_t height;                 // +36 = mirror of active slot height
    uint32_t stride;                 // +40 = mirror of active slot stride
    uint32_t slot_bytes;             // +44 = 921600
    uint32_t slot0_offset;           // +48 = 128
    uint32_t slot1_offset;           // +52 = 921728
    uint32_t max_width;              // +56 = 640
    uint32_t max_height;             // +60 = 360
    WebcamPreviewSlotMeta slots[2];  // +64 (slot 0), +96 (slot 1)
};

static_assert(sizeof(WebcamPreviewSlotMeta) == 32, "WebcamPreviewSlotMeta must be 32 bytes");
static_assert(offsetof(WebcamPreviewSlotMeta, width) == 0);
static_assert(offsetof(WebcamPreviewSlotMeta, height) == 4);
static_assert(offsetof(WebcamPreviewSlotMeta, stride) == 8);
static_assert(offsetof(WebcamPreviewSlotMeta, format) == 12);
static_assert(offsetof(WebcamPreviewSlotMeta, timestamp_us) == 16);
static_assert(offsetof(WebcamPreviewSlotMeta, seq) == 24);

static_assert(sizeof(WebcamPreviewShmHeader) == 128, "WebcamPreviewShmHeader must be 128 bytes");
static_assert(offsetof(WebcamPreviewShmHeader, magic) == 0);
static_assert(offsetof(WebcamPreviewShmHeader, version) == 4);
static_assert(offsetof(WebcamPreviewShmHeader, active_slot) == 8);
static_assert(offsetof(WebcamPreviewShmHeader, format) == 12);
static_assert(offsetof(WebcamPreviewShmHeader, seq) == 16);
static_assert(offsetof(WebcamPreviewShmHeader, timestamp_us) == 24);
static_assert(offsetof(WebcamPreviewShmHeader, width) == 32);
static_assert(offsetof(WebcamPreviewShmHeader, height) == 36);
static_assert(offsetof(WebcamPreviewShmHeader, stride) == 40);
static_assert(offsetof(WebcamPreviewShmHeader, slot_bytes) == 44);
static_assert(offsetof(WebcamPreviewShmHeader, slot0_offset) == 48);
static_assert(offsetof(WebcamPreviewShmHeader, slot1_offset) == 52);
static_assert(offsetof(WebcamPreviewShmHeader, max_width) == 56);
static_assert(offsetof(WebcamPreviewShmHeader, max_height) == 60);
static_assert(offsetof(WebcamPreviewShmHeader, slots) == 64);
static_assert(kWebcamPreviewShmTotalBytes == 1843328u);

inline uint64_t webcamPreviewNowUs() {
    return static_cast<uint64_t>(
        std::chrono::duration_cast<std::chrono::microseconds>(
            std::chrono::steady_clock::now().time_since_epoch())
            .count());
}

// Fits (srcWidth, srcHeight) into (640, 360) preserving aspect ratio without
// upscaling. Returns false for invalid dimensions.
inline bool computeWebcamPreviewShmSize(
    int srcWidth,
    int srcHeight,
    uint32_t& outWidth,
    uint32_t& outHeight) {
    if (srcWidth < 2 || srcHeight < 2 || srcWidth > 16384 || srcHeight > 16384) {
        return false;
    }
    if (static_cast<uint32_t>(srcWidth) <= kWebcamPreviewShmMaxWidth &&
        static_cast<uint32_t>(srcHeight) <= kWebcamPreviewShmMaxHeight) {
        outWidth = static_cast<uint32_t>(srcWidth);
        outHeight = static_cast<uint32_t>(srcHeight);
        return true;
    }
    const int64_t lhs = static_cast<int64_t>(srcWidth) * kWebcamPreviewShmMaxHeight;
    const int64_t rhs = static_cast<int64_t>(srcHeight) * kWebcamPreviewShmMaxWidth;
    if (lhs >= rhs) {
        outWidth = kWebcamPreviewShmMaxWidth;
        const int64_t scaledH = (static_cast<int64_t>(srcHeight) * kWebcamPreviewShmMaxWidth + srcWidth / 2) / srcWidth;
        outHeight = static_cast<uint32_t>(std::clamp<int64_t>(scaledH, 1, kWebcamPreviewShmMaxHeight));
    } else {
        outHeight = kWebcamPreviewShmMaxHeight;
        const int64_t scaledW = (static_cast<int64_t>(srcWidth) * kWebcamPreviewShmMaxHeight + srcHeight / 2) / srcHeight;
        outWidth = static_cast<uint32_t>(std::clamp<int64_t>(scaledW, 1, kWebcamPreviewShmMaxWidth));
    }
    return true;
}

class WebcamPreviewShmWriter {
public:
    WebcamPreviewShmWriter() = default;
    ~WebcamPreviewShmWriter() {
        close();
    }

    WebcamPreviewShmWriter(const WebcamPreviewShmWriter&) = delete;
    WebcamPreviewShmWriter& operator=(const WebcamPreviewShmWriter&) = delete;

    bool open(const std::wstring& shmName, const std::wstring& eventName) {
        close();
        if (shmName.empty()) {
            return false;
        }
        mapping_ = CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            nullptr,
            PAGE_READWRITE,
            0,
            kWebcamPreviewShmTotalBytes,
            shmName.c_str());
        if (!mapping_) {
            std::cerr << "WARNING: CreateFileMappingW(webcam preview SHM) failed (err="
                      << GetLastError() << ")" << std::endl;
            return false;
        }
        void* view = MapViewOfFile(mapping_, FILE_MAP_ALL_ACCESS, 0, 0, kWebcamPreviewShmTotalBytes);
        if (!view) {
            std::cerr << "WARNING: MapViewOfFile(webcam preview SHM) failed (err="
                      << GetLastError() << ")" << std::endl;
            CloseHandle(mapping_);
            mapping_ = nullptr;
            return false;
        }
        base_ = static_cast<uint8_t*>(view);

        if (!eventName.empty()) {
            event_ = CreateEventW(nullptr, FALSE, FALSE, eventName.c_str());
            if (!event_) {
                std::cerr << "WARNING: CreateEventW(webcam preview event) failed (err="
                          << GetLastError() << ")" << std::endl;
            }
        }

        auto* header = reinterpret_cast<WebcamPreviewShmHeader*>(base_);
        // Initialize static fields before publishing `magic` so a racing reader
        // never observes a valid magic with zeroed offsets.
        std::atomic_ref<uint64_t>(header->seq).store(0, std::memory_order_relaxed);
        header->version = kWebcamPreviewShmVersion;
        header->active_slot = 0;
        header->format = kWebcamPreviewShmFormatBgra8;
        header->timestamp_us = 0;
        header->width = 0;
        header->height = 0;
        header->stride = 0;
        header->slot_bytes = kWebcamPreviewShmSlotBytes;
        header->slot0_offset = kWebcamPreviewShmSlot0Offset;
        header->slot1_offset = kWebcamPreviewShmSlot1Offset;
        header->max_width = kWebcamPreviewShmMaxWidth;
        header->max_height = kWebcamPreviewShmMaxHeight;
        std::memset(header->slots, 0, sizeof(header->slots));
        std::atomic_ref<uint32_t>(header->magic).store(
            kWebcamPreviewShmMagic, std::memory_order_release);
        localSeq_ = 0;
        return true;
    }

    void close() {
        if (base_) {
            UnmapViewOfFile(base_);
            base_ = nullptr;
        }
        if (mapping_) {
            CloseHandle(mapping_);
            mapping_ = nullptr;
        }
        if (event_) {
            CloseHandle(event_);
            event_ = nullptr;
        }
        localSeq_ = 0;
    }

    bool isOpen() const {
        return base_ != nullptr;
    }

    // Publishes a contiguous NV12 or BGRA8 frame (stride == srcWidth for NV12,
    // srcWidth * 4 for BGRA8), scaling down into <= 640x360 BGRA8 in-place in
    // the inactive SHM slot.
    bool publishFrame(
        std::span<const uint8_t> frame,
        int srcWidth,
        int srcHeight,
        bool nv12,
        uint64_t timestampUs) {
        if (!base_) {
            return false;
        }
        if (nv12 && ((srcWidth % 2) != 0 || (srcHeight % 2) != 0)) {
            return false;
        }
        uint32_t outW = 0;
        uint32_t outH = 0;
        if (!computeWebcamPreviewShmSize(srcWidth, srcHeight, outW, outH)) {
            return false;
        }
        const size_t required = nv12
            ? static_cast<size_t>(srcWidth) * static_cast<size_t>(srcHeight) * 3u / 2u
            : static_cast<size_t>(srcWidth) * static_cast<size_t>(srcHeight) * 4u;
        if (frame.size() < required) {
            return false;
        }

        const uint64_t nextSeq = localSeq_ + 1;
        const uint32_t slot = static_cast<uint32_t>((nextSeq - 1) & 1u);
        uint8_t* dst = base_ + (slot == 0 ? kWebcamPreviewShmSlot0Offset : kWebcamPreviewShmSlot1Offset);

        if (sxTable_.size() != outW) {
            sxTable_.resize(outW);
        }
        for (uint32_t x = 0; x < outW; ++x) {
            sxTable_[x] = static_cast<int>(static_cast<uint64_t>(x) * static_cast<uint64_t>(srcWidth) / outW);
        }

        const uint8_t* src = frame.data();
        if (nv12) {
            const uint8_t* uvBase = src + static_cast<size_t>(srcWidth) * static_cast<size_t>(srcHeight);
            for (uint32_t y = 0; y < outH; ++y) {
                const int sy = static_cast<int>(static_cast<uint64_t>(y) * static_cast<uint64_t>(srcHeight) / outH);
                const uint8_t* yRow = src + static_cast<size_t>(sy) * static_cast<size_t>(srcWidth);
                const uint8_t* uvRow = uvBase + static_cast<size_t>(sy / 2) * static_cast<size_t>(srcWidth);
                uint8_t* outRow = dst + static_cast<size_t>(y) * static_cast<size_t>(outW) * 4u;
                for (uint32_t x = 0; x < outW; ++x) {
                    const int sx = sxTable_[x];
                    const int yy = std::max(0, static_cast<int>(yRow[sx]) - 16);
                    const int uvIdx = sx & ~1;
                    const int u = static_cast<int>(uvRow[uvIdx]) - 128;
                    const int v = static_cast<int>(uvRow[uvIdx + 1]) - 128;
                    // BT.709 limited-range YUV -> full-range BGRA
                    outRow[x * 4 + 0] = static_cast<uint8_t>(std::clamp((298 * yy + 541 * u + 128) >> 8, 0, 255));
                    outRow[x * 4 + 1] = static_cast<uint8_t>(std::clamp((298 * yy - 55 * u - 136 * v + 128) >> 8, 0, 255));
                    outRow[x * 4 + 2] = static_cast<uint8_t>(std::clamp((298 * yy + 459 * v + 128) >> 8, 0, 255));
                    outRow[x * 4 + 3] = 255;
                }
            }
        } else if (static_cast<uint32_t>(srcWidth) == outW && static_cast<uint32_t>(srcHeight) == outH) {
            const size_t totalBytes = static_cast<size_t>(outW) * static_cast<size_t>(outH) * 4u;
            std::memcpy(dst, src, totalBytes);
            for (size_t i = 3; i < totalBytes; i += 4) {
                dst[i] = 255;
            }
        } else {
            for (uint32_t y = 0; y < outH; ++y) {
                const int sy = static_cast<int>(static_cast<uint64_t>(y) * static_cast<uint64_t>(srcHeight) / outH);
                const uint8_t* srcRow = src + static_cast<size_t>(sy) * static_cast<size_t>(srcWidth) * 4u;
                uint8_t* outRow = dst + static_cast<size_t>(y) * static_cast<size_t>(outW) * 4u;
                for (uint32_t x = 0; x < outW; ++x) {
                    const uint8_t* sp = srcRow + static_cast<size_t>(sxTable_[x]) * 4u;
                    outRow[x * 4 + 0] = sp[0];
                    outRow[x * 4 + 1] = sp[1];
                    outRow[x * 4 + 2] = sp[2];
                    outRow[x * 4 + 3] = 255;
                }
            }
        }

        commitSlot(slot, nextSeq, outW, outH, timestampUs);
        return true;
    }

    // Publishes an already-downscaled top-down BGRA8 frame with arbitrary row
    // pitch (e.g. a mapped D3D11 staging texture produced by VideoProcessorBlt).
    bool publishBgraWithStride(
        const uint8_t* bgra,
        int srcStride,
        uint32_t width,
        uint32_t height,
        uint64_t timestampUs) {
        if (!base_ || !bgra || width == 0 || height == 0 ||
            width > kWebcamPreviewShmMaxWidth || height > kWebcamPreviewShmMaxHeight) {
            return false;
        }
        const uint32_t dstStride = width * 4u;
        if (srcStride < static_cast<int>(dstStride)) {
            return false;
        }

        const uint64_t nextSeq = localSeq_ + 1;
        const uint32_t slot = static_cast<uint32_t>((nextSeq - 1) & 1u);
        uint8_t* dst = base_ + (slot == 0 ? kWebcamPreviewShmSlot0Offset : kWebcamPreviewShmSlot1Offset);

        for (uint32_t y = 0; y < height; ++y) {
            const uint8_t* srcRow = bgra + static_cast<size_t>(y) * static_cast<size_t>(srcStride);
            uint8_t* dstRow = dst + static_cast<size_t>(y) * static_cast<size_t>(dstStride);
            std::memcpy(dstRow, srcRow, dstStride);
            for (uint32_t x = 0; x < width; ++x) {
                dstRow[x * 4 + 3] = 255;
            }
        }

        commitSlot(slot, nextSeq, width, height, timestampUs);
        return true;
    }

private:
    void commitSlot(uint32_t slot, uint64_t nextSeq, uint32_t width, uint32_t height, uint64_t timestampUs) {
        auto* header = reinterpret_cast<WebcamPreviewShmHeader*>(base_);
        const uint32_t stride = width * 4u;

        WebcamPreviewSlotMeta& meta = header->slots[slot];
        meta.width = width;
        meta.height = height;
        meta.stride = stride;
        meta.format = kWebcamPreviewShmFormatBgra8;
        meta.timestamp_us = timestampUs;
        meta.seq = nextSeq;

        header->width = width;
        header->height = height;
        header->stride = stride;
        header->format = kWebcamPreviewShmFormatBgra8;
        header->timestamp_us = timestampUs;
        std::atomic_ref<uint32_t>(header->active_slot).store(slot, std::memory_order_relaxed);

        // Single atomic Release publish point: readers acquire `seq`, derive
        // `slot = (seq - 1) & 1`, read `slots[slot]` + slot pixels, and verify
        // `seq` is unchanged.
        std::atomic_ref<uint64_t>(header->seq).store(nextSeq, std::memory_order_release);
        localSeq_ = nextSeq;

        if (event_) {
            SetEvent(event_);
        }
    }

    HANDLE mapping_ = nullptr;
    HANDLE event_ = nullptr;
    uint8_t* base_ = nullptr;
    uint64_t localSeq_ = 0;
    std::vector<int> sxTable_;
};
