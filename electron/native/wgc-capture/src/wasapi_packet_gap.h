#pragma once

#include <algorithm>
#include <cstdint>

/**
 * Computes how many silence frames (at the WASAPI mix format's sample rate)
 * represent a real gap before an `IAudioCaptureClient::GetBuffer` packet.
 *
 * `pu64DevicePosition` is documented as frames from stream start, but some
 * Windows audio drivers (observed on Focusrite Scarlett Solo USB when the
 * hardware endpoint runs at 192 kHz while WASAPI shared mode mixes at 48 kHz)
 * advance `devicePosition` at the hardware rate instead of
 * `mixFormat->nSamplesPerSec` (1920 ticks per 480-frame / 10 ms packet).
 * Slower hardware rates (e.g. 16 kHz headset mics) advance below the mix rate.
 *
 * Each clock maintains an anchor (`at`, `since`): the last accepted packet
 * position and the total mix-format frames emitted (audio plus filled gaps)
 * since that packet. An invalid individual clock only advances `since`.
 * TIMESTAMP_ERROR invalidates both clocks and starts a fresh interval.
 *
 * Clock scale agreement is judged by comparing QPC elapsed time against
 * `devicePosition` elapsed frames over the exact same anchor interval
 * (`qpc_.since == dev_.since`), so small corroborated gaps seen by both clocks
 * stay classified as matched rather than disabling the `devicePosition`
 * fallback.
 */
class WasapiPacketGapTracker {
public:
    static constexpr uint64_t kHnsPerSecond = 10'000'000;
    static constexpr uint32_t kVerdictStreak = 3;
    static constexpr uint32_t kMaxAnchorAgeSeconds = 10;

    enum class DeviceClock : uint8_t {
        Unknown,
        Matched,
        Mismatched,
    };

    explicit WasapiPacketGapTracker(uint32_t sampleRate = 0) : sampleRate_(sampleRate) {}

    void reset(uint32_t sampleRate) {
        *this = WasapiPacketGapTracker(sampleRate);
    }

    DeviceClock deviceClock() const {
        return clock_;
    }

    bool hasDevicePositionScaleMismatch() const {
        return clock_ == DeviceClock::Mismatched;
    }

    uint64_t advance(
        uint32_t framesAvailable,
        uint64_t devicePosition,
        uint64_t qpcPositionHns,
        bool hasDiscontinuity,
        bool hasTimestampError) {
        if (sampleRate_ == 0 || framesAvailable == 0) {
            return 0;
        }

        if (hasTimestampError) {
            // The caller submits this packet immediately. A subsequent valid
            // clock cannot tell how much silence belonged before it. Re-seed
            // both clocks instead of inserting that silence one packet late.
            qpc_ = {};
            dev_ = {};
            return 0;
        }

        // 1. Validate both clocks independently. TIMESTAMP_ERROR invalidates
        //    both pu64QPCPosition and pu64DevicePosition for this packet.
        const bool qpcCandidate = qpcPositionHns != 0;
        bool qpcOk = false;
        uint64_t qpcElapsedFrames = 0;
        uint64_t qpcGapFrames = 0;
        if (qpcCandidate) {
            if (!qpc_.has) {
                qpcOk = true;
            } else {
                const uint64_t sinceHns = framesToHns(qpc_.since, sampleRate_);
                const uint64_t slackFrames = std::min<uint64_t>(qpc_.since, framesAvailable);
                const uint64_t slackHns = framesToHns(slackFrames, sampleRate_) / 2;
                if (qpc_.at <= UINT64_MAX - sinceHns) {
                    const uint64_t expectedQpcHns = qpc_.at + sinceHns;
                    const bool causal = qpcPositionHns > qpc_.at &&
                        (qpcPositionHns >= expectedQpcHns ||
                         (expectedQpcHns - qpcPositionHns) <= slackHns);
                    if (causal) {
                        qpcOk = true;
                        qpcElapsedFrames =
                            hnsToFramesRounded(qpcPositionHns - qpc_.at, sampleRate_);
                        if (qpcPositionHns > expectedQpcHns) {
                            qpcGapFrames =
                                hnsToFramesRounded(qpcPositionHns - expectedQpcHns, sampleRate_);
                        }
                    }
                }
            }
        }
        if (qpcOk) {
            sawValidQpc_ = true;
        }

        const bool devCandidate = devicePosition <= UINT64_MAX - framesAvailable;
        bool devOk = false;
        uint64_t devElapsedFrames = 0;
        uint64_t devGapFrames = 0;
        if (devCandidate) {
            if (!dev_.has) {
                devOk = true;
            } else if (devicePosition > dev_.at) {
                devOk = true;
                devElapsedFrames = devicePosition - dev_.at;
                if (devElapsedFrames > dev_.since) {
                    devGapFrames = devElapsedFrames - dev_.since;
                }
            }
        }

        // 2. Compare both clocks over the same interval (equal `since` guarantees
        //    the same anchor packet because every packet has framesAvailable > 0).
        bool corroborated = false;
        if (qpcOk && devOk && qpc_.has && dev_.has && qpc_.since == dev_.since) {
            const uint64_t diff = qpcElapsedFrames > devElapsedFrames
                ? qpcElapsedFrames - devElapsedFrames
                : devElapsedFrames - qpcElapsedFrames;
            const uint64_t tolerance = jitterFrames() + qpcElapsedFrames / 200;
            corroborated = diff <= tolerance;
            // Skip long idle/sleep spans (> 100 ms gap) so loopback resume doesn't
            // skew the hardware clock-rate verdict.
            if (qpcGapFrames <= sampleRate_ / 10) {
                recordClockEvidence(corroborated, qpcElapsedFrames, devElapsedFrames);
            }
        }

        // 3. Measure the gap using the most reliable available clock.
        uint64_t gapFrames = 0;
        if (corroborated && deviceFallbackTrusted()) {
            // Both clocks agree; devGapFrames is sample-exact without QPC jitter.
            if (hasDiscontinuity || devGapFrames > framesAvailable) {
                gapFrames = devGapFrames;
            }
        } else if (qpcOk && qpc_.has) {
            if (hasDiscontinuity || qpcGapFrames > framesAvailable) {
                gapFrames = qpcGapFrames;
            }
        } else if (devOk && dev_.has && deviceFallbackTrusted()) {
            if (hasDiscontinuity || devGapFrames > framesAvailable) {
                gapFrames = devGapFrames;
            }
        }

        // 4. Advance anchors. Invalid samples never overwrite an anchor; they
        //    only add emitted frames (packet + any filled gap) to `since`.
        const uint64_t emittedFrames = framesAvailable + gapFrames;
        advanceAnchor(qpc_, qpcOk, qpcPositionHns, framesAvailable, emittedFrames);
        advanceAnchor(dev_, devOk, devicePosition, framesAvailable, emittedFrames);
        return gapFrames;
    }

    static uint64_t framesToHns(uint64_t frames, uint32_t sampleRate) {
        const uint64_t wholeSeconds = frames / sampleRate;
        const uint64_t remFrames = frames % sampleRate;
        return wholeSeconds * kHnsPerSecond + (remFrames * kHnsPerSecond) / sampleRate;
    }

private:
    struct Anchor {
        bool has = false;
        uint64_t at = 0;
        uint64_t since = 0;
    };

    static uint64_t hnsToFramesRounded(uint64_t hns, uint32_t sampleRate) {
        const uint64_t wholeSeconds = hns / kHnsPerSecond;
        const uint64_t remHns = hns % kHnsPerSecond;
        return wholeSeconds * sampleRate +
               (remHns * sampleRate + kHnsPerSecond / 2) / kHnsPerSecond;
    }

    void advanceAnchor(
        Anchor& anchor,
        bool valid,
        uint64_t value,
        uint32_t packetFrames,
        uint64_t emittedFrames) {
        if (valid) {
            anchor.has = true;
            anchor.at = value;
            anchor.since = packetFrames;
            return;
        }
        if (!anchor.has) {
            return;
        }
        const uint64_t maxAgeFrames =
            static_cast<uint64_t>(kMaxAnchorAgeSeconds) * sampleRate_;
        if (anchor.since > maxAgeFrames || emittedFrames > maxAgeFrames - anchor.since) {
            anchor = Anchor{};
            return;
        }
        anchor.since += emittedFrames;
    }

    void recordClockEvidence(bool agrees, uint64_t qpcFrames, uint64_t deviceFrames) {
        if (agreeStreak_ == 0) {
            rateQpcFrames_ = 0;
            rateDeviceFrames_ = 0;
        }
        if (agrees) {
            // A 48 kHz device paired with 44.1 kHz PCM drifts by only 39
            // frames in 10 ms. Allow jitter once over the whole observation,
            // rather than granting another millisecond for each packet.
            rateQpcFrames_ += qpcFrames;
            rateDeviceFrames_ += deviceFrames;
        }
        uint32_t& active = agrees ? agreeStreak_ : disagreeStreak_;
        uint32_t& other = agrees ? disagreeStreak_ : agreeStreak_;
        other = 0;
        if (++active == kVerdictStreak) {
            clock_ = agrees && rateDifference() <= jitterFrames() + rateQpcFrames_ / 200
                ? DeviceClock::Matched : DeviceClock::Mismatched;
            active = 0;
        }
    }

    uint64_t rateDifference() const {
        return rateQpcFrames_ > rateDeviceFrames_ ? rateQpcFrames_ - rateDeviceFrames_
                                                  : rateDeviceFrames_ - rateQpcFrames_;
    }

    bool deviceFallbackTrusted() const {
        if (clock_ != DeviceClock::Unknown) {
            return clock_ == DeviceClock::Matched;
        }
        // Until enough packets have arrived, require close agreement, while
        // preserving the device-only path for streams that never offer QPC.
        return !sawValidQpc_ || (agreeStreak_ > 0 && rateDifference() <= 2 + rateQpcFrames_ / 100);
    }

    uint64_t jitterFrames() const {
        const uint64_t oneMs = sampleRate_ / 1000;
        return oneMs > 2 ? oneMs : 2;
    }

    uint32_t sampleRate_ = 0;
    Anchor qpc_{};
    Anchor dev_{};
    DeviceClock clock_ = DeviceClock::Unknown;
    uint32_t agreeStreak_ = 0;
    uint32_t disagreeStreak_ = 0;
    bool sawValidQpc_ = false;
    uint64_t rateQpcFrames_ = 0;
    uint64_t rateDeviceFrames_ = 0;
};
