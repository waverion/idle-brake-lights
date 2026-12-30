/* Stand-in PengVIn host harness for Idle Brake Lights.
   cc -Ivendor/pengvin-mod/include tests/host.c -o target/host -ldl && target/host target/release/libidle_brake_lights.so */
#include <dlfcn.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "pengvin_mod.h"

static struct {
    bool driving, passenger, engine, exists, enabled, headlights_only, low_beams, high_beams;
    bool no_lights_native, no_trailer_native, no_inputs_native, no_flag_native, other_hold;
    float speed, in_throttle, in_brake;
    uint64_t veh, trailer;
} w;
static struct { bool natural, forced, shown, t_forced; uint64_t pedal; float squeeze; } lamp;
static int on_calls, release_calls, trailer_on_calls, trailer_release_calls, bad, failures;
static uint64_t last_veh;

static void say(uintptr_t c, uint8_t l, pengvin_utf8_t m) { (void)c; printf("  [log %u] %.*s\n", l, (int)m.len, m.data); }
static pengvin_config_id_t reg(uintptr_t c, pengvin_utf8_t k, pengvin_utf8_t l, pengvin_utf8_t d, bool v, pengvin_config_bool_fn f, uintptr_t u) {
    (void)c; (void)l; (void)d; (void)f; (void)u;
    if (k.len == 7 && memcmp(k.data, "enabled", 7) == 0) { w.enabled = v; return 7; }
    if (k.len == 15 && memcmp(k.data, "headlights_only", 15) == 0) { w.headlights_only = v; return 8; }
    bad++; return 0;
}
static bool get(uintptr_t c, pengvin_config_id_t id) {
    (void)c;
    if (id == 7) return w.enabled;
    if (id == 8) return w.headlights_only;
    bad++; return false;
}
static bool exists(uint64_t h) {
    if (w.no_lights_native && h == 0x322DBCF7D628E999ull) return false;
    if (w.no_trailer_native && h == 0x613CF8BE307985DCull) return false;
    if (w.no_inputs_native && h == 0x2FB102F52A8CC950ull) return false;
    if (w.no_flag_native && h == 0x4D649D5A69C1BD17ull) return false;
    return true;
}
static bool invoke(uint64_t h, const uint64_t *a, size_t n, uint64_t *r, size_t cap) {
    uint64_t out[2] = {0, 0};
    switch (h) {
    case 0x6471F11FF69D8A77ull: out[0] = 1; out[1] = 2; break;
    case 0xE5D157829F6B52FEull: if (a[0] != 1 || a[1] != 2 || n != 3) bad++; if (w.driving || w.passenger) { out[0] = w.veh; out[1] = 9; } break;
    case 0x8F49AC9944BF22DDull: if (a[0] != w.veh || a[1] != 9 || (int32_t)a[2] != -1) bad++; out[0] = w.driving ? 1 : 55; out[1] = 2; break;
    case 0x5ACC207E04945AEFull: memcpy(out, &w.speed, 4); break;
    case 0xD1F0E9882BD42914ull: out[0] = w.exists; break;
    case 0xD33613CFE552CF8Aull: out[0] = w.engine; break;
    case 0x2FB102F52A8CC950ull:
        if (n != 4 || a[1] != 9 || !a[3]) bad++;
        else if (!w.no_inputs_native) {
            float v = (a[2] == 0xEA0151DCu) ? w.in_throttle : (a[2] == 0x0E83633Cu ? w.in_brake : 0.0f);
            memcpy((void *)(uintptr_t)a[3], &v, 4);
            out[0] = 1;
        }
        break;
    case 0x613CF8BE307985DCull:
        if (n != 3 || a[1] != 9 || !a[2]) bad++;
        else if (w.trailer && !w.no_trailer_native) {
            uint64_t *t = (uint64_t *)(uintptr_t)a[2];
            t[0] = w.trailer; t[1] = 9;
            out[0] = 1;
        }
        break;
    case 0x322DBCF7D628E999ull:
        if (n != 6 || a[1] != 9 || a[2] != 0x6D5BC0DC || a[3] != 1 || a[4] != 2) bad++;
        if (a[0] >= 500) { trailer_on_calls++; lamp.t_forced = true; }
        else { on_calls++; lamp.forced = true; last_veh = a[0]; }
        break;
    case 0xE4DD7ADCA161102Bull:
        if (n != 6 || a[1] != 9 || a[2] != 0x6D5BC0DC || a[4] != 2) bad++;
        if (a[0] >= 500) { trailer_release_calls++; lamp.t_forced = false; }
        else { release_calls++; lamp.forced = false; last_veh = a[0]; }
        break;
    case 0x67AB7A0838693A63ull:
        if (n != 3) bad++;
        if (a[2] == 0x6D5BC0DC) out[0] = lamp.shown;
        else if (a[2] == 0xC6A2C4F2) out[0] = w.low_beams;
        else if (a[2] == 0xE3A0BAC9) out[0] = w.high_beams;
        else bad++;
        break;
    case 0x4D649D5A69C1BD17ull:
        if (n != 3 || a[1] != 9 || a[2] != 0x6D5BC0DC) bad++;
        if (!w.no_flag_native) out[0] = (a[0] >= 500) ? lamp.t_forced : (lamp.forced || w.other_hold);
        break;
    case 0x6A8DA5B50C5DE432ull: if (n != 2 || a[0] != 0) bad++; out[0] = lamp.pedal && a[1] == lamp.pedal && lamp.squeeze > 0.5f; break;
    case 0xACD84A9C13C36472ull: if (n != 2 || a[0] != 0) bad++; if (lamp.pedal && a[1] == lamp.pedal) memcpy(out, &lamp.squeeze, 4); break;
    default: bad++;
    }
    for (size_t i = 0; i < cap && i < 2; i++) r[i] = out[i];
    return true;
}

static pengvin_mod_callbacks_t cb;
static void step(const char *what, bool ready, int frames, int want_on, int want_release) {
    on_calls = release_calls = trailer_on_calls = trailer_release_calls = 0;
    for (int i = 0; i < frames; i++) cb.tick(cb.user, i, 0.016, ready);
    bool ok = on_calls == want_on && release_calls == want_release && !bad;
    if (!ok) failures++;
    printf("%s %s (on %d, release %d)\n", ok ? "ok  " : "FAIL", what, on_calls, release_calls);
}
static void step_t(const char *what, bool ready, int frames, int want_on, int want_rel, int want_t_on, int want_t_rel) {
    on_calls = release_calls = trailer_on_calls = trailer_release_calls = 0;
    for (int i = 0; i < frames; i++) cb.tick(cb.user, i, 0.016, ready);
    bool ok = on_calls == want_on && release_calls == want_rel
        && trailer_on_calls == want_t_on && trailer_release_calls == want_t_rel && !bad;
    if (!ok) failures++;
    printf("%s %s (on %d, rel %d, t_on %d, t_rel %d)\n",
        ok ? "ok  " : "FAIL", what, on_calls, release_calls, trailer_on_calls, trailer_release_calls);
}

#define BRAKE 0x6E1F639Bu
#define THROTTLE 0x5B9FD4E2u
static int glide(float from, float to, uint64_t pedal, bool brakes, int *dark) {
    int lit = 0; *dark = 0; lamp.pedal = pedal;
    for (int i = 0; i <= 60; i++) {
        w.speed = from + (to - from) * i / 60;
        cb.tick(cb.user, i, 0.016, true);
        lamp.natural = brakes && w.speed > 1.0f;
        lamp.shown = lamp.natural || lamp.forced;
        if (lamp.shown) lit++; else (*dark)++;
    }
    lamp.pedal = 0;
    return lit;
}
static void expect(const char *what, bool ok, int lit, int dark) {
    if (!ok || bad) failures++;
    printf("%s %s (lit %d, dark %d)\n", ok && !bad ? "ok  " : "FAIL", what, lit, dark);
}

int main(int argc, char **argv) {
    void *so = dlopen(argc > 1 ? argv[1] : "", RTLD_NOW);
    if (!so) { puts(dlerror()); return 1; }
    pengvin_mod_entry_fn entry = (pengvin_mod_entry_fn)dlsym(so, "pengvin_mod_entry");
    size_t sizes[] = { sizeof(pengvin_host_api_t), offsetof(pengvin_host_api_t, texture_layers) };
    for (int pass = 0; pass < 2; pass++) {
        static pengvin_host_api_t host;
        memset(&host, 0, sizeof host); memset(&w, 0, sizeof w); memset(&cb, 0, sizeof cb); memset(&lamp, 0, sizeof lamp); lamp.squeeze = 1;
        host.abi_version = PENGVIN_MOD_ABI_VERSION; host.size = sizes[pass]; cb.size = sizeof cb;
        host.log = say; host.config.register_bool = reg; host.config.get_bool = get;
        host.natives.exists = exists; host.natives.invoke = invoke;
        printf("-- host table of %zu bytes\n", sizes[pass]);
        if (!entry(&host, &cb)) { puts("FAIL entry refused"); return 1; }
        w.exists = true; w.veh = 100; w.engine = true;
        step("on foot", true, 5, 0, 0);
        w.driving = true; w.speed = 15; step("driving", true, 5, 0, 0);
        w.speed = 0.6f; step("still rolling to a stop", true, 5, 0, 0);
        w.speed = 0; step("stopped, engine on", true, 5, 1, 0);
        w.trailer = 500; step_t("trailer hooked while stopped", true, 5, 0, 0, 1, 0);
        w.trailer = 501; lamp.t_forced = false; step_t("trailer swapped directly", true, 5, 0, 0, 1, 1);
        w.trailer = 0; step_t("trailer unhooked while stopped", true, 5, 0, 0, 0, 1);
        w.trailer = 500; step_t("trailer re-hooked", true, 5, 0, 0, 1, 0);
        w.speed = 3; step_t("pulling away with trailer", true, 5, 0, 1, 0, 1);
        w.speed = 0; step_t("stopped again with trailer", true, 5, 1, 0, 1, 0);
        w.veh = 200; lamp.forced = false; lamp.t_forced = false; step_t("switched cars while towing", true, 5, 1, 1, 1, 1);
        if (last_veh != 200) { puts("FAIL wrong car"); failures++; }
        w.trailer = 0; step_t("detached trailer", true, 5, 0, 0, 0, 1);
        w.speed = 0.6f; step("rocking on springs", true, 5, 0, 0);
        w.speed = 3; step("pulling away", true, 5, 0, 1);
        w.speed = 0; step("stopped again", true, 5, 1, 0);
        w.engine = false; step("engine off", true, 5, 0, 1);
        w.engine = true; step("engine on", true, 5, 1, 0);
        w.enabled = false; step("setting off", true, 5, 0, 1);
        w.enabled = true; step("setting on", true, 5, 1, 0);
        w.headlights_only = true; w.low_beams = false; w.high_beams = false;
        step("headlights-only off when beams off", true, 5, 0, 1);
        w.low_beams = true; step("headlights-only on with low beams", true, 5, 1, 0);
        w.low_beams = false; w.high_beams = true; step("headlights-only on with high beams", true, 5, 0, 0);
        w.high_beams = false; step("headlights-only off when beams turn off", true, 5, 0, 1);
        w.headlights_only = false; step("headlights-only disabled resumes hold", true, 5, 1, 0);
        w.other_hold = true; lamp.forced = false; step("other mod holds: no overwrite", true, 5, 0, 0);
        w.other_hold = false; step("other mod releases: retakes hold", true, 5, 1, 0);
        w.driving = false; step("got out", true, 5, 0, 1);
        w.passenger = true; step("passenger", true, 5, 0, 0);
        w.passenger = false; w.driving = true; step("back at wheel", true, 5, 1, 0);
        step("loading", false, 5, 0, 0);
        int lit, dark;
        w.speed = 8; step("off again", true, 1, 0, 1); lamp.shown = false; cb.tick(cb.user, 0, 0.016, true);
        lit = glide(8, 0, BRAKE, true, &dark); expect("braking to a stop never goes dark", dark == 0, lit, dark);
        cb.tick(cb.user, 0, 0.016, true);
        lit = glide(0, 6, BRAKE, false, &dark); expect("fresh reverse press goes dark instantly", lit == 0, lit, dark);
        lit = glide(8, 0, BRAKE, true, &dark);
        w.in_throttle = -1.0f; w.in_brake = 0.0f;
        lit = glide(0, 0, BRAKE, false, &dark);
        w.in_throttle = 0.0f;
        expect("continuous brake shifted to negative throttle goes dark at 0 m/s", lit == 0, lit, dark);
        lit = glide(8, 2, BRAKE, true, &dark); lit = glide(2, 1.5f, 0, false, &dark);
        expect("lifting off while rolling goes dark", lit == 0, lit, dark);
        lit = glide(2, 0, BRAKE, true, &dark); expect("slow parking stop never goes dark", dark == 0, lit, dark);
        lamp.squeeze = 0.2f; lit = glide(0, 0.7f, THROTTLE, false, &dark); lamp.squeeze = 1;
        expect("creeping forward goes dark instantly", lit == 0, lit, dark);
        lit = glide(8, 0, BRAKE, true, &dark); lit = glide(0.5f, 0.6f, 0, false, &dark);
        expect("rolling slowly off pedals goes dark", lit > 0 && lit < 30, lit, dark);
        lit = glide(0, 0, 0, false, &dark); expect("standing still is lit", dark == 0, lit, dark);
        w.driving = false; w.exists = false; step("car deleted", true, 5, 0, 0);
        cb.shutdown(cb.user);

        memset(&cb, 0, sizeof cb); cb.size = sizeof cb;
        if (!entry(&host, &cb)) return 1;
        w.exists = w.driving = w.no_trailer_native = w.no_inputs_native = w.no_flag_native = true; w.speed = 0; w.trailer = 500;
        step_t("optional natives missing: car still holds", true, 5, 5, 0, 0, 0);
        cb.shutdown(cb.user);

        memset(&cb, 0, sizeof cb); cb.size = sizeof cb;
        if (!entry(&host, &cb)) return 1;
        w.exists = w.driving = w.no_lights_native = true; w.no_trailer_native = w.no_inputs_native = w.no_flag_native = false;
        step("required native missing: inactive", true, 5, 0, 0);
        cb.shutdown(cb.user);
    }
    printf("%s\n", failures ? "FAILED" : "all passed");
    return failures != 0;
}
