#include "audio_sample_utils.h"
#include "desktop_icon_cover.h"
#include "dpi_awareness.h"
#include "frame_slot_clock.h"
#include "realtime_scheduling.h"
#include "mf_encoder.h"
#include "monitor_utils.h"
#include "wasapi_device_watcher.h"
#include "wasapi_loopback_capture.h"
#include "wasapi_render_keepalive.h"
#include "frame_visibility.h"
#include "webcam_capture.h"
#include "webcam_preview.h"
#include "capture_session.h"

#include <winrt/Windows.Foundation.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cctype>
#include <cstdint>
#include <functional>
#include <iostream>
#include <memory>
#include <mutex>
#include <ratio>
#include <string>
#include <string_view>
#include <thread>

namespace {

struct CaptureConfig {
    int schemaVersion = 1;
    int64_t displayId = 0;
    int64_t recordingId = 0;
    std::string sourceType = "display";
    std::string sourceId;
    std::string windowHandle;
    std::string outputPath;
    std::string webcamOutputPath;
    std::string webcamPreviewPath;
    std::string webcamPreviewShmName;
    std::string webcamPreviewEventName;
    int fps = 60;
    int width = 0;
    int height = 0;
    MonitorBounds bounds{};
    bool hasDisplayBounds = false;
    bool captureSystemAudio = false;
    bool captureMic = false;
    bool captureAecReference = false;
    bool captureCursor = false;
    bool webcamEnabled = false;
    bool preferSoftwareEncoder = false;
    // Adapters on which the hardware encoder stalled before, one per line: the
    // app remembers them (getopenscreen/openscreen#1544).
    std::string softwareEncoderAdapters;
    bool hideDesktopIcons = false;
    std::string microphoneDeviceId;
    std::string microphoneDeviceName;
    double microphoneGain = 1.0;
    std::string webcamDeviceId;
    std::string webcamDeviceName;
    std::string webcamDirectShowClsid;
    int webcamWidth = 0;
    int webcamHeight = 0;
    int webcamFps = 0;
};

struct CaptureControl {
    std::atomic<bool> stopRequested = false;
    std::atomic<bool> paused = false;
    std::mutex mutex;
    std::condition_variable cv;
    // Stop is signalled on its own mutex/CV pair, deliberately not on `mutex`
    // (the frame-state lock in main) and not on this struct's `mutex` either.
    //
    // The frame lock is held across GPU work that cannot be interrupted: the
    // WGC frame callback's CopyResource, and the video writer's staging-texture
    // Map/readback. Waiting for a stop behind it made shutdown depend on the
    // capture pipeline still being healthy -- and a `condition_variable` has to
    // re-acquire its mutex before `wait` can return, so one wedged driver call
    // left the main thread parked forever without emitting a single
    // [stop-timing] line (issue #252). Nothing on this pair touches either
    // frame lock, so a stop is always observed no matter what the GPU is doing.
    //
    // Threads that already hold the frame lock do call requestStop(), so the
    // lock order is frame mutex -> stopMutex. Nothing ever takes them the other
    // way round.
    std::mutex stopMutex;
    std::condition_variable stopCv;
    std::chrono::steady_clock::time_point pauseStartedAt;
    std::chrono::steady_clock::duration totalPausedDuration{};
    // Shared T0 for every stream's timeline (screen video, audio, webcam).
    // Set once, right before the video writer thread starts, so all streams
    // measure elapsed time from the same real-world instant.
    std::chrono::steady_clock::time_point recordingStartedAt;

    int64_t pausedDurationHns() {
        std::scoped_lock lock(mutex);
        auto total = totalPausedDuration;
        if (paused.load()) {
            total += std::chrono::steady_clock::now() - pauseStartedAt;
        }
        return std::chrono::duration_cast<std::chrono::nanoseconds>(total).count() / 100;
    }

    void setPaused(bool nextPaused) {
        std::scoped_lock lock(mutex);
        if (nextPaused == paused.load()) {
            return;
        }
        if (nextPaused) {
            pauseStartedAt = std::chrono::steady_clock::now();
        } else {
            totalPausedDuration += std::chrono::steady_clock::now() - pauseStartedAt;
        }
        paused = nextPaused;
    }

    // The single way to ask for a stop. Every caller goes through here so that
    // a future one cannot forget half of the handshake.
    void requestStop() {
        {
            std::scoped_lock lock(stopMutex);
            stopRequested = true;
        }
        // Publishing the flag under `stopMutex` before notifying is what makes
        // waitForStop() immune to a wakeup landing between its predicate check
        // and its enqueue on the CV.
        stopCv.notify_all();
        // The frame pipeline parks on `cv`; wake it too so the video writer
        // notices on this pass instead of after its next 100 ms timeout.
        cv.notify_all();
    }

    void waitForStop() {
        std::unique_lock lock(stopMutex);
        // Bounded even though requestStop() publishes under `stopMutex`. This
        // is the one wait in the helper that must never be able to hang, and
        // re-reading an atomic every 200 ms costs nothing to guarantee it.
        while (!stopRequested.load()) {
            stopCv.wait_for(lock, std::chrono::milliseconds(200));
        }
    }
};

int readEnvInt(const char* name, int fallback) {
    char raw[32]{};
    const DWORD length = GetEnvironmentVariableA(name, raw, static_cast<DWORD>(sizeof(raw)));
    if (length == 0 || length >= sizeof(raw)) {
        return fallback;
    }

    try {
        return std::stoi(raw);
    } catch (...) {
        return fallback;
    }
}

// Rollback lever for the pull-based WGC frame delivery (default; see
// wgc_session.h). Forces the previously-shipped FrameArrived-callback path
// instead, for anyone hit by a regression the pull-based path was not tested
// against. Kept only until the pull-based path has enough field time to
// retire this flag and the legacy path with it.
bool useLegacyFrameCallback() {
    return readEnvInt("OPENSCREEN_WGC_LEGACY_FRAME_CALLBACK", 0) != 0;
}

std::wstring utf8ToWide(const std::string& value) {
    if (value.empty()) {
        return {};
    }

    const int size = MultiByteToWideChar(CP_UTF8, 0, value.data(), static_cast<int>(value.size()), nullptr, 0);
    std::wstring result(static_cast<size_t>(size), L'\0');
    MultiByteToWideChar(CP_UTF8, 0, value.data(), static_cast<int>(value.size()), result.data(), size);
    return result;
}

std::string wideToUtf8(const std::wstring& value) {
    if (value.empty()) {
        return {};
    }

    const int size = WideCharToMultiByte(CP_UTF8, 0, value.data(), static_cast<int>(value.size()), nullptr, 0, nullptr, nullptr);
    std::string result(static_cast<size_t>(size), '\0');
    WideCharToMultiByte(CP_UTF8, 0, value.data(), static_cast<int>(value.size()), result.data(), size, nullptr, nullptr);
    return result;
}

std::string jsonEscape(const std::string& value) {
    std::string result;
    result.reserve(value.size());
    for (const char c : value) {
        switch (c) {
            case '\\':
                result += "\\\\";
                break;
            case '"':
                result += "\\\"";
                break;
            case '\n':
                result += "\\n";
                break;
            case '\r':
                result += "\\r";
                break;
            case '\t':
                result += "\\t";
                break;
            default:
                result.push_back(c);
                break;
        }
    }
    return result;
}

// HighPart:LowPart, matching how Windows tooling and QueryDisplayConfig traces
// spell a LUID, so a value from a bug report can be grepped against them.
std::string formatLuid(const LUID& luid) {
    return std::to_string(luid.HighPart) + ":" + std::to_string(luid.LowPart);
}

// Reports which GPU the capture device landed on, and which one actually drives
// the monitor being captured.
//
// WgcSession creates its device with D3D11CreateDevice(nullptr, ...) -- the
// default adapter -- and nothing anywhere asks whether that is the adapter that
// owns the target display. On a single-GPU machine the question does not arise.
// On a hybrid laptop, a machine with a discrete card, or one with virtual
// display adapters, the two can differ, and then every frame WGC delivers has
// crossed an adapter boundary before the caller ever touches it. That crossing
// is driver work on both GPUs, and it is the most plausible remaining candidate
// for the stop hangs in #252 / #327, which nobody has reproduced on hardware we
// control.
//
// This does not change behaviour, and deliberately so: it turns the next bug
// report into evidence instead of another round of guessing. Failures here are
// silent -- a diagnostic that can abort a recording is worse than no diagnostic.
// Returns the device adapter's description, empty if it could not be read.
std::string reportCaptureAdapters(ID3D11Device* device, HMONITOR targetMonitor) {
    if (!device) {
        return {};
    }

    Microsoft::WRL::ComPtr<IDXGIDevice> dxgiDevice;
    if (FAILED(device->QueryInterface(IID_PPV_ARGS(&dxgiDevice)))) {
        return {};
    }
    Microsoft::WRL::ComPtr<IDXGIAdapter> deviceAdapter;
    if (FAILED(dxgiDevice->GetAdapter(&deviceAdapter))) {
        return {};
    }
    DXGI_ADAPTER_DESC deviceDesc{};
    if (FAILED(deviceAdapter->GetDesc(&deviceDesc))) {
        return {};
    }
    const std::string deviceAdapterName = wideToUtf8(deviceDesc.Description);

    // The device's own adapter knows its factory, so there is no need to create
    // one (and no second code path to keep alive if that ever needs a flag).
    Microsoft::WRL::ComPtr<IDXGIFactory1> factory;
    if (FAILED(deviceAdapter->GetParent(IID_PPV_ARGS(&factory)))) {
        return deviceAdapterName;
    }

    std::wstring monitorAdapterName;
    std::string monitorAdapterLuid;
    bool monitorAdapterFound = false;
    bool sameAdapter = false;
    // Set when EnumOutputs says the outputs could not be looked at, rather than
    // that there are none. The two are different answers and the event reports
    // them differently -- see the comment on the inner loop.
    bool enumerationUnavailable = false;
    // The loops end on FAILED(), not on DXGI_ERROR_NOT_FOUND specifically.
    // NOT_FOUND is itself a failure code, so one test covers the normal end of
    // the enumeration and every other way it can stop -- and the other ways are
    // what matter here: neither call fills its out-pointer when it fails, so
    // testing only for NOT_FOUND left a null ComPtr to be dereferenced on the
    // next line, taking down a recording from inside the one function in this
    // file that promises never to.
    for (UINT adapterIndex = 0;; ++adapterIndex) {
        Microsoft::WRL::ComPtr<IDXGIAdapter1> adapter;
        if (FAILED(factory->EnumAdapters1(adapterIndex, &adapter)) || !adapter) {
            break;
        }
        for (UINT outputIndex = 0;; ++outputIndex) {
            Microsoft::WRL::ComPtr<IDXGIOutput> output;
            // NOT_CURRENTLY_AVAILABLE is the exception to the rule above, and it
            // has to be told apart: it is what EnumOutputs answers a process in
            // session 0, and it means the outputs could not be inspected rather
            // than that the adapter has none. Collapsing the two would report
            // "no adapter claims this monitor" for a machine we never got to
            // look at -- and that is a value this diagnostic tells its readers
            // to interpret as an active virtual display. Same class of lie as
            // the identical descriptions this event was just fixed for.
            const HRESULT outputHr = adapter->EnumOutputs(outputIndex, &output);
            if (outputHr == DXGI_ERROR_NOT_CURRENTLY_AVAILABLE) {
                enumerationUnavailable = true;
                break;
            }
            if (FAILED(outputHr) || !output) {
                break;
            }
            DXGI_OUTPUT_DESC outputDesc{};
            if (FAILED(output->GetDesc(&outputDesc)) || outputDesc.Monitor != targetMonitor) {
                continue;
            }
            DXGI_ADAPTER_DESC1 adapterDesc{};
            if (FAILED(adapter->GetDesc1(&adapterDesc))) {
                continue;
            }
            monitorAdapterName = adapterDesc.Description;
            monitorAdapterLuid = formatLuid(adapterDesc.AdapterLuid);
            monitorAdapterFound = true;
            // Compared by LUID rather than by description, because two adapters
            // of the same model report the same string.
            sameAdapter = adapterDesc.AdapterLuid.LowPart == deviceDesc.AdapterLuid.LowPart &&
                adapterDesc.AdapterLuid.HighPart == deviceDesc.AdapterLuid.HighPart;
        }
        if (monitorAdapterFound) {
            break;
        }
    }

    // The LUIDs are reported, not just the descriptions, because on the exact
    // configuration this diagnostic exists to catch the two descriptions are
    // IDENTICAL. An IddCx virtual display driver renders through the physical
    // GPU and inherits its description string while being a separate DXGI
    // adapter with its own LUID -- measured on a rented multi-adapter box:
    //
    //   adapter[0]  NVIDIA Quadro RTX 4000   LUID 0:24084       -> \\.\DISPLAY1
    //   adapter[1]  NVIDIA Quadro RTX 4000   LUID 0:12889146    -> the IDD
    //
    // So a machine with the divergence would have printed two identical names
    // next to sameAdapter:false, which reads as a bug in this reporting rather
    // than as the finding it is. The comparison was always by LUID; only the
    // output was ambiguous.
    std::cout << "{\"event\":\"capture-adapter\",\"schemaVersion\":2,\"deviceAdapter\":\""
              << jsonEscape(wideToUtf8(deviceDesc.Description)) << "\",\"deviceLuid\":\""
              << formatLuid(deviceDesc.AdapterLuid) << "\",\"monitorAdapter\":";
    if (monitorAdapterFound) {
        std::cout << "\"" << jsonEscape(wideToUtf8(monitorAdapterName)) << "\",\"monitorLuid\":\""
                  << monitorAdapterLuid << "\",\"monitorLookup\":\"ok\",\"sameAdapter\":"
                  << (sameAdapter ? "true" : "false");
    } else if (enumerationUnavailable) {
        // Session 0: the outputs were never inspected. Reported as its own
        // state so nobody reads it as a finding about the hardware.
        std::cout << "null,\"monitorLuid\":null,\"monitorLookup\":\"unavailable\",\"sameAdapter\":null";
    } else {
        // The enumeration completed and no output claims this monitor: it is
        // driven by something DXGI does not enumerate, which on the machines in
        // #252 would mean a virtual display adapter. Worth seeing in its own
        // right -- but only distinguishable from the case above because that
        // one is now labelled.
        std::cout << "null,\"monitorLuid\":null,\"monitorLookup\":\"no-output-claims-it\",\"sameAdapter\":null";
    }
    std::cout << "}" << std::endl;

    // The full enumeration, to stderr, once at startup. Two adapters sharing a
    // description is the thing a reader needs to see with their own eyes before
    // they will believe sameAdapter over the names, and an adapter with no
    // output at all is how an inactive virtual display presents.
    for (UINT adapterIndex = 0;; ++adapterIndex) {
        Microsoft::WRL::ComPtr<IDXGIAdapter1> adapter;
        if (FAILED(factory->EnumAdapters1(adapterIndex, &adapter)) || !adapter) {
            break;
        }
        DXGI_ADAPTER_DESC1 desc{};
        if (FAILED(adapter->GetDesc1(&desc))) {
            continue;
        }
        std::cerr << "[adapters] " << adapterIndex << " luid=" << formatLuid(desc.AdapterLuid)
                  << " \"" << wideToUtf8(desc.Description) << "\"";
        UINT outputCount = 0;
        bool outputsUnavailable = false;
        for (UINT outputIndex = 0;; ++outputIndex) {
            Microsoft::WRL::ComPtr<IDXGIOutput> output;
            const HRESULT outputHr = adapter->EnumOutputs(outputIndex, &output);
            if (outputHr == DXGI_ERROR_NOT_CURRENTLY_AVAILABLE) {
                outputsUnavailable = true;
                break;
            }
            if (FAILED(outputHr) || !output) {
                break;
            }
            DXGI_OUTPUT_DESC outputDesc{};
            if (SUCCEEDED(output->GetDesc(&outputDesc))) {
                std::cerr << (outputCount == 0 ? " outputs=" : ",") << wideToUtf8(outputDesc.DeviceName)
                          << (outputDesc.Monitor == targetMonitor ? "(captured)" : "");
            }
            ++outputCount;
        }
        if (outputsUnavailable) {
            // Not the same as none: session 0 refuses the question entirely.
            std::cerr << " outputs=unavailable";
        } else if (outputCount == 0) {
            std::cerr << " outputs=none";
        }
        std::cerr << std::endl;
    }
    return deviceAdapterName;
}


bool findBool(const std::string& json, const std::string& key, bool fallback) {
    auto pos = json.find("\"" + key + "\"");
    if (pos == std::string::npos) {
        return fallback;
    }
    pos = json.find(':', pos);
    if (pos == std::string::npos) {
        return fallback;
    }
    pos += 1;
    while (pos < json.size() && std::isspace(static_cast<unsigned char>(json[pos]))) {
        pos += 1;
    }
    if (json.compare(pos, 4, "true") == 0) {
        return true;
    }
    if (json.compare(pos, 5, "false") == 0) {
        return false;
    }
    return fallback;
}

int64_t findInt64(const std::string& json, const std::string& key, int64_t fallback) {
    auto pos = json.find("\"" + key + "\"");
    if (pos == std::string::npos) {
        return fallback;
    }
    pos = json.find(':', pos);
    if (pos == std::string::npos) {
        return fallback;
    }
    pos += 1;
    while (pos < json.size() && std::isspace(static_cast<unsigned char>(json[pos]))) {
        pos += 1;
    }
    try {
        return std::stoll(json.substr(pos));
    } catch (...) {
        return fallback;
    }
}

int findInt(const std::string& json, const std::string& key, int fallback) {
    return static_cast<int>(findInt64(json, key, fallback));
}

double findDouble(const std::string& json, const std::string& key, double fallback) {
    auto pos = json.find("\"" + key + "\"");
    if (pos == std::string::npos) {
        return fallback;
    }
    pos = json.find(':', pos);
    if (pos == std::string::npos) {
        return fallback;
    }
    pos += 1;
    while (pos < json.size() && std::isspace(static_cast<unsigned char>(json[pos]))) {
        pos += 1;
    }
    try {
        return std::stod(json.substr(pos));
    } catch (...) {
        return fallback;
    }
}

std::string findString(const std::string& json, const std::string& key) {
    auto pos = json.find("\"" + key + "\"");
    if (pos == std::string::npos) {
        return {};
    }
    pos = json.find(':', pos);
    if (pos == std::string::npos) {
        return {};
    }
    pos += 1;
    while (pos < json.size() && std::isspace(static_cast<unsigned char>(json[pos]))) {
        pos += 1;
    }
    if (pos >= json.size() || json[pos] != '"') {
        return {};
    }
    pos += 1;

    std::string result;
    while (pos < json.size()) {
        const char c = json[pos++];
        if (c == '"') {
            break;
        }
        if (c == '\\' && pos < json.size()) {
            const char escaped = json[pos++];
            switch (escaped) {
                case '\\':
                case '"':
                case '/':
                    result.push_back(escaped);
                    break;
                case 'n':
                    result.push_back('\n');
                    break;
                case 'r':
                    result.push_back('\r');
                    break;
                case 't':
                    result.push_back('\t');
                    break;
                default:
                    result.push_back(escaped);
                    break;
            }
            continue;
        }
        result.push_back(c);
    }
    return result;
}

std::string parseWindowHandleFromSourceId(const std::string& sourceId) {
    constexpr char prefix[] = "window:";
    if (sourceId.rfind(prefix, 0) != 0) {
        return {};
    }

    const size_t start = sizeof(prefix) - 1;
    const size_t end = sourceId.find(':', start);
    const std::string handle = sourceId.substr(start, end == std::string::npos ? std::string::npos : end - start);
    return handle.empty() ? std::string{} : handle;
}

HWND parseWindowHandle(const std::string& value) {
    if (value.empty()) {
        return nullptr;
    }

    try {
        size_t parsed = 0;
        const int base = value.rfind("0x", 0) == 0 || value.rfind("0X", 0) == 0 ? 16 : 10;
        const uint64_t handleValue = std::stoull(value, &parsed, base);
        if (parsed != value.size() || handleValue == 0) {
            return nullptr;
        }
        return reinterpret_cast<HWND>(static_cast<uintptr_t>(handleValue));
    } catch (...) {
        return nullptr;
    }
}

bool parseConfig(const std::string& json, CaptureConfig& config) {
    config.schemaVersion = findInt(json, "schemaVersion", 1);
    config.outputPath = findString(json, "screenPath");
    if (config.outputPath.empty()) {
        config.outputPath = findString(json, "outputPath");
    }
    if (config.outputPath.empty()) {
        return false;
    }

    config.recordingId = findInt64(json, "recordingId", 0);
    config.sourceType = findString(json, "sourceType");
    if (config.sourceType.empty()) {
        config.sourceType = "display";
    }
    config.sourceId = findString(json, "sourceId");
    config.windowHandle = findString(json, "windowHandle");
    if (config.windowHandle.empty()) {
        config.windowHandle = parseWindowHandleFromSourceId(config.sourceId);
    }
    config.displayId = findInt64(json, "displayId", 0);
    config.fps = std::clamp(findInt(json, "fps", 60), 1, 120);
    config.width = findInt(json, "videoWidth", findInt(json, "width", 0));
    config.height = findInt(json, "videoHeight", findInt(json, "height", 0));
    config.bounds.x = findInt(json, "displayX", 0);
    config.bounds.y = findInt(json, "displayY", 0);
    config.bounds.width = findInt(json, "displayW", 0);
    config.bounds.height = findInt(json, "displayH", 0);
    config.hasDisplayBounds = findBool(json, "hasDisplayBounds", false);
    config.captureSystemAudio = findBool(json, "captureSystemAudio", false);
    config.captureMic = findBool(json, "captureMic", false);
    config.captureAecReference = findBool(json, "captureAecReference", false);
    config.captureCursor = findBool(json, "captureCursor", false);
    config.webcamEnabled = findBool(json, "webcamEnabled", false);
    config.preferSoftwareEncoder = findBool(json, "preferSoftwareEncoder", false);
    config.softwareEncoderAdapters = findString(json, "softwareEncoderAdapters");
    config.hideDesktopIcons = findBool(json, "hideDesktopIcons", false);
    config.microphoneDeviceId = findString(json, "microphoneDeviceId");
    config.microphoneDeviceName = findString(json, "microphoneDeviceName");
    config.microphoneGain = findDouble(json, "microphoneGain", 1.0);
    config.webcamDeviceId = findString(json, "webcamDeviceId");
    config.webcamDeviceName = findString(json, "webcamDeviceName");
    config.webcamDirectShowClsid = findString(json, "webcamDirectShowClsid");
    config.webcamOutputPath = findString(json, "webcamPath");
    config.webcamPreviewPath = findString(json, "webcamPreviewPath");
    config.webcamPreviewShmName = findString(json, "webcamPreviewShmName");
    config.webcamPreviewEventName = findString(json, "webcamPreviewEventName");
    config.webcamWidth = findInt(json, "webcamWidth", 0);
    config.webcamHeight = findInt(json, "webcamHeight", 0);
    config.webcamFps = findInt(json, "webcamFps", 0);
    return true;
}

void readCaptureCommands(CaptureControl& control, const std::function<void(bool)>& onPauseChanged) {
    std::string line;
    while (std::getline(std::cin, line)) {
        // The comparisons below are exact, so a stray carriage return would
        // drop the command in total silence -- the one command this helper
        // must never fail to act on.
        while (!line.empty() && (line.back() == '\r' || line.back() == '\n')) {
            line.pop_back();
        }
        if (line == "stop" || line == "q" || line == "quit") {
            // Acknowledged before anything else runs. Issue #252 was reported
            // with no way to tell "the helper never saw the stop" apart from
            // "the helper saw it and then wedged"; this line settles that in
            // every future report.
            std::cerr << "[stop-timing] step=command-received elapsed_ms=0" << std::endl;
            control.requestStop();
            return;
        }
        if (line == "pause") {
            control.setPaused(true);
            onPauseChanged(true);
            std::cout << "{\"event\":\"recording-paused\",\"schemaVersion\":2}" << std::endl;
            control.cv.notify_all();
            continue;
        }
        if (line == "resume") {
            control.setPaused(false);
            onPauseChanged(false);
            std::cout << "{\"event\":\"recording-resumed\",\"schemaVersion\":2}" << std::endl;
            control.cv.notify_all();
            continue;
        }
    }
    // stdin closed: the parent is gone or ended the channel, which is also a
    // stop. Electron relies on this as a backstop for a dropped `stop` write.
    std::cerr << "[stop-timing] step=stdin-eof elapsed_ms=0" << std::endl;
    control.requestStop();
}

} // namespace

// `wmain`, not `main`: the config JSON arrives on the command line, and a narrow
// `argv` is transcoded by the CRT through the ANSI code page, not UTF-8. Every
// non-ASCII character in the output path (a user name under AppData, a folder
// name) came out as bytes `utf8ToWide` could not decode, so Media Foundation was
// handed a directory that does not exist and failed with ERROR_PATH_NOT_FOUND
// (0x80070003) before any encoder was involved (getopenscreen/openscreen#483).
int wmain(int argc, wchar_t* argv[]) {
    // Before anything reads a coordinate. `findMonitorForCapture` matches the
    // config's display bounds against the rects `EnumDisplayMonitors` reports,
    // and the caller sends those bounds in physical pixels; a DPI-unaware
    // process would compare them against virtualized ones and silently record
    // the wrong screen (getopenscreen/openscreen#346). Refusing to start is the
    // honest outcome -- a recording of the wrong monitor is discovered far too
    // late to be worth salvaging.
    if (!enablePerMonitorV2DpiAwareness()) {
        std::cerr << "ERROR: Could not enable per-monitor-v2 DPI awareness" << std::endl;
        return 1;
    }
    const HighResolutionTiming highResolutionTiming;

    if (argc < 2) {
        std::cerr << "ERROR: Missing JSON config argument" << std::endl;
        return 1;
    }

    winrt::init_apartment(winrt::apartment_type::multi_threaded);

    // A DirectShow-only camera cannot be previewed by the editor's MF reader.
    // Reuse the recording graph and shared memory without starting a recording.
    if (std::wstring_view(argv[1]) == L"--preview-directshow") {
        if (argc != 6 || !*argv[2] || !*argv[3] || !*argv[4] || !*argv[5]) {
            return 1;
        }
        WebcamPreviewShmWriter writer;
        if (!writer.open(argv[4], argv[5])) {
            return 1;
        }
        DirectShowWebcamCapture camera;
        if (!camera.initialize(L"", argv[2], argv[3], 1280, 720, 30)) {
            return 1;
        }
        camera.setShmPreviewWriter(&writer);
        if (!camera.start()) {
            return 1;
        }
        // EOF releases the camera on handoff, including when the parent exits.
        std::cin.get();
        camera.stop();
        return 0;
    }

    CaptureConfig config;
    if (!parseConfig(wideToUtf8(argv[1]), config)) {
        std::cerr << "ERROR: Failed to parse config JSON" << std::endl;
        return 1;
    }

    char injectDefaultSinkWriterFailure[2]{};
    const DWORD injectDefaultSinkWriterFailureLength = GetEnvironmentVariableA(
        "OPENSCREEN_WGC_TEST_INJECT_DEFAULT_SINK_WRITER_FAILURE_ONCE",
        injectDefaultSinkWriterFailure,
        static_cast<DWORD>(sizeof(injectDefaultSinkWriterFailure)));
    const bool injectDefaultSinkWriterFailureOnce =
        injectDefaultSinkWriterFailureLength == 1 &&
        injectDefaultSinkWriterFailure[0] == '1';

    // Test-only: stall the video writer inside the frame lock the way a wedged
    // GPU readback does. Issue #252 only reproduced on one multi-adapter machine
    // with virtual display drivers; this makes the same failure reachable on
    // ordinary hardware, so the stop path can be regression-tested at all.
    const int testStallReadbackMs =
        std::max(0, readEnvInt("OPENSCREEN_WGC_TEST_STALL_READBACK_MS", 0));
    // Test-only: stall the WGC frame *callback* itself while it holds the
    // same frame lock, rather than the writer's readback -- the shape
    // getopenscreen/openscreen#460 actually reproduced on Intel HD 520
    // ("A WGC frame callback did not finish"). Distinct from
    // testStallReadbackMs above because quiesceLegacyCallback()'s drain only
    // ever sees the callback side: a stall placed in the writer instead leaves
    // callbacksInFlight_ at zero and wgcDrained true, which cannot exercise
    // the video-writer-join skip this stall exists to test.
    //
    // Requires OPENSCREEN_WGC_LEGACY_FRAME_CALLBACK=1: there is no callback
    // thread to stall on the default pull path, which is the point of it --
    // the wedge lands on the writer thread instead, where
    // testStallReadbackMs already reaches it and the video-writer-join
    // watchdog, not the drain, is what bounds it.
    const int testStallFrameCallbackMs =
        std::max(0, readEnvInt("OPENSCREEN_WGC_TEST_STALL_FRAME_CALLBACK_MS", 0));

    std::cout << "{\"event\":\"ready\",\"schemaVersion\":2}" << std::endl;

    // Declared before the session so it outlives it: the icons come back only
    // once nothing is recording any more.
    DesktopIconCover desktopIconCover;
    CaptureSession session;
    HMONITOR capturedMonitor = nullptr;
    if (config.sourceType == "display") {
        HMONITOR monitor = findMonitorForCapture(
            config.displayId,
            config.hasDisplayBounds ? &config.bounds : nullptr);
        if (!monitor) {
            std::cerr << "ERROR: Could not resolve monitor" << std::endl;
            return 1;
        }
        capturedMonitor = monitor;
        if (!session.initialize(monitor, config.fps, config.captureCursor)) {
            std::cerr << "ERROR: Failed to initialize display capture: Windows Graphics Capture "
                         "was refused and DXGI Desktop Duplication could not start either"
                      << std::endl;
            return 1;
        }
        // Before `recording-started`, so the first frame is already clean. A cover
        // that cannot be placed costs the option, never the recording.
        if (config.hideDesktopIcons && !desktopIconCover.show(monitor)) {
            std::cerr << "WARNING: Desktop icons stay visible in this recording" << std::endl;
        }
    } else if (config.sourceType == "window") {
        HWND window = parseWindowHandle(config.windowHandle);
        if (!window || !IsWindow(window)) {
            std::cerr << "ERROR: Native window capture requires a valid HWND" << std::endl;
            return 1;
        }
        // A window is captured by whichever display it currently sits on, which
        // is the adapter that matters for the same reason a monitor's does.
        capturedMonitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        // A window source would otherwise lose every context menu and dropdown,
        // which are windows of their own (getopenscreen/openscreen#894). Windows 11
        // 24H2+ can draw them into this capture; OPENSCREEN_WGC_DISABLE_SECONDARY_
        // WINDOWS=1 restores the window-only capture. Never for a monitor source,
        // which already contains everything on that screen.
        const bool includeSecondaryWindows =
            readEnvInt("OPENSCREEN_WGC_DISABLE_SECONDARY_WINDOWS", 0) != 1;
        if (!session.initialize(window, config.fps, config.captureCursor, includeSecondaryWindows)) {
            std::cerr << "ERROR: Failed to initialize window capture (Windows Graphics Capture)" << std::endl;
            return 1;
        }
    } else {
        std::cerr << "ERROR: Unsupported native capture source type: " << config.sourceType << std::endl;
        return 1;
    }

    const std::string captureAdapterName = reportCaptureAdapters(session.device(), capturedMonitor);
    if (!captureAdapterName.empty() &&
        ("\n" + config.softwareEncoderAdapters + "\n").find("\n" + captureAdapterName + "\n") !=
            std::string::npos) {
        std::cerr << "INFO: The hardware encoder stalled on this adapter before; "
                  << "using the software encoder." << std::endl;
        config.preferSoftwareEncoder = true;
    }

    // WGC owns the captured texture size, and the encoder uses it as it is
    // whenever H.264 can take it. A frame too large for any H.264 encoder -- a
    // 5120x2160 screen (getopenscreen/openscreen#1514) -- is scaled down on
    // the GPU to the size fitH264FrameSize picks.
    const int captureWidth = (std::max(2, session.captureWidth()) / 2) * 2;
    const int captureHeight = (std::max(2, session.captureHeight()) / 2) * 2;
    const FrameSize encodeSize = fitH264FrameSize(captureWidth, captureHeight, config.fps);
    const int width = encodeSize.width;
    const int height = encodeSize.height;
    if (width != captureWidth || height != captureHeight) {
        std::cout << "{\"event\":\"encode-size\",\"schemaVersion\":2,\"captureWidth\":" << captureWidth
                  << ",\"captureHeight\":" << captureHeight << ",\"width\":" << width
                  << ",\"height\":" << height << "}" << std::endl;
    }

    const int pixels = width * height;
    const int bitrate = pixels >= 3840 * 2160 ? 45'000'000 : pixels >= 2560 * 1440 ? 28'000'000 : 18'000'000;

    WebcamCapture webcamCapture;
    bool webcamActive = false;
    // Decided before initialize(), not after: it selects the capture pixel
    // format, and only a camera going to its own file can use NV12 -- an inline
    // picture-in-picture composite needs the frame as BGRA.
    bool writeSeparateWebcam = config.webcamEnabled && !config.webcamOutputPath.empty();
    if (config.webcamEnabled) {
        if (!webcamCapture.initialize(
                utf8ToWide(config.webcamDeviceId),
                utf8ToWide(config.webcamDeviceName),
                utf8ToWide(config.webcamDirectShowClsid),
                config.webcamWidth,
                config.webcamHeight,
                config.webcamFps > 0 ? config.webcamFps : config.fps,
                writeSeparateWebcam)) {
            // Non-fatal: a screen+audio recording the user can still use is far
            // better than losing the whole recording because one camera device
            // didn't match. Report it so the renderer can inform the user (and,
            // historically, fall back to a browser-recorded webcam sidecar), but
            // let capture continue without a native webcam track.
            std::cerr << "WARNING: Failed to initialize native webcam capture; continuing without webcam"
                      << std::endl;
            std::cout << "{\"event\":\"warning\",\"code\":\"webcam-unavailable\",\"message\":"
                         "\"Failed to initialize native webcam capture\"}"
                      << std::endl;
            config.webcamEnabled = false;
            writeSeparateWebcam = false;
        } else {
            std::cout << "{\"event\":\"webcam-format\",\"schemaVersion\":2,\"width\":" << webcamCapture.width()
                      << ",\"height\":" << webcamCapture.height()
                      << ",\"fps\":" << webcamCapture.fps()
                      << ",\"deviceName\":\"" << jsonEscape(wideToUtf8(webcamCapture.selectedDeviceName()))
                      << "\"}" << std::endl;
            // writeSeparateWebcam was decided above, before the pixel format.
        }
    }

    WasapiLoopbackCapture loopbackCapture;
    WasapiLoopbackCapture microphoneCapture;
    // getopenscreen/openscreen#724, diagnostic only: logs render/capture endpoint
    // state transitions for the duration of the recording, so a report of a headset
    // dropping mid-take can be correlated against a real timestamped Windows event
    // instead of guessed at. Does not change recording behavior in any way.
    const bool deviceWatchEnabled = readEnvInt("OPENSCREEN_WGC_LOG_AUDIO_DEVICE_EVENTS", 0) == 1;
    WasapiDeviceWatcher deviceWatcher;
    bool deviceWatchActive = false;
    const auto stopDeviceWatchIfActive = [&]() {
        if (deviceWatchActive) {
            deviceWatcher.stop();
            deviceWatchActive = false;
        }
    };
    // getopenscreen/openscreen#724: confirmed on real hardware that a mic-only
    // recording lets a wireless headset's own idle timer fire and drop it, while
    // the same recording with system audio (which reads the render endpoint via
    // loopback) does not. Only needed when system audio is off: loopback capture
    // already keeps the endpoint busy with real content on its own, so running
    // this alongside it would be redundant and would additionally get captured
    // into the recording's system-audio track, which mic-only never touches.
    // Non-fatal: a recording with no output device to keep alive, or one where
    // another app holds it exclusively, is unaffected either way.
    const bool wantAecReferenceOnly =
        config.captureMic && !config.captureSystemAudio && config.captureAecReference;
    bool captureLoopbackActive = config.captureSystemAudio;
    const bool renderKeepAliveEnabled =
        !config.captureSystemAudio && !wantAecReferenceOnly &&
        readEnvInt("OPENSCREEN_WGC_DISABLE_AUDIO_KEEPALIVE", 0) != 1;
    WasapiRenderKeepAlive renderKeepAlive;
    bool renderKeepAliveActive = false;
    const auto stopRenderKeepAliveIfActive = [&]() {
        if (renderKeepAliveActive) {
            renderKeepAlive.stop();
            renderKeepAliveActive = false;
        }
    };
    const AudioInputFormat* audioFormat = nullptr;
    AudioInputFormat encoderAudioFormat{};
    AudioInputFormat systemAudioFormat{};
    AudioInputFormat microphoneAudioFormat{};
    if (config.captureSystemAudio || wantAecReferenceOnly) {
        if (!loopbackCapture.initializeSystemLoopback()) {
            if (config.captureSystemAudio) {
                std::cerr << "ERROR: Failed to initialize WASAPI loopback capture" << std::endl;
                return 1;
            }
            std::cerr << "WARNING: Could not initialize WASAPI loopback for AEC reference; continuing mic-only"
                      << std::endl;
            captureLoopbackActive = false;
        } else {
            captureLoopbackActive = true;
            systemAudioFormat = loopbackCapture.inputFormat();
            audioFormat = &loopbackCapture.inputFormat();
        }
    }
    if (config.captureMic) {
        if (!microphoneCapture.initializeMicrophone(
                utf8ToWide(config.microphoneDeviceId),
                utf8ToWide(config.microphoneDeviceName))) {
            std::cerr << "ERROR: Failed to initialize WASAPI microphone capture" << std::endl;
            return 1;
        }
        microphoneAudioFormat = microphoneCapture.inputFormat();
        if (!audioFormat) {
            audioFormat = &microphoneCapture.inputFormat();
        }
    }
    if (audioFormat) {
        std::cout << "{\"event\":\"audio-format\",\"schemaVersion\":2,\"sampleRate\":" << audioFormat->sampleRate
                  << ",\"channels\":" << audioFormat->channels
                  << ",\"bitsPerSample\":" << audioFormat->bitsPerSample
                  << ",\"system\":" << (config.captureSystemAudio ? "true" : "false")
                  << ",\"microphone\":" << (config.captureMic ? "true" : "false");
        if (config.captureMic) {
            std::cout << ",\"microphoneDeviceName\":\""
                      << jsonEscape(wideToUtf8(microphoneCapture.selectedDeviceName())) << "\"";
        }
        std::cout << "}" << std::endl;
        AudioInputFormat sourceForEncoder = *audioFormat;
        const int forcedAacSourceRate = readEnvInt("OPENSCREEN_WGC_FORCE_AAC_SOURCE_RATE", 0);
        if (forcedAacSourceRate > 0) {
            sourceForEncoder.sampleRate = static_cast<UINT32>(forcedAacSourceRate);
            sourceForEncoder.avgBytesPerSec =
                sourceForEncoder.sampleRate * sourceForEncoder.blockAlign;
        }
        if (readEnvInt("OPENSCREEN_WGC_DISABLE_AAC_RATE_SNAP", 0) == 1) {
            encoderAudioFormat = sourceForEncoder;
            encoderAudioFormat.subtype = MFAudioFormat_PCM;
            encoderAudioFormat.channels = 2;
            encoderAudioFormat.bitsPerSample = 16;
            encoderAudioFormat.blockAlign = 4;
            encoderAudioFormat.avgBytesPerSec = encoderAudioFormat.sampleRate * 4;
        } else {
            encoderAudioFormat = makeAacCompatibleAudioFormat(sourceForEncoder);
        }

        std::cout << "{\"event\":\"encoder-audio-format\",\"schemaVersion\":2,\"sampleRate\":"
                  << encoderAudioFormat.sampleRate
                  << ",\"channels\":" << encoderAudioFormat.channels
                  << ",\"bitsPerSample\":" << encoderAudioFormat.bitsPerSample
                  << ",\"forcedSourceRate\":" << forcedAacSourceRate
                  << ",\"snapDisabled\":"
                  << (readEnvInt("OPENSCREEN_WGC_DISABLE_AAC_RATE_SNAP", 0) == 1 ? "true" : "false")
                  << ",\"aacRateProbe\":"
                  << (readEnvInt("OPENSCREEN_WGC_TEST_INJECT_AAC_RATE_PROBE", 0) == 1 ? "true"
                                                                                   : "false")
                  << "}" << std::endl;
    }

    MFEncoderOptions encoderOptions{};
    encoderOptions.preferSoftwareEncoder = config.preferSoftwareEncoder;
    encoderOptions.injectDefaultSinkWriterFailureOnce = injectDefaultSinkWriterFailureOnce;
    encoderOptions.skipAacRateSnap = readEnvInt("OPENSCREEN_WGC_DISABLE_AAC_RATE_SNAP", 0) == 1;
    encoderOptions.injectAacRateProbe =
        readEnvInt("OPENSCREEN_WGC_TEST_INJECT_AAC_RATE_PROBE", 0) == 1;
    // Zero-copy DXGI GPU input is ON by default so screen capture stays in VRAM
    // from WGC -> D3D11 VideoProcessor (scale + BGRA->NV12 BT.709) -> hardware
    // H.264 MFT without GPU->CPU staging readbacks.
    // Set OPENSCREEN_WGC_ENABLE_DXGI_INPUT=0 to force the CPU readback path.
    // MFEncoder::initialize() still falls back automatically to CPU readback
    // whenever DXGI/hardware MFT setup fails on a given machine.
    // Software encoding and inline webcam PiP still require CPU memory.
    const bool dxgiInputAllowed =
        readEnvInt("OPENSCREEN_WGC_ENABLE_DXGI_INPUT", 1) != 0 &&
        !config.preferSoftwareEncoder;
    encoderOptions.useDxgiInput =
        dxgiInputAllowed &&
        (!config.webcamEnabled || writeSeparateWebcam);
    if (width != captureWidth || height != captureHeight) {
        encoderOptions.sourceWidth = captureWidth;
        encoderOptions.sourceHeight = captureHeight;
    }

    MFEncoder encoder;
    if (!encoder.initialize(
            utf8ToWide(config.outputPath),
            width,
            height,
            config.fps,
            bitrate,
            session.device(),
            session.context(),
            audioFormat ? &encoderAudioFormat : nullptr,
            encoderOptions)) {
        std::cerr << "ERROR: Failed to initialize Media Foundation encoder" << std::endl;
        return 1;
    }
    // `videoInput` and `dxgiZeroCopy` report what the encoder settled on, not
    // what was asked for: it silently degrades to the CPU readback on any
    // machine the GPU path does not fit.
    const bool usesDxgiInput = encoder.usesDxgiInput();
    std::cout << "{\"event\":\"encoder-selection\",\"schemaVersion\":2,\"video\":\""
              << encoder.videoEncoderSelection()
              << "\",\"videoInput\":\"" << (usesDxgiInput ? "dxgi-nv12" : "cpu-rgb32")
              << "\",\"dxgiZeroCopy\":" << (usesDxgiInput ? "true" : "false")
              // Reported for the same reason `videoInput` is: the encoder falls
              // back to the plain container rather than failing a recording, and
              // "was this file supposed to survive a kill?" is unanswerable from
              // a bug report that cannot tell the two apart.
              << ",\"container\":\"" << encoder.containerFormat()
              << "\",\"preferSoftwareEncoder\":"
              << (config.preferSoftwareEncoder ? "true" : "false")
              // What BeginWriting() actually landed on, not what the "video"
              // field above asked for -- see kVideoEncoderRuntime* in
              // mf_encoder.h. "default" plus "software" here means the machine
              // never got a hardware encoder in the first place, which is a
              // different bug report than "default" plus "hardware" stalling
              // on stop.
              << ",\"videoEncoderRuntime\":\"" << encoder.videoEncoderRuntime()
              << "\"}" << std::endl;
    MFEncoder webcamEncoder;
    if (writeSeparateWebcam) {
        MFEncoderOptions webcamEncoderOptions = encoderOptions;
        webcamEncoderOptions.injectDefaultSinkWriterFailureOnce = false;
        const bool webcamCanUseDxgi =
            dxgiInputAllowed &&
            webcamCapture.usesD3dManager() &&
            webcamCapture.deliversNv12() &&
            webcamCapture.device() != nullptr &&
            webcamCapture.context() != nullptr;
        webcamEncoderOptions.useDxgiInput = webcamCanUseDxgi;
        webcamEncoderOptions.dxgiInputIsNv12 = webcamCanUseDxgi;
        webcamEncoderOptions.sourceWidth = 0;
        webcamEncoderOptions.sourceHeight = 0;
        // The two-step ladder this replaces topped out at 8 Mbit/s for anything
        // 720p or larger. That was sized for a camera nobody had configured
        // above 640x480; now that the capture runs at the camera's real
        // resolution, 8 Mbit/s starves a 1440p or 2160p frame badly enough to
        // undo the extra pixels. The tiers mirror the screen ladder above.
        const int webcamPixels = std::max(1, webcamCapture.width()) * std::max(1, webcamCapture.height());
        const int webcamBitrate = webcamPixels >= 3840 * 2160   ? 40'000'000
                                  : webcamPixels >= 2560 * 1440 ? 24'000'000
                                  : webcamPixels >= 1920 * 1080 ? 16'000'000
                                  : webcamPixels >= 1280 * 720  ? 8'000'000
                                                                : 4'000'000;
        if (!webcamEncoder.initialize(
                utf8ToWide(config.webcamOutputPath),
                webcamCapture.width(),
                webcamCapture.height(),
                webcamCapture.fps(),
                webcamBitrate,
                webcamCanUseDxgi ? webcamCapture.device() : session.device(),
                webcamCanUseDxgi ? webcamCapture.context() : session.context(),
                nullptr,
                webcamEncoderOptions)) {
            std::cerr << "ERROR: Failed to initialize native webcam encoder" << std::endl;
            return 1;
        }
        webcamCapture.setNeedsCpuFrames(
            !webcamEncoder.usesDxgiInput() || !config.webcamPreviewPath.empty());
        std::cerr << "INFO: Webcam encoder path="
                  << (webcamEncoder.usesDxgiInput() ? "dxgi-nv12" : "cpu")
                  << " runtime=" << webcamEncoder.videoEncoderRuntime() << std::endl;
    }

    // By default, no mutex guards frame handoff: writeVideoFrames is the
    // only thread that ever touches WGC or latestFrameTexture. It pulls each
    // frame with session.tryGetNextFrame() itself (see wgc_session.h for
    // why) instead of a separate thread pushing into a shared, lock-guarded
    // texture. A CopyResource that wedges inside the display
    // driver (issue #252, and the DXGI path in PR #305 did not avoid it
    // either) then blocks only this thread, which is already the thread
    // whose job is to notice stopRequested and give up -- there is no second
    // thread left for it to take down with it.
    //
    // OPENSCREEN_WGC_LEGACY_FRAME_CALLBACK=1 reverts to the previously
    // shipped push-based design (frameMutex/frameCv guard the handoff from
    // WGC's own callback thread) as a rollback lever -- see wgc_session.h.
    // The DXGI fallback is pull-only (see capture_session.h), so the legacy
    // FrameArrived rollback lever only means anything on the WGC backend.
    const bool legacyFrameCallback = useLegacyFrameCallback() && !session.usingDxgi();
    CaptureControl control;
    std::atomic<bool> firstFrameWritten = false;
    std::atomic<bool> encodeFailed = false;
    std::atomic<bool> webcamEncodeFailed = false;
    // Frames the GPU bridge was too busy to take. Reported at stop rather than
    // per frame: a handful over a recording is normal contention, a stream of
    // them is the next bug report, and neither is worth a log line each.
    std::atomic<uint64_t> contendedFrames = 0;
    Microsoft::WRL::ComPtr<ID3D11Texture2D> latestFrameTexture;
    std::vector<BYTE> latestWebcamFrame;
    int latestWebcamWidth = 0;
    int latestWebcamHeight = 0;
    uint64_t latestWebcamSequence = 0;
    bool hasVisibleWebcamFrame = false;

    // Legacy-path-only state. frameMutex guards latestFrameTexture between
    // WGC's callback thread (writer) and writeVideoFrames (reader); frameCv
    // wakes the reader. Both are unused on the default pull-based path.
    std::timed_mutex frameMutex;
    std::condition_variable_any frameCv;

    if (legacyFrameCallback) {
        session.setFrameCallback([&](ID3D11Texture2D* texture, int64_t /*timestampHns*/) {
            if (control.stopRequested || control.paused) {
                return;
            }
            std::scoped_lock lock(frameMutex);
            if (!latestFrameTexture) {
                D3D11_TEXTURE2D_DESC desc{};
                texture->GetDesc(&desc);
                desc.BindFlags = 0;
                desc.CPUAccessFlags = 0;
                desc.MiscFlags = 0;
                if (FAILED(session.device()->CreateTexture2D(&desc, nullptr, &latestFrameTexture))) {
                    encodeFailed = true;
                    control.requestStop();
                    return;
                }
            }

            // Gated on an already-arrived first frame: main() blocks up to 10s
            // waiting for firstFrameWritten before it will even print
            // recording-started, a startup budget this stall is meant to
            // outlast (it needs to still be asleep when `stop` arrives,
            // seconds later). Stalling the first frame trips that unrelated
            // timeout instead of reaching the steady-state shutdown path this
            // exists to test, and does not match the real report either --
            // getopenscreen/openscreen#460's diagnostic shows
            // recording-started succeeding before the hang.
            if (testStallFrameCallbackMs > 0 && firstFrameWritten.load()) {
                std::this_thread::sleep_for(std::chrono::milliseconds(testStallFrameCallbackMs));
            }
            session.context()->CopyResource(latestFrameTexture.Get(), texture);
            if (!firstFrameWritten.exchange(true)) {
                frameCv.notify_all();
            }
        });
    }

    auto writeVideoFrames = [&]() {
        const MmcssThread mmcss(L"Capture");
        const auto frameDuration = std::chrono::duration_cast<std::chrono::steady_clock::duration>(
            std::chrono::duration<double>(1.0 / config.fps));
        uint64_t frameIndex = 0;
        // Ticks that pulled a new screen frame. frameIndex counts every tick,
        // repeats included, so it cannot show a capture that only delivers
        // every other frame (#510).
        uint64_t uniqueFrames = 0;
        int64_t lastEncodedVideoTimestampHns = -1;
        bool hasCapturedAnyFrame = false;
        UINT expectedCaptureWidth = 0;
        UINT expectedCaptureHeight = 0;
        // Screen stream is written on a real-time cadence via FrameSlotClock,
        // repeating the latest picture when the screen has nothing newer.
        // Separate webcam encoding runs on its own dedicated webcamWriterThread
        // so webcam encode latency never stalls 60 fps screen pacing.
        FrameSlotClock videoClock(config.fps);
        // Real elapsed host-clock time since the shared recording start,
        // pauses excluded: not a synthetic frame-index clock, so a long
        // recording can't accumulate clock-origin drift.
        using Hns = std::chrono::duration<int64_t, std::ratio<1, 10'000'000>>;
        auto recordingElapsedHns = [&]() {
            const auto elapsed = std::chrono::steady_clock::now() - control.recordingStartedAt;
            return std::max<int64_t>(
                0,
                std::chrono::duration_cast<Hns>(elapsed).count() - control.pausedDurationHns());
        };
        while (!control.stopRequested && !encodeFailed) {
            int64_t tickStartHns = recordingElapsedHns();
            Microsoft::WRL::ComPtr<IMFSample> videoSample;
            bool hasVideoSample = false;
            // Whether the picture this tick encodes differs from the last one:
            // a new WGC frame, or a new camera frame drawn into it (inline PiP).
            bool pictureChanged = legacyFrameCallback;

            std::unique_lock<std::timed_mutex> legacyLock;
            {
                if (legacyFrameCallback) {
                    legacyLock = std::unique_lock<std::timed_mutex>(frameMutex, std::defer_lock);
                    if (!legacyLock.try_lock_for(std::chrono::milliseconds(100))) {
                        if (control.stopRequested || encodeFailed) {
                            break;
                        }
                        continue;
                    }
                    frameCv.wait_for(legacyLock, std::chrono::milliseconds(100), [&] {
                        return control.stopRequested.load() ||
                            encodeFailed.load() ||
                            (!control.paused.load() && latestFrameTexture);
                    });
                    if (control.stopRequested || encodeFailed) {
                        break;
                    }
                    if (control.paused || !latestFrameTexture) {
                        continue;
                    }
                    tickStartHns = recordingElapsedHns();
                } else if (usesDxgiInput) {
                    // Zero-copy DXGI pull path: pass wgcTexture directly into
                    // captureDxgiSample() (bridge -> GPU VideoProcessor -> NV12)
                    // without allocating or copying into latestFrameTexture, and
                    // reuse the last GPU NV12 sample when the screen is static.
                    if (control.paused) {
                        std::this_thread::sleep_for(std::chrono::milliseconds(100));
                        continue;
                    }

                    ID3D11Texture2D* wgcTexture = nullptr;
                    int64_t wgcTimestampHns = 0;
                    const bool gotFrame = session.tryGetNextFrame(&wgcTexture, &wgcTimestampHns);
                    const int64_t frameTimestampHns =
                        sampleTimeForTick(tickStartHns, lastEncodedVideoTimestampHns);
                    if (gotFrame) {
                        D3D11_TEXTURE2D_DESC frameDesc{};
                        wgcTexture->GetDesc(&frameDesc);
                        if (expectedCaptureWidth == 0) {
                            expectedCaptureWidth = frameDesc.Width;
                            expectedCaptureHeight = frameDesc.Height;
                        } else if (
                            frameDesc.Width != expectedCaptureWidth ||
                            frameDesc.Height != expectedCaptureHeight) {
                            session.releaseFrame();
                            std::cerr << "ERROR: Capture size changed mid-recording ("
                                      << expectedCaptureWidth << "x" << expectedCaptureHeight
                                      << " -> " << frameDesc.Width << "x" << frameDesc.Height
                                      << "); ending the take" << std::endl;
                            encodeFailed = true;
                            control.requestStop();
                            break;
                        }
                        if (testStallReadbackMs > 0) {
                            std::this_thread::sleep_for(std::chrono::milliseconds(testStallReadbackMs));
                        }
                        const bool captured = encoder.captureDxgiSample(
                            wgcTexture, frameTimestampHns, videoSample);
                        session.releaseFrame();
                        if (!captured) {
                            encodeFailed = true;
                            control.requestStop();
                            break;
                        }
                        hasVideoSample = videoSample != nullptr;
                        if (hasVideoSample) {
                            hasCapturedAnyFrame = true;
                            uniqueFrames += 1;
                            firstFrameWritten = true;
                            lastEncodedVideoTimestampHns = frameTimestampHns;
                        } else {
                            contendedFrames += 1;
                        }
                    } else if (!hasCapturedAnyFrame) {
                        std::this_thread::sleep_for(std::chrono::milliseconds(1));
                        continue;
                    } else {
                        if (testStallReadbackMs > 0) {
                            std::this_thread::sleep_for(std::chrono::milliseconds(testStallReadbackMs));
                        }
                        if (!encoder.repeatLastVideoSample(frameTimestampHns, videoSample)) {
                            encodeFailed = true;
                            control.requestStop();
                            break;
                        }
                        hasVideoSample = videoSample != nullptr;
                        if (hasVideoSample) {
                            lastEncodedVideoTimestampHns = frameTimestampHns;
                        }
                    }
                } else {
                    if (control.paused) {
                        std::this_thread::sleep_for(std::chrono::milliseconds(100));
                        continue;
                    }

                    ID3D11Texture2D* wgcTexture = nullptr;
                    int64_t wgcTimestampHns = 0;
                    const bool gotFrame = session.tryGetNextFrame(&wgcTexture, &wgcTimestampHns);
                    pictureChanged = gotFrame;
                    if (gotFrame) {
                        if (!latestFrameTexture) {
                            D3D11_TEXTURE2D_DESC desc{};
                            wgcTexture->GetDesc(&desc);
                            desc.BindFlags = 0;
                            desc.CPUAccessFlags = 0;
                            desc.MiscFlags = 0;
                            if (FAILED(session.device()->CreateTexture2D(&desc, nullptr, &latestFrameTexture))) {
                                session.releaseFrame();
                                encodeFailed = true;
                                control.requestStop();
                                break;
                            }
                        }
                        D3D11_TEXTURE2D_DESC frameDesc{};
                        D3D11_TEXTURE2D_DESC latestDesc{};
                        wgcTexture->GetDesc(&frameDesc);
                        latestFrameTexture->GetDesc(&latestDesc);
                        if (frameDesc.Width != latestDesc.Width || frameDesc.Height != latestDesc.Height) {
                            session.releaseFrame();
                            std::cerr << "ERROR: Capture size changed mid-recording (" << latestDesc.Width
                                      << "x" << latestDesc.Height << " -> " << frameDesc.Width << "x"
                                      << frameDesc.Height << "); ending the take" << std::endl;
                            encodeFailed = true;
                            control.requestStop();
                            break;
                        }
                        session.context()->CopyResource(latestFrameTexture.Get(), wgcTexture);
                        session.releaseFrame();
                        uniqueFrames += 1;
                        firstFrameWritten = true;
                    } else if (!latestFrameTexture) {
                        std::this_thread::sleep_for(std::chrono::milliseconds(1));
                        continue;
                    }
                }

                // Inline PiP webcam compositing (only when webcam is NOT written
                // to its own file on webcamWriterThread).
                if (webcamActive && !writeSeparateWebcam) {
                    WebcamFrameSnapshot candidateWebcamFrame;
                    if (webcamCapture.copyLatestFrame(candidateWebcamFrame, latestWebcamSequence) &&
                        hasVisibleWebcamContent(candidateWebcamFrame.data, webcamCapture.deliversNv12())) {
                        latestWebcamFrame = std::move(candidateWebcamFrame.data);
                        latestWebcamWidth = candidateWebcamFrame.width;
                        latestWebcamHeight = candidateWebcamFrame.height;
                        latestWebcamSequence = candidateWebcamFrame.sequence;
                        hasVisibleWebcamFrame = true;
                        pictureChanged = true;
                    }
                }
                const BgraFrameView webcamFrame{
                    hasVisibleWebcamFrame && !latestWebcamFrame.empty() ? latestWebcamFrame.data() : nullptr,
                    latestWebcamWidth,
                    latestWebcamHeight,
                };

                if (legacyFrameCallback || !usesDxgiInput) {
                    const int64_t frameTimestampHns =
                        sampleTimeForTick(tickStartHns, lastEncodedVideoTimestampHns);
                    if (testStallReadbackMs > 0) {
                        std::this_thread::sleep_for(std::chrono::milliseconds(testStallReadbackMs));
                    }
                    if (latestFrameTexture) {
                        bool captured = false;
                        if (!pictureChanged &&
                            encoder.repeatLastVideoSample(frameTimestampHns, videoSample)) {
                            captured = true;
                        } else if (usesDxgiInput) {
                            captured = encoder.captureDxgiSample(
                                latestFrameTexture.Get(),
                                frameTimestampHns,
                                videoSample);
                        } else {
                            captured = encoder.captureVideoSample(
                                latestFrameTexture.Get(),
                                frameTimestampHns,
                                !writeSeparateWebcam && webcamFrame.data ? &webcamFrame : nullptr,
                                videoSample);
                        }
                        if (!captured) {
                            encodeFailed = true;
                            control.requestStop();
                            break;
                        }
                        hasVideoSample = videoSample != nullptr;
                        if (hasVideoSample) {
                            lastEncodedVideoTimestampHns = frameTimestampHns;
                        } else {
                            contendedFrames += 1;
                        }
                    }
                }
            }
            if (legacyLock.owns_lock()) {
                legacyLock.unlock();
            }

            if (hasVideoSample && !encoder.submitVideoSample(videoSample.Get())) {
                encodeFailed = true;
                control.requestStop();
                break;
            }

            frameIndex += 1;
            const int64_t nowHns = recordingElapsedHns();
            videoClock.advance(tickStartHns);
            std::this_thread::sleep_for(std::min<std::chrono::steady_clock::duration>(
                std::chrono::duration_cast<std::chrono::steady_clock::duration>(
                    Hns(videoClock.nextDueHns() - nowHns)),
                frameDuration));
        }
        const auto pacingElapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                                         std::chrono::steady_clock::now() - control.recordingStartedAt)
                                         .count();
        std::cerr << "[pacing] frames=" << frameIndex << " elapsed_ms=" << pacingElapsedMs
                  << " last_sample_ms=" << lastEncodedVideoTimestampHns / 10'000
                  << " unique_frames=" << uniqueFrames << " unique_fps="
                  << (pacingElapsedMs > 0 ? uniqueFrames * 1000.0 / pacingElapsedMs : 0.0)
                  << std::endl;
    };

    // Dedicated webcam encoding thread: completely decouples webcam sample
    // capture and synchronous H.264 WriteSample() from 60 fps screen pacing,
    // while sharing control.recordingStartedAt / pausedDurationHns() so screen,
    // audio, and webcam stay on one common clock origin.
    auto writeWebcamFrames = [&]() {
        const MmcssThread mmcss(L"Capture");
        const HRESULT coinitHr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        const int targetWebcamFps = std::max(1, webcamCapture.fps());
        const auto frameDuration = std::chrono::duration_cast<std::chrono::steady_clock::duration>(
            std::chrono::duration<double>(1.0 / targetWebcamFps));
        FrameSlotClock webcamClock(targetWebcamFps);
        int64_t lastWebcamTimestampHns = -1;
        uint64_t webcamFramesWritten = 0;
        uint64_t seenSequence = latestWebcamSequence;
        bool visible = hasVisibleWebcamFrame || webcamCapture.hasVisibleFrame();
        bool latestIsGpu = false;
        Microsoft::WRL::ComPtr<ID3D11Texture2D> latestGpuTexture;
        std::vector<BYTE> localWebcamFrame = latestWebcamFrame;
        int localWebcamWidth = latestWebcamWidth;
        int localWebcamHeight = latestWebcamHeight;

        using Hns = std::chrono::duration<int64_t, std::ratio<1, 10'000'000>>;
        auto recordingElapsedHns = [&]() {
            const auto elapsed = std::chrono::steady_clock::now() - control.recordingStartedAt;
            return std::max<int64_t>(
                0,
                std::chrono::duration_cast<Hns>(elapsed).count() - control.pausedDurationHns());
        };

        while (!control.stopRequested && !encodeFailed && !webcamEncodeFailed) {
            if (control.paused) {
                std::this_thread::sleep_for(std::chrono::milliseconds(20));
                continue;
            }
            const int64_t tickStartHns = recordingElapsedHns();
            bool frameChanged = false;

            if (webcamEncoder.usesDxgiInput()) {
                uint64_t gpuSeq = 0;
                bool gpuVisible = false;
                if (webcamCapture.copyLatestGpuTexture(latestGpuTexture, gpuSeq, gpuVisible, seenSequence)) {
                    if (visible || gpuVisible) {
                        seenSequence = gpuSeq;
                        latestIsGpu = true;
                        visible = true;
                        frameChanged = true;
                    }
                }
            }
            if (!frameChanged && (!latestIsGpu || !webcamEncoder.usesDxgiInput())) {
                WebcamFrameSnapshot snap;
                if (webcamCapture.copyLatestFrame(snap, seenSequence) &&
                    (visible || hasVisibleWebcamContent(snap.data, webcamCapture.deliversNv12()))) {
                    localWebcamFrame = std::move(snap.data);
                    localWebcamWidth = snap.width;
                    localWebcamHeight = snap.height;
                    seenSequence = snap.sequence;
                    latestIsGpu = false;
                    visible = true;
                    frameChanged = true;
                }
            }

            if (!visible || (!latestIsGpu && localWebcamFrame.empty()) || (latestIsGpu && !latestGpuTexture)) {
                std::this_thread::sleep_for(std::chrono::milliseconds(5));
                continue;
            }

            if (tickStartHns >= webcamClock.nextDueHns()) {
                const int64_t webcamTimestampHns =
                    sampleTimeForTick(tickStartHns, lastWebcamTimestampHns);
                Microsoft::WRL::ComPtr<IMFSample> webcamSample;
                bool captured = false;
                if (!frameChanged && webcamEncoder.repeatLastVideoSample(webcamTimestampHns, webcamSample)) {
                    captured = true;
                } else if (webcamEncoder.usesDxgiInput()) {
                    if (latestIsGpu && latestGpuTexture) {
                        captured = webcamEncoder.captureDxgiSample(
                            latestGpuTexture.Get(), webcamTimestampHns, webcamSample);
                    } else if (!localWebcamFrame.empty() && webcamCapture.deliversNv12()) {
                        captured = webcamEncoder.captureDxgiCpuNv12Sample(
                            Nv12FrameView{localWebcamFrame.data(), localWebcamWidth, localWebcamHeight},
                            webcamTimestampHns,
                            webcamSample);
                    }
                } else if (webcamCapture.deliversNv12()) {
                    captured = webcamEncoder.captureNv12Sample(
                        Nv12FrameView{localWebcamFrame.data(), localWebcamWidth, localWebcamHeight},
                        webcamTimestampHns,
                        webcamSample);
                } else {
                    captured = webcamEncoder.captureBgraSample(
                        BgraFrameView{localWebcamFrame.data(), localWebcamWidth, localWebcamHeight},
                        webcamTimestampHns,
                        webcamSample);
                }

                if (!captured) {
                    std::cerr << "ERROR: Failed to capture webcam sample on dedicated writer thread"
                              << std::endl;
                    webcamEncodeFailed = true;
                    break;
                }
                if (webcamSample) {
                    if (!webcamEncoder.submitVideoSample(webcamSample.Get())) {
                        std::cerr << "ERROR: Failed to submit webcam sample on dedicated writer thread"
                                  << std::endl;
                        webcamEncodeFailed = true;
                        break;
                    }
                    lastWebcamTimestampHns = webcamTimestampHns;
                    webcamFramesWritten += 1;
                }
                webcamClock.advance(tickStartHns);
            }

            const int64_t nowHns = recordingElapsedHns();
            const auto sleepDuration = std::clamp<std::chrono::steady_clock::duration>(
                std::chrono::duration_cast<std::chrono::steady_clock::duration>(
                    Hns(webcamClock.nextDueHns() - nowHns)),
                std::chrono::milliseconds(1),
                frameDuration);
            std::this_thread::sleep_for(sleepDuration);
        }

        latestGpuTexture.Reset();
        std::cerr << "[webcam-pacing] frames=" << webcamFramesWritten
                  << " last_sample_ms=" << lastWebcamTimestampHns / 10'000
                  << " gpu=" << (latestIsGpu ? "true" : "false") << std::endl;
        if (SUCCEEDED(coinitHr)) {
            CoUninitialize();
        }
    };

    std::thread videoWriterThread;
    std::thread webcamWriterThread;

    auto stopVideoWriter = [&]() {
        if (videoWriterThread.joinable()) {
            videoWriterThread.join();
        }
    };

    auto stopWebcamWriter = [&]() {
        if (webcamWriterThread.joinable()) {
            webcamWriterThread.join();
        }
    };

    auto startVideoWriter = [&]() {
        videoWriterThread = std::thread(writeVideoFrames);
        if (writeSeparateWebcam && webcamActive) {
            webcamWriterThread = std::thread(writeWebcamFrames);
        }
    };

    // Declared before the mixer: its thread writes to them until it is joined.
    SourceWavWriter voiceWriter;
    SourceWavWriter systemWriter;
    {
        const std::wstring screen = utf8ToWide(config.outputPath);
        const std::wstring stem = screen.substr(0, screen.find_last_of(L'.'));
        AudioInputFormat sourceFormat = encoderAudioFormat;
        if (!audioFormat) {
            sourceFormat = makeAacCompatibleAudioFormat(AudioInputFormat{});
        }
        if (!voiceWriter.open(stem + L"-voice.wav", sourceFormat, 1) ||
            !systemWriter.open(stem + L"-system.wav", sourceFormat, 2)) {
            std::cerr << "WARNING: Could not keep the voice apart from the system sound" << std::endl;
        }
    }

    std::unique_ptr<AudioMixer> audioMixer;
    auto startAudioCaptures = [&]() -> bool {
        if (!audioFormat) {
            return true;
        }

        audioMixer = std::make_unique<AudioMixer>(
            encoderAudioFormat,
            captureLoopbackActive ? systemAudioFormat : encoderAudioFormat,
            config.captureMic ? microphoneAudioFormat : encoderAudioFormat,
            captureLoopbackActive,
            config.captureMic,
            config.microphoneGain,
            [&](const BYTE* data, DWORD byteCount, int64_t timestampHns, int64_t durationHns) {
                if (!encoder.writeAudio(data, byteCount, timestampHns, durationHns)) {
                    encodeFailed = true;
                    control.requestStop();
                    return false;
                }
                return true;
            },
            [&](bool microphone, const BYTE* data, DWORD byteCount, double gain) {
                (microphone ? voiceWriter : systemWriter).write(data, byteCount, gain);
            },
            config.captureSystemAudio);

        if (!audioMixer->start()) {
            std::cerr << "ERROR: Failed to start native audio mixer" << std::endl;
            return false;
        }

        if (config.captureMic) {
            if (!microphoneCapture.start([&](
                    const BYTE* data,
                    DWORD byteCount,
                    int64_t timestampHns,
                    int64_t durationHns,
                    uint64_t precedingGapFrames) {
                    (void)timestampHns;
                    (void)durationHns;
                    if (control.stopRequested || !audioMixer) {
                        return;
                    }

                    audioMixer->pushMicrophone(data, byteCount, precedingGapFrames);
                })) {
                std::cerr << "ERROR: Failed to start WASAPI microphone capture" << std::endl;
                audioMixer->stop();
                return false;
            }
        }

        if (captureLoopbackActive) {
            if (!loopbackCapture.start([&](
                    const BYTE* data,
                    DWORD byteCount,
                    int64_t timestampHns,
                    int64_t durationHns,
                    uint64_t precedingGapFrames) {
                    (void)timestampHns;
                    (void)durationHns;
                    if (control.stopRequested || !audioMixer) {
                        return;
                    }

                    audioMixer->pushSystem(data, byteCount, precedingGapFrames);
                })) {
                if (config.captureSystemAudio) {
                    std::cerr << "ERROR: Failed to start WASAPI loopback capture" << std::endl;
                    microphoneCapture.stop();
                    audioMixer->stop();
                    return false;
                }
                std::cerr << "WARNING: Failed to start WASAPI loopback for AEC reference; continuing mic-only"
                          << std::endl;
            }
        }

        return true;
    };

    if (deviceWatchEnabled) {
        deviceWatchActive = deviceWatcher.start();
        if (!deviceWatchActive) {
            std::cerr << "WARNING: Failed to start audio device watcher; continuing without it"
                      << std::endl;
        }
    }

    if (renderKeepAliveEnabled) {
        renderKeepAliveActive = renderKeepAlive.start();
        if (!renderKeepAliveActive) {
            std::cerr << "WARNING: Failed to start render keep-alive stream; continuing without it"
                      << std::endl;
        }
    }

    if (!startAudioCaptures()) {
        stopDeviceWatchIfActive();
        stopRenderKeepAliveIfActive();
        return 1;
    }
    // Attach shared-memory + legacy BMP preview before webcamCapture.start() so
    // even the earliest warm-up frames stream live into the floating camera HUD.
    WebcamPreview webcamPreview(
        webcamCapture,
        config.webcamEnabled ? utf8ToWide(config.webcamPreviewPath) : L"",
        config.webcamEnabled ? utf8ToWide(config.webcamPreviewShmName) : L"",
        config.webcamEnabled ? utf8ToWide(config.webcamPreviewEventName) : L"");

    if (config.webcamEnabled) {
        if (!webcamCapture.start()) {
            microphoneCapture.stop();
            loopbackCapture.stop();
            stopDeviceWatchIfActive();
            stopRenderKeepAliveIfActive();
            if (audioMixer) {
                audioMixer->stop();
            }
            std::cerr << "ERROR: Failed to start native webcam capture" << std::endl;
            return 1;
        }
        webcamActive = true;
        const auto webcamDeadline = std::chrono::steady_clock::now() + std::chrono::seconds(3);
        while (std::chrono::steady_clock::now() < webcamDeadline && !hasVisibleWebcamFrame) {
            if (writeSeparateWebcam && webcamCapture.hasVisibleFrame()) {
                hasVisibleWebcamFrame = true;
                break;
            }
            WebcamFrameSnapshot candidateWebcamFrame;
            if (webcamCapture.copyLatestFrame(candidateWebcamFrame, latestWebcamSequence) &&
                hasVisibleWebcamContent(candidateWebcamFrame.data, webcamCapture.deliversNv12())) {
                latestWebcamFrame = std::move(candidateWebcamFrame.data);
                latestWebcamWidth = candidateWebcamFrame.width;
                latestWebcamHeight = candidateWebcamFrame.height;
                latestWebcamSequence = candidateWebcamFrame.sequence;
                hasVisibleWebcamFrame = true;
                break;
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(20));
        }
        if (!hasVisibleWebcamFrame) {
            std::cerr << "WARNING: Native webcam started but no visible frame was available before screen capture"
                      << std::endl;
        }
    }

    if (!session.start()) {
        webcamCapture.stop();
        microphoneCapture.stop();
        loopbackCapture.stop();
        stopDeviceWatchIfActive();
        stopRenderKeepAliveIfActive();
        if (audioMixer) {
            audioMixer->stop();
        }
        std::cerr << "ERROR: Failed to start native capture session (" << session.backendName() << ")"
              << std::endl;
        return 1;
    }

    std::thread stdinThread(readCaptureCommands, std::ref(control), [&](bool isPaused) {
        if (audioMixer) {
            audioMixer->setPaused(isPaused);
        }
    });

    // writeVideoFrames is the only caller of session.tryGetNextFrame() now
    // (see wgc_session.h), so it has to be running before anything can wait
    // for a first frame to arrive -- there is no separate WGC callback thread
    // left to deliver one on its own.
    if (audioMixer) {
        audioMixer->beginTimeline();
    }
    control.recordingStartedAt = std::chrono::steady_clock::now();
    startVideoWriter();

    // firstFrameWritten is set by writeVideoFrames on its own thread; this
    // just polls it with the same 10s ceiling the old condition-variable wait
    // used.
    bool firstFrameArrived = false;
    {
        const auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(10);
        while (!firstFrameWritten.load() && !control.stopRequested.load() &&
               std::chrono::steady_clock::now() < deadline) {
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        firstFrameArrived = firstFrameWritten.load();
    }
    if (!firstFrameArrived) {
        // The parent can terminate us while startup cleanup is still running.
        std::cerr << (control.stopRequested.load()
                          ? "ERROR: Capture stopped before writing the first frame"
                          : "ERROR: Timed out waiting for first WGC frame")
                  << std::endl;
        control.requestStop();
        if (stdinThread.joinable()) {
            stdinThread.detach();
        }
        stopVideoWriter();
        stopWebcamWriter();
        microphoneCapture.stop();
        loopbackCapture.stop();
        stopDeviceWatchIfActive();
        stopRenderKeepAliveIfActive();
        webcamCapture.stop();
        if (audioMixer) {
            audioMixer->stop();
        }
        session.stop();
        return 1;
    }

    std::cout << "{\"event\":\"recording-started\",\"schemaVersion\":2}" << std::endl;
    std::cout << "Recording started" << std::endl;

    control.waitForStop();

    // The take ends here, for the sound as for the picture: the video writer
    // stops on this same request. The mixer is clock-driven, so left running
    // it would go on writing chunks through the half second the steps below
    // take, and every take ended with ~0.5 s of audio past its video
    // (getopenscreen/openscreen#942, measured on three takes). A pause writes
    // what the cushion holds up to this instant and then nothing; one already
    // in place is left where it is.
    if (audioMixer) {
        audioMixer->setPaused(true);
    }

    const auto stopStart = std::chrono::steady_clock::now();
    auto stopElapsedMs = [&] {
        return std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - stopStart).count();
    };
    // Which step we are inside right now, as opposed to which ones finished.
    // Issue #252 was reported with an empty [stop-timing] log precisely because
    // the old instrumentation only spoke after a step returned, which is the
    // one thing a hung step never does.
    std::atomic<const char*> currentStopStep{"stop-wait"};
    std::atomic<bool> shutdownComplete = false;

    // A ceiling on the whole shutdown, and a tighter one per step.
    //
    // The ceiling exists because the app is waiting on the other end of the
    // pipe: NATIVE_WINDOWS_CAPTURE_STOP_TIMEOUT_MS in
    // electron/recording/nativeWindowsCaptureStop.ts must stay comfortably
    // above this, so the helper always ends itself rather than being killed
    // mid-finalize by a parent that ran out of patience. Change one and change
    // the other.
    //
    // The per-step budget is tighter because most steps fail differently:
    // stopping threads and closing WGC either completes in milliseconds or is
    // wedged inside a driver, and there is no slow-but-working case worth
    // waiting for -- waiting is exactly what cost issue #252 a minute of the
    // user's time. Finalizing is the opposite. IMFSinkWriter::Finalize drains
    // the encoder and writes the MP4 index, which on a long recording through
    // the software encoder legitimately takes seconds (issue #34 raised the
    // app-side timeout for precisely this), so it gets whatever is left of the
    // ceiling rather than a step budget of its own.
    const int shutdownBudgetMs = std::max(2000, readEnvInt("OPENSCREEN_WGC_STOP_BUDGET_MS", 50000));
    const int stepBudgetMs =
        std::min(shutdownBudgetMs, std::max(1000, readEnvInt("OPENSCREEN_WGC_STEP_BUDGET_MS", 8000)));
    std::atomic<int64_t> currentStepDeadlineMs{stepBudgetMs};

    auto beginStopStep = [&](const char* step, int budgetMs) {
        currentStopStep = step;
        // Clamped to the ceiling: no sequence of individually-patient steps can
        // add up to a shutdown the app has already given up on.
        currentStepDeadlineMs =
            std::min<int64_t>(stopElapsedMs() + budgetMs, shutdownBudgetMs);
        std::cerr << "[stop-timing] step=" << step << " elapsed_ms=" << stopElapsedMs()
                  << " phase=begin" << std::endl;
    };
    // `step=<name> elapsed_ms=<n>` has to stay the leading shape of every line:
    // scripts/diagnostic-tool/diagnostic.mjs matches on it, so a trailing
    // `phase=` is additive but a leading one would hide the line from the tool.
    auto logStopStep = [&](const char* step) {
        std::cerr << "[stop-timing] step=" << step << " elapsed_ms=" << stopElapsedMs() << std::endl;
    };

    // None of the steps below can be interrupted: a wedged GPU readback, a
    // camera that stops delivering samples, or a WinRT Close() that never
    // returns would each leave the helper alive forever, which the app sees as a
    // freeze ending in a lost recording (issue #252). Give each step a deadline
    // and end the process if one blows through it, naming the step so the next
    // bug report starts where this one had to guess. Joinable rather than
    // detached: it references main's locals, and its poll interval makes the
    // join at the end cost at most one tick.
    std::thread shutdownWatchdog([&] {
        while (!shutdownComplete.load()) {
            // Re-read the flag as part of the same decision as the deadline.
            // Checking them separately let a shutdown that completed during the
            // sleep still be killed.
            if (stopElapsedMs() >= currentStepDeadlineMs.load() && !shutdownComplete.load()) {
                const char* step = currentStopStep.load();
                // The encoder stage is what turns "video-writer-join was
                // abandoned" into something actionable: it names the call the
                // writer thread is sitting in, instead of leaving the next
                // report to guess the way issue #252 had to.
                // Both threads are named, because either can be the one that is
                // stuck and each has its own slot: encode_stage is the video
                // writer, audio_stage the mixer. A report showing audio_stage
                // parked on write-audio while encode_stage sits at a bridge
                // call says the two are fighting over writerMutex_, which no
                // single-slot breadcrumb could ever have shown.
                std::cerr << "[stop-timing] step=" << step << " elapsed_ms=" << stopElapsedMs()
                          << " phase=abandoned encode_stage=" << encoder.encodeStage()
                          << " audio_stage=" << encoder.audioStage() << std::endl;
                std::cout << "{\"event\":\"stop-timeout\",\"schemaVersion\":2,\"step\":\"" << step
                          << "\"}" << std::endl;
                std::cout.flush();
                std::cerr.flush();
                // TerminateProcess rather than exit(): exit() runs static
                // destructors on this thread, and ~MFEncoder finalizes the sink
                // writer behind the very lock a wedged encoder would be holding.
                // This thread exists to end the process, not to queue behind the
                // hang it is reporting.
                TerminateProcess(GetCurrentProcess(), 3);
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(50));
        }
    });

    // Quiesce the frame producer first. Until WGC is closed, callbacks keep
    // arriving and keep taking the frame lock, racing the writer's last pass on
    // the shared D3D context at exactly the moment we can least afford a stall.
    //
    // Only the legacy push path has a producer thread to quiesce: on the
    // default pull path writeVideoFrames is the sole caller of
    // tryGetNextFrame(), so its own exit from the loop is the producer
    // stopping, and quiesceLegacyCallback() returns immediately with nothing
    // to drain. The step still runs and still reports on both paths, so the
    // traces line up step for step and `mode` says which one produced them --
    // every report on #252/#460 so far has been read by comparing these lines
    // against each other.
    beginStopStep("wgc-quiesce", stepBudgetMs);
    // The drain outcome decides the shape of the whole rest of the shutdown:
    // a callback that never came back makes wgc-session-close skip the device
    // release, so a report that does not say which happened cannot be read.
    const bool wgcDrained = session.quiesceLegacyCallback();
    std::cerr << "[stop-timing] step=wgc-quiesce elapsed_ms=" << stopElapsedMs()
              << " drained=" << (wgcDrained ? "true" : "false")
              << " mode=" << (legacyFrameCallback ? "legacy-callback" : "pull")
              << std::endl;
    beginStopStep("microphone", stepBudgetMs);
    microphoneCapture.stop();
    logStopStep("microphone");
    beginStopStep("loopback", stepBudgetMs);
    loopbackCapture.stop();
    logStopStep("loopback");
    if (deviceWatchActive) {
        beginStopStep("device-watcher", stepBudgetMs);
        stopDeviceWatchIfActive();
        logStopStep("device-watcher");
    }
    if (renderKeepAliveActive) {
        beginStopStep("render-keepalive", stepBudgetMs);
        stopRenderKeepAliveIfActive();
        logStopStep("render-keepalive");
    }
    if (writeSeparateWebcam && webcamActive) {
        beginStopStep("webcam-writer-join", stepBudgetMs);
        stopWebcamWriter();
        logStopStep("webcam-writer-join");
    }
    beginStopStep("webcam", stepBudgetMs);
    webcamCapture.stop();
    logStopStep("webcam");
    beginStopStep("audio-mixer", stepBudgetMs);
    if (audioMixer) {
        audioMixer->stop();
    }
    voiceWriter.close();
    systemWriter.close();
    logStopStep("audio-mixer");
    beginStopStep("video-writer-join", stepBudgetMs);
    if (wgcDrained) {
        stopVideoWriter();
        logStopStep("video-writer-join");
    } else {
        // wgc-quiesce already reported the frame callback stuck inside the
        // driver (getopenscreen/openscreen#460 on Intel HD 520: a
        // CopyResource that never returns), still holding the same
        // frame-state `mutex` writeVideoFrames takes for its own
        // per-iteration wait -- the one it also needs to notice
        // stopRequested. Joining is not a step that can time out here, it is
        // one that cannot ever succeed, and this is not the only step that
        // assumed it would: encoder.finalize() below resets the very D3D
        // device/context a still-blocked writer thread might resume touching
        // the moment that lock frees, and quiesceLegacyCallback()/stop() already
        // treat "leave everything alone and let process exit reclaim it" as
        // the only safe response to exactly this state. So this ends the
        // process here, on this thread, rather than pretending the rest of a
        // clean shutdown is reachable -- which cost nothing extra before
        // today: the same TerminateProcess happened anyway, just
        // stepBudgetMs later, once this step's own watchdog gave up waiting
        // on a join that could never return. detach() first, not because
        // TerminateProcess needs it (it does not touch the C++ runtime, no
        // std::thread destructor runs), but so nothing between here and the
        // kill can trip over a still-joinable thread.
        //
        // The fragmented sink writes moof+mdat incrementally, roughly once a
        // second, so this is not a new source of loss: whatever was already
        // on disk before the callback wedged is on disk regardless of
        // whether Finalize() ever runs, on this path or the slower one it
        // replaces.
        videoWriterThread.detach();
        std::cerr << "[stop-timing] step=video-writer-join elapsed_ms=" << stopElapsedMs()
                  << " phase=abandoned encode_stage=" << encoder.encodeStage()
                  << " audio_stage=" << encoder.audioStage() << " reason=frame-callback-stuck"
                  << std::endl;
        std::cout << "{\"event\":\"stop-timeout\",\"schemaVersion\":2,\"step\":\"video-writer-join\"}"
                  << std::endl;
        std::cout.flush();
        std::cerr.flush();
        TerminateProcess(GetCurrentProcess(), 3);
    }
    if (usesDxgiInput) {
        std::cerr << "[frame-drops] gpu_bridge_contended=" << contendedFrames.load() << std::endl;
    }
    // Finalizing before closing the WGC session, not after: MFEncoder holds
    // its own ComPtr<ID3D11Device>/ComPtr<ID3D11DeviceContext> (see
    // mf_encoder.h), separate from WgcSession's, so session.stop() resetting
    // WgcSession's pointers would not by itself invalidate what finalize()
    // uses -- COM reference counting keeps the underlying device alive until
    // MFEncoder releases its own. This ordering does not rely on that: it
    // removes the dependency instead of documenting it, so a future change to
    // MFEncoder (taking a raw, non-owning pointer, say) cannot silently
    // reintroduce a use-after-free.
    //
    // No frame lock here either, and the ordering above is what makes that
    // safe rather than incidental: stopVideoWriter() joined the only thread that calls into
    // the encoder's GPU readback, and audioMixer->stop() joined the only other
    // thread that writes to it. MFEncoder's own writerMutex_ deliberately does
    // NOT cover copyFrameToBuffer, so finalizing before those joins would race
    // the staging texture -- do not reorder these. Reaching this line at all
    // means wgcDrained was true above: the branch that was not is a
    // TerminateProcess call, not a fallthrough.
    beginStopStep("encoder-finalize", shutdownBudgetMs);
    // A hardware encoder that stalled in Finalize() is still inside it on a
    // detached thread: nothing after this is safe, and waiting out the
    // watchdog only costs the user time. The event names the adapter so the
    // app records the next take on the software encoder. Whatever fragments
    // reached the disk stay there for the app's salvage.
    auto abandonStalledEncoder = [&](const char* step) {
        std::cerr << "[stop-timing] step=" << step << " elapsed_ms=" << stopElapsedMs()
                  << " phase=abandoned reason=hardware-encoder-stalled" << std::endl;
        std::cout << "{\"event\":\"hardware-encoder-stalled\",\"schemaVersion\":2,\"adapter\":\""
                  << jsonEscape(captureAdapterName) << "\"}" << std::endl;
        std::cout << "{\"event\":\"stop-timeout\",\"schemaVersion\":2,\"step\":\"" << step
                  << "\"}" << std::endl;
        std::cout.flush();
        std::cerr.flush();
        TerminateProcess(GetCurrentProcess(), 3);
    };
    const bool screenFinalized = encoder.finalize();
    if (encoder.hardwareEncoderStalled()) {
        abandonStalledEncoder("encoder-finalize");
    }
    logStopStep("encoder-finalize");
    if (!screenFinalized) {
        std::cerr << "ERROR: Failed to finalize the recording" << std::endl;
    }

    // Report success the moment the screen file is durable, not at the end of
    // the process's life. Finalize is what writes the MP4 index; everything
    // after it is housekeeping that cannot improve that file but can still
    // wedge on a bad driver. Announcing here means a watchdog kill during
    // teardown costs the user nothing -- the app reads this line and keeps the
    // recording.
    //
    // Gated on the SCREEN finalize alone, and printed before the webcam's.
    // The app treats this line as proof the screen file is playable, so a
    // failed screen Finalize must not reach it. The webcam is a second,
    // optional file and must not be able to veto the first: letting it decide
    // meant one bad camera clip discarded a complete capture, and because both
    // finalizes share the same ceiling, a slow screen finalize could leave the
    // webcam step no budget at all and get the process killed before this line
    // ever ran. A webcam that fails below is an error on stderr and a non-zero
    // exit -- not a lost recording.
    if (!encodeFailed && screenFinalized) {
        std::cout << "{\"event\":\"recording-stopped\",\"schemaVersion\":2,\"screenPath\":\""
                  << jsonEscape(config.outputPath) << "\"";
        if (writeSeparateWebcam) {
            std::cout << ",\"webcamPath\":\"" << jsonEscape(config.webcamOutputPath) << "\"";
        }
        std::cout << "}" << std::endl;
        std::cout << "Recording stopped. Output path: " << config.outputPath << std::endl;
    }

    bool webcamFinalized = true;
    if (writeSeparateWebcam) {
        beginStopStep("webcam-encoder-finalize", shutdownBudgetMs);
        webcamFinalized = webcamEncoder.finalize() && !webcamEncodeFailed.load();
        if (webcamEncoder.hardwareEncoderStalled()) {
            abandonStalledEncoder("webcam-encoder-finalize");
        }
        logStopStep("webcam-encoder-finalize");
        if (!webcamFinalized) {
            std::cerr << "ERROR: Failed to finalize the webcam recording" << std::endl;
        }
    }

    // Releasing the device goes last, after every encoder that might still
    // hold a reference to WgcSession's device has released it via finalize()
    // above. By now no thread can still be holding the D3D context: on the
    // default pull path writeVideoFrames -- already joined by
    // stopVideoWriter() -- was the only caller of tryGetNextFrame()/
    // CopyResource, so its own exit from the while loop is the producer
    // stopping; on the legacy path it is wgc-quiesce's drain.
    beginStopStep("wgc-session-close", stepBudgetMs);
    session.stop();
    logStopStep("wgc-session-close");

    shutdownComplete = true;
    shutdownWatchdog.join();

    if (stdinThread.joinable()) {
        stdinThread.detach();
    }

    if (encodeFailed) {
        std::cerr << "ERROR: Failed to encode WGC frame" << std::endl;
        return 1;
    }
    if (!screenFinalized || !webcamFinalized) {
        return 1;
    }

    return 0;
}
