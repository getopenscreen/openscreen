#include "dshow_webcam_capture.h"

#include "realtime_scheduling.h"
#include "webcam_format.h"
#include "webcam_preview_shm.h"

#include <initguid.h>
#include <dshow.h>
#include "dshow_webcam_format.h"
#include <wrl/client.h>

#include <algorithm>
#include <array>
#include <chrono>
#include <exception>
#include <iomanip>
#include <iostream>
#include <sstream>

namespace {

const CLSID CLSID_SampleGrabberLocal = {0xC1F400A0, 0x3F08, 0x11D3, {0x9F, 0x0B, 0x00, 0x60, 0x08, 0x03, 0x9E, 0x37}};
const CLSID CLSID_NullRendererLocal = {0xC1F400A4, 0x3F08, 0x11D3, {0x9F, 0x0B, 0x00, 0x60, 0x08, 0x03, 0x9E, 0x37}};
const CLSID CLSID_ObsVirtualCamera = {0xA3FCE0F5, 0x3493, 0x419F, {0x95, 0x8A, 0xAB, 0xA1, 0x25, 0x0E, 0xC2, 0x0B}};

MIDL_INTERFACE("6B652FFF-11FE-4FCE-92AD-0266B5D7C78F")
ISampleGrabber : public IUnknown {
public:
    virtual HRESULT STDMETHODCALLTYPE SetOneShot(BOOL oneShot) = 0;
    virtual HRESULT STDMETHODCALLTYPE SetMediaType(const AM_MEDIA_TYPE* type) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetConnectedMediaType(AM_MEDIA_TYPE* type) = 0;
    virtual HRESULT STDMETHODCALLTYPE SetBufferSamples(BOOL bufferThem) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetCurrentBuffer(long* bufferSize, long* buffer) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetCurrentSample(IMediaSample** sample) = 0;
    virtual HRESULT STDMETHODCALLTYPE SetCallback(IUnknown* callback, long whichMethodToCallback) = 0;
};

/**
 * Is this subtype something the graph must DECODE before this class can unpack it?
 *
 * Listed positively -- an unknown subtype counts as compressed -- because
 * guessing wrong this way only costs resolution, while guessing wrong the other
 * way costs the camera track entirely.
 */
bool isCompressedDshowSubtype(const GUID& subtype) {
    return !(subtype == MEDIASUBTYPE_YUY2 || subtype == MEDIASUBTYPE_NV12 ||
             isBgraDshowSubtype(subtype) || subtype == MEDIASUBTYPE_RGB24 ||
             subtype == MEDIASUBTYPE_UYVY || subtype == MEDIASUBTYPE_YV12);
}

bool succeeded(HRESULT hr, const char* label) {
    if (SUCCEEDED(hr)) {
        return true;
    }

    std::cerr << "ERROR: " << label << " failed (hr=0x" << std::hex << hr << std::dec << ")"
              << std::endl;
    return false;
}

std::string guidToString(const GUID& guid) {
    if (guid == MEDIASUBTYPE_ARGB32) {
        return "ARGB32";
    }
    if (guid == MEDIASUBTYPE_RGB32) {
        return "RGB32";
    }
    if (guid == MEDIASUBTYPE_YUY2) {
        return "YUY2";
    }
    if (guid == MEDIASUBTYPE_NV12) {
        return "NV12";
    }

    std::ostringstream stream;
    stream << std::hex << std::setfill('0')
           << '{' << std::setw(8) << guid.Data1
           << '-' << std::setw(4) << guid.Data2
           << '-' << std::setw(4) << guid.Data3
           << '-';
    for (int index = 0; index < 2; index += 1) {
        stream << std::setw(2) << static_cast<int>(guid.Data4[index]);
    }
    stream << '-';
    for (int index = 2; index < 8; index += 1) {
        stream << std::setw(2) << static_cast<int>(guid.Data4[index]);
    }
    stream << '}';
    return stream.str();
}

void freeMediaType(AM_MEDIA_TYPE& type) {
    if (type.cbFormat != 0) {
        CoTaskMemFree(type.pbFormat);
        type.cbFormat = 0;
        type.pbFormat = nullptr;
    }
    if (type.pUnk) {
        type.pUnk->Release();
        type.pUnk = nullptr;
    }
}

BYTE clampToByte(int value) {
    return static_cast<BYTE>(std::clamp(value, 0, 255));
}

std::array<BYTE, 3> yuvToBgr(int y, int u, int v) {
    const int c = y - 16;
    const int d = u - 128;
    const int e = v - 128;
    const int blue = (298 * c + 516 * d + 128) >> 8;
    const int green = (298 * c - 100 * d - 208 * e + 128) >> 8;
    const int red = (298 * c + 409 * e + 128) >> 8;
    return {clampToByte(blue), clampToByte(green), clampToByte(red)};
}

} // namespace

struct DirectShowWebcamCapture::Impl {
    Microsoft::WRL::ComPtr<IGraphBuilder> graph;
    Microsoft::WRL::ComPtr<ICaptureGraphBuilder2> captureGraph;
    Microsoft::WRL::ComPtr<IBaseFilter> captureFilter;
    Microsoft::WRL::ComPtr<IBaseFilter> sampleGrabberFilter;
    Microsoft::WRL::ComPtr<ISampleGrabber> sampleGrabber;
    Microsoft::WRL::ComPtr<IBaseFilter> nullRenderer;
    Microsoft::WRL::ComPtr<IMediaControl> mediaControl;
    bool comInitialized = false;
    bool running = false;
};

DirectShowWebcamCapture::~DirectShowWebcamCapture() {
    stop();
    delete impl_;
}

void DirectShowWebcamCapture::applyPreferredFormat(int requestedWidth, int requestedHeight, int requestedFps) {
    Microsoft::WRL::ComPtr<IAMStreamConfig> streamConfig;
    if (FAILED(impl_->captureGraph->FindInterface(
            &PIN_CATEGORY_CAPTURE,
            &MEDIATYPE_Video,
            impl_->captureFilter.Get(),
            IID_PPV_ARGS(&streamConfig)))) {
        // Virtual cameras commonly expose a single fixed format and no
        // IAMStreamConfig at all. Nothing to choose from; let the graph connect.
        return;
    }

    int capCount = 0;
    int capSize = 0;
    if (FAILED(streamConfig->GetNumberOfCapabilities(&capCount, &capSize)) ||
        capSize != sizeof(VIDEO_STREAM_CONFIG_CAPS)) {
        return;
    }

    std::vector<WebcamFormat> formats;
    formats.reserve(static_cast<size_t>(std::max(0, capCount)));
    for (int index = 0; index < capCount; ++index) {
        VIDEO_STREAM_CONFIG_CAPS caps{};
        AM_MEDIA_TYPE* mediaType = nullptr;
        if (FAILED(streamConfig->GetStreamCaps(index, &mediaType, reinterpret_cast<BYTE*>(&caps))) || !mediaType) {
            continue;
        }
        if (mediaType->formattype == FORMAT_VideoInfo && mediaType->pbFormat) {
            const auto* videoInfo = reinterpret_cast<VIDEOINFOHEADER*>(mediaType->pbFormat);
            // AvgTimePerFrame is in 100ns units; 333333 is 30 fps.
            const int fps = videoInfo->AvgTimePerFrame > 0
                                ? static_cast<int>((10'000'000LL + videoInfo->AvgTimePerFrame / 2) / videoInfo->AvgTimePerFrame)
                                : 0;
            formats.push_back(WebcamFormat{
                std::abs(videoInfo->bmiHeader.biWidth),
                std::abs(videoInfo->bmiHeader.biHeight),
                fps,
                isCompressedDshowSubtype(mediaType->subtype),
                index});
        }
        freeMediaType(*mediaType);
        CoTaskMemFree(mediaType);
    }

    const WebcamFormat chosen = chooseWebcamFormat(
        formats,
        requestedWidth > 0 ? requestedWidth : 1920,
        requestedHeight > 0 ? requestedHeight : 1080,
        std::max(1, requestedFps));

    if (chosen.sourceIndex < 0) {
        return;
    }
    // Re-read the exact capability, preserving its subtype and frame interval.
    // Several raw subtypes can have the same dimensions but different rates.
    VIDEO_STREAM_CONFIG_CAPS caps{};
    AM_MEDIA_TYPE* mediaType = nullptr;
    if (FAILED(streamConfig->GetStreamCaps(chosen.sourceIndex, &mediaType, reinterpret_cast<BYTE*>(&caps))) || !mediaType) {
        return;
    }
    if (SUCCEEDED(streamConfig->SetFormat(mediaType))) {
        std::cerr << "INFO: DirectShow webcam format " << chosen.width << "x" << chosen.height
                  << "@" << chosen.fps << " capability=" << chosen.sourceIndex << std::endl;
    }
    freeMediaType(*mediaType);
    CoTaskMemFree(mediaType);
}

bool DirectShowWebcamCapture::buildGraph(
    const CLSID& sourceClsid,
    const GUID* preferredSubtype,
    int preferredWidth,
    int preferredHeight) {
    // Every attempt starts from empty filters. A RenderStream that fails can
    // leave pins connected behind it, and retrying on top of that half-built
    // graph is how you get a second failure that says nothing about the format.
    impl_->mediaControl.Reset();
    impl_->nullRenderer.Reset();
    impl_->sampleGrabber.Reset();
    impl_->sampleGrabberFilter.Reset();
    impl_->captureFilter.Reset();
    impl_->captureGraph.Reset();
    impl_->graph.Reset();

    if (!succeeded(CoCreateInstance(sourceClsid, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&impl_->captureFilter)),
                   "CoCreateInstance(DirectShow webcam filter)")) {
        return false;
    }
    if (!succeeded(CoCreateInstance(CLSID_FilterGraph, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&impl_->graph)),
                   "CoCreateInstance(FilterGraph)")) {
        return false;
    }
    if (!succeeded(CoCreateInstance(CLSID_CaptureGraphBuilder2, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&impl_->captureGraph)),
                   "CoCreateInstance(CaptureGraphBuilder2)")) {
        return false;
    }
    if (!succeeded(impl_->captureGraph->SetFiltergraph(impl_->graph.Get()), "SetFiltergraph(DirectShow webcam)")) {
        return false;
    }
    if (!succeeded(impl_->graph->AddFilter(impl_->captureFilter.Get(), L"OpenScreen Webcam Source"),
                   "AddFilter(DirectShow webcam source)")) {
        return false;
    }

    if (!succeeded(CoCreateInstance(CLSID_SampleGrabberLocal, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&impl_->sampleGrabberFilter)),
                   "CoCreateInstance(SampleGrabber)")) {
        return false;
    }
    if (!succeeded(impl_->sampleGrabberFilter.As(&impl_->sampleGrabber), "QueryInterface(ISampleGrabber)")) {
        return false;
    }

    AM_MEDIA_TYPE requestedType{};
    requestedType.majortype = MEDIATYPE_Video;
    requestedType.formattype = FORMAT_VideoInfo;
    if (preferredSubtype) {
        requestedType.subtype = *preferredSubtype;
    }
    if (!succeeded(impl_->sampleGrabber->SetMediaType(&requestedType), "SetMediaType(DirectShow video)")) {
        return false;
    }

    if (!succeeded(impl_->graph->AddFilter(impl_->sampleGrabberFilter.Get(), L"OpenScreen Webcam Sample Grabber"),
                   "AddFilter(SampleGrabber)")) {
        return false;
    }
    if (!succeeded(CoCreateInstance(CLSID_NullRendererLocal, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&impl_->nullRenderer)),
                   "CoCreateInstance(NullRenderer)")) {
        return false;
    }
    if (!succeeded(impl_->graph->AddFilter(impl_->nullRenderer.Get(), L"OpenScreen Webcam Null Renderer"),
                   "AddFilter(NullRenderer)")) {
        return false;
    }

    applyPreferredFormat(preferredWidth, preferredHeight, fps_);

    return succeeded(impl_->captureGraph->RenderStream(
                         &PIN_CATEGORY_CAPTURE,
                         &MEDIATYPE_Video,
                         impl_->captureFilter.Get(),
                         impl_->sampleGrabberFilter.Get(),
                         impl_->nullRenderer.Get()),
                     "RenderStream(DirectShow webcam)");
}

bool DirectShowWebcamCapture::initialize(
    const std::wstring& deviceId,
    const std::wstring& deviceName,
    const std::wstring& directShowClsid,
    int requestedWidth,
    int requestedHeight,
    int requestedFps) {
    (void)deviceId;
    stop();
    delete impl_;
    impl_ = nullptr;
    impl_ = new Impl();
    fps_ = std::clamp(requestedFps > 0 ? requestedFps : 30, 1, 60);

    HRESULT hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    if (SUCCEEDED(hr)) {
        impl_->comInitialized = true;
    } else if (hr != RPC_E_CHANGED_MODE) {
        return succeeded(hr, "CoInitializeEx(DirectShow webcam)");
    }

    if (directShowClsid.empty()) {
        std::cerr << "ERROR: DirectShow webcam fallback requires a resolved filter CLSID" << std::endl;
        return false;
    }

    CLSID selectedClsid{};
    if (FAILED(CLSIDFromString(directShowClsid.c_str(), &selectedClsid))) {
        std::cerr << "ERROR: DirectShow webcam fallback received an invalid filter CLSID" << std::endl;
        return false;
    }
    selectedDeviceName_ = deviceName.empty() ? directShowClsid : deviceName;

    // The camera's own format first, a forced RGB32 conversion only if we cannot
    // read it.
    //
    // Order matters, and not for style. Leaving the grabber unconstrained lets
    // intelligent connect hand through the source's native output, which is what
    // every camera that works today relies on — asking for RGB32 up front made
    // OBS Virtual Camera connect as RGB32 and then deliver no frames at all, a
    // straight regression. But this class can only unpack YUY2, NV12 and packed BGRA,
    // so a camera speaking anything else used to be rejected after the graph was
    // already built, and the recording simply had no webcam. RGB32 and ARGB32
    // (NVIDIA Broadcast's native output) both pass through without conversion.
    // Naming a concrete subtype for other formats on the retry is
    // what makes DirectShow insert a colour converter for it.
    if (!buildGraph(selectedClsid, nullptr, requestedWidth, requestedHeight)) {
        return false;
    }
    if (!resolveConnectedFormat(requestedWidth, requestedHeight, false)) {
        std::cerr << "WARNING: DirectShow webcam speaks a format this build cannot unpack; "
                     "asking for RGB32 so the graph converts it"
                  << std::endl;
        if (!buildGraph(selectedClsid, &MEDIASUBTYPE_RGB32, requestedWidth, requestedHeight)) {
            return false;
        }
        if (!resolveConnectedFormat(requestedWidth, requestedHeight, true)) {
            return false;
        }
    }

    impl_->sampleGrabber->SetBufferSamples(TRUE);
    impl_->sampleGrabber->SetOneShot(FALSE);
    // The OBS virtual camera can stall after its first sample when the null
    // renderer schedules against a graph reference clock. The recorder assigns
    // camera and screen timestamps from its own shared clock.
    if (selectedClsid == CLSID_ObsVirtualCamera) {
        Microsoft::WRL::ComPtr<IMediaFilter> mediaFilter;
        if (!succeeded(impl_->graph.As(&mediaFilter), "QueryInterface(OBS Virtual Camera graph clock)") ||
            !succeeded(mediaFilter->SetSyncSource(nullptr), "SetSyncSource(OBS Virtual Camera)")) {
            return false;
        }
        std::cerr << "INFO: OBS Virtual Camera DirectShow graph clock disabled" << std::endl;
    }
    if (!succeeded(impl_->graph.As(&impl_->mediaControl), "QueryInterface(IMediaControl)")) {
        return false;
    }

    return true;
}

bool DirectShowWebcamCapture::resolveConnectedFormat(
    int requestedWidth,
    int requestedHeight,
    bool reportUnsupported) {
    AM_MEDIA_TYPE connectedType{};
    if (!succeeded(impl_->sampleGrabber->GetConnectedMediaType(&connectedType), "GetConnectedMediaType(DirectShow webcam)")) {
        return false;
    }
    if (connectedType.subtype == MEDIASUBTYPE_YUY2) {
        pixelFormat_ = PixelFormat::Yuy2;
    } else if (connectedType.subtype == MEDIASUBTYPE_NV12) {
        pixelFormat_ = PixelFormat::Nv12;
    } else if (isBgraDshowSubtype(connectedType.subtype)) {
        pixelFormat_ = PixelFormat::Bgra;
        if (connectedType.subtype == MEDIASUBTYPE_ARGB32) {
            std::cerr << "INFO: DirectShow webcam ARGB32 passthrough" << std::endl;
        }
    } else {
        // Silent on the first pass: the caller answers an unreadable format by
        // rebuilding the graph with a conversion, and an ERROR line for a case
        // that is about to be handled reads like a failure that never happened.
        if (reportUnsupported) {
            std::cerr << "ERROR: Unsupported DirectShow webcam media subtype "
                      << guidToString(connectedType.subtype) << std::endl;
        }
        freeMediaType(connectedType);
        return false;
    }
    if (connectedType.formattype == FORMAT_VideoInfo && connectedType.pbFormat) {
        const auto* videoInfo = reinterpret_cast<VIDEOINFOHEADER*>(connectedType.pbFormat);
        width_ = std::abs(videoInfo->bmiHeader.biWidth);
        height_ = std::abs(videoInfo->bmiHeader.biHeight);
        const int bitsPerPixel = videoInfo->bmiHeader.biBitCount > 0 ? videoInfo->bmiHeader.biBitCount : 16;
        if (pixelFormat_ == PixelFormat::Nv12) {
            sourceStride_ = ((width_ + 3) / 4) * 4;
        } else {
            sourceStride_ = ((width_ * bitsPerPixel + 31) / 32) * 4;
        }
        sourceTopDown_ = pixelFormat_ != PixelFormat::Bgra || videoInfo->bmiHeader.biHeight < 0;
        // The rate the graph settled on, not the one that was asked for.
        //
        // `chooseWebcamFormat` deliberately settles for less than the target
        // when a camera offers nothing faster, and a driver may pick its own
        // nearest rate after SetFormat regardless. `fps()` feeds three things
        // that all have to agree with the frames actually arriving: the
        // `webcam-format` event, the webcam encoder's nominal rate, and the
        // constant-rate write interval in main.cpp. Left at the requested
        // value, a 24 fps camera asked for 30 is encoded and paced as 30.
        if (videoInfo->AvgTimePerFrame > 0) {
            const int negotiated = static_cast<int>(
                (10'000'000LL + videoInfo->AvgTimePerFrame / 2) / videoInfo->AvgTimePerFrame);
            if (negotiated > 0 && negotiated != fps_) {
                std::cerr << "INFO: DirectShow webcam negotiated " << negotiated << " fps (asked for "
                          << fps_ << ")" << std::endl;
                fps_ = std::clamp(negotiated, 1, 60);
            }
        }
    }
    std::cerr << "INFO: DirectShow webcam connected subtype " << guidToString(connectedType.subtype)
              << " " << width_ << "x" << height_ << "@" << fps_ << " stride=" << sourceStride_
              << std::endl;
    freeMediaType(connectedType);
    if (width_ <= 0 || height_ <= 0) {
        width_ = requestedWidth > 0 ? requestedWidth : 1280;
        height_ = requestedHeight > 0 ? requestedHeight : 720;
    }
    if (sourceStride_ <= 0) {
        sourceStride_ = pixelFormat_ == PixelFormat::Bgra ? width_ * 4 : ((width_ + 3) / 4) * 4;
    }

    return true;
}

bool DirectShowWebcamCapture::start() {
    if (!impl_ || !impl_->mediaControl || impl_->running) {
        return false;
    }
    HRESULT hr = impl_->mediaControl->Run();
    if (!succeeded(hr, "Run(DirectShow webcam)")) {
        return false;
    }
    stopRequested_ = false;
    try {
        thread_ = std::thread(&DirectShowWebcamCapture::captureLoop, this);
    } catch (const std::exception& error) {
        stopRequested_ = true;
        impl_->mediaControl->Stop();
        std::cerr << "ERROR: Failed to start DirectShow webcam capture thread: " << error.what() << std::endl;
        return false;
    } catch (...) {
        stopRequested_ = true;
        impl_->mediaControl->Stop();
        std::cerr << "ERROR: Failed to start DirectShow webcam capture thread" << std::endl;
        return false;
    }
    impl_->running = true;
    return true;
}

void DirectShowWebcamCapture::stop() {
    stopRequested_ = true;
    if (thread_.joinable()) {
        thread_.join();
    }
    if (!impl_) {
        return;
    }
    if (impl_->mediaControl && impl_->running) {
        impl_->mediaControl->Stop();
    }
    impl_->running = false;
    impl_->mediaControl.Reset();
    impl_->nullRenderer.Reset();
    impl_->sampleGrabber.Reset();
    impl_->sampleGrabberFilter.Reset();
    impl_->captureFilter.Reset();
    impl_->captureGraph.Reset();
    impl_->graph.Reset();
    if (impl_->comInitialized) {
        CoUninitialize();
        impl_->comInitialized = false;
    }
}

void DirectShowWebcamCapture::captureLoop() {
    const MmcssThread mmcss(L"Capture");
    const HRESULT coinitHr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    const auto interval = std::chrono::microseconds(1'000'000 / std::max(1, fps_));
    auto nextDeadline = std::chrono::steady_clock::now();
    std::vector<BYTE> buffer;
    while (!stopRequested_ && impl_ && impl_->sampleGrabber) {
        long bufferSize = 0;
        HRESULT hr = impl_->sampleGrabber->GetCurrentBuffer(&bufferSize, nullptr);
        if (SUCCEEDED(hr) && bufferSize > 0) {
            if (buffer.size() < static_cast<size_t>(bufferSize)) {
                buffer.resize(static_cast<size_t>(bufferSize));
            }
            hr = impl_->sampleGrabber->GetCurrentBuffer(&bufferSize, reinterpret_cast<long*>(buffer.data()));
            if (SUCCEEDED(hr)) {
                storeFrame(buffer.data(), bufferSize);
            }
        }
        nextDeadline += interval;
        const auto now = std::chrono::steady_clock::now();
        if (nextDeadline < now) {
            nextDeadline = now;
        }
        std::this_thread::sleep_until(nextDeadline);
    }
    if (SUCCEEDED(coinitHr)) {
        CoUninitialize();
    }
}

void DirectShowWebcamCapture::storeFrame(const BYTE* buffer, long length) {
    const int destinationStride = width_ * 4;
    const int sourceStride = sourceStride_ > 0 ? sourceStride_ : destinationStride;
    const int expectedLength = pixelFormat_ == PixelFormat::Nv12
        ? sourceStride * height_ + sourceStride * ((height_ + 1) / 2)
        : sourceStride * height_;
    if (!buffer || length < expectedLength || width_ <= 0 || height_ <= 0) {
        return;
    }

    std::vector<BYTE> frame(static_cast<size_t>(destinationStride * height_));
    for (int y = 0; y < height_; y += 1) {
        const int sourceY = sourceTopDown_ ? y : height_ - 1 - y;
        const BYTE* source = buffer + sourceY * sourceStride;
        BYTE* destination = frame.data() + y * destinationStride;
        if (pixelFormat_ == PixelFormat::Bgra) {
            std::copy(source, source + destinationStride, destination);
            for (int x = 0; x < width_; x += 1) {
                destination[x * 4 + 3] = 255;
            }
            continue;
        }

        if (pixelFormat_ == PixelFormat::Nv12) {
            const BYTE* yPlane = buffer + sourceY * sourceStride;
            const BYTE* uvPlane = buffer + sourceStride * height_ + (sourceY / 2) * sourceStride;
            for (int x = 0; x < width_; x += 1) {
                const int uvX = (x / 2) * 2;
                const auto color = yuvToBgr(yPlane[x], uvPlane[uvX], uvPlane[uvX + 1]);
                BYTE* pixel = destination + x * 4;
                pixel[0] = color[0];
                pixel[1] = color[1];
                pixel[2] = color[2];
                pixel[3] = 255;
            }
            continue;
        }

        for (int x = 0; x + 1 < width_; x += 2) {
            const BYTE y0 = source[x * 2];
            const BYTE u = source[x * 2 + 1];
            const BYTE y1 = source[x * 2 + 2];
            const BYTE v = source[x * 2 + 3];
            const auto first = yuvToBgr(y0, u, v);
            const auto second = yuvToBgr(y1, u, v);
            BYTE* firstPixel = destination + x * 4;
            BYTE* secondPixel = firstPixel + 4;
            firstPixel[0] = first[0];
            firstPixel[1] = first[1];
            firstPixel[2] = first[2];
            firstPixel[3] = 255;
            secondPixel[0] = second[0];
            secondPixel[1] = second[1];
            secondPixel[2] = second[2];
            secondPixel[3] = 255;
        }
        if (width_ % 2 == 1) {
            const int x = width_ - 1;
            const int previousPairStart = ((x - 1) / 2) * 4;
            const BYTE y = source[x * 2];
            const BYTE u = source[previousPairStart + 1];
            const BYTE v = source[previousPairStart + 3];
            const auto color = yuvToBgr(y, u, v);
            BYTE* pixel = destination + x * 4;
            pixel[0] = color[0];
            pixel[1] = color[1];
            pixel[2] = color[2];
            pixel[3] = 255;
        }
    }

    {
        std::scoped_lock previewLock(previewMutex_);
        if (shmPreviewWriter_ && shmPreviewWriter_->isOpen()) {
            shmPreviewWriter_->publishFrame(
                std::span<const uint8_t>(frame.data(), frame.size()),
                width_,
                height_,
                false,
                webcamPreviewNowUs());
        }
    }

    std::scoped_lock lock(frameMutex_);
    latestFrame_ = std::move(frame);
    latestFrameSequence_ += 1;
}

void DirectShowWebcamCapture::setShmPreviewWriter(WebcamPreviewShmWriter* writer) {
    std::scoped_lock previewLock(previewMutex_);
    shmPreviewWriter_ = writer;
}

bool DirectShowWebcamCapture::copyLatestFrame(WebcamFrameSnapshot& destination, uint64_t lastSeenSequence) {
    std::scoped_lock lock(frameMutex_);
    return snapshotWebcamFrame(
        latestFrame_, width_, height_, latestFrameSequence_, lastSeenSequence, destination);
}

int DirectShowWebcamCapture::width() const {
    return width_;
}

int DirectShowWebcamCapture::height() const {
    return height_;
}

int DirectShowWebcamCapture::fps() const {
    return fps_;
}

const std::wstring& DirectShowWebcamCapture::selectedDeviceName() const {
    return selectedDeviceName_;
}
