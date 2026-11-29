// EasyZip Win11 现代右键菜单扩展（IExplorerCommand COM DLL）
//
// Win11 22H2+ 的一级菜单只认带包身份的 IExplorerCommand COM 扩展，
// 传统注册表 verb 只能进"显示更多选项"。本 DLL 配合 Sparse MSIX 包
// 提供 4 个归档命令，路径从 DLL 同目录的 easyzip-cli.txt / easyzip-gui.txt 读取。

#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <shobjidl_core.h>
#include <shellapi.h>
#include <shlwapi.h>
#include <string>
#include <vector>

#pragma comment(lib, "shell32.lib")
#pragma comment(lib, "ole32.lib")
#pragma comment(lib, "uuid.lib")
#pragma comment(lib, "shlwapi.lib")

namespace {

// 每个动词一个 CLSID（与 AppxManifest.xml 中一致）
constexpr CLSID CLSID_Open = {0x11111111,0x2222,0x3333,{0x44,0x44,0x55,0x55,0x55,0x55,0x55,0x51}};
constexpr CLSID CLSID_ExtractDialog = {0x11111111,0x2222,0x3333,{0x44,0x44,0x55,0x55,0x55,0x55,0x55,0x52}};
constexpr CLSID CLSID_ExtractFolder = {0x11111111,0x2222,0x3333,{0x44,0x44,0x55,0x55,0x55,0x55,0x55,0x53}};
constexpr CLSID CLSID_ExtractHere = {0x11111111,0x2222,0x3333,{0x44,0x44,0x55,0x55,0x55,0x55,0x55,0x54}};
constexpr CLSID CLSID_CompressZip = {0x11111111,0x2222,0x3333,{0x44,0x44,0x55,0x55,0x55,0x55,0x55,0x55}};
constexpr CLSID CLSID_Compress7z  = {0x11111111,0x2222,0x3333,{0x44,0x44,0x55,0x55,0x55,0x55,0x55,0x56}};
constexpr CLSID CLSID_CompressHereZip = {0x11111111,0x2222,0x3333,{0x44,0x44,0x55,0x55,0x55,0x55,0x55,0x57}};
constexpr CLSID CLSID_CompressHere7z  = {0x11111111,0x2222,0x3333,{0x44,0x44,0x55,0x55,0x55,0x55,0x55,0x58}};
constexpr CLSID CLSID_AddToDialog    = {0x11111111,0x2222,0x3333,{0x44,0x44,0x55,0x55,0x55,0x55,0x55,0x59}};
constexpr CLSID CLSID_AddToQuick     = {0x11111111,0x2222,0x3333,{0x44,0x44,0x55,0x55,0x55,0x55,0x55,0x5A}};

// 命令 canonical GUID（与 CLSID 相同即可，用于 Shell 去重）
constexpr GUID GUID_Open = CLSID_Open;
constexpr GUID GUID_ExtractDialog = CLSID_ExtractDialog;
constexpr GUID GUID_ExtractFolder = CLSID_ExtractFolder;
constexpr GUID GUID_ExtractHere = CLSID_ExtractHere;
constexpr GUID GUID_CompressZip = CLSID_CompressZip;
constexpr GUID GUID_Compress7z = CLSID_Compress7z;
constexpr GUID GUID_CompressHereZip = CLSID_CompressHereZip;
constexpr GUID GUID_CompressHere7z = CLSID_CompressHere7z;
constexpr GUID GUID_AddToDialog = CLSID_AddToDialog;
constexpr GUID GUID_AddToQuick = CLSID_AddToQuick;

enum class Verb { Open, ExtractDialog, ExtractFolder, ExtractHere,
                  CompressZip, Compress7z, CompressHereZip, CompressHere7z,
                  AddToDialog, AddToQuick, Invalid };

long g_refCount = 0;
HMODULE g_hinst = nullptr;

// 从绝对路径读取一行文本（去 BOM/空白），失败返回 false。
bool ReadFirstLine(const std::wstring& path, std::wstring& out) {
    HANDLE h = CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr,
                           OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (h == INVALID_HANDLE_VALUE) return false;
    std::vector<char> buf(4096, 0);
    DWORD read = 0;
    BOOL ok = ReadFile(h, buf.data(), (DWORD)buf.size() - 2, &read, nullptr);
    CloseHandle(h);
    if (!ok || read == 0) return false;
    // 兼容 UTF-8 BOM
    size_t start = 0;
    if (read >= 3 && (unsigned char)buf[0] == 0xEF && (unsigned char)buf[1] == 0xBB && (unsigned char)buf[2] == 0xBF)
        start = 3;
    int len = MultiByteToWideChar(CP_UTF8, 0, buf.data() + start, (int)read - (int)start, nullptr, 0);
    if (len <= 0) return false;
    out.assign((size_t)len, L'\0');
    MultiByteToWideChar(CP_UTF8, 0, buf.data() + start, (int)read - (int)start, out.data(), len);
    // 去掉行尾空白
    while (!out.empty() && (out.back() == L'\r' || out.back() == L'\n' || out.back() == L' ')) out.pop_back();
    return !out.empty();
}

// 获取 DLL 所在目录
std::wstring ModuleDir() {
    wchar_t path[MAX_PATH]{};
    GetModuleFileNameW(g_hinst, path, MAX_PATH);
    std::wstring s(path);
    size_t pos = s.find_last_of(L"\\/");
    return pos == std::wstring::npos ? s : s.substr(0, pos);
}

bool GetCliPath(std::wstring& out) { return ReadFirstLine(ModuleDir() + L"\\easyzip-cli.txt", out); }
bool GetGuiPath(std::wstring& out) { return ReadFirstLine(ModuleDir() + L"\\easyzip-gui.txt", out); }

/// 常见归档扩展名：压缩这些文件没有意义，压缩类动词应隐藏
bool IsArchivePath(const std::wstring& path) {
    const wchar_t* ext = PathFindExtensionW(path.c_str());
    static const wchar_t* archives[] = {
        L".zip", L".7z", L".rar", L".tar", L".gz", L".bz2", L".xz", L".iso", L".cab", L".jar"
    };
    for (const auto* a : archives) {
        if (StrCmpIW(ext, a) == 0) return true;
    }
    return false;
}

HRESULT CopyString(const wchar_t* value, PWSTR* out) {
    if (!out) return E_POINTER;
    *out = nullptr;
    size_t bytes = (wcslen(value) + 1) * sizeof(wchar_t);
    PWSTR buf = (PWSTR)CoTaskMemAlloc(bytes);
    if (!buf) return E_OUTOFMEMORY;
    memcpy(buf, value, bytes);
    *out = buf;
    return S_OK;
}

void AppendQuoted(std::wstring& cmd, const std::wstring& value) {
    if (!cmd.empty()) cmd += L' ';
    cmd += L'"';
    for (wchar_t c : value) {
        if (c == L'"') cmd += L'\\';
        cmd += c;
    }
    cmd += L'"';
}

class EasyZipCommand final : public IExplorerCommand {
public:
    explicit EasyZipCommand(Verb verb) : refCount_(1), verb_(verb) {
        InterlockedIncrement(&g_refCount);
    }

    // ---- IUnknown ----
    IFACEMETHODIMP QueryInterface(REFIID iid, void** obj) override {
        if (!obj) return E_POINTER;
        *obj = nullptr;
        if (iid == IID_IUnknown || iid == IID_IExplorerCommand) {
            *obj = static_cast<IExplorerCommand*>(this);
            AddRef();
            return S_OK;
        }
        return E_NOINTERFACE;
    }
    IFACEMETHODIMP_(ULONG) AddRef() override { return InterlockedIncrement(&refCount_); }
    IFACEMETHODIMP_(ULONG) Release() override {
        ULONG n = InterlockedDecrement(&refCount_);
        if (n == 0) delete this;
        return n;
    }

    // ---- IExplorerCommand ----
    IFACEMETHODIMP GetTitle(IShellItemArray* items, PWSTR* title) override {
        if (verb_ == Verb::AddToQuick && items) {
            DWORD count = 0;
            if (SUCCEEDED(items->GetCount(&count)) && count > 0) {
                IShellItem* item = nullptr;
                if (SUCCEEDED(items->GetItemAt(0, &item))) {
                    PWSTR displayName = nullptr;
                    HRESULT hr = item->GetDisplayName(SIGDN_NORMALDISPLAY, &displayName);
                    item->Release();
                    if (SUCCEEDED(hr) && displayName) {
                        std::wstring name(displayName);
                        CoTaskMemFree(displayName);
                        size_t dot = name.find_last_of(L'.');
                        if (dot != std::wstring::npos && dot > 0) name = name.substr(0, dot);
                        std::wstring label = L"添加到「" + name + L".zip」";
                        return CopyString(label.c_str(), title);
                    }
                }
            }
        }
        switch (verb_) {
            case Verb::Open:           return CopyString(L"用 EasyZip 打开", title);
            case Verb::ExtractDialog:  return CopyString(L"解压文件(A)…", title);
            case Verb::ExtractFolder:  return CopyString(L"解压到「归档名」文件夹", title);
            case Verb::ExtractHere:    return CopyString(L"解压到当前文件夹(X)", title);
            case Verb::CompressZip:    return CopyString(L"使用 EasyZip 压缩为 ZIP", title);
            case Verb::Compress7z:     return CopyString(L"使用 EasyZip 压缩为 7Z", title);
            case Verb::CompressHereZip:return CopyString(L"压缩当前目录为 ZIP", title);
            case Verb::CompressHere7z: return CopyString(L"压缩当前目录为 7Z", title);
            case Verb::AddToDialog:    return CopyString(L"添加到压缩文件...", title);
            case Verb::AddToQuick:     return CopyString(L"添加到「归档.zip」", title);
            default:                   return CopyString(L"EasyZip", title);
        }
    }

    IFACEMETHODIMP GetIcon(IShellItemArray*, PWSTR* icon) override {
        std::wstring gui;
        if (GetGuiPath(gui)) {
            std::wstring spec = gui + L",0";
            return CopyString(spec.c_str(), icon);
        }
        return CopyString(L"shell32.dll,-165", icon); // 回退：通用压缩图标
    }

    IFACEMETHODIMP GetToolTip(IShellItemArray*, PWSTR* tip) override {
        return CopyString(L"EasyZip 高性能压缩/解压", tip);
    }

    IFACEMETHODIMP GetCanonicalName(GUID* name) override {
        if (!name) return E_POINTER;
        switch (verb_) {
            case Verb::Open:          *name = GUID_Open; break;
            case Verb::ExtractDialog: *name = GUID_ExtractDialog; break;
            case Verb::ExtractFolder: *name = GUID_ExtractFolder; break;
            case Verb::ExtractHere:   *name = GUID_ExtractHere; break;
            case Verb::CompressZip:   *name = GUID_CompressZip; break;
            case Verb::Compress7z:    *name = GUID_Compress7z; break;
            case Verb::CompressHereZip: *name = GUID_CompressHereZip; break;
            case Verb::CompressHere7z:  *name = GUID_CompressHere7z; break;
            case Verb::AddToDialog:     *name = GUID_AddToDialog; break;
            case Verb::AddToQuick:      *name = GUID_AddToQuick; break;
            default:                  return E_FAIL;
        }
        return S_OK;
    }

    IFACEMETHODIMP GetState(IShellItemArray* items, BOOL, EXPCMDSTATE* state) override {
        if (!state) return E_POINTER;
        DWORD count = 0;
        if (!items || FAILED(items->GetCount(&count)) || count == 0) {
            *state = ECS_DISABLED;
            return S_OK;
        }
        *state = ECS_ENABLED;
        // 压缩类动词：若选中的全是归档文件（zip/7z/rar...），完全隐藏
        const bool compressVerb =
            verb_ == Verb::CompressZip || verb_ == Verb::Compress7z ||
            verb_ == Verb::CompressHereZip || verb_ == Verb::CompressHere7z ||
            verb_ == Verb::AddToDialog || verb_ == Verb::AddToQuick;
        if (compressVerb) {
            bool allArchives = true;
            for (DWORD i = 0; i < count; ++i) {
                IShellItem* item = nullptr;
                if (FAILED(items->GetItemAt(i, &item))) { allArchives = false; break; }
                PWSTR raw = nullptr;
                HRESULT hr = item->GetDisplayName(SIGDN_FILESYSPATH, &raw);
                item->Release();
                if (FAILED(hr) || !raw) { allArchives = false; break; }
                std::wstring p(raw);
                CoTaskMemFree(raw);
                if (!IsArchivePath(p)) { allArchives = false; break; }
            }
            if (allArchives) *state = ECS_HIDDEN;
        }
        return S_OK;
    }

    IFACEMETHODIMP Invoke(IShellItemArray* items, IBindCtx*) override {
        if (!items) return E_INVALIDARG;
        std::wstring cli;
        if (!GetCliPath(cli)) return E_FAIL;

        DWORD count = 0;
        if (FAILED(items->GetCount(&count)) || count == 0) return E_FAIL;

        std::vector<std::wstring> paths;
        for (DWORD i = 0; i < count; ++i) {
            IShellItem* item = nullptr;
            if (FAILED(items->GetItemAt(i, &item))) continue;
            PWSTR rawPath = nullptr;
            HRESULT hrPath = item->GetDisplayName(SIGDN_FILESYSPATH, &rawPath);
            item->Release();
            if (SUCCEEDED(hrPath) && rawPath) {
                paths.push_back(rawPath);
                CoTaskMemFree(rawPath);
            }
        }
        if (paths.empty()) return E_FAIL;
        const std::wstring& path = paths[0];

        std::wstring cmd;
        switch (verb_) {
            case Verb::Open:
                cmd = L"\"" + cli + L"\" gui --open "; AppendQuoted(cmd, path); break;
            case Verb::ExtractDialog:
                cmd = L"\"" + cli + L"\" gui --extract "; AppendQuoted(cmd, path); break;
            case Verb::ExtractFolder:
                cmd = L"\"" + cli + L"\" cli extract "; AppendQuoted(cmd, path); break;
            case Verb::ExtractHere:
                cmd = L"\"" + cli + L"\" cli extract "; AppendQuoted(cmd, path); cmd += L" --here"; break;
            case Verb::CompressZip:
            case Verb::Compress7z: {
                cmd = L"\"" + cli + L"\" cli compress ";
                for (const auto& p : paths) AppendQuoted(cmd, p);
                cmd += (verb_ == Verb::CompressZip) ? L" --format zip" : L" --format 7z";
                break;
            }
            case Verb::CompressHereZip:
                cmd = L"\"" + cli + L"\" cli compress-here "; AppendQuoted(cmd, path); cmd += L" --format zip"; break;
            case Verb::CompressHere7z:
                cmd = L"\"" + cli + L"\" cli compress-here "; AppendQuoted(cmd, path); cmd += L" --format 7z"; break;
            case Verb::AddToDialog: {
                cmd = L"\"" + cli + L"\" gui --compress ";
                for (const auto& p : paths) AppendQuoted(cmd, p);
                break;
            }
            case Verb::AddToQuick: {
                cmd = L"\"" + cli + L"\" cli compress ";
                for (const auto& p : paths) AppendQuoted(cmd, p);
                break; // 默认 zip + 默认输出（归档名.zip）
            }
            default:
                return E_FAIL;
        }

        STARTUPINFOW si{}; si.cb = sizeof(si); si.dwFlags = STARTF_USESHOWWINDOW; si.wShowWindow = SW_HIDE;
        PROCESS_INFORMATION pi{};
        std::vector<wchar_t> mutableCmd(cmd.begin(), cmd.end());
        mutableCmd.push_back(L'\0');
        BOOL ok = CreateProcessW(nullptr, mutableCmd.data(), nullptr, nullptr, FALSE,
                                 CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi);
        if (!ok) return HRESULT_FROM_WIN32(GetLastError());
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        return S_OK;
    }

    IFACEMETHODIMP GetFlags(EXPCMDFLAGS* flags) override {
        if (!flags) return E_POINTER;
        *flags = ECF_DEFAULT;
        return S_OK;
    }

    IFACEMETHODIMP EnumSubCommands(IEnumExplorerCommand** enumCommands) override {
        if (!enumCommands) return E_POINTER;
        *enumCommands = nullptr;
        return E_NOTIMPL;
    }

private:
    ~EasyZipCommand() { InterlockedDecrement(&g_refCount); }
    volatile long refCount_;
    Verb verb_;
};

class EasyZipClassFactory final : public IClassFactory {
public:
    explicit EasyZipClassFactory(Verb verb) : refCount_(1), verb_(verb) {
        InterlockedIncrement(&g_refCount);
    }

    IFACEMETHODIMP QueryInterface(REFIID iid, void** obj) override {
        if (!obj) return E_POINTER;
        *obj = nullptr;
        if (iid == IID_IUnknown || iid == IID_IClassFactory) {
            *obj = static_cast<IClassFactory*>(this);
            AddRef();
            return S_OK;
        }
        return E_NOINTERFACE;
    }
    IFACEMETHODIMP_(ULONG) AddRef() override { return InterlockedIncrement(&refCount_); }
    IFACEMETHODIMP_(ULONG) Release() override {
        ULONG n = InterlockedDecrement(&refCount_);
        if (n == 0) delete this;
        return n;
    }
    IFACEMETHODIMP CreateInstance(IUnknown* outer, REFIID iid, void** obj) override {
        if (!obj) return E_POINTER;
        *obj = nullptr;
        if (outer) return CLASS_E_NOAGGREGATION;
        EasyZipCommand* command = new EasyZipCommand(verb_);
        HRESULT hr = command->QueryInterface(iid, obj);
        command->Release();
        return hr;
    }
    IFACEMETHODIMP LockServer(BOOL lock) override {
        if (lock) InterlockedIncrement(&g_refCount);
        else InterlockedDecrement(&g_refCount);
        return S_OK;
    }
private:
    ~EasyZipClassFactory() { InterlockedDecrement(&g_refCount); }
    volatile long refCount_;
    Verb verb_;
};

} // namespace


extern "C" {

HRESULT WINAPI DllGetClassObject(REFCLSID clsid, REFIID iid, void** obj) {
    if (!obj) return E_POINTER;
    *obj = nullptr;
    Verb verb = Verb::Invalid;
    if (clsid == CLSID_Open) verb = Verb::Open;
    else if (clsid == CLSID_ExtractDialog) verb = Verb::ExtractDialog;
    else if (clsid == CLSID_ExtractFolder) verb = Verb::ExtractFolder;
    else if (clsid == CLSID_ExtractHere) verb = Verb::ExtractHere;
    else if (clsid == CLSID_CompressZip) verb = Verb::CompressZip;
    else if (clsid == CLSID_Compress7z) verb = Verb::Compress7z;
    else if (clsid == CLSID_CompressHereZip) verb = Verb::CompressHereZip;
    else if (clsid == CLSID_CompressHere7z) verb = Verb::CompressHere7z;
    else if (clsid == CLSID_AddToDialog) verb = Verb::AddToDialog;
    else if (clsid == CLSID_AddToQuick) verb = Verb::AddToQuick;
    else return CLASS_E_CLASSNOTAVAILABLE;

    EasyZipClassFactory* factory = new EasyZipClassFactory(verb);
    HRESULT hr = factory->QueryInterface(iid, obj);
    factory->Release();
    return hr;
}

HRESULT WINAPI DllCanUnloadNow() {
    return g_refCount == 0 ? S_OK : S_FALSE;
}

BOOL WINAPI DllMain(HMODULE hinst, DWORD reason, LPVOID) {
    if (reason == DLL_PROCESS_ATTACH) {
        g_hinst = hinst;
        DisableThreadLibraryCalls(hinst);
    }
    return TRUE;
}

} // extern "C"
