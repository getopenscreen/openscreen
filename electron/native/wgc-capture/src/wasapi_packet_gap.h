#pragma once

#include <cstdint>

/**
 * Computes how many silence frames (at the WASAPI mix format's sample rate)
 * should fill a real gap before an `IAudioCaptureClient::GetBuffer` packet.
 *
 * `pu64DevicePosition` is documented as frames from stream start, but some
 * Windows audio drivers (observed on Focusrite Scarlett Solo USB when the
 * hardware endpoint runs at 192 kHz while WASAPI shared mode mixes at 48 kHz)
 * advance `devicePosition` at the hardware rate instead of
 * `mixFormat->nSamplesPerSec` (1920 ticks per 480-frame / 10 ms packet).
 * Comparing `devicePosition - (prevDevicePosition + prevFrames)` against
 * `framesAvailable` then invents a phantom 30 ms gap on every contiguous
 * packet and injects silence between every 10 ms of speech.
 *
 * `pu64QPCPosition` is always in 100 ns units unless `TIMESTAMP_ERROR` is set
 * or it is 0, so comparing it against `lastQpcHns + lastPacketDuration`
 * measures real elapsed gaps regardless of what clock `devicePosition` ticks
 * on. When QPC is unavailable, fall back to `devicePosition` only if QPC has
 * not already shown `devicePosition` advancing in different units.
 */
class WasapiPacketGapTracker {
public:
    static constexpr uint64_t kHnsPerSecond = 10'000'000;

    explicit WasapiPacketGapTracker(uint32_t sampleRate = 0) : sampleRate_(sampleRate) {}

    void reset(uint32_t sampleRate) {
        sampleRate_ = sampleRate;
        hasLastDevicePosition_ = false;
        lastDevicePositionEnd_ = 0;
        hasLastQpc_ = false;
        lastQpcHns_ = 0;
        lastFrames_ = 0;
        devicePositionScaleMismatch_ = false;
    }

    bool hasDevicePositionScaleMismatch() const {
        return devicePositionScaleMismatch_;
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

        const bool qpcValid = !hasTimestampError && qpcPositionHns > 0;
        uint64_t gapFrames = 0;

        if (qpcValid && hasLastQpc_) {
            const uint64_t lastDurationHns = framesToHns(lastFrames_, sampleRate_);
            if (lastQpcHns_ <= UINT64_MAX - lastDurationHns) {
                const uint64_t expectedQpcHns = lastQpcHns_ + lastDurationHns;
                if (qpcPositionHns > expectedQpcHns) {
                    const uint64_t qpcGapHns = qpcPositionHns - expectedQpcHns;
                    const uint64_t qpcGapFrames = hnsToFramesRounded(qpcGapHns, sampleRate_);
                    if (hasDiscontinuity || qpcGapFrames > framesAvailable) {
                        gapFrames = qpcGapFrames;
                    }
                }
            }

            // QPC confirmed this packet arrived continuously, yet `devicePosition`
            // jumped well past the previous packet's mix-format frame count:
            // `devicePosition` is ticking at a different rate than `sampleRate_`.
            if (gapFrames == 0 && !hasDiscontinuity &&
                hasLastDevicePosition_ && devicePosition > lastDevicePositionEnd_ &&
                (devicePosition - lastDevicePositionEnd_) > (lastFrames_ / 2)) {
                devicePositionScaleMismatch_ = true;
            }
        } else if (!devicePositionScaleMismatch_ &&
                   hasLastDevicePosition_ && devicePosition > lastDevicePositionEnd_) {
            const uint64_t devGapFrames = devicePosition - lastDevicePositionEnd_;
            if (hasDiscontinuity || devGapFrames > framesAvailable) {
                gapFrames = devGapFrames;
            }
        }

        if (qpcValid) {
            lastQpcHns_ = qpcPositionHns;
            lastFrames_ = framesAvailable;
            hasLastQpc_ = true;
        } else {
            // Do not bridge QPC across an untrusted timestamp; otherwise the
            // next valid packet would count this packet's duration as a gap.
            hasLastQpc_ = false;
        }

        lastDevicePositionEnd_ = devicePosition + framesAvailable;
        hasLastDevicePosition_ = true;
        return gapFrames;
    }

private:
    static uint64_t framesToHns(uint64_t frames, uint32_t sampleRate) {
        const uint64_t wholeSeconds = frames / sampleRate;
        const uint64_t remFrames = frames % sampleRate;
        return wholeSeconds * kHnsPerSecond + (remFrames * kHnsPerSecond) / sampleRate;
    }

    static uint64_t hnsToFramesRounded(uint64_t hns, uint32_t sampleRate) {
        const uint64_t wholeSeconds = hns / kHnsPerSecond;
        const uint64_t remHns = hns % kHnsPerSecond;
        return wholeSeconds * sampleRate +
               (remHns * sampleRate + kHnsPerSecond / 2) / kHnsPerSecond;
    }

    uint32_t sampleRate_ = 0;
    bool hasLastDevicePosition_ = false;
    uint64_t lastDevicePositionEnd_ = 0;
    bool hasLastQpc_ = false;
    uint64_t lastQpcHns_ = 0;
    uint32_t lastFrames_ = 0;
    bool devicePositionScaleMismatch_ = false;
};
