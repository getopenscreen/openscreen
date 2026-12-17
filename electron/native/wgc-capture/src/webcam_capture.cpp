#include "webcam_capture.h"

#include "frame_visibility.h"
#include "realtime_scheduling.h"
#include "webcam_format.h"
#include "webcam_preview_shm.h"

#include <d3d10.h>
#include <mfapi.h>
#include <mferror.h>
#include <propvarutil.h>

#include <algorithm>
#include <chrono>
#include <cwctype>
#include <iostream>

namespace {

bool envFlagEnabled(const char* name) {
    char raw[16]{};
    const DWORD length = GetEnvironmentVariableA(name, raw, static_cast<DWORD>(sizeof(raw)));
    return length > 0 && length < sizeof(raw) && raw[0] == '1';
}

bool hasVisibleStridedBgra(const uint8_t* bgra, int stride, uint32_t width, uint32_t height) {
    if (!bgra || width == 0 || height == 0 || stride < static_cast<int>(width * 4u)) {
        return false;
    }
    const uint64_t totalPixels = static_cast<uint64_t>(width) * height;
    const uint64_t step = std::max<uint64_t>(1, totalPixels / 4096u);
    uint64_t lumaTotal = 0;
    int maxLuma = 0;
    uint64_t sampled = 0;
    for (uint64_t idx = 0; idx < totalPixels; idx += step) {
        const uint32_t y = static_cast<uint32_t>(idx / width);
        const uint32_t x = static_cast<uint32_t>(idx % width);
        const uint8_t* p = bgra + static_cast<size_t>(y) * static_cast<size_t>(stride) + static_cast<size_t>(x) * 4u;
        const int luma = (p[2] * 54 + p[1] * 183 + p[0] * 19) >> 8;
        lumaTotal += static_cast<uint64_t>(luma);
        maxLuma = std::max(maxLuma, luma);
        sampled += 1;
    }
    const uint64_t avgLuma = sampled > 0 ? lumaTotal / sampled : 0;
    return maxLuma > 24 || avgLuma > 4;
}

bool succeeded(HRESULT hr, const char* label) {
    if (SUCCEEDED(hr)) {
        return true;
    }

    std::cerr << "ERROR: " << label << " failed (hr=0x" << std::hex << hr << std::dec << ")"
              << std::endl;
    return false;
}

std::wstring readAllocatedString(IMFActivate* activate, REFGUID key) {
    WCHAR* value = nullptr;
    UINT32 length = 0;
    if (FAILED(activate->GetAllocatedString(key, &value, &length)) || !value) {
        return {};
    }

    std::wstring result(value, value + length);
    CoTaskMemFree(value);
    return result;
}

/**
 * Does one of these appear inside the other as WHOLE WORDS?
 *
 * Plain containment answered for devices that merely share a spelling: a
 * requested "Logi" is inside "Logitech", and "Micro" inside "Microphone",
 * neither of them as a word. Matching on that resolved a camera nobody asked
 * for -- and resolving one is exactly what stops the request reaching the
 * DirectShow fallback, where the cameras Media Foundation cannot enumerate live.
 *
 * Both sides arrive normalized, so a boundary is the start of the string, its
 * end, or a space.
 */
bool containsAsWords(const std::wstring& haystack, const std::wstring& needle) {
    if (haystack.empty() || needle.empty()) {
        return false;
    }
    size_t pos = haystack.find(needle);
    while (pos != std::wstring::npos) {
        const bool startsOnBoundary = pos == 0 || haystack[pos - 1] == L' ';
        const size_t after = pos + needle.size();
        const bool endsOnBoundary = after == haystack.size() || haystack[after] == L' ';
        if (startsOnBoundary && endsOnBoundary) {
            return true;
        }
        pos = haystack.find(needle, pos + 1);
    }
    return false;
}

bool containsInsensitive(const std::wstring& haystack, const std::wstring& needle) {
    return containsAsWords(haystack, needle) || containsAsWords(needle, haystack);
}

std::wstring normalizeDeviceName(const std::wstring& value) {
    std::wstring normalized;
    normalized.reserve(value.size());
    bool lastWasSpace = true;
    for (const wchar_t ch : value) {
        if (std::iswalnum(ch)) {
            normalized.push_back(static_cast<wchar_t>(std::towlower(ch)));
            lastWasSpace = false;
            continue;
        }
        if (!lastWasSpace) {
            normalized.push_back(L' ');
            lastWasSpace = true;
        }
    }
    while (!normalized.empty() && normalized.back() == L' ') {
        normalized.pop_back();
    }
    return normalized;
}

/**
 * How well a candidate answers a requested name, or 0 for "not this one".
 *
 * Only decisive matches count: the names being equal once normalized, or one
 * containing the other -- which is the ordinary case, since Chromium appends USB
 * ids to what the driver reports.
 *
 * A further tier used to score shared WORDS, to bridge names differing more than
 * that. It bridged names that were not the same device. "Logi Capture" and
 * "Logitech StreamCam" share no word, yet "logi" sits inside "logitech" and that
 * scored high enough to win -- so asking for a camera Media Foundation cannot
 * enumerate opened a DIFFERENT camera, instead of returning nothing and letting
 * the DirectShow fallback find the real one (getopenscreen/openscreen#405).
 *
 * Returning 0 is what makes that fallback reachable, so it is a real answer
 * rather than a weak match. Keep this in step with
 * `electron/recording/deviceNameMatching.ts`, which states the same rules for
 * the Electron side and carries their unit tests.
 */
int deviceMatchScore(
    const std::wstring& candidateName,
    const std::wstring& candidateLink,
    const std::wstring& requestedName,
    const std::wstring& requestedId) {
    int score = 0;
    const auto normalizedName = normalizeDeviceName(candidateName);
    const auto normalizedLink = normalizeDeviceName(candidateLink);
    const auto normalizedRequestedName = normalizeDeviceName(requestedName);
    const auto normalizedRequestedId = normalizeDeviceName(requestedId);

    if (!normalizedRequestedName.empty()) {
        if (normalizedName == normalizedRequestedName) {
            score = std::max(score, 1000);
        }
        if (containsInsensitive(normalizedName, normalizedRequestedName)) {
            score = std::max(score, 900);
        }
        if (containsInsensitive(normalizedLink, normalizedRequestedName)) {
            score = std::max(score, 800);
        }
    }

    if (!normalizedRequestedId.empty()) {
        if (containsInsensitive(normalizedLink, normalizedRequestedId)) {
            score = std::max(score, 700);
        }
        if (containsInsensitive(normalizedName, normalizedRequestedId)) {
            score = std::max(score, 600);
        }
    }

    return score;
}

} // namespace

WebcamCapture::~WebcamCapture() {
    stop();
}

bool WebcamCapture::initialize(
    const std::wstring& deviceId,
    const std::wstring& deviceName,
    const std::wstring& directShowClsid,
    int requestedWidth,
    int requestedHeight,
    int requestedFps,
    bool preferNv12) {
    fps_ = std::clamp(requestedFps > 0 ? requestedFps : 30, 1, 60);
    usingDirectShow_ = false;
    selectedMatchScore_ = 0;
    if (!succeeded(MFStartup(MF_VERSION), "MFStartup(webcam)")) {
        if (directShowCapture_.initialize(deviceId, deviceName, directShowClsid, requestedWidth, requestedHeight, fps_)) {
            usingDirectShow_ = true;
            return true;
        }
        return false;
    }
    mfStarted_ = true;
    if (!selectDevice(deviceId, deviceName)) {
        if (mfStarted_) {
            MFShutdown();
            mfStarted_ = false;
        }
        if (directShowCapture_.initialize(deviceId, deviceName, directShowClsid, requestedWidth, requestedHeight, fps_)) {
            usingDirectShow_ = true;
            return true;
        }
        return false;
    }

    if ((!deviceId.empty() || !deviceName.empty()) && selectedMatchScore_ <= 0) {
        if (mediaSource_) {
            mediaSource_->Shutdown();
        }
        sourceReader_.Reset();
        mediaSource_.Reset();
        if (mfStarted_) {
            MFShutdown();
            mfStarted_ = false;
        }
        if (directShowCapture_.initialize(deviceId, deviceName, directShowClsid, requestedWidth, requestedHeight, fps_)) {
            usingDirectShow_ = true;
            return true;
        }
        std::cerr << "ERROR: Requested webcam device was not found by native Windows webcam providers"
                  << std::endl;
        return false;
    }

    return configureReader(requestedWidth, requestedHeight, fps_, preferNv12);
}

bool WebcamCapture::selectDevice(const std::wstring& deviceId, const std::wstring& deviceName) {
    Microsoft::WRL::ComPtr<IMFAttributes> attributes;
    if (!succeeded(MFCreateAttributes(&attributes, 1), "MFCreateAttributes(webcam enumeration)")) {
        return false;
    }
    if (!succeeded(attributes->SetGUID(
            MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID),
            "SetGUID(webcam source type)")) {
        return false;
    }

    IMFActivate** devices = nullptr;
    UINT32 deviceCount = 0;
    HRESULT hr = MFEnumDeviceSources(attributes.Get(), &devices, &deviceCount);
    if (!succeeded(hr, "MFEnumDeviceSources") || deviceCount == 0) {
        if (devices) {
            CoTaskMemFree(devices);
        }
        std::cerr << "ERROR: No native Windows webcam devices were found" << std::endl;
        return false;
    }

    UINT32 selectedIndex = 0;
    int bestScore = 0;
    for (UINT32 index = 0; index < deviceCount; index += 1) {
        const std::wstring name = readAllocatedString(devices[index], MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME);
        const std::wstring symbolicLink = readAllocatedString(devices[index], MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK);
        const int score = deviceMatchScore(name, symbolicLink, deviceName, deviceId);
        std::wcerr << L"INFO: Native webcam candidate [" << index << L"] name=\"" << name << L"\" score=" << score << std::endl;
        if (score > bestScore) {
            selectedIndex = index;
            bestScore = score;
        }
    }

    if ((!deviceId.empty() || !deviceName.empty()) && bestScore <= 0) {
        std::cerr << "WARNING: Requested webcam device was not found by Media Foundation; trying DirectShow"
                  << std::endl;
    }

    selectedMatchScore_ = bestScore;
    selectedDeviceName_ = readAllocatedString(devices[selectedIndex], MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME);
    hr = devices[selectedIndex]->ActivateObject(IID_PPV_ARGS(&mediaSource_));

    for (UINT32 index = 0; index < deviceCount; index += 1) {
        devices[index]->Release();
    }
    CoTaskMemFree(devices);

    return succeeded(hr, "ActivateObject(webcam)");
}

namespace {

/**
 * Is this subtype something the source reader must DECODE before it can convert?
 *
 * Listed positively -- an unknown subtype counts as compressed -- because the
 * cost of guessing wrong the other way is a camera that silently records
 * nothing, while guessing wrong this way only costs resolution.
 */
bool isCompressedVideoSubtype(const GUID& subtype) {
    static const GUID* const kUncompressed[] = {
        &MFVideoFormat_NV12,
        &MFVideoFormat_YUY2,
        &MFVideoFormat_RGB32,
        &MFVideoFormat_RGB24,
        &MFVideoFormat_ARGB32,
        &MFVideoFormat_UYVY,
        &MFVideoFormat_YV12,
        &MFVideoFormat_I420,
        &MFVideoFormat_IYUV,
    };
    for (const GUID* candidate : kUncompressed) {
        if (subtype == *candidate) {
            return false;
        }
    }
    return true;
}

/**
 * Every video format the camera advertises, read off the source reader.
 *
 * MF_MT_FRAME_RATE is a ratio; a 30000/1001 entry is NTSC 29.97 and rounds to
 * 30, which is what we want to compare against the requested rate. A type
 * missing either attribute is skipped rather than guessed at -- it cannot be
 * requested by size anyway.
 */
std::vector<WebcamFormat> readNativeFormats(IMFSourceReader* reader) {
    std::vector<WebcamFormat> formats;
    for (DWORD index = 0;; ++index) {
        Microsoft::WRL::ComPtr<IMFMediaType> nativeType;
        const HRESULT hr =
            reader->GetNativeMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM, index, &nativeType);
        if (hr == MF_E_NO_MORE_TYPES || FAILED(hr)) {
            break;
        }

        UINT32 width = 0;
        UINT32 height = 0;
        if (FAILED(MFGetAttributeSize(nativeType.Get(), MF_MT_FRAME_SIZE, &width, &height))) {
            continue;
        }

        UINT32 numerator = 0;
        UINT32 denominator = 0;
        int fps = 0;
        if (SUCCEEDED(MFGetAttributeRatio(nativeType.Get(), MF_MT_FRAME_RATE, &numerator, &denominator)) &&
            denominator > 0) {
            fps = static_cast<int>((numerator + denominator / 2) / denominator);
        }

        GUID subtype{};
        const bool compressed = SUCCEEDED(nativeType->GetGUID(MF_MT_SUBTYPE, &subtype))
                                    ? isCompressedVideoSubtype(subtype)
                                    : true;

        formats.push_back(
            WebcamFormat{static_cast<int>(width), static_cast<int>(height), fps, compressed});
    }
    return formats;
}


/**
 * Puts the camera itself on `wanted` by selecting the matching native type.
 *
 * Best-effort: a driver that refuses leaves the reader on whatever it had, and
 * the output request that follows still produces a usable -- if smaller -- frame.
 */
void selectNativeFormat(IMFSourceReader* reader, const WebcamFormat& wanted) {
    for (DWORD index = 0;; ++index) {
        Microsoft::WRL::ComPtr<IMFMediaType> nativeType;
        const HRESULT hr =
            reader->GetNativeMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM, index, &nativeType);
        if (hr == MF_E_NO_MORE_TYPES || FAILED(hr)) {
            return;
        }

        UINT32 width = 0;
        UINT32 height = 0;
        if (FAILED(MFGetAttributeSize(nativeType.Get(), MF_MT_FRAME_SIZE, &width, &height))) {
            continue;
        }
        if (static_cast<int>(width) != wanted.width || static_cast<int>(height) != wanted.height) {
            continue;
        }

        GUID subtype{};
        if (FAILED(nativeType->GetGUID(MF_MT_SUBTYPE, &subtype)) ||
            isCompressedVideoSubtype(subtype) != wanted.compressed) {
            continue;
        }

        UINT32 numerator = 0;
        UINT32 denominator = 0;
        if (wanted.fps > 0 &&
            SUCCEEDED(MFGetAttributeRatio(nativeType.Get(), MF_MT_FRAME_RATE, &numerator, &denominator)) &&
            denominator > 0) {
            const int fps = static_cast<int>((numerator + denominator / 2) / denominator);
            if (fps != wanted.fps) {
                continue;
            }
        }

        if (SUCCEEDED(reader->SetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM, nullptr, nativeType.Get()))) {
            return;
        }
    }
}

}  // namespace

bool WebcamCapture::initializeD3dManager() {
    releaseD3dManager();
    const UINT flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
    D3D_FEATURE_LEVEL featureLevels[] = {
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
    };
    D3D_FEATURE_LEVEL featureLevel{};
    if (!succeeded(
            D3D11CreateDevice(
                nullptr,
                D3D_DRIVER_TYPE_HARDWARE,
                nullptr,
                flags,
                featureLevels,
                ARRAYSIZE(featureLevels),
                D3D11_SDK_VERSION,
                &d3dDevice_,
                &featureLevel,
                &d3dContext_),
            "D3D11CreateDevice(webcam)")) {
        return false;
    }
    Microsoft::WRL::ComPtr<ID3D10Multithread> multithread;
    if (!succeeded(d3dContext_.As(&multithread), "Query ID3D10Multithread(webcam)")) {
        releaseD3dManager();
        return false;
    }
    multithread->SetMultithreadProtected(TRUE);
    if (!succeeded(
            MFCreateDXGIDeviceManager(&dxgiResetToken_, &dxgiDeviceManager_),
            "MFCreateDXGIDeviceManager(webcam)") ||
        !succeeded(
            dxgiDeviceManager_->ResetDevice(d3dDevice_.Get(), dxgiResetToken_),
            "IMFDXGIDeviceManager::ResetDevice(webcam)")) {
        releaseD3dManager();
        return false;
    }
    usingD3dManager_ = true;
    return true;
}

void WebcamCapture::releaseD3dManager() {
    previewInputView_.Reset();
    previewOutView_.Reset();
    previewProcessor_.Reset();
    previewEnumerator_.Reset();
    previewOutTexture_.Reset();
    previewStagingTexture_.Reset();
    previewVideoContext_.Reset();
    previewVideoDevice_.Reset();
    previewOutWidth_ = 0;
    previewOutHeight_ = 0;
    previewSrcWidth_ = 0;
    previewSrcHeight_ = 0;
    previewSrcFormat_ = DXGI_FORMAT_UNKNOWN;
    previewPipelineFailed_ = false;
    latestGpuTexture_.Reset();
    latestGpuFormat_ = DXGI_FORMAT_UNKNOWN;
    dxgiDeviceManager_.Reset();
    dxgiResetToken_ = 0;
    d3dContext_.Reset();
    d3dDevice_.Reset();
    usingD3dManager_ = false;
}

bool WebcamCapture::configureReader(
    int requestedWidth,
    int requestedHeight,
    int requestedFps,
    bool preferNv12) {
    auto configureWithMode = [&](bool enableD3dManager) -> bool {
        sourceReader_.Reset();
        Microsoft::WRL::ComPtr<IMFAttributes> attributes;
        if (!succeeded(MFCreateAttributes(&attributes, 4), "MFCreateAttributes(webcam reader)")) {
            return false;
        }
        if (enableD3dManager && dxgiDeviceManager_) {
            if (FAILED(attributes->SetUnknown(MF_SOURCE_READER_D3D_MANAGER, dxgiDeviceManager_.Get()))) {
                return false;
            }
            attributes->SetUINT32(MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, TRUE);
        } else {
            attributes->SetUINT32(MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, TRUE);
        }
        attributes->SetUINT32(MF_READWRITE_DISABLE_CONVERTERS, FALSE);
        // Ask the pipeline to minimize internal buffering/lookahead so a frame
        // reaches ReadSample() as soon as possible after the driver delivers it,
        // rather than sitting queued behind MF's default lookahead buffering.
        attributes->SetUINT32(MF_LOW_LATENCY, TRUE);

        if (FAILED(MFCreateSourceReaderFromMediaSource(
                mediaSource_.Get(), attributes.Get(), &sourceReader_))) {
            return false;
        }

        const WebcamFormat chosen = chooseWebcamFormat(
            readNativeFormats(sourceReader_.Get()),
            requestedWidth > 0 ? requestedWidth : 1920,
            requestedHeight > 0 ? requestedHeight : 1080,
            std::max(1, requestedFps));
        std::cerr << "INFO: Native webcam format " << chosen.width << "x" << chosen.height << "@"
                  << chosen.fps << (chosen.compressed ? " (compressed)" : " (uncompressed)")
                  << (enableD3dManager ? " [d3d-manager]" : " [cpu-reader]") << std::endl;
        selectNativeFormat(sourceReader_.Get(), chosen);

        const auto requestOutput = [&](const GUID& subtype) {
            for (const bool sized : {true, false}) {
                Microsoft::WRL::ComPtr<IMFMediaType> outputType;
                if (FAILED(MFCreateMediaType(&outputType))) {
                    return false;
                }
                outputType->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video);
                outputType->SetGUID(MF_MT_SUBTYPE, subtype);
                if (sized) {
                    MFSetAttributeSize(
                        outputType.Get(),
                        MF_MT_FRAME_SIZE,
                        static_cast<UINT32>(chosen.width),
                        static_cast<UINT32>(chosen.height));
                    MFSetAttributeRatio(
                        outputType.Get(),
                        MF_MT_FRAME_RATE,
                        static_cast<UINT32>(chosen.fps > 0 ? chosen.fps : std::max(1, requestedFps)),
                        1);
                }
                if (SUCCEEDED(sourceReader_->SetCurrentMediaType(
                        MF_SOURCE_READER_FIRST_VIDEO_STREAM, nullptr, outputType.Get()))) {
                    return true;
                }
                if (sized) {
                    std::cerr << "WARNING: Webcam rejected "
                              << (subtype == MFVideoFormat_NV12 ? "NV12" : "RGB32") << " at "
                              << chosen.width << "x" << chosen.height
                              << "; trying the device default size" << std::endl;
                }
            }
            return false;
        };

        deliversNv12_ = preferNv12 && requestOutput(MFVideoFormat_NV12);
        if (preferNv12 && !deliversNv12_) {
            std::cerr << "WARNING: Webcam cannot deliver NV12; capturing RGB32 instead" << std::endl;
        }
        if (!deliversNv12_ && !requestOutput(MFVideoFormat_RGB32)) {
            return false;
        }
        sourceReader_->SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS, FALSE);
        sourceReader_->SetStreamSelection(MF_SOURCE_READER_FIRST_VIDEO_STREAM, TRUE);

        Microsoft::WRL::ComPtr<IMFMediaType> currentType;
        if (!succeeded(
                sourceReader_->GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM, &currentType),
                "GetCurrentMediaType(webcam)")) {
            return false;
        }

        UINT32 width = 0;
        UINT32 height = 0;
        if (FAILED(MFGetAttributeSize(currentType.Get(), MF_MT_FRAME_SIZE, &width, &height)) ||
            width == 0 || height == 0) {
            width = static_cast<UINT32>(requestedWidth > 0 ? requestedWidth : 1280);
            height = static_cast<UINT32>(requestedHeight > 0 ? requestedHeight : 720);
        }
        width_ = static_cast<int>(width);
        height_ = static_cast<int>(height);
        return true;
    };

    const bool tryD3dManager = !envFlagEnabled("OPENSCREEN_WGC_DISABLE_WEBCAM_D3D_MANAGER");
    if (tryD3dManager && initializeD3dManager()) {
        if (configureWithMode(true)) {
            return true;
        }
        std::cerr << "WARNING: Webcam IMFSourceReader with MF_SOURCE_READER_D3D_MANAGER failed; "
                  << "falling back to CPU source reader" << std::endl;
        sourceReader_.Reset();
        releaseD3dManager();
    }

    if (!configureWithMode(false)) {
        std::cerr << "ERROR: Webcam accepted neither NV12 nor RGB32 output" << std::endl;
        return false;
    }
    return true;
}

bool WebcamCapture::ensureGpuPreviewPipeline(int srcWidth, int srcHeight, DXGI_FORMAT srcFormat) {
    if (previewPipelineFailed_ || !d3dDevice_ || !d3dContext_ || !latestGpuTexture_) {
        return false;
    }
    if (previewProcessor_ && previewSrcWidth_ == srcWidth && previewSrcHeight_ == srcHeight &&
        previewSrcFormat_ == srcFormat && previewInputView_ && previewOutView_ && previewStagingTexture_) {
        return true;
    }

    previewInputView_.Reset();
    previewOutView_.Reset();
    previewProcessor_.Reset();
    previewEnumerator_.Reset();
    previewOutTexture_.Reset();
    previewStagingTexture_.Reset();

    uint32_t outW = 0;
    uint32_t outH = 0;
    if (!computeWebcamPreviewShmSize(srcWidth, srcHeight, outW, outH)) {
        previewPipelineFailed_ = true;
        return false;
    }

    if (!previewVideoDevice_ && FAILED(d3dDevice_.As(&previewVideoDevice_))) {
        previewPipelineFailed_ = true;
        return false;
    }
    if (!previewVideoContext_ && FAILED(d3dContext_.As(&previewVideoContext_))) {
        previewPipelineFailed_ = true;
        return false;
    }

    D3D11_VIDEO_PROCESSOR_CONTENT_DESC contentDesc{};
    contentDesc.InputFrameFormat = D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE;
    contentDesc.InputFrameRate = {static_cast<UINT>(std::max(1, fps_)), 1};
    contentDesc.InputWidth = static_cast<UINT>(srcWidth);
    contentDesc.InputHeight = static_cast<UINT>(srcHeight);
    contentDesc.OutputFrameRate = {static_cast<UINT>(std::max(1, fps_)), 1};
    contentDesc.OutputWidth = outW;
    contentDesc.OutputHeight = outH;
    contentDesc.Usage = D3D11_VIDEO_USAGE_PLAYBACK_NORMAL;

    if (FAILED(previewVideoDevice_->CreateVideoProcessorEnumerator(&contentDesc, &previewEnumerator_)) ||
        FAILED(previewVideoDevice_->CreateVideoProcessor(previewEnumerator_.Get(), 0, &previewProcessor_))) {
        previewPipelineFailed_ = true;
        return false;
    }

    const RECT srcRect{0, 0, srcWidth, srcHeight};
    const RECT dstRect{0, 0, static_cast<LONG>(outW), static_cast<LONG>(outH)};
    previewVideoContext_->VideoProcessorSetOutputTargetRect(previewProcessor_.Get(), TRUE, &dstRect);
    previewVideoContext_->VideoProcessorSetStreamFrameFormat(
        previewProcessor_.Get(), 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
    previewVideoContext_->VideoProcessorSetStreamSourceRect(previewProcessor_.Get(), 0, TRUE, &srcRect);
    previewVideoContext_->VideoProcessorSetStreamDestRect(previewProcessor_.Get(), 0, TRUE, &dstRect);
    previewVideoContext_->VideoProcessorSetStreamAutoProcessingMode(previewProcessor_.Get(), 0, FALSE);

    D3D11_VIDEO_PROCESSOR_COLOR_SPACE inCs{};
    if (srcFormat == DXGI_FORMAT_NV12) {
        inCs.YCbCr_Matrix = 1;
        inCs.Nominal_Range = D3D11_VIDEO_PROCESSOR_NOMINAL_RANGE_16_235;
    } else {
        inCs.RGB_Range = 0;
        inCs.Nominal_Range = D3D11_VIDEO_PROCESSOR_NOMINAL_RANGE_0_255;
    }
    previewVideoContext_->VideoProcessorSetStreamColorSpace(previewProcessor_.Get(), 0, &inCs);

    D3D11_VIDEO_PROCESSOR_COLOR_SPACE outCs{};
    outCs.RGB_Range = 0;
    outCs.Nominal_Range = D3D11_VIDEO_PROCESSOR_NOMINAL_RANGE_0_255;
    previewVideoContext_->VideoProcessorSetOutputColorSpace(previewProcessor_.Get(), &outCs);

    D3D11_TEXTURE2D_DESC outDesc{};
    outDesc.Width = outW;
    outDesc.Height = outH;
    outDesc.MipLevels = 1;
    outDesc.ArraySize = 1;
    outDesc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    outDesc.SampleDesc.Count = 1;
    outDesc.Usage = D3D11_USAGE_DEFAULT;
    outDesc.BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
    if (FAILED(d3dDevice_->CreateTexture2D(&outDesc, nullptr, &previewOutTexture_))) {
        previewPipelineFailed_ = true;
        return false;
    }

    D3D11_TEXTURE2D_DESC stagingDesc = outDesc;
    stagingDesc.Usage = D3D11_USAGE_STAGING;
    stagingDesc.BindFlags = 0;
    stagingDesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(d3dDevice_->CreateTexture2D(&stagingDesc, nullptr, &previewStagingTexture_))) {
        previewPipelineFailed_ = true;
        return false;
    }

    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC inViewDesc{};
    inViewDesc.ViewDimension = D3D11_VPIV_DIMENSION_TEXTURE2D;
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC outViewDesc{};
    outViewDesc.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2D;
    if (FAILED(previewVideoDevice_->CreateVideoProcessorInputView(
            latestGpuTexture_.Get(), previewEnumerator_.Get(), &inViewDesc, &previewInputView_)) ||
        FAILED(previewVideoDevice_->CreateVideoProcessorOutputView(
            previewOutTexture_.Get(), previewEnumerator_.Get(), &outViewDesc, &previewOutView_))) {
        previewPipelineFailed_ = true;
        return false;
    }

    previewOutWidth_ = outW;
    previewOutHeight_ = outH;
    previewSrcWidth_ = srcWidth;
    previewSrcHeight_ = srcHeight;
    previewSrcFormat_ = srcFormat;
    return true;
}

bool WebcamCapture::publishGpuPreviewFrame(
    int srcWidth,
    int srcHeight,
    DXGI_FORMAT srcFormat,
    bool& outVisible) {
    if (!ensureGpuPreviewPipeline(srcWidth, srcHeight, srcFormat)) {
        return false;
    }
    D3D11_VIDEO_PROCESSOR_STREAM stream{};
    stream.Enable = TRUE;
    stream.pInputSurface = previewInputView_.Get();
    if (FAILED(previewVideoContext_->VideoProcessorBlt(
            previewProcessor_.Get(), previewOutView_.Get(), 0, 1, &stream))) {
        return false;
    }
    d3dContext_->CopyResource(previewStagingTexture_.Get(), previewOutTexture_.Get());
    D3D11_MAPPED_SUBRESOURCE mapped{};
    if (FAILED(d3dContext_->Map(previewStagingTexture_.Get(), 0, D3D11_MAP_READ, 0, &mapped))) {
        return false;
    }
    const auto* pixels = static_cast<const uint8_t*>(mapped.pData);
    outVisible = hasVisibleStridedBgra(
        pixels, static_cast<int>(mapped.RowPitch), previewOutWidth_, previewOutHeight_);
    {
        std::scoped_lock previewLock(previewMutex_);
        if (shmPreviewWriter_ && shmPreviewWriter_->isOpen()) {
            shmPreviewWriter_->publishBgraWithStride(
                pixels,
                static_cast<int>(mapped.RowPitch),
                previewOutWidth_,
                previewOutHeight_,
                webcamPreviewNowUs());
        }
    }
    d3dContext_->Unmap(previewStagingTexture_.Get(), 0);
    return true;
}

bool WebcamCapture::start() {
    if (usingDirectShow_) {
        return directShowCapture_.start();
    }
    if (!sourceReader_ || thread_.joinable()) {
        return false;
    }

    stopRequested_ = false;
    thread_ = std::thread(&WebcamCapture::captureLoop, this);
    return true;
}

void WebcamCapture::stop() {
    directShowCapture_.stop();
    stopRequested_ = true;
    if (thread_.joinable()) {
        thread_.join();
    }
    if (mediaSource_) {
        mediaSource_->Shutdown();
    }
    sourceReader_.Reset();
    mediaSource_.Reset();
    releaseD3dManager();
    if (mfStarted_) {
        MFShutdown();
        mfStarted_ = false;
    }
}

void WebcamCapture::captureLoop() {
    const MmcssThread mmcss(L"Capture");
    CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    const auto loopStartedAt = std::chrono::steady_clock::now();

    while (!stopRequested_) {
        DWORD streamIndex = 0;
        DWORD flags = 0;
        LONGLONG timestamp = 0;
        Microsoft::WRL::ComPtr<IMFSample> sample;
        const auto readStartedAt = std::chrono::steady_clock::now();
        HRESULT hr = sourceReader_->ReadSample(
            MF_SOURCE_READER_FIRST_VIDEO_STREAM,
            0,
            &streamIndex,
            &flags,
            &timestamp,
            &sample);
        readSampleUs_ += static_cast<uint64_t>(
            std::chrono::duration_cast<std::chrono::microseconds>(
                std::chrono::steady_clock::now() - readStartedAt)
                .count());
        (void)streamIndex;
        (void)timestamp;

        if (FAILED(hr)) {
            // Counted, not printed: a reader that fails every call would other-
            // wise write thousands of identical lines over a long take.
            readFailures_ += 1;
            lastReadFailure_ = hr;
            std::this_thread::sleep_for(std::chrono::milliseconds(20));
            continue;
        }
        if ((flags & MF_SOURCE_READERF_ENDOFSTREAM) != 0) {
            sawEndOfStream_ = true;
            break;
        }
        if (!sample) {
            // Normal in small numbers (MF_SOURCE_READERF_STREAMTICK); a run of
            // nothing else is a camera that never started producing.
            emptySamples_ += 1;
            continue;
        }

        // Zero-copy GPU path: when MF_SOURCE_READER_D3D_MANAGER is active and
        // the driver/MFT delivers an IMFDXGIBuffer, keep the full-resolution
        // frame in VRAM and only downscale <= 640x360 BGRA for the live SHM
        // preview & visibility check.
        bool storedGpuFrame = false;
        bool publishedShmThisFrame = false;
        if (usingD3dManager_ && d3dDevice_ && d3dContext_) {
            Microsoft::WRL::ComPtr<IMFMediaBuffer> firstBuffer;
            Microsoft::WRL::ComPtr<IMFDXGIBuffer> dxgiBuffer;
            Microsoft::WRL::ComPtr<ID3D11Texture2D> gpuTexture;
            if (SUCCEEDED(sample->GetBufferByIndex(0, &firstBuffer)) && firstBuffer &&
                SUCCEEDED(firstBuffer.As(&dxgiBuffer)) && dxgiBuffer &&
                SUCCEEDED(dxgiBuffer->GetResource(
                    __uuidof(ID3D11Texture2D),
                    reinterpret_cast<void**>(gpuTexture.GetAddressOf()))) &&
                gpuTexture) {
                UINT subresourceIndex = 0;
                dxgiBuffer->GetSubresourceIndex(&subresourceIndex);
                D3D11_TEXTURE2D_DESC texDesc{};
                gpuTexture->GetDesc(&texDesc);
                const DXGI_FORMAT expectedFmt =
                    deliversNv12_ ? DXGI_FORMAT_NV12 : DXGI_FORMAT_B8G8R8A8_UNORM;
                if (texDesc.Format == expectedFmt &&
                    texDesc.Width == static_cast<UINT>(width_) &&
                    texDesc.Height == static_cast<UINT>(height_)) {
                    if (framesDelivered_ == 0) {
                        const auto waitedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                                                  std::chrono::steady_clock::now() - loopStartedAt)
                                                  .count();
                        std::cerr << "INFO: First GPU webcam frame after " << waitedMs << "ms"
                                  << std::endl;
                    }
                    const auto storeStartedAt = std::chrono::steady_clock::now();
                    {
                        std::scoped_lock lock(frameMutex_);
                        if (!latestGpuTexture_ || latestGpuFormat_ != texDesc.Format) {
                            D3D11_TEXTURE2D_DESC copyDesc{};
                            copyDesc.Width = texDesc.Width;
                            copyDesc.Height = texDesc.Height;
                            copyDesc.MipLevels = 1;
                            copyDesc.ArraySize = 1;
                            copyDesc.Format = texDesc.Format;
                            copyDesc.SampleDesc.Count = 1;
                            copyDesc.Usage = D3D11_USAGE_DEFAULT;
                            copyDesc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
                            if (SUCCEEDED(d3dDevice_->CreateTexture2D(&copyDesc, nullptr, &latestGpuTexture_))) {
                                latestGpuFormat_ = texDesc.Format;
                                previewInputView_.Reset();
                            }
                        }
                        if (latestGpuTexture_) {
                            d3dContext_->CopySubresourceRegion(
                                latestGpuTexture_.Get(), 0, 0, 0, 0, gpuTexture.Get(), subresourceIndex, nullptr);
                            latestFrameIsGpu_ = true;
                            latestFrameSequence_ += 1;
                            storedGpuFrame = true;
                        }
                    }
                    if (storedGpuFrame) {
                        framesDelivered_ += 1;
                        sawGpuFrame_.store(true, std::memory_order_relaxed);
                        bool hasPreviewListener = false;
                        {
                            std::scoped_lock previewLock(previewMutex_);
                            hasPreviewListener = shmPreviewWriter_ && shmPreviewWriter_->isOpen();
                        }
                        if (hasPreviewListener || !latestFrameVisible_.load(std::memory_order_relaxed)) {
                            bool visible = false;
                            if (publishGpuPreviewFrame(width_, height_, texDesc.Format, visible)) {
                                publishedShmThisFrame = true;
                                if (visible) {
                                    latestFrameVisible_.store(true, std::memory_order_relaxed);
                                }
                            }
                        }
                        storeUs_ += static_cast<uint64_t>(
                            std::chrono::duration_cast<std::chrono::microseconds>(
                                std::chrono::steady_clock::now() - storeStartedAt)
                                .count());
                        if (!needsCpuFrames_.load(std::memory_order_relaxed) && publishedShmThisFrame) {
                            continue;
                        }
                    }
                }
            }
        }

        // `Lock()` below is enough; row padding cannot reach `latestFrame_`.
        //
        // A 2-D media buffer may well pad each row out to a stride wider than
        // the frame, but that padding is never what `Lock()` hands back:
        // "The Lock method returns a buffer that is guaranteed to be
        // contiguous. If the underlying buffer is not contiguous, the method
        // copies the data into a new buffer" (IMF2DBuffer, Remarks).
        Microsoft::WRL::ComPtr<IMFMediaBuffer> buffer;
        if (FAILED(sample->ConvertToContiguousBuffer(&buffer)) || !buffer) {
            if (!storedGpuFrame) {
                bufferFailures_ += 1;
            }
            continue;
        }

        BYTE* data = nullptr;
        DWORD maxLength = 0;
        DWORD currentLength = 0;
        if (FAILED(buffer->Lock(&data, &maxLength, &currentLength)) || !data) {
            if (!storedGpuFrame) {
                bufferFailures_ += 1;
            }
            continue;
        }

        const int pixels = std::max(0, width_) * std::max(0, height_);
        const DWORD expectedLength =
            static_cast<DWORD>(deliversNv12_ ? pixels * 3 / 2 : pixels * 4);
        if (currentLength >= expectedLength && expectedLength > 0) {
            if (!storedGpuFrame && framesDelivered_ == 0) {
                const auto waitedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                                          std::chrono::steady_clock::now() - loopStartedAt)
                                          .count();
                std::cerr << "INFO: First webcam frame after " << waitedMs << "ms" << std::endl;
            }
            if (!storedGpuFrame) {
                framesDelivered_ += 1;
            }
            if (!publishedShmThisFrame) {
                std::scoped_lock previewLock(previewMutex_);
                if (shmPreviewWriter_ && shmPreviewWriter_->isOpen()) {
                    shmPreviewWriter_->publishFrame(
                        std::span<const uint8_t>(data, expectedLength),
                        width_,
                        height_,
                        deliversNv12_,
                        webcamPreviewNowUs());
                }
            }
            const auto storeStartedAt = std::chrono::steady_clock::now();
            {
                std::scoped_lock lock(frameMutex_);
                latestFrame_.assign(data, data + expectedLength);
                if (!storedGpuFrame) {
                    latestFrameIsGpu_ = false;
                    latestFrameSequence_ += 1;
                }
            }
            if (!latestFrameVisible_.load(std::memory_order_relaxed)) {
                std::vector<uint8_t> probe;
                {
                    std::scoped_lock lock(frameMutex_);
                    if (hasVisibleWebcamContent(latestFrame_, deliversNv12_)) {
                        latestFrameVisible_.store(true, std::memory_order_relaxed);
                    }
                }
            }
            storeUs_ += static_cast<uint64_t>(
                std::chrono::duration_cast<std::chrono::microseconds>(
                    std::chrono::steady_clock::now() - storeStartedAt)
                    .count());
        } else if (!storedGpuFrame && (shortBuffers_++, !reportedShortBuffer_)) {
            reportedShortBuffer_ = true;
            std::cerr << "WARNING: Webcam frame is " << currentLength << " bytes, expected "
                      << expectedLength << " for " << width_ << "x" << height_ << " "
                      << (deliversNv12_ ? "NV12" : "RGB32") << "; dropping frames" << std::endl;
        }

        buffer->Unlock();
    }

    std::cerr << "INFO: Webcam capture loop ended: delivered=" << framesDelivered_
              << " emptySamples=" << emptySamples_ << " shortBuffers=" << shortBuffers_
              << " bufferFailures=" << bufferFailures_ << " readFailures=" << readFailures_
              << " lastReadHr=0x" << std::hex << lastReadFailure_ << std::dec
              << " endOfStream=" << (sawEndOfStream_ ? "yes" : "no")
              << " readSampleMs=" << (readSampleUs_ / 1000) << " storeMs=" << (storeUs_ / 1000)
              << std::endl;

    CoUninitialize();
}

bool WebcamCapture::copyLatestFrame(WebcamFrameSnapshot& destination, uint64_t lastSeenSequence) {
    if (usingDirectShow_) {
        return directShowCapture_.copyLatestFrame(destination, lastSeenSequence);
    }
    std::scoped_lock lock(frameMutex_);
    return snapshotWebcamFrame(
        latestFrame_, width_, height_, latestFrameSequence_, lastSeenSequence, destination);
}

bool WebcamCapture::copyLatestGpuTexture(
    Microsoft::WRL::ComPtr<ID3D11Texture2D>& destinationTexture,
    uint64_t& outSequence,
    bool& outVisible,
    uint64_t lastSeenSequence) {
    if (usingDirectShow_ || !usingD3dManager_ || !d3dDevice_ || !d3dContext_) {
        return false;
    }
    std::scoped_lock lock(frameMutex_);
    if (!latestFrameIsGpu_ || !latestGpuTexture_ || latestFrameSequence_ == lastSeenSequence) {
        return false;
    }
    if (!destinationTexture) {
        D3D11_TEXTURE2D_DESC desc{};
        latestGpuTexture_->GetDesc(&desc);
        desc.BindFlags = 0;
        desc.CPUAccessFlags = 0;
        desc.MiscFlags = 0;
        if (FAILED(d3dDevice_->CreateTexture2D(&desc, nullptr, &destinationTexture))) {
            return false;
        }
    }
    d3dContext_->CopyResource(destinationTexture.Get(), latestGpuTexture_.Get());
    outSequence = latestFrameSequence_;
    outVisible = latestFrameVisible_.load(std::memory_order_relaxed);
    return true;
}

void WebcamCapture::setShmPreviewWriter(WebcamPreviewShmWriter* writer) {
    directShowCapture_.setShmPreviewWriter(writer);
    std::scoped_lock previewLock(previewMutex_);
    shmPreviewWriter_ = writer;
}

void WebcamCapture::setNeedsCpuFrames(bool needsCpu) {
    needsCpuFrames_.store(needsCpu, std::memory_order_relaxed);
}

ID3D11Device* WebcamCapture::device() const {
    return usingDirectShow_ ? nullptr : d3dDevice_.Get();
}

ID3D11DeviceContext* WebcamCapture::context() const {
    return usingDirectShow_ ? nullptr : d3dContext_.Get();
}

bool WebcamCapture::usesD3dManager() const {
    return !usingDirectShow_ && usingD3dManager_;
}

bool WebcamCapture::hasGpuFrames() const {
    return !usingDirectShow_ && sawGpuFrame_.load(std::memory_order_relaxed);
}

bool WebcamCapture::hasVisibleFrame() const {
    return latestFrameVisible_.load(std::memory_order_relaxed);
}

bool WebcamCapture::deliversNv12() const {
    return !usingDirectShow_ && deliversNv12_;
}

int WebcamCapture::width() const {
    if (usingDirectShow_) {
        return directShowCapture_.width();
    }
    return width_;
}

int WebcamCapture::height() const {
    if (usingDirectShow_) {
        return directShowCapture_.height();
    }
    return height_;
}

int WebcamCapture::fps() const {
    if (usingDirectShow_) {
        return directShowCapture_.fps();
    }
    return fps_;
}

const std::wstring& WebcamCapture::selectedDeviceName() const {
    if (usingDirectShow_) {
        return directShowCapture_.selectedDeviceName();
    }
    return selectedDeviceName_;
}
