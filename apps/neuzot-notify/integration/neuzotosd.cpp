#include <fcitx/addonfactory.h>
#include <fcitx/addonmanager.h>
#include <fcitx/event.h>
#include <fcitx/inputcontext.h>
#include <fcitx/instance.h>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <string>
#include <string_view>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

namespace {
constexpr std::string_view mode(std::string_view im) {
    if (im == "hangul" || im == "colemakhangul") return "korean";
    if (im == "keyboard-us" || im.starts_with("keyboard-us-")) return "english";
    return {};
}

constexpr std::string_view change(std::string_view oldIM, std::string_view newIM) {
    const auto before = mode(oldIM);
    return before.empty() || before == mode(newIM) ? std::string_view{} : mode(newIM);
}
static_assert(change("hangul", "keyboard-us") == "english");
static_assert(change("keyboard-us", "colemakhangul") == "korean");
static_assert(change("keyboard-us-dvorak", "hangul") == "korean");
static_assert(change("keyboard-us", "keyboard-us-colemak").empty());
static_assert(change("hangul", "colemakhangul").empty());
static_assert(change("", "keyboard-us").empty());
static_assert(change("hangul", "pinyin").empty());

void emitMode(std::string_view message) {
    const auto *runtime = std::getenv("XDG_RUNTIME_DIR");
    if (message.empty() || !runtime || *runtime != '/') return;
    const std::string path = std::string(runtime) + "/neuzot-notify.sock";
    sockaddr_un addr{};
    if (path.size() >= sizeof(addr.sun_path)) return;
    addr.sun_family = AF_UNIX;
    std::memcpy(addr.sun_path, path.c_str(), path.size() + 1);
    const int fd = socket(AF_UNIX, SOCK_DGRAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
    if (fd < 0) return;
    sendto(fd, message.data(), message.size(), MSG_NOSIGNAL,
           reinterpret_cast<const sockaddr *>(&addr), sizeof(addr));
    close(fd);
}

class Osd final : public fcitx::AddonInstance {
    std::unique_ptr<fcitx::HandlerTableEntry<fcitx::EventHandler>> handler;
public:
    explicit Osd(fcitx::Instance *instance) {
        handler = instance->watchEvent(fcitx::EventType::InputContextSwitchInputMethod,
            fcitx::EventWatcherPhase::Default, [instance](fcitx::Event &event) {
                auto &sw = static_cast<fcitx::InputContextSwitchInputMethodEvent &>(event);
                auto *ic = sw.inputContext();
                if (ic && ic->hasFocus()) {
                    emitMode(change(sw.oldInputMethod(), instance->inputMethod(ic)));
                }
            });
    }
};

class Factory final : public fcitx::AddonFactory {
public:
    fcitx::AddonInstance *create(fcitx::AddonManager *manager) override {
        return new Osd(manager->instance());
    }
};
} // namespace

FCITX_ADDON_FACTORY_V2(neuzotosd, Factory)
