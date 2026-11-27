/*
 * Spotify Soloist 1.4.0.23 advertises the wrong mDNS address when the host has
 * Docker/ZeroTier interfaces. It has no CLI option to choose the LAN interface.
 * This small LD_PRELOAD shim hides every interface except the LAN interface and
 * loopback from getifaddrs(), so Soloist advertises the reachable LAN address.
 *
 * Build:
 *   gcc -shared -fPIC -O2 -o ~/.local/lib/voicemusic/libfilterifaddrs.so \
 *       scripts/soloist_ifaddrs_filter.c -ldl
 *
 * This is a local workaround, not part of the application protocol.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <ifaddrs.h>
#include <stdlib.h>
#include <string.h>

static int (*real_getifaddrs)(struct ifaddrs **);

int getifaddrs(struct ifaddrs **ifap) {
    if (!real_getifaddrs) {
        real_getifaddrs = dlsym(RTLD_NEXT, "getifaddrs");
    }
    if (!real_getifaddrs) {
        return -1;
    }

    struct ifaddrs *head = NULL;
    int rc = real_getifaddrs(&head);
    if (rc != 0) {
        return rc;
    }

    const char *want = getenv("SOLOIST_LAN_IFACE");
    if (want == NULL || *want == '\0') {
        want = "enp7s0";
    }

    struct ifaddrs *keep = NULL;
    struct ifaddrs **tail = &keep;
    for (struct ifaddrs *p = head; p != NULL;) {
        struct ifaddrs *next = p->ifa_next;
        if (strcmp(p->ifa_name, want) == 0 || strcmp(p->ifa_name, "lo") == 0) {
            p->ifa_next = NULL;
            *tail = p;
            tail = &p->ifa_next;
        }
        p = next;
    }
    *ifap = keep;
    return 0;
}

void freeifaddrs(struct ifaddrs *ifa) {
    /* The filtered list is intentionally small and short-lived. */
    (void)ifa;
}
