// What the H.264 track actually says about itself (getopenscreen/openscreen#922,
// #923). Drives the real MFEncoder with synthetic BGRA frames -- three solid
// bands, red, green and blue -- into a temporary MP4, then reads the file back
// with ffprobe and ffmpeg: the profile, the colour tags, and the YUV values the
// encoder really produced for each band. The compositor decodes every
// recording as BT.709 limited range, so that is what the file has to be and
// has to say.
//
// Needs ffprobe and ffmpeg on PATH; without them the checks are skipped, not
// failed. The hardware encoder is covered when the host has one.

#include "mf_encoder.h"

#include <d3d11.h>
#include <wrl/client.h>

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <iostream>
#include <string>
#include <vector>

namespace {

int g_ran = 0;
int g_failed = 0;

void expect(const std::string& name, bool ok, const std::string& detail) {
    g_ran += 1;
    std::cout << (ok ? "PASS " : "FAIL ") << name << (ok ? "" : " " + detail) << "\n";
    if (!ok) {
        g_failed += 1;
    }
}

void skip(const std::string& name, const std::string& reason) {
    std::cout << "SKIP " << name << " " << reason << "\n";
}

std::string run(const std::string& command) {
    std::string output;
    FILE* pipe = _popen(command.c_str(), "rb");
    if (!pipe) {
        return output;
    }
    char buffer[65536];
    size_t read = 0;
    while ((read = fread(buffer, 1, sizeof(buffer), pipe)) > 0) {
        output.append(buffer, read);
    }
    _pclose(pipe);
    return output;
}

// GetTempPathA answers in the ANSI code page, which _popen also speaks; the
// encoder takes a wide path, so widen it through that code page, not per byte.
std::wstring widen(const std::string& ansi) {
    const int size = MultiByteToWideChar(CP_ACP, 0, ansi.data(), static_cast<int>(ansi.size()), nullptr, 0);
    std::wstring result(size, L'\0');
    MultiByteToWideChar(CP_ACP, 0, ansi.data(), static_cast<int>(ansi.size()), result.data(), size);
    return result;
}

bool toolsAvailable() {
    return run("ffprobe -version 2>NUL").find("ffprobe") != std::string::npos &&
           run("ffmpeg -version 2>NUL").find("ffmpeg") != std::string::npos;
}

std::string field(const std::string& probe, const std::string& key) {
    const auto at = probe.find(key + "=");
    if (at == std::string::npos) {
        return "";
    }
    const auto start = at + key.size() + 1;
    const auto end = probe.find_first_of("\r\n", start);
    return probe.substr(start, end - start);
}

constexpr int kWidth = 480;
constexpr int kHeight = 272;
constexpr int kFrames = 30;

struct Expected {
    const char* name;
    int y, cb, cr;
};
// BT.709, studio range. BT.601 would put red at Y 81, Cb 90.
constexpr Expected kBands[] = {{"red", 63, 102, 240}, {"green", 173, 42, 26}, {"blue", 32, 240, 118}};

void checkEncoder(ID3D11Device* device, ID3D11DeviceContext* context, bool software) {
    const std::string label = software ? "software" : "default";
    char tempDir[MAX_PATH]{};
    GetTempPathA(MAX_PATH, tempDir);
    const std::string path = std::string(tempDir) + "openscreen-mf-encoder-color-" + label + ".mp4";
    const std::wstring widePath = widen(path);
    DeleteFileA(path.c_str());

    std::vector<BYTE> bgra(static_cast<size_t>(kWidth) * kHeight * 4);
    for (int y = 0; y < kHeight; y += 1) {
        for (int x = 0; x < kWidth; x += 1) {
            BYTE* pixel = &bgra[(static_cast<size_t>(y) * kWidth + x) * 4];
            const int band = x * 3 / kWidth;
            pixel[0] = band == 2 ? 255 : 0;  // B
            pixel[1] = band == 1 ? 255 : 0;  // G
            pixel[2] = band == 0 ? 255 : 0;  // R
            pixel[3] = 255;
        }
    }

    {
        MFEncoder encoder;
        MFEncoderOptions options;
        options.preferSoftwareEncoder = software;
        if (!encoder.initialize(widePath, kWidth, kHeight, 30, 2'000'000, device, context, nullptr, options)) {
            expect("encoder-initialize-" + label, false, "initialize failed");
            return;
        }
        const std::string runtime = encoder.videoEncoderRuntime();
        std::cout << "COLOR_RAW " << label << " runtime=" << runtime << "\n";
        if (!software && runtime != kVideoEncoderRuntimeHardware) {
            skip("encoder-" + label, "no hardware H.264 encoder on this host (" + runtime + ")");
            encoder.finalize();
            return;
        }
        const BgraFrameView frame{bgra.data(), kWidth, kHeight};
        bool wrote = true;
        for (int i = 0; i < kFrames && wrote; i += 1) {
            Microsoft::WRL::ComPtr<IMFSample> sample;
            wrote = encoder.captureBgraSample(frame, static_cast<int64_t>(i) * 333'333, sample) &&
                    encoder.submitVideoSample(sample.Get());
        }
        expect("encoder-writes-" + label, wrote && encoder.finalize(), "write or finalize failed");
    }

    const std::string probe = run(
        "ffprobe -v error -select_streams v:0 -show_entries "
        "stream=profile,has_b_frames,color_range,color_space,color_primaries,color_transfer -of default=nw=1 \"" +
        path + "\"");
    std::cout << "COLOR_RAW " << label << " profile=" << field(probe, "profile")
              << " range=" << field(probe, "color_range") << " space=" << field(probe, "color_space")
              << " primaries=" << field(probe, "color_primaries")
              << " transfer=" << field(probe, "color_transfer") << "\n";
    expect("profile-high-" + label, field(probe, "profile") == "High", probe);
    // B-frames broke the fragmented writer on macOS; the profile must not bring them.
    expect("no-b-frames-" + label, field(probe, "has_b_frames") == "0", probe);
    expect(
        "colour-tags-bt709-limited-" + label,
        field(probe, "color_range") == "tv" && field(probe, "color_space") == "bt709" &&
            field(probe, "color_primaries") == "bt709" && field(probe, "color_transfer") == "bt709",
        probe);

    // The last frame, as the encoder wrote its samples: yuv420p out of a yuv420p
    // stream is a straight copy, no range or matrix conversion on the way.
    const std::string yuv = run(
        "ffmpeg -v error -sseof -0.2 -i \"" + path + "\" -frames:v 1 -f rawvideo -pix_fmt yuv420p -");
    const size_t lumaSize = static_cast<size_t>(kWidth) * kHeight;
    if (yuv.size() < lumaSize * 3 / 2) {
        expect("yuv-readback-" + label, false, "ffmpeg returned " + std::to_string(yuv.size()) + " bytes");
        return;
    }
    for (int band = 0; band < 3; band += 1) {
        const int x = kWidth * (2 * band + 1) / 6;
        const int y = kHeight / 2;
        const int luma = static_cast<unsigned char>(yuv[static_cast<size_t>(y) * kWidth + x]);
        const size_t chroma = static_cast<size_t>(y / 2) * (kWidth / 2) + x / 2;
        const int cb = static_cast<unsigned char>(yuv[lumaSize + chroma]);
        const int cr = static_cast<unsigned char>(yuv[lumaSize + lumaSize / 4 + chroma]);
        const Expected& want = kBands[band];
        char detail[128]{};
        sprintf_s(
            detail, "%s Y=%d Cb=%d Cr=%d, BT.709 limited wants %d/%d/%d", want.name, luma, cb, cr, want.y,
            want.cb, want.cr);
        std::cout << "COLOR_RAW " << label << " " << detail << "\n";
        expect(
            std::string("yuv-bt709-") + want.name + "-" + label,
            std::abs(luma - want.y) <= 3 && std::abs(cb - want.cb) <= 3 && std::abs(cr - want.cr) <= 3,
            detail);
    }
    DeleteFileA(path.c_str());
}

// The converter against BT.709 in double precision, on noise: solid bands
// cannot tell a 2x2 average from a wrong pairing of pixels, and 38 wide with a
// padded stride runs the SIMD body, its scalar tail and the row pitch.
void checkConverterAgainstReference() {
    constexpr int width = 38;
    constexpr int height = 22;
    constexpr int stride = width * 4 + 24;
    std::vector<BYTE> bgra(static_cast<size_t>(stride) * height);
    uint32_t seed = 12345;
    for (BYTE& value : bgra) {
        seed = seed * 1664525u + 1013904223u;
        value = static_cast<BYTE>(seed >> 24);
    }
    std::vector<BYTE> nv12(static_cast<size_t>(width) * height * 3 / 2);
    convertBgraToNv12Bt709(bgra.data(), stride, width, height, nv12.data());

    const double kr = 0.2126;
    const double kb = 0.0722;
    const auto channel = [&](int x, int y, int c) { return bgra[static_cast<size_t>(y) * stride + x * 4 + c] / 255.0; };
    int worst = 0;
    for (int y = 0; y < height; y += 1) {
        for (int x = 0; x < width; x += 1) {
            const double luma = kr * channel(x, y, 2) + (1 - kr - kb) * channel(x, y, 1) + kb * channel(x, y, 0);
            const int want = static_cast<int>(std::lround(16 + 219 * luma));
            worst = std::max(worst, std::abs(want - nv12[static_cast<size_t>(y) * width + x]));
        }
    }
    for (int y = 0; y < height; y += 2) {
        for (int x = 0; x < width; x += 2) {
            double r = 0, g = 0, b = 0;
            for (int dy = 0; dy < 2; dy += 1) {
                for (int dx = 0; dx < 2; dx += 1) {
                    r += channel(x + dx, y + dy, 2) / 4;
                    g += channel(x + dx, y + dy, 1) / 4;
                    b += channel(x + dx, y + dy, 0) / 4;
                }
            }
            const double luma = kr * r + (1 - kr - kb) * g + kb * b;
            const int cb = static_cast<int>(std::lround(128 + 224 * (b - luma) / (2 * (1 - kb))));
            const int cr = static_cast<int>(std::lround(128 + 224 * (r - luma) / (2 * (1 - kr))));
            const size_t at = static_cast<size_t>(width) * height + static_cast<size_t>(y / 2) * width + x;
            worst = std::max({worst, std::abs(cb - nv12[at]), std::abs(cr - nv12[at + 1])});
        }
    }
    std::cout << "COLOR_RAW converter worst deviation from BT.709 = " << worst << " code values" << std::endl;
    expect("converter-matches-bt709-reference", worst <= 1, "worst=" + std::to_string(worst));
}

// Not a pass/fail: what one 1080p frame costs to hand over and encode, for a
// before/after comparison of the conversion's cost.
void timeFullHd(ID3D11Device* device, ID3D11DeviceContext* context) {
    constexpr int width = 1920;
    constexpr int height = 1080;
    constexpr int frames = 120;
    char tempDir[MAX_PATH]{};
    GetTempPathA(MAX_PATH, tempDir);
    const std::string path = std::string(tempDir) + "openscreen-mf-encoder-timing.mp4";
    const std::wstring widePath = widen(path);
    std::vector<BYTE> bgra(static_cast<size_t>(width) * height * 4);
    for (size_t i = 0; i < bgra.size(); i += 1) {
        bgra[i] = static_cast<BYTE>((i * 2654435761u) >> 24);
    }
    MFEncoder encoder;
    if (!encoder.initialize(widePath, width, height, 60, 18'000'000, device, context, nullptr, {})) {
        return;
    }
    const BgraFrameView frame{bgra.data(), width, height};
    double captureMs = 0.0;
    double submitMs = 0.0;
    for (int i = 0; i < frames; i += 1) {
        Microsoft::WRL::ComPtr<IMFSample> sample;
        const auto start = std::chrono::steady_clock::now();
        encoder.captureBgraSample(frame, static_cast<int64_t>(i) * 166'667, sample);
        const auto captured = std::chrono::steady_clock::now();
        encoder.submitVideoSample(sample.Get());
        const auto submitted = std::chrono::steady_clock::now();
        captureMs += std::chrono::duration<double, std::milli>(captured - start).count();
        submitMs += std::chrono::duration<double, std::milli>(submitted - captured).count();
    }
    encoder.finalize();
    DeleteFileA(path.c_str());
    std::cout << "COLOR_RAW timing 1080p " << encoder.videoEncoderRuntime() << ": capture "
              << captureMs / frames << " ms, submit " << submitMs / frames << " ms per frame" << std::endl;
}

// A tick with no new WGC frame repeats the last buffer instead of reading the
// texture back again (getopenscreen/openscreen#925). The file must still hold
// one frame per tick, each the captured picture; and the repeat must cost next
// to nothing next to a readback, or it is not worth having.
void checkRepeatedFrames(ID3D11Device* device, ID3D11DeviceContext* context) {
    const auto makeTexture = [&](int width, int height, Microsoft::WRL::ComPtr<ID3D11Texture2D>& texture) {
        std::vector<BYTE> bgra(static_cast<size_t>(width) * height * 4);
        for (int y = 0; y < height; y += 1) {
            for (int x = 0; x < width; x += 1) {
                BYTE* pixel = &bgra[(static_cast<size_t>(y) * width + x) * 4];
                pixel[2] = 255;  // solid red
                pixel[3] = 255;
            }
        }
        D3D11_TEXTURE2D_DESC desc{};
        desc.Width = width;
        desc.Height = height;
        desc.MipLevels = 1;
        desc.ArraySize = 1;
        desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        desc.SampleDesc.Count = 1;
        desc.Usage = D3D11_USAGE_DEFAULT;
        desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
        D3D11_SUBRESOURCE_DATA initial{bgra.data(), static_cast<UINT>(width * 4), 0};
        return SUCCEEDED(device->CreateTexture2D(&desc, &initial, &texture));
    };
    char tempDir[MAX_PATH]{};
    GetTempPathA(MAX_PATH, tempDir);

    {
        const std::string path = std::string(tempDir) + "openscreen-mf-encoder-repeat.mp4";
        const std::wstring widePath = widen(path);
        Microsoft::WRL::ComPtr<ID3D11Texture2D> texture;
        MFEncoder encoder;
        if (!makeTexture(kWidth, kHeight, texture) ||
            !encoder.initialize(widePath, kWidth, kHeight, 30, 2'000'000, device, context, nullptr, {})) {
            expect("repeat-setup", false, "texture or encoder");
            return;
        }
        Microsoft::WRL::ComPtr<IMFSample> sample;
        bool wrote = !encoder.repeatLastVideoSample(0, sample) &&  // nothing to repeat yet
            encoder.captureVideoSample(texture.Get(), 0, nullptr, sample) && encoder.submitVideoSample(sample.Get());
        for (int i = 1; i < kFrames && wrote; i += 1) {
            wrote = encoder.repeatLastVideoSample(static_cast<int64_t>(i) * 333'333, sample) &&
                    encoder.submitVideoSample(sample.Get());
        }
        expect("repeat-writes", wrote && encoder.finalize(), "write or finalize failed");
        const std::string frames = run(
            "ffprobe -v error -count_frames -select_streams v:0 -show_entries stream=nb_read_frames "
            "-of default=nw=1:nk=1 \"" + path + "\"");
        const std::string yuv = run(
            "ffmpeg -v error -sseof -0.2 -i \"" + path + "\" -frames:v 1 -f rawvideo -pix_fmt yuv420p -");
        const int luma = yuv.empty() ? -1 : static_cast<unsigned char>(yuv[static_cast<size_t>(kHeight / 2) * kWidth + kWidth / 2]);
        std::cout << "REPEAT_RAW frames=" << std::atoi(frames.c_str()) << " last-frame Y=" << luma << std::endl;
        expect("repeat-keeps-one-frame-per-tick", std::atoi(frames.c_str()) == kFrames, frames);
        expect("repeat-keeps-the-picture", std::abs(luma - 63) <= 3, "Y=" + std::to_string(luma));
        DeleteFileA(path.c_str());
    }

    {
        const std::string path = std::string(tempDir) + "openscreen-mf-encoder-repeat-timing.mp4";
        const std::wstring widePath = widen(path);
        Microsoft::WRL::ComPtr<ID3D11Texture2D> texture;
        MFEncoder encoder;
        if (!makeTexture(1920, 1080, texture) ||
            !encoder.initialize(widePath, 1920, 1080, 60, 18'000'000, device, context, nullptr, {})) {
            return;
        }
        double readbackMs = 0.0;
        double repeatMs = 0.0;
        constexpr int rounds = 60;
        for (int i = 0; i < rounds; i += 1) {
            Microsoft::WRL::ComPtr<IMFSample> sample;
            const auto start = std::chrono::steady_clock::now();
            encoder.captureVideoSample(texture.Get(), static_cast<int64_t>(2 * i) * 166'667, nullptr, sample);
            const auto read = std::chrono::steady_clock::now();
            encoder.submitVideoSample(sample.Get());
            const auto repeatStart = std::chrono::steady_clock::now();
            encoder.repeatLastVideoSample(static_cast<int64_t>(2 * i + 1) * 166'667, sample);
            const auto repeated = std::chrono::steady_clock::now();
            encoder.submitVideoSample(sample.Get());
            readbackMs += std::chrono::duration<double, std::milli>(read - start).count();
            repeatMs += std::chrono::duration<double, std::milli>(repeated - repeatStart).count();
        }
        encoder.finalize();
        DeleteFileA(path.c_str());
        std::cout << "REPEAT_RAW 1080p readback " << readbackMs / rounds << " ms, repeat " << repeatMs / rounds
                  << " ms per frame" << std::endl;
    }
}

// Every frame must play at the time it was stamped with, across fragment
// boundaries too. The fragmented sink closes each fragment on its last sample's
// SampleDuration and starts the next one right after it, so a nominal 1/fps
// there dropped whatever the real gap held beyond it: a writer running late at
// 40 fps, or a stall, lost time at every fragment and the video fell behind the
// audio (217 ms over a ten-minute take, #1164).
void checkSampleTimesKept(ID3D11Device* device, ID3D11DeviceContext* context, bool software) {
    const std::string label = software ? "software" : "default";
    char tempDir[MAX_PATH]{};
    GetTempPathA(MAX_PATH, tempDir);
    const std::string path = std::string(tempDir) + "openscreen-mf-encoder-times-" + label + ".mp4";
    DeleteFileA(path.c_str());

    // 60 fps nominal, written every 25 ms for 4 s, with a 300 ms stall at 2 s.
    std::vector<int64_t> stamps;
    for (int64_t t = 0; t < 40'000'000; t += 250'000) {
        stamps.push_back(t < 20'000'000 ? t : t + 3'000'000);
    }
    {
        std::vector<BYTE> bgra(static_cast<size_t>(kWidth) * kHeight * 4, 128);
        const BgraFrameView frame{bgra.data(), kWidth, kHeight};
        MFEncoder encoder;
        MFEncoderOptions options;
        options.preferSoftwareEncoder = software;
        if (!encoder.initialize(widen(path), kWidth, kHeight, 60, 2'000'000, device, context, nullptr, options)) {
            expect("sample-times-initialize-" + label, false, "initialize failed");
            return;
        }
        bool wrote = true;
        for (size_t i = 0; i < stamps.size() && wrote; i += 1) {
            Microsoft::WRL::ComPtr<IMFSample> sample;
            wrote = encoder.captureBgraSample(frame, stamps[i], sample) && encoder.submitVideoSample(sample.Get());
        }
        expect("sample-times-writes-" + label, wrote && encoder.finalize(), "write or finalize failed");
    }

    const std::string probe =
        run("ffprobe -v error -select_streams v:0 -show_entries packet=pts_time -of csv=p=0 \"" + path + "\"");
    std::vector<double> pts;
    for (size_t at = 0; at < probe.size();) {
        const size_t end = probe.find_first_of("\r\n", at);
        const std::string line = probe.substr(at, end == std::string::npos ? std::string::npos : end - at);
        if (!line.empty()) {
            pts.push_back(std::atof(line.c_str()));
        }
        at = end == std::string::npos ? probe.size() : end + 1;
    }
    std::sort(pts.begin(), pts.end());
    double worstMs = pts.size() == stamps.size() ? 0.0 : 1e9;
    for (size_t i = 0; i < pts.size() && i < stamps.size(); i += 1) {
        worstMs = std::max(worstMs, std::abs(pts[i] * 1000.0 - stamps[i] / 10'000.0));
    }
    std::cout << "TIMES_RAW " << label << " frames=" << pts.size() << "/" << stamps.size()
              << " worst pts error " << worstMs << " ms\n";
    expect("sample-times-kept-" + label, worstMs < 0.5, std::to_string(worstMs) + " ms");
    DeleteFileA(path.c_str());
}

// The encoded size (getopenscreen/openscreen#1514). Every size H.264 level 5.2
// holds stays as it is, including the ones that only the software encoder
// takes; anything larger fits 4096 a side and level 5.2 at the capture rate.
void checkFitH264FrameSize() {
    const auto same = [](int width, int height, int fps) {
        const FrameSize size = fitH264FrameSize(width, height, fps);
        expect(
            "fit-keeps-" + std::to_string(width) + "x" + std::to_string(height) + "@" + std::to_string(fps),
            size.width == width && size.height == height,
            std::to_string(size.width) + "x" + std::to_string(size.height));
    };
    same(1920, 1080, 60);
    same(3840, 2160, 60);
    same(3840, 2160, 120);  // records today; the rate alone never scales
    same(3842, 2180, 60);   // the reporter's NVENC window
    same(5102, 1444, 60);   // the reporter's software-encoder window
    same(5120, 1440, 60);   // 320x90 macroblocks: wider than NVENC, still level 5.2

    const auto fits = [](int width, int height, int fps, int wantWidth, int wantHeight) {
        const FrameSize size = fitH264FrameSize(width, height, fps);
        const long long macroblocks =
            static_cast<long long>((size.width + 15) / 16) * ((size.height + 15) / 16);
        const double aspectError =
            std::abs(static_cast<double>(size.width) / size.height - static_cast<double>(width) / height) /
            (static_cast<double>(width) / height);
        const bool ok = size.width <= 4096 && size.height <= 4096 && size.width % 2 == 0 &&
            size.height % 2 == 0 && macroblocks <= 36'864 && macroblocks * fps <= 2'073'600 &&
            aspectError < 0.005 && (wantWidth == 0 || (size.width == wantWidth && size.height == wantHeight));
        expect(
            "fit-scales-" + std::to_string(width) + "x" + std::to_string(height) + "@" + std::to_string(fps),
            ok,
            std::to_string(size.width) + "x" + std::to_string(size.height));
    };
    fits(5120, 2160, 60, 4096, 1728);  // the reporter's screen
    fits(4516, 2144, 60, 4096, 1944);  // the reporter's failing window
    fits(5120, 2160, 120, 0, 0);
    fits(7680, 4320, 60, 0, 0);
    fits(6016, 3384, 30, 0, 0);
    fits(10000, 400, 60, 0, 0);  // wider than level 5.2's 543 macroblocks a side
}

// A capture larger than H.264 takes is scaled on the GPU, not refused
// (getopenscreen/openscreen#1514): a 5120x2160 frame in, a 4096x1728 file out,
// with the picture where it was. Also times the scale pass.
void checkScaledCapture(ID3D11Device* device, ID3D11DeviceContext* context) {
    constexpr int sourceWidth = 5120;
    constexpr int sourceHeight = 2160;
    const FrameSize size = fitH264FrameSize(sourceWidth, sourceHeight, 60);
    std::vector<BYTE> bgra(static_cast<size_t>(sourceWidth) * sourceHeight * 4);
    for (int y = 0; y < sourceHeight; y += 1) {
        for (int x = 0; x < sourceWidth; x += 1) {
            BYTE* pixel = &bgra[(static_cast<size_t>(y) * sourceWidth + x) * 4];
            const int band = x * 3 / sourceWidth;
            pixel[0] = band == 2 ? 255 : 0;
            pixel[1] = band == 1 ? 255 : 0;
            pixel[2] = band == 0 ? 255 : 0;
            pixel[3] = 255;
        }
    }
    D3D11_TEXTURE2D_DESC desc{};
    desc.Width = sourceWidth;
    desc.Height = sourceHeight;
    desc.MipLevels = 1;
    desc.ArraySize = 1;
    desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    desc.SampleDesc.Count = 1;
    desc.Usage = D3D11_USAGE_DEFAULT;
    // No bind flags, like main.cpp's latestFrameTexture.
    D3D11_SUBRESOURCE_DATA initial{bgra.data(), static_cast<UINT>(sourceWidth * 4), 0};
    Microsoft::WRL::ComPtr<ID3D11Texture2D> texture;
    if (FAILED(device->CreateTexture2D(&desc, &initial, &texture))) {
        expect("scaled-setup", false, "CreateTexture2D");
        return;
    }

    char tempDir[MAX_PATH]{};
    GetTempPathA(MAX_PATH, tempDir);
    const std::string path = std::string(tempDir) + "openscreen-mf-encoder-scaled.mp4";
    DeleteFileA(path.c_str());
    {
        MFEncoder encoder;
        MFEncoderOptions options;
        options.sourceWidth = sourceWidth;
        options.sourceHeight = sourceHeight;
        if (!encoder.initialize(
                widen(path), size.width, size.height, 60, 28'000'000, device, context, nullptr, options)) {
            expect("scaled-initialize", false, "initialize failed");
            return;
        }
        bool wrote = true;
        double captureMs = 0.0;
        for (int i = 0; i < kFrames && wrote; i += 1) {
            Microsoft::WRL::ComPtr<IMFSample> sample;
            const auto start = std::chrono::steady_clock::now();
            wrote = encoder.captureVideoSample(texture.Get(), static_cast<int64_t>(i) * 166'667, nullptr, sample);
            captureMs += std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - start).count();
            wrote = wrote && encoder.submitVideoSample(sample.Get());
        }
        std::cout << "SCALED_RAW runtime=" << encoder.videoEncoderRuntime() << " scale+readback "
                  << captureMs / kFrames << " ms per frame" << std::endl;
        expect("scaled-writes", wrote && encoder.finalize(), "write or finalize failed");
    }

    const std::string probe =
        run("ffprobe -v error -select_streams v:0 -show_entries stream=width,height -of default=nw=1 \"" + path + "\"");
    expect(
        "scaled-file-size",
        field(probe, "width") == std::to_string(size.width) && field(probe, "height") == std::to_string(size.height),
        probe);
    const std::string yuv = run(
        "ffmpeg -v error -sseof -0.2 -i \"" + path + "\" -frames:v 1 -f rawvideo -pix_fmt yuv420p -");
    const size_t lumaSize = static_cast<size_t>(size.width) * size.height;
    if (yuv.size() < lumaSize * 3 / 2) {
        expect("scaled-readback", false, "ffmpeg returned " + std::to_string(yuv.size()) + " bytes");
        return;
    }
    for (int band = 0; band < 3; band += 1) {
        const int x = size.width * (2 * band + 1) / 6;
        const int y = size.height / 2;
        const int luma = static_cast<unsigned char>(yuv[static_cast<size_t>(y) * size.width + x]);
        const size_t chroma = static_cast<size_t>(y / 2) * (size.width / 2) + x / 2;
        const int cb = static_cast<unsigned char>(yuv[lumaSize + chroma]);
        const int cr = static_cast<unsigned char>(yuv[lumaSize + lumaSize / 4 + chroma]);
        const Expected& want = kBands[band];
        char detail[128]{};
        sprintf_s(detail, "%s Y=%d Cb=%d Cr=%d, wants %d/%d/%d", want.name, luma, cb, cr, want.y, want.cb, want.cr);
        expect(
            std::string("scaled-picture-") + want.name,
            std::abs(luma - want.y) <= 3 && std::abs(cb - want.cb) <= 3 && std::abs(cr - want.cr) <= 3,
            detail);
    }
    DeleteFileA(path.c_str());
}

// Verifies DXGI zero-copy GPU path with cached ID3D11VideoProcessorOutputView
// and zero-copy DXGI static-frame repeat across >60 frames (exceeding the 30-slot
// sample allocator pool to guarantee pool recycling works cleanly).
void checkDxgiZeroCopyAndRepeat(ID3D11Device* device, ID3D11DeviceContext* context) {
    std::vector<BYTE> bgra(static_cast<size_t>(kWidth) * kHeight * 4);
    for (int y = 0; y < kHeight; y += 1) {
        for (int x = 0; x < kWidth; x += 1) {
            BYTE* pixel = &bgra[(static_cast<size_t>(y) * kWidth + x) * 4];
            const int band = x * 3 / kWidth;
            pixel[0] = band == 2 ? 255 : 0;
            pixel[1] = band == 1 ? 255 : 0;
            pixel[2] = band == 0 ? 255 : 0;
            pixel[3] = 255;
        }
    }
    D3D11_TEXTURE2D_DESC desc{};
    desc.Width = kWidth;
    desc.Height = kHeight;
    desc.MipLevels = 1;
    desc.ArraySize = 1;
    desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    desc.SampleDesc.Count = 1;
    desc.Usage = D3D11_USAGE_DEFAULT;
    D3D11_SUBRESOURCE_DATA initial{bgra.data(), static_cast<UINT>(kWidth * 4), 0};
    Microsoft::WRL::ComPtr<ID3D11Texture2D> texture;
    if (FAILED(device->CreateTexture2D(&desc, &initial, &texture))) {
        expect("dxgi-repeat-setup", false, "CreateTexture2D");
        return;
    }

    char tempDir[MAX_PATH]{};
    GetTempPathA(MAX_PATH, tempDir);
    const std::string path = std::string(tempDir) + "openscreen-mf-encoder-dxgi-repeat.mp4";
    DeleteFileA(path.c_str());

    constexpr int totalFrames = 90;
    bool usedDxgi = false;
    {
        MFEncoder encoder;
        MFEncoderOptions options;
        options.useDxgiInput = true;
        if (!encoder.initialize(widen(path), kWidth, kHeight, 60, 4'000'000, device, context, nullptr, options)) {
            expect("dxgi-repeat-initialize", false, "initialize failed");
            return;
        }
        usedDxgi = encoder.usesDxgiInput();
        std::cout << "DXGI_RAW runtime=" << encoder.videoEncoderRuntime()
                  << " usesDxgi=" << (usedDxgi ? "true" : "false") << "\n";
        if (!usedDxgi) {
            skip("dxgi-zero-copy-repeat", "host has no DXGI hardware H.264 encoder");
            encoder.finalize();
            DeleteFileA(path.c_str());
            return;
        }
        Microsoft::WRL::ComPtr<IMFSample> sample;
        bool wrote = !encoder.repeatLastVideoSample(0, sample);
        for (int i = 0; i < totalFrames && wrote; i += 1) {
            const int64_t ts = static_cast<int64_t>(i) * 166'667;
            // Alternate new GPU conversions (to exercise outputViewCache_ past 30 pool slots)
            // and static repeats (to exercise DXGI repeatLastVideoSample pin lifecycle).
            if (i == 0 || (i % 2 == 0)) {
                wrote = encoder.captureDxgiSample(texture.Get(), ts, sample) &&
                    sample != nullptr && encoder.submitVideoSample(sample.Get());
            } else {
                wrote = encoder.repeatLastVideoSample(ts, sample) &&
                    sample != nullptr && encoder.submitVideoSample(sample.Get());
            }
        }
        expect("dxgi-repeat-writes", wrote && encoder.finalize(), "write or finalize failed");
    }

    const std::string frames = run(
        "ffprobe -v error -count_frames -select_streams v:0 -show_entries stream=nb_read_frames "
        "-of default=nw=1:nk=1 \"" + path + "\"");
    expect("dxgi-repeat-frame-count", std::atoi(frames.c_str()) == totalFrames, frames);
    const std::string yuv = run(
        "ffmpeg -v error -sseof -0.2 -i \"" + path + "\" -frames:v 1 -f rawvideo -pix_fmt yuv420p -");
    const size_t lumaSize = static_cast<size_t>(kWidth) * kHeight;
    if (yuv.size() >= lumaSize * 3 / 2) {
        for (int band = 0; band < 3; band += 1) {
            const int x = kWidth * (2 * band + 1) / 6;
            const int y = kHeight / 2;
            const int luma = static_cast<unsigned char>(yuv[static_cast<size_t>(y) * kWidth + x]);
            const size_t chroma = static_cast<size_t>(y / 2) * (kWidth / 2) + x / 2;
            const int cb = static_cast<unsigned char>(yuv[lumaSize + chroma]);
            const int cr = static_cast<unsigned char>(yuv[lumaSize + lumaSize / 4 + chroma]);
            const Expected& want = kBands[band];
            char detail[128]{};
            sprintf_s(detail, "%s Y=%d Cb=%d Cr=%d wants %d/%d/%d", want.name, luma, cb, cr, want.y, want.cb, want.cr);
            expect(
                std::string("dxgi-bt709-") + want.name,
                std::abs(luma - want.y) <= 4 && std::abs(cb - want.cb) <= 4 && std::abs(cr - want.cr) <= 4,
                detail);
        }
    } else {
        expect("dxgi-repeat-yuv-readback", false, "short yuv");
    }
    DeleteFileA(path.c_str());
}

// Verifies scaled DXGI zero-copy (5120x2160 -> 4096x1728 in one D3D11 VideoProcessor pass).
void checkDxgiScaledCapture(ID3D11Device* device, ID3D11DeviceContext* context) {
    constexpr int sourceWidth = 5120;
    constexpr int sourceHeight = 2160;
    const FrameSize size = fitH264FrameSize(sourceWidth, sourceHeight, 60);
    std::vector<BYTE> bgra(static_cast<size_t>(sourceWidth) * sourceHeight * 4);
    for (int y = 0; y < sourceHeight; y += 1) {
        for (int x = 0; x < sourceWidth; x += 1) {
            BYTE* pixel = &bgra[(static_cast<size_t>(y) * sourceWidth + x) * 4];
            const int band = x * 3 / sourceWidth;
            pixel[0] = band == 2 ? 255 : 0;
            pixel[1] = band == 1 ? 255 : 0;
            pixel[2] = band == 0 ? 255 : 0;
            pixel[3] = 255;
        }
    }
    D3D11_TEXTURE2D_DESC desc{};
    desc.Width = sourceWidth;
    desc.Height = sourceHeight;
    desc.MipLevels = 1;
    desc.ArraySize = 1;
    desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    desc.SampleDesc.Count = 1;
    desc.Usage = D3D11_USAGE_DEFAULT;
    D3D11_SUBRESOURCE_DATA initial{bgra.data(), static_cast<UINT>(sourceWidth * 4), 0};
    Microsoft::WRL::ComPtr<ID3D11Texture2D> texture;
    if (FAILED(device->CreateTexture2D(&desc, &initial, &texture))) {
        expect("dxgi-scaled-setup", false, "CreateTexture2D");
        return;
    }

    char tempDir[MAX_PATH]{};
    GetTempPathA(MAX_PATH, tempDir);
    const std::string path = std::string(tempDir) + "openscreen-mf-encoder-dxgi-scaled.mp4";
    DeleteFileA(path.c_str());
    {
        MFEncoder encoder;
        MFEncoderOptions options;
        options.useDxgiInput = true;
        options.sourceWidth = sourceWidth;
        options.sourceHeight = sourceHeight;
        if (!encoder.initialize(
                widen(path), size.width, size.height, 60, 28'000'000, device, context, nullptr, options)) {
            expect("dxgi-scaled-initialize", false, "initialize failed");
            return;
        }
        if (!encoder.usesDxgiInput()) {
            skip("dxgi-scaled", "host fell back to CPU for scaled DXGI");
            encoder.finalize();
            DeleteFileA(path.c_str());
            return;
        }
        bool wrote = true;
        double captureMs = 0.0;
        for (int i = 0; i < kFrames && wrote; i += 1) {
            Microsoft::WRL::ComPtr<IMFSample> sample;
            const auto start = std::chrono::steady_clock::now();
            wrote = encoder.captureDxgiSample(texture.Get(), static_cast<int64_t>(i) * 166'667, sample) &&
                sample != nullptr;
            captureMs += std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - start).count();
            wrote = wrote && encoder.submitVideoSample(sample.Get());
        }
        std::cout << "DXGI_SCALED_RAW runtime=" << encoder.videoEncoderRuntime() << " gpu-scale+csc "
                  << captureMs / kFrames << " ms per frame" << std::endl;
        expect("dxgi-scaled-writes", wrote && encoder.finalize(), "write or finalize failed");
    }

    const std::string probe =
        run("ffprobe -v error -select_streams v:0 -show_entries stream=width,height -of default=nw=1 \"" + path + "\"");
    expect(
        "dxgi-scaled-file-size",
        field(probe, "width") == std::to_string(size.width) && field(probe, "height") == std::to_string(size.height),
        probe);
    DeleteFileA(path.c_str());
}

} // namespace

// A key frame at least every second, whatever the encoder's own default GOP:
// the editor seeks to the key frame before its target and decodes forward, so
// a take with a single key frame made every seek decode from its start (#1475).
void checkKeyFrameInterval(ID3D11Device* device, ID3D11DeviceContext* context, bool software) {
    const std::string label = software ? "software" : "default";
    char tempDir[MAX_PATH]{};
    GetTempPathA(MAX_PATH, tempDir);
    const std::string path = std::string(tempDir) + "openscreen-mf-encoder-gop-" + label + ".mp4";
    DeleteFileA(path.c_str());

    constexpr int kFps = 30;
    constexpr int kGopFrames = kFps * 4;
    {
        std::vector<BYTE> bgra(static_cast<size_t>(kWidth) * kHeight * 4, 0);
        const BgraFrameView frame{bgra.data(), kWidth, kHeight};
        MFEncoder encoder;
        MFEncoderOptions options;
        options.preferSoftwareEncoder = software;
        if (!encoder.initialize(widen(path), kWidth, kHeight, kFps, 2'000'000, device, context, nullptr, options)) {
            expect("key-frame-interval-initialize-" + label, false, "initialize failed");
            return;
        }
        bool wrote = true;
        for (int i = 0; i < kGopFrames && wrote; i += 1) {
            // A moving picture, so no encoder can treat the take as one still.
            std::fill(bgra.begin(), bgra.end(), static_cast<BYTE>((i * 7) % 256));
            Microsoft::WRL::ComPtr<IMFSample> sample;
            wrote = encoder.captureBgraSample(frame, static_cast<int64_t>(i) * 10'000'000 / kFps, sample) &&
                encoder.submitVideoSample(sample.Get());
        }
        expect("key-frame-interval-writes-" + label, wrote && encoder.finalize(), "write or finalize failed");
    }

    const std::string probe =
        run("ffprobe -v error -select_streams v:0 -show_entries packet=flags -of csv=p=0 \"" + path + "\"");
    int frames = 0;
    int sinceKey = 0;
    int longestRun = 0;
    for (size_t at = 0; at < probe.size();) {
        const size_t end = probe.find_first_of("\r\n", at);
        const std::string line = probe.substr(at, end == std::string::npos ? std::string::npos : end - at);
        if (!line.empty()) {
            frames += 1;
            sinceKey = line[0] == 'K' ? 1 : sinceKey + 1;
            longestRun = std::max(longestRun, sinceKey);
        }
        at = end == std::string::npos ? probe.size() : end + 1;
    }
    std::cout << "GOP " << label << " frames=" << frames << " longest run without a key frame=" << longestRun
              << "\n";
    expect("key-frame-interval-" + label, frames == kGopFrames && longestRun <= kFps,
        std::to_string(longestRun) + " frames between key frames");
    DeleteFileA(path.c_str());
}

int main() {
    checkConverterAgainstReference();
    checkFitH264FrameSize();
    if (!toolsAvailable()) {
        skip("mf-encoder-color", "ffprobe/ffmpeg not on PATH");
        return g_failed == 0 ? 0 : 1;
    }
    if (FAILED(CoInitializeEx(nullptr, COINIT_MULTITHREADED))) {
        skip("mf-encoder-color", "CoInitializeEx failed");
        return 0;
    }
    Microsoft::WRL::ComPtr<ID3D11Device> device;
    Microsoft::WRL::ComPtr<ID3D11DeviceContext> context;
    const UINT flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
    if (FAILED(D3D11CreateDevice(
            nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, flags, nullptr, 0, D3D11_SDK_VERSION, &device,
            nullptr, &context)) &&
        FAILED(D3D11CreateDevice(
            nullptr, D3D_DRIVER_TYPE_WARP, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0,
            D3D11_SDK_VERSION, &device, nullptr, &context))) {
        skip("mf-encoder-color", "no D3D11 device");
        return 0;
    }
    checkEncoder(device.Get(), context.Get(), true);
    checkEncoder(device.Get(), context.Get(), false);
    timeFullHd(device.Get(), context.Get());
    checkRepeatedFrames(device.Get(), context.Get());
    checkScaledCapture(device.Get(), context.Get());
    checkDxgiZeroCopyAndRepeat(device.Get(), context.Get());
    checkDxgiScaledCapture(device.Get(), context.Get());
    checkSampleTimesKept(device.Get(), context.Get(), true);
    checkSampleTimesKept(device.Get(), context.Get(), false);
    checkKeyFrameInterval(device.Get(), context.Get(), true);
    checkKeyFrameInterval(device.Get(), context.Get(), false);

    std::cout << "ran " << g_ran << " tests\n";
    if (g_failed != 0) {
        std::cout << g_failed << " failed\n";
        return 1;
    }
    return 0;
}
