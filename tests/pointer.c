/* A virtual mouse for the test desktop. Reads commands from the input:
 *   set X Y W H    go to X,Y in a screen of W by H
 *   press | release | click | scroll N | wait MS
 */
#include <stdio.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>
#include "virtual-pointer.h"

static struct wl_seat *seat;
static struct zwlr_virtual_pointer_manager_v1 *manager;

static void found(void *d, struct wl_registry *r, uint32_t name, const char *what, uint32_t version) {
    if (!strcmp(what, "wl_seat")) seat = wl_registry_bind(r, name, &wl_seat_interface, 1);
    if (!strcmp(what, "zwlr_virtual_pointer_manager_v1"))
        manager = wl_registry_bind(r, name, &zwlr_virtual_pointer_manager_v1_interface, 1);
}
static void gone(void *d, struct wl_registry *r, uint32_t name) {}
static const struct wl_registry_listener listener = {found, gone};

static uint32_t ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1000 + t.tv_nsec / 1000000;
}

int main(void) {
    struct wl_display *display = wl_display_connect(NULL);
    if (!display) return 1;
    struct wl_registry *registry = wl_display_get_registry(display);
    wl_registry_add_listener(registry, &listener, NULL);
    wl_display_roundtrip(display);
    if (!manager) return 2;
    struct zwlr_virtual_pointer_v1 *mouse = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(manager, seat);
    wl_display_roundtrip(display);
    char line[128];
    while (fgets(line, sizeof line, stdin)) {
        unsigned x, y, w, h;
        int n;
        if (sscanf(line, "set %u %u %u %u", &x, &y, &w, &h) == 4)
            zwlr_virtual_pointer_v1_motion_absolute(mouse, ms(), x, y, w, h);
        else if (!strncmp(line, "press", 5) || !strncmp(line, "release", 7))
            zwlr_virtual_pointer_v1_button(mouse, ms(), 0x110, line[0] == 'p');
        else if (!strncmp(line, "click", 5)) {
            zwlr_virtual_pointer_v1_button(mouse, ms(), 0x110, 1);
            zwlr_virtual_pointer_v1_frame(mouse);
            wl_display_roundtrip(display);
            usleep(40000);
            zwlr_virtual_pointer_v1_button(mouse, ms(), 0x110, 0);
        } else if (sscanf(line, "scroll %d", &n) == 1) {
            zwlr_virtual_pointer_v1_axis_source(mouse, 0);
            zwlr_virtual_pointer_v1_axis_discrete(mouse, ms(), 0, wl_fixed_from_int(n * 15), n);
        } else if (sscanf(line, "wait %d", &n) == 1) {
            usleep(n * 1000);
            continue;
        }
        zwlr_virtual_pointer_v1_frame(mouse);
        wl_display_roundtrip(display);
        usleep(8000);
    }
    return 0;
}
