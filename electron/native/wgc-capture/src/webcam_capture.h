#pragma once

#include "dshow_webcam_capture.h"

#include <Windows.h>
#include <d3d11.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <wrl/client.h>

#include <atomic>
#include <cstdint>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

class WebcamPreviewShmWriter;

class WebcamCapture {
public:
    WebcamCapture() = default;
    ~WebcamCapture();

    WebcamCapture(const WebcamCapture&) = delete;
    WebcamCapture& operator=(const WebcamCapture&) = delete;

    bool initialize(
        const std::wstring& deviceId,
        const std::wstring& deviceName,
        const std::wstring& directShowClsid,
        int requestedWidth,
        int requestedHeight,
        int requestedFps,
        bool preferNv12);
    bool start();
    void stop();
    bool copyLatestFrame(WebcamFrameSnapshot& destination, uint64_t lastSeenSequence);
    // Copies the latest GPU texture snapshot into `destinationTexture` (owned by
    // caller, lazily created on `device()`) if a newer GPU frame is available.
    bool copyLatestGpuTexture(
        Microsoft::WRL::ComPtr<ID3D11Texture2D>& destinationTexture,
        uint64_t& outSequence,
        bool& outVisible,
        uint64_t lastSeenSequence);
    void setShmPreviewWriter(WebcamPreviewShmWriter* writer);
    void setNeedsCpuFrames(bool needsCpu);

    int width() const;
    int height() const;
    int fps() const;
    ID3D11Device* device() const;
    ID3D11DeviceContext* context() const;
    bool usesD3dManager() const;
    bool hasGpuFrames() const;
    bool hasVisibleFrame() const;
    /**
     * Do the frames from `copyLatestFrame` carry NV12 rather than BGRA?
     *
     * Always false on the DirectShow fallback, which unpacks whatever the
     * camera speaks into BGRA itself. Callers must ask rather than assume:
     * the two layouts differ in size as well as in meaning.
     */
    bool deliversNv12() const;
    const std::wstring& selectedDeviceName() const;

private:
    bool selectDevice(const std::wstring& deviceId, const std::wstring& deviceName);
    bool initializeD3dManager();
    void releaseD3dManager();
    bool configureReader(int requestedWidth, int requestedHeight, int requestedFps, bool preferNv12);
    bool ensureGpuPreviewPipeline(int srcWidth, int srcHeight, DXGI_FORMAT srcFormat);
    bool publishGpuPreviewFrame(int srcWidth, int srcHeight, DXGI_FORMAT srcFormat, bool& outVisible);
    void captureLoop();

    Microsoft::WRL::ComPtr<ID3D11Device> d3dDevice_;
    Microsoft::WRL::ComPtr<ID3D11DeviceContext> d3dContext_;
    Microsoft::WRL::ComPtr<IMFDXGIDeviceManager> dxgiDeviceManager_;
    UINT dxgiResetToken_ = 0;
    bool usingD3dManager_ = false;
    Microsoft::WRL::ComPtr<ID3D11Texture2D> latestGpuTexture_;
    DXGI_FORMAT latestGpuFormat_ = DXGI_FORMAT_UNKNOWN;
    Microsoft::WRL::ComPtr<ID3D11VideoDevice> previewVideoDevice_;
    Microsoft::WRL::ComPtr<ID3D11VideoContext> previewVideoContext_;
    Microsoft::WRL::ComPtr<ID3D11VideoProcessorEnumerator> previewEnumerator_;
    Microsoft::WRL::ComPtr<ID3D11VideoProcessor> previewProcessor_;
    Microsoft::WRL::ComPtr<ID3D11VideoProcessorInputView> previewInputView_;
    Microsoft::WRL::ComPtr<ID3D11Texture2D> previewOutTexture_;
    Microsoft::WRL::ComPtr<ID3D11VideoProcessorOutputView> previewOutView_;
    Microsoft::WRL::ComPtr<ID3D11Texture2D> previewStagingTexture_;
    uint32_t previewOutWidth_ = 0;
    uint32_t previewOutHeight_ = 0;
    int previewSrcWidth_ = 0;
    int previewSrcHeight_ = 0;
    DXGI_FORMAT previewSrcFormat_ = DXGI_FORMAT_UNKNOWN;
    bool previewPipelineFailed_ = false;
    Microsoft::WRL::ComPtr<IMFMediaSource> mediaSource_;
    Microsoft::WRL::ComPtr<IMFSourceReader> sourceReader_;
    DirectShowWebcamCapture directShowCapture_;
    std::thread thread_;
    std::atomic<bool> stopRequested_ = false;
    std::atomic<bool> needsCpuFrames_ = true;
    std::atomic<bool> sawGpuFrame_ = false;
    std::atomic<bool> latestFrameVisible_ = false;
    std::mutex frameMutex_;
    std::vector<BYTE> latestFrame_;
    uint64_t latestFrameSequence_ = 0;
    bool latestFrameIsGpu_ = false;
    std::mutex previewMutex_;
    WebcamPreviewShmWriter* shmPreviewWriter_ = nullptr;
    int width_ = 0;
    int height_ = 0;
    int fps_ = 30;
    bool mfStarted_ = false;
    bool usingDirectShow_ = false;
    bool deliversNv12_ = false;
    /** Latches the short-buffer warning so it is said once, not 30x a second. */
    bool reportedShortBuffer_ = false;
    /**
     * Why the capture loop did or did not produce frames.
     *
     * A camera that delivers nothing used to surface only as
     * MF_E_SINK_NO_SAMPLES_PROCESSED from the encoder's Finalize -- the one
     * place that cannot say which of the loop's five silent `continue` paths
     * swallowed the frames. These are reported once when the loop ends.
     */
    uint64_t framesDelivered_ = 0;
    uint64_t emptySamples_ = 0;
    uint64_t readFailures_ = 0;
    uint64_t shortBuffers_ = 0;
    uint64_t bufferFailures_ = 0;
    bool sawEndOfStream_ = false;
    HRESULT lastReadFailure_ = S_OK;
    /** Where the loop's wall time goes, in microseconds. */
    uint64_t readSampleUs_ = 0;
    uint64_t storeUs_ = 0;
    int selectedMatchScore_ = 0;
    std::wstring selectedDeviceName_;
};
