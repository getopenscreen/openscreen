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

    // At 44.1 kHz a 48 kHz device clock differs by only 39 frames per packet.
    // This looks like jitter for a single packet, but adds up across three.
    for (uint64_t clockStep : {441ULL, 480ULL}) {
        WasapiPacketGapTracker tracker(44100);
        for (uint64_t i = 0; i < 4; ++i) {
            expectEqual("44.1 kHz warmup",
                        tracker.advance(441, i * clockStep, 10'000'000 + i * 10 * kMsHns, false, false), 0);
        }
        expectTrue("44.1 kHz scale verdict", tracker.hasDevicePositionScaleMismatch() == (clockStep != 441));
        expectEqual("missing QPC does not invent a 39-frame gap",
                    tracker.advance(441, 4 * clockStep, 0, true, false), 0);
        expectEqual("recover real gap only when fallback is reliable",
                    tracker.advance(441, 5 * clockStep + 42, 0, true, false), clockStep == 441 ? 42 : 0);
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
        uint64_t devPos = 1000;
        uint64_t qpc = 10'000'000;
        for (int i = 0; i < 4; ++i) {
            expectEqual("mismatch warmup", tracker.advance(480, devPos, qpc, i == 0, false), 0);
            devPos += 1920;
            qpc += 10 * kMsHns;
        }
        expectTrue("mismatch detected", tracker.hasDevicePositionScaleMismatch());

        expectEqual("TIMESTAMP_ERROR on mismatched stream emits 0",
                    tracker.advance(480, devPos, qpc, false, true), 0);
        devPos += 1920;
        qpc += 10 * kMsHns;
        expectEqual("first valid QPC after TIMESTAMP_ERROR emits 0",
                    tracker.advance(480, devPos, qpc, false, false), 0);
        devPos += 1920;
        qpc += 10 * kMsHns;
        expectEqual("subsequent contiguous packet emits 0",
                    tracker.advance(480, devPos, qpc, false, false), 0);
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

    // Regression: TIMESTAMP_ERROR with a bogus high devicePosition must be
    // discarded on BOTH clocks (no ~20.8 s silence burst), without poisoning
    // subsequent real gap detection.
    {
        WasapiPacketGapTracker tracker(48000);
        const uint64_t Q = 10'000'000;
        expectEqual("tsErr high-dev seed", tracker.advance(480, 0, Q, true, false), 0);
        expectEqual("tsErr high-dev ignored",
                    tracker.advance(480, 1'000'000, Q + 10 * kMsHns, false, true), 0);
        expectEqual("tsErr high-dev recovery packet emits 0",
                    tracker.advance(480, 960, Q + 20 * kMsHns, false, false), 0);
        expectEqual("tsErr high-dev later 20 ms gap still caught",
                    tracker.advance(480, 2400, Q + 50 * kMsHns, false, false), 960);
    }

    // Same TIMESTAMP_ERROR + bogus high devicePosition on a device-only (qpc=0) stream.
    {
        WasapiPacketGapTracker tracker(48000);
        expectEqual("tsErr no-qpc seed", tracker.advance(480, 0, 0, true, false), 0);
        expectEqual("tsErr no-qpc ignored", tracker.advance(480, 1'000'000, 0, false, true), 0);
        expectEqual("tsErr no-qpc recovery emits 0", tracker.advance(480, 960, 0, false, false), 0);
        expectEqual("tsErr no-qpc later 20 ms gap caught",
                    tracker.advance(480, 2400, 0, false, false), 960);
    }

    // Regression: TIMESTAMP_ERROR with a bogus low devicePosition must not
    // overwrite the device anchor and invent a ~1 s gap on the next packet.
    {
        WasapiPacketGapTracker tracker(48000);
        const uint64_t Q = 10'000'000;
        expectEqual("tsErr low-dev seed", tracker.advance(480, 48'000, Q, true, false), 0);
        expectEqual("tsErr low-dev ignored",
                    tracker.advance(480, 0, Q + 10 * kMsHns, false, true), 0);
        expectEqual("tsErr low-dev recovery emits 0",
                    tracker.advance(480, 48'960, Q + 20 * kMsHns, false, false), 0);
    }

    // Regression: unflagged bogus low devicePosition (valid QPC) must also be
    // discarded rather than overwriting the device anchor and breaking a later
    // qpc=0 packet.
    {
        WasapiPacketGapTracker tracker(48000);
        const uint64_t Q = 10'000'000;
        expectEqual("bogus low-dev seed", tracker.advance(480, 48'000, Q, true, false), 0);
        expectEqual("bogus low-dev discarded",
                    tracker.advance(480, 0, Q + 10 * kMsHns, false, false), 0);
        expectEqual("bogus low-dev next qpc=0 packet emits 0",
                    tracker.advance(480, 48'960, 0, false, false), 0);
    }

    // Regression: Focusrite stream starting with TIMESTAMP_ERROR on packet 0
    // must not fall back to raw devicePosition before a pair has corroborated.
    {
        WasapiPacketGapTracker tracker(48000);
        const uint64_t Q = 10'000'000;
        expectEqual("focusrite pkt0 tsErr", tracker.advance(480, 1000, Q, true, true), 0);
        expectEqual("focusrite pkt1 seeds cleanly",
                    tracker.advance(480, 2920, Q + 10 * kMsHns, false, false), 0);
        expectEqual("focusrite pkt2 qpc=0 does not trust unverified dev",
                    tracker.advance(480, 4840, 0, false, false), 0);
    }

    // Regression: a small 300-frame gap corroborated by BOTH clocks is NOT a
    // clock mismatch and must keep devicePosition fallback working when QPC
    // later becomes unavailable.
    {
        WasapiPacketGapTracker tracker(48000);
        const uint64_t Q = 10'000'000;
        expectEqual("corrob300 seed", tracker.advance(480, 0, Q, true, false), 0);
        expectEqual("corrob300 warm-up", tracker.advance(480, 480, Q + 10 * kMsHns, false, false), 0);
        // 300 frames at 48 kHz = 6.25 ms = 62,500 hns; total elapsed = 780 frames = 162,500 hns.
        expectEqual("corrob300 small unflagged gap emits 0",
                    tracker.advance(480, 1260, Q + 262'500, false, false), 0);
        expectTrue("corrob300 does not flag scale mismatch",
                   !tracker.hasDevicePositionScaleMismatch());
        // Next packet loses QPC and has a real 20 ms (960-frame) gap: 1260 + 480 + 960 = 2700.
        expectEqual("corrob300 later 20 ms qpc=0 gap is still caught",
                    tracker.advance(480, 2700, 0, false, false), 960);
    }

    // Same 300-frame corroborated gap immediately on packet 1 (no warm-up).
    {
        WasapiPacketGapTracker tracker(48000);
        const uint64_t Q = 10'000'000;
        expectEqual("corrob300-nowarm seed", tracker.advance(480, 0, Q, true, false), 0);
        expectEqual("corrob300-nowarm pkt1",
                    tracker.advance(480, 780, Q + 162'500, false, false), 0);
        expectTrue("corrob300-nowarm not mismatched", !tracker.hasDevicePositionScaleMismatch());
        expectEqual("corrob300-nowarm later 20 ms qpc=0 gap caught",
                    tracker.advance(480, 2220, 0, false, false), 960);
    }

    // Regression: flagged corroborated gap sizes from exact devGap (not jittered QPC).
    {
        WasapiPacketGapTracker tracker(48000);
        uint64_t devPos = 0;
        uint64_t qpc = 10'000'000;
        for (int i = 0; i < 5; ++i) {
            expectEqual("corrob-exact warmup", tracker.advance(480, devPos, qpc, i == 0, false), 0);
            devPos += 480;
            qpc += 10 * kMsHns;
        }
        // 100-frame real gap = 20,833 hns, plus +200 hns QPC jitter (~101 frames on QPC).
        expectEqual("corrob-exact flagged gap uses sample-exact devGap",
                    tracker.advance(480, devPos + 100, qpc + 20'833 + 200, true, false), 100);
        expectTrue("corrob-exact stays Matched",
                   tracker.deviceClock() == WasapiPacketGapTracker::DeviceClock::Matched);
    }

    // Regression: backward QPC, equal QPC, or implausibly early QPC must be
    // discarded and never become the baseline for the next packet.
    {
        WasapiPacketGapTracker tracker(48000);
        const uint64_t Q = 10'000'000;
        expectEqual("back-qpc seed", tracker.advance(480, 0, Q, true, false), 0);
        expectEqual("back-qpc pkt1", tracker.advance(480, 480, Q + 10 * kMsHns, false, false), 0);
        expectEqual("back-qpc backward value discarded",
                    tracker.advance(480, 960, Q - 50 * kMsHns, false, false), 0);
        expectEqual("back-qpc next normal packet emits 0",
                    tracker.advance(480, 1440, Q + 30 * kMsHns, false, false), 0);
        expectEqual("back-qpc following packet emits 0",
                    tracker.advance(480, 1920, Q + 40 * kMsHns, false, false), 0);
    }

    {
        WasapiPacketGapTracker tracker(48000);
        const uint64_t Q = 10'000'000;
        expectEqual("eq-qpc seed", tracker.advance(480, 0, Q, true, false), 0);
        expectEqual("eq-qpc stalled value discarded", tracker.advance(480, 480, Q, false, false), 0);
        expectEqual("eq-qpc next normal packet emits 0",
                    tracker.advance(480, 960, Q + 20 * kMsHns, true, false), 0);
    }

    {
        WasapiPacketGapTracker tracker(48000);
        const uint64_t Q = 10'000'000;
        expectEqual("early-qpc seed", tracker.advance(480, 0, Q, true, false), 0);
        expectEqual("early-qpc +1ms discarded",
                    tracker.advance(480, 480, Q + 1 * kMsHns, false, false), 0);
        expectEqual("early-qpc next normal packet emits 0",
                    tracker.advance(480, 960, Q + 20 * kMsHns, true, false), 0);
    }

    // Regression: backward QPC on a flagged discontinuity packet in a matched
    // stream still recovers the real gap via trusted device fallback.
    {
        WasapiPacketGapTracker tracker(48000);
        uint64_t devPos = 0;
        uint64_t qpc = 10'000'000;
        for (int i = 0; i < 4; ++i) {
            expectEqual("back-qpc-disc warmup", tracker.advance(480, devPos, qpc, i == 0, false), 0);
            devPos += 480;
            qpc += 10 * kMsHns;
        }
        expectEqual("back-qpc-disc falls back to matched dev",
                    tracker.advance(480, devPos + 960, qpc - 50 * kMsHns, true, false), 960);
    }

    // A packet with no reliable timestamp has already gone to the mixer.
    // The following packet must not inherit silence from before that packet.
    for (uint64_t gap : {100ULL, 2880ULL}) {
        WasapiPacketGapTracker tracker(48000);
        const uint64_t Q = 10'000'000;
        expectEqual("pend-disc seed", tracker.advance(480, 0, Q, true, false), 0);
        expectEqual("pend-disc unmeasurable tsErr",
                    tracker.advance(480, 480, Q + 10 * kMsHns, true, true), 0);
        const uint64_t resumed = Q + 20 * kMsHns + tracker.framesToHns(gap, 48000);
        expectEqual("no deferred gap after TIMESTAMP_ERROR",
                    tracker.advance(480, 960 + gap, resumed, false, false), 0);
        expectEqual("next independently measurable gap is preserved",
                    tracker.advance(480, 2400 + gap, resumed + 30 * kMsHns, false, false), 960);
    }

    {
        WasapiPacketGapTracker tracker(48000);
        const uint64_t Q = 10'000'000;
        expectEqual("pend-disc-pkt0 tsErr", tracker.advance(480, 0, Q, true, true), 0);
        expectEqual("pend-disc-pkt0 pkt1 seeds",
                    tracker.advance(480, 480, Q + 10 * kMsHns, false, false), 0);
        expectEqual("pend-disc-pkt0 pkt2 jitter emits 0",
                    tracker.advance(480, 960, Q + 20 * kMsHns + 200, false, false), 0);
    }

    // Regression: no double-fill when device fills a gap during a qpc=0 packet
    // and QPC returns on the following packet.
    {
        WasapiPacketGapTracker tracker(48000);
        const uint64_t Q = 10'000'000;
        expectEqual("nodbl seed", tracker.advance(480, 0, Q, true, false), 0);
        expectEqual("nodbl warmup", tracker.advance(480, 480, Q + 10 * kMsHns, false, false), 0);
        // 20 ms (960-frame) gap filled from device while qpc=0.
        expectEqual("nodbl dev fills 960", tracker.advance(480, 1920, 0, false, false), 960);
        // Next packet is 10 ms later (total 40 ms after warmup anchor): already accounted for.
        expectEqual("nodbl qpc return does not double-fill",
                    tracker.advance(480, 2400, Q + 50 * kMsHns, false, false), 0);
    }

    // Regression: a single glitchy devicePosition packet on a matched stream
    // does not latch Mismatched (requires kVerdictStreak consecutive pairs).
    {
        WasapiPacketGapTracker tracker(48000);
        uint64_t devPos = 0;
        uint64_t qpc = 10'000'000;
        for (int i = 0; i < 6; ++i) {
            expectEqual("single-glitch warmup", tracker.advance(480, devPos, qpc, i == 0, false), 0);
            devPos += 480;
            qpc += 10 * kMsHns;
        }
        // One unflagged +1440 device jump while QPC is contiguous.
        devPos += 960;
        expectEqual("single-glitch packet emits 0 via QPC",
                    tracker.advance(480, devPos, qpc, false, false), 0);
        expectTrue("single-glitch stays Matched", !tracker.hasDevicePositionScaleMismatch());
        devPos += 480;
        expectEqual("single-glitch later 20 ms qpc=0 gap still caught",
                    tracker.advance(480, devPos + 960, 0, false, false), 960);
    }

    // Regression: slower hardware clock (16 kHz headset mic with 48 kHz mix,
    // dev advances +160 per 480-frame packet) is also detected as Mismatched.
    {
        WasapiPacketGapTracker tracker(48000);
        uint64_t devPos = 1000;
        uint64_t qpc = 10'000'000;
        uint64_t totalGap = 0;
        for (int i = 0; i < 10; ++i) {
            totalGap += tracker.advance(480, devPos, qpc, i == 0, false);
            devPos += 160;
            qpc += 10 * kMsHns;
        }
        expectEqual("16 kHz / 48 kHz stream emits 0 silence", totalGap, 0);
        expectTrue("16 kHz / 48 kHz latches Mismatched", tracker.hasDevicePositionScaleMismatch());
        expectEqual("16 kHz / 48 kHz disables untrusted qpc=0 fallback",
                    tracker.advance(480, devPos + 3200, 0, false, false), 0);
    }

    // Regression: near-UINT64_MAX devicePosition is rejected without wraparound.
    {
        WasapiPacketGapTracker tracker(48000);
        const uint64_t Q = 10'000'000;
        expectEqual("dev-overflow seed", tracker.advance(480, 0, Q, true, false), 0);
        expectEqual("dev-overflow rejected",
                    tracker.advance(480, UINT64_MAX - 10, Q + 10 * kMsHns, false, false), 0);
        expectEqual("dev-overflow next packet emits 0",
                    tracker.advance(480, 960, Q + 20 * kMsHns, false, false), 0);
    }

    // Regression: stale QPC anchor (> 10 s without valid QPC) is dropped so
    // accumulated crystal drift does not invent a gap when QPC returns.
    {
        WasapiPacketGapTracker tracker(48000);
        const uint64_t Q = 10'000'000;
        expectEqual("stale-anchor seed", tracker.advance(480, 0, Q, true, false), 0);
        uint64_t devPos = 480;
        for (int i = 0; i < 1100; ++i) {
            expectEqual("stale-anchor qpc=0 contiguous",
                        tracker.advance(480, devPos, 0, false, false), 0);
            devPos += 480;
        }
        // 11.01 s + 2 ms crystal drift after seed; anchor expired so re-seeds cleanly.
        expectEqual("stale-anchor QPC return re-seeds without false gap",
                    tracker.advance(480, devPos, Q + 11'010 * kMsHns + 2 * kMsHns, true, false), 0);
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
