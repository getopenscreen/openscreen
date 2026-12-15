#include "wasapi_packet_gap.h"

#include <cstdint>
#include <cstdio>

namespace {

int failures = 0;

void expectEqual(const char* label, uint64_t actual, uint64_t expected) {
    if (actual == expected) {
        return;
    }
    std::printf("FAIL %s: expected %llu, got %llu\n", label,
                static_cast<unsigned long long>(expected),
                static_cast<unsigned long long>(actual));
    ++failures;
}

void expectTrue(const char* label, bool condition) {
    if (condition) {
        return;
    }
    std::printf("FAIL %s\n", label);
    ++failures;
}

constexpr uint64_t kMsHns = 10'000;

}  // namespace

int main() {
    // Packet 0 always carries AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY on Windows;
    // it seeds the tracker and must never emit silence.
    {
        WasapiPacketGapTracker tracker(48000);
        const uint64_t gap = tracker.advance(480, 47'537'280, 1'000'000, true, false);
        expectEqual("first packet with discontinuity emits no gap", gap, 0);
    }

    // Normal 48 kHz device + 48 kHz mix format with realistic +/- 0.02 ms QPC jitter.
    {
        WasapiPacketGapTracker tracker(48000);
        uint64_t devPos = 6'364'800;
        uint64_t qpc = 10'000'000;
        const int64_t jitterHns[] = {0, -100, 200, -100, -100, 100, 100, -100, 0, 0};
        uint64_t totalGap = 0;
        for (int i = 0; i < 100; ++i) {
            totalGap += tracker.advance(480, devPos, qpc, i == 0, false);
            devPos += 480;
            qpc += 10 * kMsHns + jitterHns[i % 10];
        }
        expectEqual("contiguous 48 kHz stream emits no silence", totalGap, 0);
        expectTrue("matching clock does not flag scale mismatch", !tracker.hasDevicePositionScaleMismatch());
    }

    // Regression: Focusrite Scarlett Solo USB running at 192 kHz hardware while
    // WASAPI shared mode hands out 48 kHz (480-frame / 10 ms) packets.
    // `devicePosition` ticks by +1920 per 10 ms while QPC advances by 10 ms.
    {
        WasapiPacketGapTracker tracker(48000);
        uint64_t devPos = 47'537'280;
        uint64_t qpc = 50'000'000;
        uint64_t totalGap = 0;
        for (int i = 0; i < 100; ++i) {
            const int64_t jitter = (i % 3 == 0) ? 200 : ((i % 3 == 1) ? -100 : 0);
            totalGap += tracker.advance(480, devPos, qpc, i == 0, false);
            devPos += 1920;
            qpc += 10 * kMsHns + jitter;
        }
        expectEqual("192 kHz devicePosition with 48 kHz mix emits no silence", totalGap, 0);
        expectTrue("192 kHz / 48 kHz flags devicePosition scale mismatch",
                   tracker.hasDevicePositionScaleMismatch());
    }

    // 96 kHz hardware / 48 kHz mix (exact 2x ratio: devGap == framesAvailable).
    {
        WasapiPacketGapTracker tracker(48000);
        uint64_t devPos = 1000;
        uint64_t qpc = 10'000'000;
        uint64_t totalGap = 0;
        for (int i = 0; i < 20; ++i) {
            totalGap += tracker.advance(480, devPos, qpc, i == 0, false);
            devPos += 960;
            qpc += 10 * kMsHns;
        }
        expectEqual("96 kHz devicePosition with 48 kHz mix emits no silence", totalGap, 0);
        expectTrue("96 kHz / 48 kHz flags devicePosition scale mismatch",
                   tracker.hasDevicePositionScaleMismatch());
    }

    // Real 50 ms dropout on a 192 kHz / 48 kHz stream must emit 50 ms at 48 kHz
    // (2400 frames), not 4x inflated hardware frames (11040).
    {
        WasapiPacketGapTracker tracker(48000);
        expectEqual("seed 192 kHz stream", tracker.advance(480, 1000, 10'000'000, true, false), 0);
        expectEqual("contiguous packet", tracker.advance(480, 2920, 10'100'000, false, false), 0);

        // 60 ms elapsed (10 ms packet + 50 ms dropped), flagged discontinuity.
        const uint64_t flaggedGap = tracker.advance(480, 2920 + 11'520, 10'700'000, true, false);
        expectEqual("flagged 50 ms gap on 192 kHz stream is 2400 mix frames", flaggedGap, 2400);

        // Unflagged 50 ms dropout also uses QPC and emits 2400 mix frames.
        const uint64_t unflaggedGap = tracker.advance(480, 2920 + 23'040, 11'300'000, false, false);
        expectEqual("unflagged 50 ms gap on 192 kHz stream is 2400 mix frames", unflaggedGap, 2400);
    }

    // Transient TIMESTAMP_ERROR on a known mismatched stream must neither fall
    // back to the broken devicePosition delta nor poison the following QPC packet.
    {
        WasapiPacketGapTracker tracker(48000);
        expectEqual("seed", tracker.advance(480, 1000, 10'000'000, true, false), 0);
        expectEqual("detect mismatch", tracker.advance(480, 2920, 10'100'000, false, false), 0);
        expectTrue("mismatch detected", tracker.hasDevicePositionScaleMismatch());

        expectEqual("TIMESTAMP_ERROR on mismatched stream emits 0",
                    tracker.advance(480, 4840, 10'200'000, false, true), 0);
        expectEqual("first valid QPC after TIMESTAMP_ERROR emits 0",
                    tracker.advance(480, 6760, 10'300'000, false, false), 0);
        expectEqual("subsequent contiguous packet emits 0",
                    tracker.advance(480, 8680, 10'400'000, false, false), 0);
    }

    // Variable packet sizes (10 ms -> 20 ms -> 10 ms) remain contiguous.
    {
        WasapiPacketGapTracker tracker(48000);
        expectEqual("var pkt 0 (10 ms)", tracker.advance(480, 0, 1'000'000, true, false), 0);
        expectEqual("var pkt 1 (20 ms)", tracker.advance(960, 480, 1'100'000, false, false), 0);
        expectEqual("var pkt 2 (10 ms)", tracker.advance(480, 1440, 1'300'000, false, false), 0);
    }

    // When QPC is never provided (qpcPosition == 0), devicePosition fallback
    // keeps working for real gaps while ignoring <= 1-packet jitter.
    {
        WasapiPacketGapTracker tracker(48000);
        expectEqual("no-qpc seed", tracker.advance(480, 0, 0, true, false), 0);
        expectEqual("no-qpc small jitter ignored", tracker.advance(480, 600, 0, false, false), 0);
        expectEqual("no-qpc large unflagged gap filled", tracker.advance(480, 2080, 0, false, false), 1000);
        expectEqual("no-qpc small flagged gap filled", tracker.advance(480, 2660, 0, true, false), 100);
    }

    // Overflow safety on a multi-hour QPC gap (10 hours at 48 kHz = 1,728,000,000 frames).
    {
        WasapiPacketGapTracker tracker(48000);
        const uint64_t tenHoursHns = 10ULL * 3600ULL * WasapiPacketGapTracker::kHnsPerSecond;
        expectEqual("long gap seed", tracker.advance(480, 0, 10'000'000, true, false), 0);
        const uint64_t longGap = tracker.advance(480, 480, 10'100'000 + tenHoursHns, true, false);
        expectEqual("10-hour gap computed without overflow", longGap, 10ULL * 3600ULL * 48000ULL);
    }

    if (failures > 0) {
        std::printf("%d failure(s)\n", failures);
        return 1;
    }
    std::printf("wasapi_packet_gap_test: all checks passed\n");
    return 0;
}
