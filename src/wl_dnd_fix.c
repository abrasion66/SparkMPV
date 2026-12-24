#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

struct wl_proxy;
struct wl_interface {
    const char *name;
    int version;
    int method_count;
    const void *methods;
    int event_count;
    const void *events;
};
union wl_argument {
    int32_t i;
    uint32_t u;
    int32_t f;
    const char *s;
    void *o;
    uint32_t n;
    void *a;
    int32_t h;
};

extern const char *wl_proxy_get_class(struct wl_proxy *proxy);

struct wl_proxy *wl_proxy_marshal_array_flags(
    struct wl_proxy *proxy,
    uint32_t opcode,
    const struct wl_interface *interface,
    uint32_t version,
    uint32_t flags,
    union wl_argument *args
) {
    static struct wl_proxy *(*real_fn)(
        struct wl_proxy *, uint32_t, const struct wl_interface *, uint32_t, uint32_t, union wl_argument *
    ) = NULL;
    if (!real_fn) {
        real_fn = dlsym(RTLD_NEXT, "wl_proxy_marshal_array_flags");
    }
    if (proxy && opcode == 0) {
        const char *cls = wl_proxy_get_class(proxy);
        if (cls && strcmp(cls, "wl_data_offer") == 0 && args && args[1].s == NULL) {
            /* Bloque sctk/winit quand il envoie wl_data_offer::accept(serial, NULL) */
            return NULL;
        }
    }
    return real_fn(proxy, opcode, interface, version, flags, args);
}
