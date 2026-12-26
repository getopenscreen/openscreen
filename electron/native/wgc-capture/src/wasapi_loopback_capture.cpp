#include "wasapi_loopback_capture.h"
#include "realtime_scheduling.h"

#include <Functiondiscoverykeys_devpkey.h>
#include <ksmedia.h>
#include <propvarutil.h>

#include <algorithm>
#include <chrono>
#include <cwctype>
#include <iostream>
#include <sstream>

namespace {

constexpr REFERENCE_TIME BufferDurationHns = 10'000'000;

bool succeeded(HRESULT hr, const char* label) {
    if (SUCCEEDED(hr)) {
        return true;
    }

    std::cerr << "ERROR: " << label << " failed (hr=0x" << std::hex << hr << std::dec << ")"
              << std::endl;
    return false;
}

const char* initializeLabelForEndpoint(WasapiCaptureEndpoint endpoint) {
    return endpoint == WasapiCaptureEndpoint::SystemLoopback
        ? "IAudioClient::Initialize(loopback)"
        : "IAudioClient::Initialize(microphone)";
}

bool checkEndpointResult(WasapiCaptureEndpoint endpoint, HRESULT hr, const char* label) {
    if (SUCCEEDED(hr)) {
        return true;
    }
    if (endpoint == WasapiCaptureEndpoint::Microphone && hr == E_ACCESSDENIED) {
        std::cerr << "ERROR: Microphone access denied by Windows privacy settings (hr=0x"
                  << std::hex << static_cast<unsigned long>(hr) << std::dec << ")"
                  << std::endl;
        return false;
    }
    return succeeded(hr, label);
}

GUID audioSubtypeFromFormat(WAVEFORMATEX* format) {
    if (format->wFormatTag == WAVE_FORMAT_IEEE_FLOAT) {
        return MFAudioFormat_Float;
    }
    if (format->wFormatTag == WAVE_FORMAT_PCM) {
        return MFAudioFormat_PCM;
    }
    if (format->wFormatTag == WAVE_FORMAT_EXTENSIBLE &&
        format->cbSize >= sizeof(WAVEFORMATEXTENSIBLE) - sizeof(WAVEFORMATEX)) {
        auto* extensible = reinterpret_cast<WAVEFORMATEXTENSIBLE*>(format);
        if (extensible->SubFormat == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT) {
            return MFAudioFormat_Float;
        }
        if (extensible->SubFormat == KSDATAFORMAT_SUBTYPE_PCM) {
            return MFAudioFormat_PCM;
        }
    }
    return GUID_NULL;
}

std::wstring normalizeDeviceName(const std::wstring& value) {
    std::wstring result;
    result.reserve(value.size());
    bool lastWasSpace = true;

    for (const wchar_t c : value) {
        if (std::iswalnum(c)) {
            result.push_back(static_cast<wchar_t>(std::towlower(c)));
            lastWasSpace = false;
        } else if (!lastWasSpace) {
            result.push_back(L' ');
            lastWasSpace = true;
        }
    }

    if (!result.empty() && result.back() == L' ') {
        result.pop_back();
    }
    return result;
}

/**
 * Does `needle` appear in `haystack` as whole words?
 *
 * Plain containment is what let a requested "Micro" answer for
 * "Microphone (Logitech StreamCam)" -- the request is inside the name, just not
 * as a word -- and a requested "Logi" for "Logitech". Either resolved an
 * endpoint nobody asked for, and silenced the fallback warning by doing so.
 *
 * Both sides are normalized, so a boundary is the start of the string, the end,
 * or a space.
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

/**
 * How well a candidate endpoint answers a requested name, or 0 for "not this
 * one" -- which the caller must treat as a real answer.
 *
 * Only decisive matches count: equal once normalized, or one containing the
 * other, which is the ordinary case since Chromium appends USB ids to what the
 * driver reports.
 *
 * A further tier used to score shared WORDS, to bridge names differing more than
 * that. It bridged endpoints that were not the same device -- a requested
 * "micro" matched the "microphone" that opens nearly every Windows endpoint
 * name, so asking for a microphone that does not exist quietly recorded
 * whichever one sorted first, and the fallback warning could not fire because a
 * device HAD been resolved (getopenscreen/openscreen#404). Returning 0 is what
 * makes that warning reachable.
 */
int scoreDeviceName(const std::wstring& candidateName, const std::wstring& candidateId, const std::wstring& requestedName) {
    const std::wstring candidate = normalizeDeviceName(candidateName);
    const std::wstring id = normalizeDeviceName(candidateId);
    const std::wstring requested = normalizeDeviceName(requestedName);
    if (requested.empty()) {
        return 0;
    }
    if (candidate == requested) {
        return 1000;
    }
    if (containsAsWords(candidate, requested) || containsAsWords(requested, candidate)) {
        return 900;
    }
    if (containsAsWords(id, requested) || containsAsWords(requested, id)) {
        return 800;
    }

    return 0;
}

std::wstring getDeviceFriendlyName(IMMDevice* device) {
    if (!device) {
        return {};
    }

    Microsoft::WRL::ComPtr<IPropertyStore> properties;
    HRESULT hr = device->OpenPropertyStore(STGM_READ, &properties);
    if (FAILED(hr) || !properties) {
        return {};
    }

    PROPVARIANT value;
    PropVariantInit(&value);
    hr = properties->GetValue(PKEY_Device_FriendlyName, &value);
    std::wstring name;
    if (SUCCEEDED(hr) && value.vt == VT_LPWSTR && value.pwszVal) {
        name = value.pwszVal;
    }
    PropVariantClear(&value);
    return name;
}

} // namespace

WasapiLoopbackCapture::~WasapiLoopbackCapture() {
    stop();
    captureClient_.Reset();
    audioClient_.Reset();
    if (audioEvent_) {
        CloseHandle(audioEvent_);
        audioEvent_ = nullptr;
    }
    if (mixFormat_) {
        CoTaskMemFree(mixFormat_);
        mixFormat_ = nullptr;
    }
}

bool WasapiLoopbackCapture::initializeSystemLoopback() {
    return initialize(WasapiCaptureEndpoint::SystemLoopback, {}, {});
}

bool WasapiLoopbackCapture::initializeMicrophone(const std::wstring& deviceId, const std::wstring& deviceName) {
    return initialize(WasapiCaptureEndpoint::Microphone, deviceId, deviceName);
}

bool WasapiLoopbackCapture::initialize(WasapiCaptureEndpoint endpoint, const std::wstring& deviceId, const std::wstring& deviceName) {
    endpoint_ = endpoint;
    HRESULT hr = CoCreateInstance(
        __uuidof(MMDeviceEnumerator),
        nullptr,
        CLSCTX_ALL,
        IID_PPV_ARGS(&deviceEnumerator_));
    if (!succeeded(hr, "CoCreateInstance(MMDeviceEnumerator)")) {
        return false;
    }

    if (endpoint == WasapiCaptureEndpoint::Microphone && !deviceId.empty() && deviceId != L"default") {
        hr = deviceEnumerator_->GetDevice(deviceId.c_str(), &device_);
        if (FAILED(hr)) {
            std::wcerr << L"WARNING: Could not resolve microphone device id directly"
                       << std::endl;
            device_.Reset();
        }
    }

    if (endpoint == WasapiCaptureEndpoint::Microphone && !device_ && !deviceName.empty()) {
        if (!resolveMicrophoneByName(deviceName)) {
            std::wcerr << L"WARNING: Could not resolve microphone by name; using default capture endpoint"
                       << std::endl;
        }
    }

    if (!device_) {
        // A particular microphone was asked for and nothing here could find it,
        // so the recording is about to capture whatever Windows calls the default
        // input. Worth saying out loud, and keyed on the OUTCOME rather than on
        // which lookup failed: the caller sends an empty name when it could not
        // resolve one in time, but a name that simply matches no endpoint lands
        // in exactly the same place. Either way the take sounds like the wrong
        // microphone with nothing explaining why (getopenscreen/openscreen#404).
        // "default" vetoes the name, it does not merely sit beside it. The picker
        // persists BOTH fields from whichever entry was clicked, and Chromium's own
        // Default entry carries the label "Default - Microphone (…)" — a string no
        // endpoint FriendlyName ever matches. Reading the name as an alternative
        // therefore warned about a microphone the user never chose, every time they
        // picked Default explicitly instead of leaving the picker alone.
        const bool wantedAParticularMicrophone =
            endpoint == WasapiCaptureEndpoint::Microphone && deviceId != L"default" &&
            (!deviceId.empty() || !deviceName.empty());
        if (wantedAParticularMicrophone) {
            std::cerr << "{\"event\":\"warning\",\"code\":\"microphone-defaulted\","
                         "\"message\":\"The requested microphone could not be resolved; "
                         "capturing the default input\"}"
                      << std::endl;
        }

        const EDataFlow flow =
            endpoint == WasapiCaptureEndpoint::SystemLoopback ? eRender : eCapture;
        hr = deviceEnumerator_->GetDefaultAudioEndpoint(flow, eConsole, &device_);
        if (!succeeded(hr, "GetDefaultAudioEndpoint")) {
            return false;
        }
    }

    selectedDeviceName_ = getDeviceFriendlyName(device_.Get());

    hr = device_->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr, &audioClient_);
    if (!checkEndpointResult(endpoint, hr, "IMMDevice::Activate(IAudioClient)")) {
        return false;
    }

    hr = audioClient_->GetMixFormat(&mixFormat_);
    if (!checkEndpointResult(endpoint, hr, "IAudioClient::GetMixFormat") || !mixFormat_) {
        return false;
    }

    if (!resolveInputFormat(mixFormat_)) {
        std::cerr << "ERROR: Unsupported WASAPI loopback mix format" << std::endl;
        return false;
    }

    const DWORD baseFlags =
        endpoint == WasapiCaptureEndpoint::SystemLoopback ? AUDCLNT_STREAMFLAGS_LOOPBACK : 0;
    const char* initLabel = initializeLabelForEndpoint(endpoint);
    useEventCallback_ = false;
    if (audioEvent_) {
        CloseHandle(audioEvent_);
        audioEvent_ = nullptr;
    }
    audioEvent_ = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    if (audioEvent_) {
        hr = audioClient_->Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            baseFlags | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            BufferDurationHns,
            0,
            mixFormat_,
            nullptr);
        if (SUCCEEDED(hr)) {
            hr = audioClient_->SetEventHandle(audioEvent_);
            if (SUCCEEDED(hr)) {
                useEventCallback_ = true;
            } else {
                std::cerr << "WARNING: IAudioClient::SetEventHandle failed (hr=0x" << std::hex
                          << hr << std::dec << "); falling back to 5ms polling" << std::endl;
                audioClient_.Reset();
                if (!checkEndpointResult(
                        endpoint,
                        device_->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr, &audioClient_),
                        "IMMDevice::Activate(IAudioClient fallback)")) {
                    return false;
                }
            }
        } else if (endpoint == WasapiCaptureEndpoint::Microphone && hr == E_ACCESSDENIED) {
            return checkEndpointResult(endpoint, hr, initLabel);
        } else {
            std::cerr << "INFO: WASAPI AUDCLNT_STREAMFLAGS_EVENTCALLBACK unavailable (hr=0x"
                      << std::hex << hr << std::dec << "); falling back to 5ms polling"
                      << std::endl;
            audioClient_.Reset();
            if (!checkEndpointResult(
                    endpoint,
                    device_->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr, &audioClient_),
                    "IMMDevice::Activate(IAudioClient fallback)")) {
                return false;
            }
        }
    }

    if (!useEventCallback_) {
        if (audioEvent_) {
            CloseHandle(audioEvent_);
            audioEvent_ = nullptr;
        }
        hr = audioClient_->Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            baseFlags,
            BufferDurationHns,
            0,
            mixFormat_,
            nullptr);
        if (!checkEndpointResult(endpoint, hr, initLabel)) {
            return false;
        }
    }

    hr = audioClient_->GetService(IID_PPV_ARGS(&captureClient_));
    if (!succeeded(hr, "IAudioClient::GetService(IAudioCaptureClient)")) {
        return false;
    }

    return true;
}

bool WasapiLoopbackCapture::resolveMicrophoneByName(const std::wstring& deviceName) {
    if (!deviceEnumerator_ || deviceName.empty()) {
        return false;
    }

    Microsoft::WRL::ComPtr<IMMDeviceCollection> devices;
    HRESULT hr = deviceEnumerator_->EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE, &devices);
    if (!succeeded(hr, "IMMDeviceEnumerator::EnumAudioEndpoints(eCapture)")) {
        return false;
    }

    UINT count = 0;
    hr = devices->GetCount(&count);
    if (!succeeded(hr, "IMMDeviceCollection::GetCount")) {
        return false;
    }

    Microsoft::WRL::ComPtr<IMMDevice> bestDevice;
    std::wstring bestId;
    std::wstring bestName;
    int bestScore = 0;
    for (UINT i = 0; i < count; ++i) {
        Microsoft::WRL::ComPtr<IMMDevice> candidate;
        hr = devices->Item(i, &candidate);
        if (FAILED(hr) || !candidate) {
            continue;
        }

        LPWSTR rawId = nullptr;
        std::wstring candidateId;
        if (SUCCEEDED(candidate->GetId(&rawId)) && rawId) {
            candidateId = rawId;
            CoTaskMemFree(rawId);
        }

        const std::wstring candidateName = getDeviceFriendlyName(candidate.Get());
        const int score = scoreDeviceName(candidateName, candidateId, deviceName);
        std::wcerr << L"Native microphone candidate: " << candidateName << L" score=" << score << std::endl;
        if (score > bestScore) {
            bestScore = score;
            bestDevice = candidate;
            bestId = candidateId;
            bestName = candidateName;
        }
    }

    if (!bestDevice || bestScore <= 0) {
        return false;
    }

    device_ = bestDevice;
    std::wcerr << L"Selected native microphone endpoint: " << bestName << L" id=" << bestId << std::endl;
    return true;
}

bool WasapiLoopbackCapture::resolveInputFormat(WAVEFORMATEX* mixFormat) {
    const GUID subtype = audioSubtypeFromFormat(mixFormat);
    if (subtype == GUID_NULL) {
        return false;
    }

    inputFormat_.subtype = subtype;
    inputFormat_.sampleRate = mixFormat->nSamplesPerSec;
    inputFormat_.channels = mixFormat->nChannels;
    inputFormat_.bitsPerSample = mixFormat->wBitsPerSample;
    inputFormat_.blockAlign = mixFormat->nBlockAlign;
    inputFormat_.avgBytesPerSec = mixFormat->nAvgBytesPerSec;
    return inputFormat_.sampleRate > 0 && inputFormat_.channels > 0 && inputFormat_.blockAlign > 0;
}

bool WasapiLoopbackCapture::start(AudioCallback callback) {
    if (!audioClient_ || !captureClient_ || !callback) {
        return false;
    }

    callback_ = std::move(callback);
    stopRequested_ = false;
    writtenFrames_ = 0;
    packetGapTracker_.reset(inputFormat_.sampleRate);

    HRESULT hr = audioClient_->Start();
    if (!succeeded(hr, "IAudioClient::Start")) {
        return false;
    }

    thread_ = std::thread([this] {
        const MmcssThread mmcss(L"Pro Audio");
        captureLoop();
    });
    return true;
}

void WasapiLoopbackCapture::stop() {
    stopRequested_ = true;
    if (audioEvent_) {
        SetEvent(audioEvent_);
    }
    if (thread_.joinable()) {
        thread_.join();
    }
    if (audioClient_) {
        audioClient_->Stop();
    }
}

const AudioInputFormat& WasapiLoopbackCapture::inputFormat() const {
    return inputFormat_;
}

const std::wstring& WasapiLoopbackCapture::selectedDeviceName() const {
    return selectedDeviceName_;
}

void WasapiLoopbackCapture::reportCaptureLoss(const char* operation, HRESULT hr) const {
    if (stopRequested_) {
        return;
    }
    const char* source = endpoint_ == WasapiCaptureEndpoint::Microphone ? "microphone" : "system-audio";
    std::ostringstream line;
    line << "{\"event\":\"warning\",\"code\":\"wasapi-audio-lost\",\"source\":\"" << source
         << "\",\"operation\":\"" << operation << "\",\"hr\":\"0x" << std::hex
         << static_cast<uint32_t>(hr) << "\"}\n";
    std::cerr << line.str();
}

void WasapiLoopbackCapture::captureLoop() {
    while (!stopRequested_) {
        UINT32 packetFrames = 0;
        HRESULT hr = captureClient_->GetNextPacketSize(&packetFrames);
        if (FAILED(hr)) {
            reportCaptureLoss("GetNextPacketSize", hr);
            return;
        }

        while (packetFrames > 0 && !stopRequested_) {
            BYTE* data = nullptr;
            UINT32 framesAvailable = 0;
            DWORD flags = 0;
            UINT64 devicePosition = 0;
            UINT64 qpcPosition = 0;

            hr = captureClient_->GetBuffer(&data, &framesAvailable, &flags, &devicePosition, &qpcPosition);
            if (hr == AUDCLNT_E_DEVICE_INVALIDATED) {
                reportCaptureLoss("GetBuffer", hr);
                return;
            }
            if (FAILED(hr)) {
                std::cerr << "ERROR: IAudioCaptureClient::GetBuffer failed (hr=0x" << std::hex
                          << hr << std::dec << ")" << std::endl;
                break;
            }

            const uint64_t gapFrames = packetGapTracker_.advance(
                framesAvailable,
                devicePosition,
                qpcPosition,
                (flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY) != 0,
                (flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR) != 0);
            writtenFrames_ += gapFrames;

            const DWORD byteCount = framesAvailable * inputFormat_.blockAlign;
            const int64_t timestampHns =
                static_cast<int64_t>(WasapiPacketGapTracker::framesToHns(writtenFrames_, inputFormat_.sampleRate));
            const int64_t durationHns =
                static_cast<int64_t>(WasapiPacketGapTracker::framesToHns(framesAvailable, inputFormat_.sampleRate));

            if (byteCount > 0) {
                const BYTE* packetData = data;
                if ((flags & AUDCLNT_BUFFERFLAGS_SILENT) != 0 || !data) {
                    silenceBuffer_.assign(byteCount, 0);
                    packetData = silenceBuffer_.data();
                }
                callback_(packetData, byteCount, timestampHns, durationHns, gapFrames);
            }

            writtenFrames_ += framesAvailable;
            hr = captureClient_->ReleaseBuffer(framesAvailable);
            if (hr == AUDCLNT_E_DEVICE_INVALIDATED) {
                reportCaptureLoss("ReleaseBuffer", hr);
                return;
            }

            hr = captureClient_->GetNextPacketSize(&packetFrames);
            if (hr == AUDCLNT_E_DEVICE_INVALIDATED) {
                reportCaptureLoss("GetNextPacketSize", hr);
                return;
            }
            if (FAILED(hr)) {
                std::cerr << "ERROR: IAudioCaptureClient::GetNextPacketSize failed (hr=0x"
                          << std::hex << hr << std::dec << ")" << std::endl;
                break;
            }
        }

        if (stopRequested_) {
            break;
        }
        if (useEventCallback_ && audioEvent_) {
            // Event-driven wakeup as soon as WASAPI delivers an audio buffer;
            // bounded at 50 ms so loopback stays responsive during silent periods
            // and stop() always wakes immediately via SetEvent(audioEvent_).
            WaitForSingleObject(audioEvent_, 50);
        } else {
            std::this_thread::sleep_for(std::chrono::milliseconds(5));
        }
    }

}
