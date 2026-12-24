// Native Windows Media Foundation frame-server. No HWND, browser, or process.
// All exported functions must be called on the same dedicated MTA thread.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfmediaengine.h>
#include <wincodec.h>
#include <dxgiformat.h>
#include <wrl/client.h>
#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <new>
#include <memory>
#include <vector>

using Microsoft::WRL::ComPtr;

class VideoNotify final : public IMFMediaEngineNotify {
    std::atomic<ULONG> refs_{1};
public:
    std::atomic<HRESULT> error{S_OK};
    STDMETHODIMP QueryInterface(REFIID iid, void** out) override {
        if (!out) return E_POINTER;
        *out = nullptr;
        if (iid == __uuidof(IUnknown) || iid == __uuidof(IMFMediaEngineNotify)) {
            *out = static_cast<IMFMediaEngineNotify*>(this); AddRef(); return S_OK;
        }
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return ++refs_; }
    STDMETHODIMP_(ULONG) Release() override {
        ULONG refs = --refs_; if (!refs) delete this; return refs;
    }
    STDMETHODIMP EventNotify(DWORD event, DWORD_PTR first, DWORD second) override {
        // Required by Media Engine while resolving media on its internal threads.
        if (event == MF_MEDIA_ENGINE_EVENT_NOTIFYSTABLESTATE)
            SetEvent(reinterpret_cast<HANDLE>(first));
        if (event == MF_MEDIA_ENGINE_EVENT_ERROR)
            error.store(FAILED(static_cast<HRESULT>(second)) ? static_cast<HRESULT>(second) : E_FAIL);
        return S_OK;
    }
};

struct VideoEngine {
    bool com = false;
    bool mf = false;
    ComPtr<VideoNotify> notify;
    ComPtr<IMFMediaEngine> media;
    ComPtr<IWICImagingFactory> imaging;
    ComPtr<IWICBitmap> bitmap;
    UINT width = 0, height = 0;
    std::vector<uint8_t> rgba;
    ~VideoEngine() {
        if (media) media->Shutdown();
        media.Reset(); bitmap.Reset(); imaging.Reset(); notify.Reset();
        if (mf) MFShutdown();
        if (com) CoUninitialize();
    }
    HRESULT start(const wchar_t* path) {
        HRESULT hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        if (FAILED(hr)) return hr;
        com = true;
        hr = MFStartup(MF_VERSION);
        if (FAILED(hr)) return hr;
        mf = true;
        notify.Attach(new (std::nothrow) VideoNotify);
        if (!notify) return E_OUTOFMEMORY;
        ComPtr<IMFAttributes> attributes;
        hr = MFCreateAttributes(&attributes, 3);
        if (FAILED(hr)) return hr;
        hr = attributes->SetUnknown(MF_MEDIA_ENGINE_CALLBACK, notify.Get());
        if (FAILED(hr)) return hr;
        hr = attributes->SetUINT32(MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM);
        if (FAILED(hr)) return hr;
        ComPtr<IMFMediaEngineClassFactory> factory;
        hr = CoCreateInstance(CLSID_MFMediaEngineClassFactory, nullptr, CLSCTX_INPROC_SERVER,
                              IID_PPV_ARGS(&factory));
        if (FAILED(hr)) return hr;
        // No playback HWND and no DXGI manager selects the software frame-server.
        hr = factory->CreateInstance(0, attributes.Get(), &media);
        if (FAILED(hr)) return hr;
        hr = CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                              IID_PPV_ARGS(&imaging));
        if (FAILED(hr)) return hr;
        hr = media->SetAutoPlay(FALSE);
        if (FAILED(hr)) return hr;
        hr = media->SetPreload(MF_MEDIA_ENGINE_PRELOAD_AUTOMATIC);
        if (FAILED(hr)) return hr;
        BSTR source = SysAllocString(path);
        if (!source) return E_OUTOFMEMORY;
        hr = media->SetSource(source);
        SysFreeString(source);
        if (FAILED(hr)) return hr;
        return media->Load();
    }
    HRESULT frame(bool* fresh) {
        *fresh = false;
        HRESULT callback_error = notify->error.load();
        if (FAILED(callback_error)) return callback_error;
        if (media->GetReadyState() < MF_MEDIA_ENGINE_READY_HAVE_CURRENT_DATA) return S_OK;
        LONGLONG timestamp = 0;
        HRESULT tick = media->OnVideoStreamTick(&timestamp);
        // LOADEDDATA can precede the first decoded surface. Transferring merely
        // on that event publishes a black poster; wait for an actual frame tick.
        if (tick != S_OK) return FAILED(tick) ? tick : S_OK;
        DWORD native_width = 0, native_height = 0;
        HRESULT hr = media->GetNativeVideoSize(&native_width, &native_height);
        if (FAILED(hr)) return hr;
        if (!native_width || !native_height) return S_OK;
        const double scale = std::min(1.0, 1280.0 / std::max(native_width, native_height));
        const UINT w = std::max(1U, static_cast<UINT>(native_width * scale));
        const UINT h = std::max(1U, static_cast<UINT>(native_height * scale));
        if (!bitmap || w != width || h != height) {
            bitmap.Reset();
            hr = imaging->CreateBitmap(w, h, GUID_WICPixelFormat32bppBGRA,
                                       WICBitmapCacheOnLoad, &bitmap);
            if (FAILED(hr)) return hr;
            width = w; height = h;
            rgba.resize(static_cast<size_t>(w) * h * 4);
        }
        RECT destination{0, 0, static_cast<LONG>(w), static_cast<LONG>(h)};
        MFARGB border{0, 0, 0, 255};
        hr = media->TransferVideoFrame(bitmap.Get(), nullptr, &destination, &border);
        if (FAILED(hr)) return hr;
        WICRect region{0, 0, static_cast<INT>(w), static_cast<INT>(h)};
        ComPtr<IWICBitmapLock> lock;
        hr = bitmap->Lock(&region, WICBitmapLockRead, &lock);
        if (FAILED(hr)) return hr;
        UINT stride = 0, count = 0; BYTE* pixels = nullptr;
        hr = lock->GetStride(&stride);
        if (FAILED(hr)) return hr;
        hr = lock->GetDataPointer(&count, &pixels);
        if (FAILED(hr)) return hr;
        if (stride < w * 4 || count < static_cast<uint64_t>(stride) * (h - 1) + w * 4)
            return E_UNEXPECTED;
        for (UINT y = 0; y < h; ++y) {
            const BYTE* input = pixels + static_cast<size_t>(y) * stride;
            BYTE* output = rgba.data() + static_cast<size_t>(y) * w * 4;
            for (UINT x = 0; x < w; ++x) {
                output[x * 4] = input[x * 4 + 2];
                output[x * 4 + 1] = input[x * 4 + 1];
                output[x * 4 + 2] = input[x * 4];
                output[x * 4 + 3] = 255;
            }
        }
        *fresh = true;
        return S_OK;
    }
};

struct ClaudexVideoPoll {
    const uint8_t* rgba;
    uint32_t width, height;
    double position, duration;
    int32_t playing, ended;
};

extern "C" {
__declspec(dllexport) HRESULT claudex_video_open(const wchar_t* path, VideoEngine** output) noexcept {
    if (!path || !output) return E_POINTER;
    *output = nullptr;
    try {
        std::unique_ptr<VideoEngine> engine(new (std::nothrow) VideoEngine);
        if (!engine) return E_OUTOFMEMORY;
        HRESULT hr = engine->start(path);
        if (FAILED(hr)) return hr;
        *output = engine.release(); return S_OK;
    } catch (...) { return E_OUTOFMEMORY; }
}
__declspec(dllexport) HRESULT claudex_video_poll(VideoEngine* engine, ClaudexVideoPoll* output) noexcept {
    if (!engine || !output) return E_POINTER;
    *output = {};
    try {
        bool fresh = false;
        HRESULT hr = engine->frame(&fresh);
        if (FAILED(hr)) return hr;
        if (fresh) {
            output->rgba = engine->rgba.data(); output->width = engine->width; output->height = engine->height;
        }
        double time = engine->media->GetCurrentTime();
        double duration = engine->media->GetDuration();
        output->position = std::isfinite(time) ? time : 0;
        output->duration = std::isfinite(duration) ? duration : 0;
        output->ended = engine->media->IsEnded() ? 1 : 0;
        output->playing = !engine->media->IsPaused() && !output->ended ? 1 : 0;
        return S_OK;
    } catch (...) { return E_OUTOFMEMORY; }
}
__declspec(dllexport) HRESULT claudex_video_command(VideoEngine* engine, int32_t command, double value) noexcept {
    if (!engine) return E_POINTER;
    switch (command) {
    case 1: return engine->media->Play();
    case 2: return engine->media->Pause();
    case 3:
        if (!std::isfinite(value) || value < 0) return E_INVALIDARG;
        return engine->media->SetCurrentTime(value);
    case 4:
        if (!std::isfinite(value) || value < 0 || value > 1) return E_INVALIDARG;
        return engine->media->SetVolume(value);
    default: return E_INVALIDARG;
    }
}
__declspec(dllexport) void claudex_video_close(VideoEngine* engine) noexcept { delete engine; }
}
