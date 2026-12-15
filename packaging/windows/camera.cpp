#include <algorithm>
#include <atomic>
#include <chrono>
#include <dshow.h>
#include <ks.h>
#include <ksmedia.h>
#include <new>
#include <windows.h>

static const GUID cameraId = {
    0xdae6571c, 0x2526, 0x46bd, {0xab, 0x67, 0x6a, 0xa1, 0xe0, 0x3e, 0x5d, 0x48}};
static LONG objects;
struct Counted {
  LONG refs = 1;
  Counted() { InterlockedIncrement(&objects); }
  ~Counted() { InterlockedDecrement(&objects); }
};
#define REFCOUNT                                                                                   \
  ULONG STDMETHODCALLTYPE AddRef() override { return InterlockedIncrement(&refs); }                \
  ULONG STDMETHODCALLTYPE Release() override {                                                     \
    auto n = InterlockedDecrement(&refs);                                                          \
    if (!n)                                                                                        \
      delete this;                                                                                 \
    return n;                                                                                      \
  }
#define HR HRESULT STDMETHODCALLTYPE

struct Format {
  LONG w = 1920, h = 1080;
  REFERENCE_TIME period = 333333;
  LONG bytes() const { return w * h * 3 / 2; }
  HRESULT describe(AM_MEDIA_TYPE *m) const {
    if (!m)
      return E_POINTER;
    *m = {};
    auto v = (VIDEOINFOHEADER *)CoTaskMemAlloc(sizeof(VIDEOINFOHEADER));
    if (!v)
      return E_OUTOFMEMORY;
    *v = {};
    v->AvgTimePerFrame = period;
    auto &b = v->bmiHeader;
    b.biSize = sizeof(b);
    b.biWidth = w;
    b.biHeight = h;
    b.biPlanes = 1;
    b.biBitCount = 12;
    b.biCompression = MAKEFOURCC('N', 'V', '1', '2');
    b.biSizeImage = bytes();
    m->majortype = MEDIATYPE_Video;
    m->subtype = MEDIASUBTYPE_NV12;
    m->bFixedSizeSamples = TRUE;
    m->lSampleSize = bytes();
    m->formattype = FORMAT_VideoInfo;
    m->cbFormat = sizeof(*v);
    m->pbFormat = (BYTE *)v;
    return S_OK;
  }
};

struct Reader {
  HANDLE mapping = nullptr;
  const DWORD *data = nullptr;
  DWORD previous = 0;
  ULONGLONG updated = 0;
  ~Reader() { close(); }
  void close() {
    if (data)
      UnmapViewOfFile(data);
    if (mapping)
      CloseHandle(mapping);
    data = nullptr;
    mapping = nullptr;
  }
  bool open(Format &f) {
    if (!data) {
      mapping = OpenFileMappingW(FILE_MAP_READ, FALSE, L"Local\\Lenvix.Video.v1");
      if (!mapping)
        return false;
      data = (const DWORD *)MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
      if (!data) {
        close();
        return false;
      }
      previous = 0;
      updated = GetTickCount64();
    }
    auto state = __atomic_load_n(data + 2, __ATOMIC_ACQUIRE);
    Format candidate{(LONG)data[7], (LONG)data[8], data[10]};
    if (state != 2 || data[6] != 0x3158564c || candidate.w <= 0 || candidate.h <= 0 ||
        candidate.w > 8192 || candidate.h > 8192 || ((candidate.w | candidate.h) & 1) ||
        candidate.period < 10000 || candidate.period > 10000000) {
      close();
      return false;
    }
    f = candidate;
    return true;
  }
  void read(BYTE *dst, const Format &out) {
    Format f;
    if (open(f) && f.w == out.w && f.h == out.h) {
      auto seq = __atomic_load_n(data + 1, __ATOMIC_ACQUIRE);
      if (previous != seq) {
        previous = seq;
        updated = GetTickCount64();
      }
      size_t offset = size_t(data[3 + seq % 3]) + 32;
      MEMORY_BASIC_INFORMATION region{};
      if (GetTickCount64() - updated >= 2000) {
        memset(dst, 16, out.w * out.h);
        memset(dst + out.w * out.h, 128, out.w * out.h / 2);
        return;
      }
      if (VirtualQuery(data, &region, sizeof(region)) &&
          offset + out.bytes() <= region.RegionSize) {
        memcpy(dst, (const BYTE *)data + offset, out.bytes());
        return;
      }
    }
    close();
    memset(dst, 16, out.w * out.h);
    memset(dst + out.w * out.h, 128, out.w * out.h / 2);
  }
};

template <class Interface, class Item> class Single final : public Interface, public Counted {
  IPin *pin;
  bool used;

public:
  Single(IPin *p, bool consumed = false) : pin(p), used(consumed) { pin->AddRef(); }
  ~Single() { pin->Release(); }
  REFCOUNT
  HR QueryInterface(REFIID id, void **p) override {
    if (!p)
      return E_POINTER;
    *p = nullptr;
    if (id != IID_IUnknown && id != __uuidof(Interface))
      return E_NOINTERFACE;
    *p = static_cast<Interface *>(this);
    AddRef();
    return S_OK;
  }
  HR Next(ULONG n, Item **out, ULONG *got) override {
    if (got)
      *got = 0;
    if (!n)
      return S_OK;
    if (!out || (!got && n != 1))
      return E_POINTER;
    if (used)
      return S_FALSE;
    if constexpr (std::is_same_v<Item, IPin>) {
      *out = pin;
      pin->AddRef();
    } else {
      IAMStreamConfig *cfg = nullptr;
      HRESULT hr = pin->QueryInterface(IID_IAMStreamConfig, (void **)&cfg);
      if (FAILED(hr))
        return hr;
      hr = cfg->GetFormat(out);
      cfg->Release();
      if (FAILED(hr))
        return hr;
    }
    used = true;
    if (got)
      *got = 1;
    return n == 1 ? S_OK : S_FALSE;
  }
  HR Skip(ULONG n) override {
    if (!n)
      return S_OK;
    bool ok = !used && n == 1;
    used = true;
    return ok ? S_OK : S_FALSE;
  }
  HR Reset() override {
    used = false;
    return S_OK;
  }
  HR Clone(Interface **out) override {
    if (!out)
      return E_POINTER;
    *out = new (std::nothrow) Single(pin, used);
    return *out ? S_OK : E_OUTOFMEMORY;
  }
};

class Camera final : public IBaseFilter,
                     public IPin,
                     public IAMStreamConfig,
                     public IKsPropertySet,
                     public Counted {
  IFilterGraph *graph = nullptr;
  IReferenceClock *clock = nullptr;
  WCHAR name[128] = L"Lenvix";
  std::atomic<FILTER_STATE> state{State_Stopped};
  IPin *peer = nullptr;
  IMemInputPin *input = nullptr;
  IMemAllocator *allocator = nullptr;
  HANDLE stop = CreateEventW(nullptr, TRUE, FALSE, nullptr), worker = nullptr;
  Format fmt;
  static DWORD WINAPI stream(void *ctx) {
    auto self = static_cast<Camera *>(ctx);
    Reader reader;
    REFERENCE_TIME t = 0;
    using Clock = std::chrono::steady_clock;
    using Tick = std::chrono::duration<REFERENCE_TIME, std::ratio<1, 10000000>>;
    auto next = Clock::now();
    HANDLE timer = CreateWaitableTimerExW(nullptr, nullptr, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                                         TIMER_MODIFY_STATE | SYNCHRONIZE);
    while (WaitForSingleObject(self->stop, 0) == WAIT_TIMEOUT) {
      if (self->state != State_Running) {
        reader.close();
        Sleep(5);
        next = Clock::now();
        continue;
      }
      IMediaSample *sample = nullptr;
      if (FAILED(self->allocator->GetBuffer(&sample, nullptr, nullptr, 0)))
        break;
      BYTE *dst = nullptr;
      auto end = t + self->fmt.period;
      HRESULT hr = E_FAIL;
      if (sample->GetSize() >= self->fmt.bytes() && SUCCEEDED(sample->GetPointer(&dst))) {
        reader.read(dst, self->fmt);
        sample->SetActualDataLength(self->fmt.bytes());
        sample->SetTime(&t, &end);
        sample->SetSyncPoint(TRUE);
        sample->SetDiscontinuity(t == 0);
        hr = self->input->Receive(sample);
      }
      sample->Release();
      if (FAILED(hr))
        break;
      t = end;
      next += std::chrono::duration_cast<Clock::duration>(Tick(self->fmt.period));
      auto now = Clock::now();
      auto remaining = std::chrono::duration_cast<Tick>(next - now).count();
      if (remaining > 0) {
        LARGE_INTEGER due{};
        due.QuadPart = -remaining;
        if (timer && SetWaitableTimer(timer, &due, 0, nullptr, nullptr, FALSE)) {
          HANDLE handles[] = {self->stop, timer};
          WaitForMultipleObjects(2, handles, FALSE, INFINITE);
        } else {
          WaitForSingleObject(self->stop, (DWORD)((remaining + 9999) / 10000));
        }
      } else if (-remaining >= self->fmt.period) {
        next = now;
      }
    }
    if (timer)
      CloseHandle(timer);
    return 0;
  }

public:
  Camera() {
    Reader reader;
    reader.open(fmt);
  }
  ~Camera() {
    Stop();
    Disconnect();
    SetSyncSource(nullptr);
    if (stop)
      CloseHandle(stop);
  }
  REFCOUNT
  HR QueryInterface(REFIID id, void **p) override {
    if (!p)
      return E_POINTER;
    *p = nullptr;
    if (id == IID_IUnknown || id == IID_IBaseFilter || id == IID_IMediaFilter || id == IID_IPersist)
      *p = static_cast<IBaseFilter *>(this);
    else if (id == IID_IPin)
      *p = static_cast<IPin *>(this);
    else if (id == IID_IAMStreamConfig)
      *p = static_cast<IAMStreamConfig *>(this);
    else if (id == IID_IKsPropertySet)
      *p = static_cast<IKsPropertySet *>(this);
    else
      return E_NOINTERFACE;
    AddRef();
    return S_OK;
  }
  HR GetClassID(CLSID *p) override {
    if (!p)
      return E_POINTER;
    *p = cameraId;
    return S_OK;
  }
  HR Stop() override {
    state = State_Stopped;
    if (worker) {
      SetEvent(stop);
      peer->BeginFlush();
      allocator->Decommit();
      WaitForSingleObject(worker, INFINITE);
      CloseHandle(worker);
      worker = nullptr;
      peer->EndFlush();
    }
    return S_OK;
  }
  HR Pause() override {
    state = State_Paused;
    return S_OK;
  }
  HR Run(REFERENCE_TIME) override {
    if (!worker && allocator) {
      if (!stop)
        return E_FAIL;
      HRESULT hr = allocator->Commit();
      if (FAILED(hr))
        return hr;
      ResetEvent(stop);
      worker = CreateThread(nullptr, 0, stream, this, 0, nullptr);
      if (!worker) {
        allocator->Decommit();
        return E_FAIL;
      }
    }
    state = State_Running;
    return S_OK;
  }
  HR GetState(DWORD, FILTER_STATE *s) override {
    if (!s)
      return E_POINTER;
    *s = state;
    return *s == State_Paused ? VFW_S_CANT_CUE : S_OK;
  }
  HR SetSyncSource(IReferenceClock *c) override {
    if (c)
      c->AddRef();
    if (clock)
      clock->Release();
    clock = c;
    return S_OK;
  }
  HR GetSyncSource(IReferenceClock **c) override {
    if (!c)
      return E_POINTER;
    *c = clock;
    if (clock)
      clock->AddRef();
    return S_OK;
  }
  HR EnumPins(IEnumPins **e) override {
    if (!e)
      return E_POINTER;
    *e = new (std::nothrow) Single<IEnumPins, IPin>(this);
    return *e ? S_OK : E_OUTOFMEMORY;
  }
  HR FindPin(LPCWSTR id, IPin **p) override {
    if (!id || !p)
      return E_POINTER;
    *p = nullptr;
    if (wcscmp(id, L"Capture"))
      return VFW_E_NOT_FOUND;
    *p = this;
    AddRef();
    return S_OK;
  }
  HR QueryFilterInfo(FILTER_INFO *i) override {
    if (!i)
      return E_POINTER;
    lstrcpynW(i->achName, name, 128);
    i->pGraph = graph;
    if (graph)
      graph->AddRef();
    return S_OK;
  }
  HR JoinFilterGraph(IFilterGraph *g, LPCWSTR n) override {
    graph = g;
    if (n)
      lstrcpynW(name, n, 128);
    return S_OK;
  }
  HR QueryVendorInfo(LPWSTR *) override { return E_NOTIMPL; }

  HR Connect(IPin *p, const AM_MEDIA_TYPE *m) override {
    if (!p)
      return E_POINTER;
    if (peer)
      return VFW_E_ALREADY_CONNECTED;
    if (state != State_Stopped)
      return VFW_E_NOT_STOPPED;
    if (m && m->majortype != GUID_NULL && m->majortype != MEDIATYPE_Video)
      return VFW_E_TYPE_NOT_ACCEPTED;
    if (m && m->subtype != GUID_NULL && m->subtype != MEDIASUBTYPE_NV12)
      return VFW_E_TYPE_NOT_ACCEPTED;
    if (m && m->pbFormat && QueryAccept(m) != S_OK)
      return VFW_E_TYPE_NOT_ACCEPTED;
    AM_MEDIA_TYPE type{};
    auto hr = fmt.describe(&type);
    if (FAILED(hr))
      return hr;
    hr = p->ReceiveConnection(this, &type);
    CoTaskMemFree(type.pbFormat);
    if (FAILED(hr))
      return hr;
    peer = p;
    p->AddRef();
    hr = p->QueryInterface(IID_IMemInputPin, (void **)&input);
    if (SUCCEEDED(hr)) {
      hr = input->GetAllocator(&allocator);
      if (FAILED(hr))
        hr = CoCreateInstance(CLSID_MemoryAllocator, nullptr, CLSCTX_INPROC_SERVER,
                              IID_PPV_ARGS(&allocator));
    }
    if (SUCCEEDED(hr)) {
      ALLOCATOR_PROPERTIES req{}, actual{};
      input->GetAllocatorRequirements(&req);
      req.cbBuffer = std::max<LONG>(fmt.bytes(), req.cbBuffer);
      req.cBuffers = std::max<LONG>(3, req.cBuffers);
      req.cbAlign = std::max<LONG>(1, req.cbAlign);
      hr = allocator->SetProperties(&req, &actual);
      if (SUCCEEDED(hr) && actual.cbBuffer < fmt.bytes())
        hr = E_FAIL;
      if (SUCCEEDED(hr))
        hr = input->NotifyAllocator(allocator, FALSE);
    }
    if (FAILED(hr)) {
      p->Disconnect();
      Disconnect();
    }
    return hr;
  }
  HR ReceiveConnection(IPin *, const AM_MEDIA_TYPE *) override { return VFW_E_INVALID_DIRECTION; }
  HR Disconnect() override {
    if (state != State_Stopped)
      return VFW_E_NOT_STOPPED;
    if (!peer)
      return S_FALSE;
    if (allocator)
      allocator->Release();
    allocator = nullptr;
    if (input)
      input->Release();
    input = nullptr;
    peer->Release();
    peer = nullptr;
    return S_OK;
  }
  HR ConnectedTo(IPin **p) override {
    if (!p)
      return E_POINTER;
    *p = peer;
    if (!peer)
      return VFW_E_NOT_CONNECTED;
    peer->AddRef();
    return S_OK;
  }
  HR ConnectionMediaType(AM_MEDIA_TYPE *m) override {
    return peer ? fmt.describe(m) : VFW_E_NOT_CONNECTED;
  }
  HR QueryPinInfo(PIN_INFO *i) override {
    if (!i)
      return E_POINTER;
    i->pFilter = this;
    AddRef();
    i->dir = PINDIR_OUTPUT;
    lstrcpyW(i->achName, L"Capture");
    return S_OK;
  }
  HR QueryDirection(PIN_DIRECTION *d) override {
    if (!d)
      return E_POINTER;
    *d = PINDIR_OUTPUT;
    return S_OK;
  }
  HR QueryId(LPWSTR *id) override {
    if (!id)
      return E_POINTER;
    *id = (WCHAR *)CoTaskMemAlloc(sizeof(L"Capture"));
    if (!*id)
      return E_OUTOFMEMORY;
    lstrcpyW(*id, L"Capture");
    return S_OK;
  }
  HR QueryAccept(const AM_MEDIA_TYPE *m) override {
    if (!m || m->majortype != MEDIATYPE_Video || m->subtype != MEDIASUBTYPE_NV12 ||
        m->formattype != FORMAT_VideoInfo || !m->pbFormat || m->cbFormat < sizeof(VIDEOINFOHEADER))
      return S_FALSE;
    auto v = (VIDEOINFOHEADER *)m->pbFormat;
    return v->bmiHeader.biWidth == fmt.w && v->bmiHeader.biHeight == fmt.h ? S_OK : S_FALSE;
  }
  HR EnumMediaTypes(IEnumMediaTypes **e) override {
    if (!e)
      return E_POINTER;
    *e = new (std::nothrow) Single<IEnumMediaTypes, AM_MEDIA_TYPE>(this);
    return *e ? S_OK : E_OUTOFMEMORY;
  }
  HR QueryInternalConnections(IPin **, ULONG *) override { return E_NOTIMPL; }
  HR EndOfStream() override { return E_UNEXPECTED; }
  HR BeginFlush() override { return E_UNEXPECTED; }
  HR EndFlush() override { return E_UNEXPECTED; }
  HR NewSegment(REFERENCE_TIME, REFERENCE_TIME, double) override { return E_UNEXPECTED; }
  HR SetFormat(AM_MEDIA_TYPE *m) override {
    return !m || QueryAccept(m) == S_OK ? S_OK : VFW_E_TYPE_NOT_ACCEPTED;
  }
  HR GetFormat(AM_MEDIA_TYPE **m) override {
    if (!m)
      return E_POINTER;
    *m = (AM_MEDIA_TYPE *)CoTaskMemAlloc(sizeof(AM_MEDIA_TYPE));
    if (!*m)
      return E_OUTOFMEMORY;
    auto hr = fmt.describe(*m);
    if (FAILED(hr)) {
      CoTaskMemFree(*m);
      *m = nullptr;
    }
    return hr;
  }
  HR GetNumberOfCapabilities(int *n, int *s) override {
    if (!n || !s)
      return E_POINTER;
    *n = 1;
    *s = sizeof(VIDEO_STREAM_CONFIG_CAPS);
    return S_OK;
  }
  HR GetStreamCaps(int i, AM_MEDIA_TYPE **m, BYTE *b) override {
    if (i != 0)
      return S_FALSE;
    if (!b)
      return E_POINTER;
    auto c = (VIDEO_STREAM_CONFIG_CAPS *)b;
    *c = {};
    c->guid = FORMAT_VideoInfo;
    c->InputSize = c->MinCroppingSize = c->MaxCroppingSize = c->MinOutputSize =
        c->MaxOutputSize = {fmt.w, fmt.h};
    c->MinFrameInterval = c->MaxFrameInterval = fmt.period;
    c->MinBitsPerSecond = c->MaxBitsPerSecond =
        (LONG)std::min<LONGLONG>(LONG_MAX, fmt.bytes() * 80000000LL / fmt.period);
    return GetFormat(m);
  }
  HR Set(REFGUID, DWORD, LPVOID, DWORD, LPVOID, DWORD) override { return E_NOTIMPL; }
  HR Get(REFGUID set, DWORD id, LPVOID, DWORD, LPVOID data, DWORD size, DWORD *returned) override {
    if (set != AMPROPSETID_Pin || id != AMPROPERTY_PIN_CATEGORY)
      return E_NOTIMPL;
    if (returned)
      *returned = sizeof(GUID);
    if (!data)
      return returned ? S_OK : E_POINTER;
    if (size < sizeof(GUID))
      return E_INVALIDARG;
    memcpy(data, &PIN_CATEGORY_CAPTURE, sizeof(GUID));
    return S_OK;
  }
  HR QuerySupported(REFGUID set, DWORD id, DWORD *p) override {
    if (!p)
      return E_POINTER;
    if (set != AMPROPSETID_Pin || id != AMPROPERTY_PIN_CATEGORY)
      return E_NOTIMPL;
    *p = KSPROPERTY_SUPPORT_GET;
    return S_OK;
  }
};

class Factory final : public IClassFactory, public Counted {
public:
  REFCOUNT
  HR QueryInterface(REFIID id, void **p) override {
    if (!p)
      return E_POINTER;
    *p = nullptr;
    if (id != IID_IUnknown && id != IID_IClassFactory)
      return E_NOINTERFACE;
    *p = static_cast<IClassFactory *>(this);
    AddRef();
    return S_OK;
  }
  HR CreateInstance(IUnknown *outer, REFIID id, void **p) override {
    if (outer)
      return CLASS_E_NOAGGREGATION;
    auto c = new (std::nothrow) Camera;
    if (!c)
      return E_OUTOFMEMORY;
    auto hr = c->QueryInterface(id, p);
    c->Release();
    return hr;
  }
  HR LockServer(BOOL lock) override {
    if (lock)
      InterlockedIncrement(&objects);
    else
      InterlockedDecrement(&objects);
    return S_OK;
  }
};
extern "C" __declspec(dllexport) HR DllCanUnloadNow() {
  return InterlockedCompareExchange(&objects, 0, 0) ? S_FALSE : S_OK;
}
extern "C" __declspec(dllexport) HR DllGetClassObject(REFCLSID cls, REFIID id, void **p) {
  if (cls != cameraId)
    return CLASS_E_CLASSNOTAVAILABLE;
  auto f = new (std::nothrow) Factory;
  if (!f)
    return E_OUTOFMEMORY;
  auto hr = f->QueryInterface(id, p);
  f->Release();
  return hr;
}
