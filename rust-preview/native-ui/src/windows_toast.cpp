// Native, unpackaged desktop Windows toast. OS activation carries an opaque
// single-use identifier only. No shell command, path or message is parsed.
#include <windows.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Data.Xml.Dom.h>
#include <winrt/Windows.UI.Notifications.h>
#include <string>
#include <cstdio>
#pragma comment(lib, "windowsapp.lib")
#pragma comment(lib, "advapi32.lib")
using namespace winrt::Windows::UI::Notifications;
static constexpr wchar_t app_id[] = L"com.riseon.cockdex";
static constexpr wchar_t group_id[] = L"claudex.chat";
static constexpr wchar_t prefix[] = L"claudex-native://notice/";

static bool token_valid(const std::wstring& value) {
    return value.size()==32 && value.find_first_not_of(L"0123456789abcdef")==std::wstring::npos;
}
static std::wstring event_name(const std::wstring& key) {
    return L"Local\\Claudex.Native.Notice." + key;
}
extern "C" int claudex_toast_click(const wchar_t* uri) noexcept {
    try {
        std::wstring url(uri);
        if (url.rfind(prefix,0)!=0) return 0;
        auto key=url.substr(wcslen(prefix));
        if (!token_valid(key)) return 0;
        auto handle=OpenEventW(EVENT_MODIFY_STATE,FALSE,event_name(key).c_str());
        if (!handle) return 0;
        BOOL ok=SetEvent(handle);
        CloseHandle(handle);
        return ok ? 1 : 0;
    } catch (...) {return 0;}
}

static void install_protocol() {
    wchar_t exe[32768]{};
    DWORD len=GetModuleFileNameW(nullptr,exe,32768);
    if (!len || len>=32768) throw winrt::hresult_invalid_argument();
    std::wstring command=L"\""+std::wstring(exe,len)+L"\" --native-notice \"%1\"";
    auto set=[](const wchar_t* path,const wchar_t* name,const wchar_t* value) {
        winrt::check_win32(RegSetKeyValueW(HKEY_CURRENT_USER,path,name,REG_SZ,value,static_cast<DWORD>((wcslen(value)+1)*sizeof(wchar_t))));
    };
    const wchar_t* root=L"Software\\Classes\\claudex-native";
    set(root,nullptr,L"URL:Claudex");
    set(root,L"URL Protocol",L"");
    set(L"Software\\Classes\\claudex-native\\shell\\open\\command",nullptr,command.c_str());
    // Left by the app when it was called Cockdex; it points to a removed file.
    RegDeleteTreeW(HKEY_CURRENT_USER,L"Software\\Classes\\cockdex-native");
}

static ToastNotification make_toast(const wchar_t* title,const wchar_t* body,const std::wstring& key) {
    using namespace winrt::Windows::Data::Xml::Dom;
    XmlDocument xml;
    xml.LoadXml(L"<toast activationType=\"protocol\"><visual><binding template=\"ToastGeneric\"><text/><text/></binding></visual><audio silent=\"true\"/></toast>");
    xml.DocumentElement().SetAttribute(L"launch",std::wstring(prefix)+key);
    auto texts=xml.GetElementsByTagName(L"text");
    texts.Item(0).AppendChild(xml.CreateTextNode(title));
    texts.Item(1).AppendChild(xml.CreateTextNode(body));
    ToastNotification t(xml);
    t.Tag(key.substr(0,16)); t.Group(group_id);
    t.ExpirationTime(winrt::box_value(winrt::clock::now()+std::chrono::minutes(30)).as<winrt::Windows::Foundation::IReference<winrt::Windows::Foundation::DateTime>>());
    return t;
}
extern "C" int claudex_toast_blocked() noexcept {
    try {
        winrt::init_apartment(winrt::apartment_type::multi_threaded);
        return ToastNotificationManager::CreateToastNotifier(app_id).Setting()!=NotificationSetting::Enabled;
    } catch (...) {return 0;}
}
extern "C" long claudex_toast_show(const wchar_t* title,const wchar_t* body,const wchar_t* token,HANDLE* handle) noexcept {
    try {
        static thread_local const bool ready=[](){
            winrt::init_apartment(winrt::apartment_type::multi_threaded);
            return true;
        }();
        (void)ready;
        std::wstring key(token);
        if(!token_valid(key)) return E_INVALIDARG;
        auto toast=make_toast(title,body,key);
        auto notifier=ToastNotificationManager::CreateToastNotifier(app_id);
        if(notifier.Setting()!=NotificationSetting::Enabled) return S_FALSE;
#ifdef CLAUDEX_TOAST_QA
        toast.SuppressPopup(true);
#else
        static thread_local const bool registered=[](){install_protocol();return true;}();
        (void)registered;
#endif
        winrt::handle signal(CreateEventW(nullptr,FALSE,FALSE,event_name(key).c_str()));
        if (!signal) return HRESULT_FROM_WIN32(GetLastError());
        notifier.Show(toast);
        *handle=signal.detach();
        return S_OK;
    } catch (...) {return winrt::to_hresult();}
}
#ifdef CLAUDEX_TOAST_QA
int wmain() {
    using namespace winrt;
    winrt::guid uid{}; CoCreateGuid(reinterpret_cast<GUID*>(&uid)); auto guid=to_hstring(uid);
    std::wstring token;
    for(auto c:guid) if(iswxdigit(c)) token+=static_cast<wchar_t>(towlower(c));
    HANDLE signal=nullptr;
    long hr=claudex_toast_show(L"Claudex",L"Kiểm tra nội bộ <ảnh> & dữ liệu",token.c_str(),&signal);
    printf("native HRESULT=0x%08lx\n",hr);
    if(hr!=S_OK) return 2;
    bool read=false;
    auto history=ToastNotificationManager::History();
    for(int i=0;i<30 && !read;++i) {
        Sleep(100);
        for(auto toast:history.GetHistory(app_id)){
            if(toast.Group()==group_id && toast.Tag()==token.substr(0,16)) {
                auto url=toast.Content().DocumentElement().GetAttribute(L"launch");
                read=url==std::wstring(prefix)+token && claudex_toast_click(url.c_str())==1;
            }
        }
    }
    history.Remove(token.substr(0,16),group_id,app_id);
    bool passed=read && WaitForSingleObject(signal,1000)==WAIT_OBJECT_0 && WaitForSingleObject(signal,0)==WAIT_TIMEOUT;
    CloseHandle(signal);
    printf("history=%d routed_once=%d expired_rejected=%d\n",read,passed,claudex_toast_click((std::wstring(prefix)+token).c_str())==0);
    return passed?0:3;
}
#endif
