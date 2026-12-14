// A synchronous Media Foundation reader owned by the wallpaper worker.
// Select only the video stream. No audio session or playback window is created.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <wrl/client.h>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <vector>

namespace {
using Microsoft::WRL::ComPtr;
using Present = int (*)(void*, const uint8_t*, uint32_t, uint32_t, int64_t);
constexpr DWORD video = MF_SOURCE_READER_FIRST_VIDEO_STREAM;

void check(HRESULT hr) {
    if (FAILED(hr)) throw hr;
}

struct Apartment {
    Apartment() { check(CoInitializeEx(nullptr, COINIT_MULTITHREADED)); }
    ~Apartment() { CoUninitialize(); }
};

// Windows N editions can lack the Media Feature Pack. Load these DLLs only
// for an MP4 so the rest of the application can still run there.
struct Library {
    HMODULE module;
    explicit Library(const wchar_t* name)
        : module(LoadLibraryExW(name, nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32)) {
        if (!module) throw E_NOINTERFACE;
    }
    ~Library() { FreeLibrary(module); }
    template<typename F> F get(const char* name) const {
        auto address = GetProcAddress(module, name);
        if (!address) throw E_NOINTERFACE;
        return reinterpret_cast<F>(address);
    }
};

struct Media {
    Library platform{L"mfplat.dll"}, reader{L"mfreadwrite.dll"};
    decltype(&MFShutdown) stop = platform.get<decltype(&MFShutdown)>("MFShutdown");
    Media() {
        check(platform.get<decltype(&MFStartup)>("MFStartup")(MF_VERSION, MFSTARTUP_LITE));
    }
    ~Media() { stop(); }
};

struct Format {
    UINT32 width, height, rotation;
    LONG stride;
    LONGLONG duration;
};

Format configure(const Media& media, IMFSourceReader* reader, UINT32 side) {
    check(reader->SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS, FALSE));
    check(reader->SetStreamSelection(video, TRUE));
    ComPtr<IMFMediaType> native, target, actual;
    check(reader->GetNativeMediaType(video, MF_SOURCE_READER_CURRENT_TYPE_INDEX, &native));
    UINT32 w, h;
    check(MFGetAttributeSize(native.Get(), MF_MT_FRAME_SIZE, &w, &h));
    if (!w || !h || w > 8192 || h > 8192 || uint64_t(w) * h > 36000000 || side < 2)
        throw E_INVALIDARG;
    UINT32 rotation = MFGetAttributeUINT32(native.Get(), MF_MT_VIDEO_ROTATION, 0);
    if (rotation % 90 || rotation > 270) rotation = 0;
    UINT32 rate, scale;
    LONGLONG duration = 333333;
    if (SUCCEEDED(MFGetAttributeRatio(native.Get(), MF_MT_FRAME_RATE, &rate, &scale)) && rate && scale)
        duration = 10000000LL * scale / rate;

    // Preserve the displayed aspect ratio, including non-square source pixels.
    UINT32 px, py;
    double width = w;
    if (SUCCEEDED(MFGetAttributeRatio(native.Get(), MF_MT_PIXEL_ASPECT_RATIO, &px, &py)) && px && py)
        width *= double(px) / py;
    const double factor = std::min(1.0, side / std::max(width, double(h)));
    const auto even = [](double n) { return std::max(2u, UINT32(std::round(n / 2)) * 2); };
    const UINT32 outW = std::min(side, even(width * factor));
    const UINT32 outH = std::min(side, even(h * factor));
    check(media.platform.get<decltype(&MFCreateMediaType)>("MFCreateMediaType")(&target));
    check(target->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video));
    check(target->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_RGB32));
    check(target->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive));
    check(MFSetAttributeSize(target.Get(), MF_MT_FRAME_SIZE, outW, outH));
    check(MFSetAttributeRatio(target.Get(), MF_MT_PIXEL_ASPECT_RATIO, 1, 1));
    check(reader->SetCurrentMediaType(video, nullptr, target.Get()));
    check(reader->GetCurrentMediaType(video, &actual));
    check(MFGetAttributeSize(actual.Get(), MF_MT_FRAME_SIZE, &w, &h));
    if (w != outW || h != outH) throw E_UNEXPECTED;
    LONG stride = LONG(MFGetAttributeUINT32(actual.Get(), MF_MT_DEFAULT_STRIDE, UINT32(-LONG(w * 4))));
    return {w, h, rotation, stride, duration};
}

// Lock2D returns the first visible row, even for a bottom-up RGB surface.
// For a flat buffer compute that row from its signed default stride.
struct Rows {
    ComPtr<IMFMediaBuffer> buffer;
    ComPtr<IMF2DBuffer> plane;
    BYTE* top = nullptr;
    LONG pitch;
    Rows(IMFSample* sample, const Format& f) : pitch(f.stride) {
        check(sample->ConvertToContiguousBuffer(&buffer));
        if (SUCCEEDED(buffer.As(&plane))) {
            check(plane->Lock2D(&top, &pitch));
        } else {
            DWORD size;
            check(buffer->Lock(&top, nullptr, &size));
            auto step = std::abs(int64_t(pitch));
            if ((f.height - 1) * step + f.width * 4 > size) {
                buffer->Unlock();
                throw E_UNEXPECTED;
            }
            if (pitch < 0) top += (f.height - 1) * step;
        }
    }
    ~Rows() {
        if (plane) plane->Unlock2D();
        else buffer->Unlock();
    }
};

void convert(IMFSample* sample, const Format& f, std::vector<uint32_t>& rgba) {
    Rows rows(sample, f);
    const auto w = f.width, h = f.height;
    if (std::abs(int64_t(rows.pitch)) < w * 4) throw E_UNEXPECTED;
    for (UINT32 y = 0; y < h; ++y) {
        const BYTE* src = rows.top + int64_t(y) * rows.pitch;
        // MF_MT_VIDEO_ROTATION describes the counterclockwise rotation
        // already applied to the stored frame. Undo it for display.
        int64_t pos = y * w, step = 1;
        switch (f.rotation) {
        case 90:  pos = h - 1 - y; step = h; break;
        case 180: pos = (h - y) * w - 1; step = -1; break;
        case 270: pos = (w - 1) * h + y; step = -int64_t(h); break;
        }
        for (UINT32 x = 0; x < w; ++x, src += 4, pos += step) {
            rgba[pos] = 0xff000000u | (uint32_t(src[0]) << 16) | (uint32_t(src[1]) << 8) | src[2];
        }
    }
}
} // namespace

extern "C" int spotifast_video(const wchar_t* path, UINT32 side, void* user, Present present) noexcept {
    try {
        Apartment apartment;
        Media media;
        ComPtr<IMFAttributes> attrs;
        check(media.platform.get<decltype(&MFCreateAttributes)>("MFCreateAttributes")(&attrs, 1));
        check(attrs->SetUINT32(MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, TRUE));
        ComPtr<IMFSourceReader> reader;
        check(media.reader.get<decltype(&MFCreateSourceReaderFromURL)>("MFCreateSourceReaderFromURL")(
            path, attrs.Get(), &reader));
        auto f = configure(media, reader.Get(), side);
        std::vector<uint32_t> rgba(size_t(f.width) * f.height);
        const bool swap = f.rotation == 90 || f.rotation == 270;
        bool played = false;
        for (;;) {
            DWORD flags = 0;
            ComPtr<IMFSample> sample;
            check(reader->ReadSample(video, 0, nullptr, &flags, nullptr, &sample));
            if (flags & MF_SOURCE_READERF_ERROR) return E_UNEXPECTED;
            if (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) {
                // The first sample can announce the decoder's actual stride.
                // Revalidate the negotiated layout before accessing any rows.
                ComPtr<IMFMediaType> actual;
                check(reader->GetCurrentMediaType(video, &actual));
                GUID subtype;
                UINT32 w, h;
                check(actual->GetGUID(MF_MT_SUBTYPE, &subtype));
                check(MFGetAttributeSize(actual.Get(), MF_MT_FRAME_SIZE, &w, &h));
                if (subtype != MFVideoFormat_RGB32 || w != f.width || h != f.height)
                    return E_UNEXPECTED;
                f.stride = LONG(MFGetAttributeUINT32(actual.Get(), MF_MT_DEFAULT_STRIDE, UINT32(f.stride)));
            }
            if (sample) {
                LONGLONG duration = 0;
                if (FAILED(sample->GetSampleDuration(&duration)) || duration <= 0) duration = f.duration;
                convert(sample.Get(), f, rgba);
                // Release decoder resources before blocking on the UI.
                sample.Reset();
                if (!present(user, reinterpret_cast<const uint8_t*>(rgba.data()),
                             swap ? f.height : f.width, swap ? f.width : f.height, duration))
                    return S_OK;
                played = true;
            }
            if (flags & MF_SOURCE_READERF_ENDOFSTREAM) {
                if (!played) return E_FAIL;
                PROPVARIANT zero{};
                zero.vt = VT_I8;
                check(reader->SetCurrentPosition(GUID_NULL, zero));
                played = false;
            }
        }
    } catch (HRESULT error) {
        return error;
    } catch (...) {
        return E_FAIL;
    }
}
