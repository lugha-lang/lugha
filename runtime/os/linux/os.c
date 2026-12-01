/*
 * os/linux/os.c — part of lugha_rt.c: the runtime's operating-system layer
 * for Linux, with Linux's own headers. Shared fragments reach the OS only
 * through these `os_*` functions, declared in the core; another system
 * supplies the same functions in a file of its own.
 *
 * Events come from one epoll set: a socket armed for one wake-up, and two
 * eventfds, the helpers' and the workers' wake-up, each carrying back the
 * token it was registered with. Waiting on a word is a futex.
 *
 * A fragment, not compiled on its own: joined right after the core, before
 * every other part, so the headers below come before the code needing them
 * (lockdown.c's seccomp and Landlock, dir.c's openat2).
 */

#include <linux/audit.h>
#include <linux/filter.h>
#include <linux/futex.h>
#include <linux/landlock.h>
#include <linux/openat2.h>
#include <linux/seccomp.h>
#include <sys/epoll.h>
#include <sys/eventfd.h>
#include <sys/prctl.h>
#include <sys/resource.h>
#include <sys/random.h>
#include <sys/syscall.h>

#if !defined(__x86_64__) && !defined(__aarch64__) && !defined(__arm__)
#error "green threads need a stack switch for this CPU (os/linux/ has x86_64.c, aarch64.c and arm.c)"
#endif

/* The thread pointer, read by the CPU's own instruction
 * (os/linux/<cpu>.c). */
static inline uintptr_t thread_pointer(void);

#if defined(LUGHA_RT_LIBRARY)

/* In a shared library a thread's thread-locals aren't at one place from
 * its thread pointer: a library opened later (`dlopen`, as a JVM loads
 * one) gets a block per thread, wherever it fits. So the address is asked
 * each time, through a call whose result the compiler can neither fold
 * nor keep across a task switch, which may move the task to another
 * thread. */
__attribute__((noinline)) static Worker *os_worker_here(void) {
    Worker *w = &this_worker;
    __asm__ volatile("" : "+r"(w));
    return w;
}

static inline Worker *os_worker(void) {
    return os_worker_here();
}

#else

/* Where `this_worker` lies from the thread pointer: the same in every
 * thread (the executable's own thread-local block, at a fixed place in
 * each thread's under ELF), set before `main`. */
static intptr_t worker_offset;

__attribute__((constructor)) static void worker_offset_init(void) {
    worker_offset = (intptr_t)((uintptr_t)&this_worker - thread_pointer());
}

/* The running thread's worker: one access relative to the thread
 * pointer, read fresh. */
static inline Worker *os_worker(void) {
    return (Worker *)(thread_pointer() + (uintptr_t)worker_offset);
}

#endif

/* The clock deadlines and sleeps are measured on: one that stops while
 * the machine is suspended. */
#define OS_MONOTONIC CLOCK_MONOTONIC

/* The event set, made at the first socket wait, job or wake-up. */
static int os_poll_fd = -1;

static void os_poll_open(void) {
    if (os_poll_fd < 0) {
        os_poll_fd = epoll_create1(EPOLL_CLOEXEC);
        if (os_poll_fd < 0) {
            die("panic: epoll_create1 failed\n");
        }
    }
}

/* A socket's events carry its descriptor with this bit, so none is taken
 * for a signal's token. */
#define OS_FD_EVENT (UINT64_C(1) << 63)

/* `fd` reported once, as itself, when ready for `want` (OS_READ,
 * OS_WRITE); armed again for each wait, for every direction waited on. */
static void os_poll_arm(int fd, uint32_t want) {
    uint32_t events = EPOLLONESHOT | ((want & OS_READ) != 0 ? EPOLLIN : 0) |
                      ((want & OS_WRITE) != 0 ? EPOLLOUT : 0);
    struct epoll_event ev = {.events = events, .data = {.u64 = OS_FD_EVENT | (uint32_t)fd}};
    if (epoll_ctl(os_poll_fd, EPOLL_CTL_MOD, fd, &ev) != 0 &&
        epoll_ctl(os_poll_fd, EPOLL_CTL_ADD, fd, &ev) != 0 && errno != EBADF) {
        die("panic: epoll_ctl failed\n");
    }
}

/* `fd` reported no more, until armed again. */
static void os_poll_disarm(int fd) {
    struct epoll_event off = {.events = 0, .data = {.u64 = OS_FD_EVENT | (uint32_t)fd}};
    // Failing means it was never armed, or is closed: nothing to stop.
    (void)epoll_ctl(os_poll_fd, EPOLL_CTL_MOD, fd, &off);
}

/* Waits up to `timeout_ms` (< 0 for ever, 0 not at all) for events; up to
 * `max` of them into `out`. Their count, 0 when none. An error or hang-up
 * makes a socket ready both ways: whichever waits then finds out. */
static int os_poll_wait(OsEvent *out, int max, int timeout_ms) {
    struct epoll_event events[64];
    int n = epoll_wait(os_poll_fd, events, max < 64 ? max : 64, timeout_ms);
    for (int i = 0; i < n; i++) {
        uint64_t data = events[i].data.u64;
        uint32_t got = events[i].events;
        bool socket = (data & OS_FD_EVENT) != 0;
        out[i].token = socket ? 0 : data;
        out[i].fd = socket ? (int)(uint32_t)data : -1;
        out[i].ready = !socket ? 0
                               : ((got & (EPOLLIN | EPOLLERR | EPOLLHUP)) != 0 ? OS_READ : 0) |
                                     ((got & (EPOLLOUT | EPOLLERR | EPOLLHUP)) != 0 ? OS_WRITE : 0);
    }
    return n < 0 ? 0 : n;
}

/* A signal another thread raises to wake the poll, reported with `token`;
 * -1 if it can't be made. */
static OsSignal os_signal_new(uint64_t token) {
    os_poll_open();
    int fd = eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK);
    struct epoll_event ev = {.events = EPOLLIN, .data = {.u64 = token}};
    if (fd < 0 || epoll_ctl(os_poll_fd, EPOLL_CTL_ADD, fd, &ev) != 0) {
        return -1;
    }
    return fd;
}

/* Raises `s`; safe in a signal handler. Raised already is as good. */
static void os_signal_raise(OsSignal s) {
    uint64_t one = 1;
    while (write((int)s, &one, sizeof one) < 0 && errno == EINTR) {
    }
}

/* `s` was reported: lowered, so the next raise is reported too. */
static void os_signal_take(OsSignal s) {
    uint64_t count;
    // Nothing to read is fine: one read takes every raise since the last.
    while (read((int)s, &count, sizeof count) < 0 && errno == EINTR) {
    }
}

/* Waits while `*word` is `expected`, or until woken (spuriously too). */
static void os_wait_on(uint32_t *word, uint32_t expected) {
    syscall(SYS_futex, word, FUTEX_WAIT_PRIVATE, expected, NULL, NULL, 0);
}

/* Wakes up to `n` threads waiting on `word`. */
static void os_wake_on(uint32_t *word, int n) {
    syscall(SYS_futex, word, FUTEX_WAKE_PRIVATE, n, NULL, NULL, 0);
}

/* The number of CPUs this process may run on. */
static int os_cpus(void) {
    cpu_set_t set;
    if (sched_getaffinity(0, sizeof set, &set) == 0) {
        int n = CPU_COUNT(&set);
        return n > 0 ? n : 1;
    }
    long n = sysconf(_SC_NPROCESSORS_ONLN);
    return n > 0 ? (int)n : 1;
}

/* A TLS client trusts OpenSSL's roots, which are where Linux keeps them. */
#define OS_TLS_TRUST 0

/* 64 random bits from the kernel into `out`: getrandom(2), else
 * /dev/urandom; false if it has none to give. */
static bool os_random64(uint64_t *out) {
    ssize_t got;
    do {
        got = getrandom(out, sizeof *out, 0);
    } while (got < 0 && errno == EINTR);
    return got == (ssize_t)sizeof *out || posix_urandom64(out);
}

/* The main thread's stack: its lowest address and size, as far as it may
 * grow: the `[stack]` mapping's top less the stack limit (glibc's own
 * answer, read the same way); false if the system won't say. musl's
 * `pthread_getattr_np` instead probes down a page at a time, which under
 * qemu, where the whole 32-bit space below looks mapped, takes seconds. */
static bool os_thread_stack(void **base, size_t *size) {
    FILE *maps = fopen("/proc/self/maps", "re");
    if (maps == NULL) {
        return false;
    }
    char line[512];
    uintptr_t low = 0, high = 0;
    bool found = false;
    while (!found && fgets(line, sizeof line, maps) != NULL) {
        found = strstr(line, "[stack]") != NULL &&
                sscanf(line, "%" SCNxPTR "-%" SCNxPTR, &low, &high) == 2;
    }
    fclose(maps);
    struct rlimit limit;
    if (!found || getrlimit(RLIMIT_STACK, &limit) != 0) {
        return false;
    }
    // Unlimited, or more than the space below: as far as it reaches now.
    uintptr_t most = limit.rlim_cur == RLIM_INFINITY || limit.rlim_cur > high ? high - low
                                                                               : (uintptr_t)limit.rlim_cur;
    *base = (void *)(high - most);
    *size = most;
    return true;
}

/* Sockets' Linux details for os/posix/sockets.c: flags set atomically as
 * the socket is made, so no program started meanwhile inherits it. */
#define OS_SEND_FLAGS MSG_NOSIGNAL

static int os_sock_raw(int family, int type, int protocol) {
    return socket(family, type | SOCK_NONBLOCK | SOCK_CLOEXEC, protocol);
}

static int os_accept_raw(int s) {
    return accept4(s, NULL, NULL, SOCK_NONBLOCK | SOCK_CLOEXEC);
}

/* Linux hands a socket bound to a wildcard address every group any socket
 * on the machine joined; off, it hears only the groups it joined itself,
 * so `leave` means what it says. IPv6's switch is newer (Linux 4.20), so
 * its absence isn't an error. */
static bool os_udp_own_groups(int s, int family) {
    int zero = 0;
    if (family == AF_INET) {
        return setsockopt(s, IPPROTO_IP, IP_MULTICAST_ALL, &zero, sizeof zero) == 0;
    }
#ifdef IPV6_MULTICAST_ALL
    if (family == AF_INET6) {
        (void)setsockopt(s, IPPROTO_IPV6, IPV6_MULTICAST_ALL, &zero, sizeof zero);
    }
#endif
    return true;
}

/* SIGPIPE goes to the writing thread here, which a helper blocks. */
static void os_no_sigpipe(int fd) {
    (void)fd;
}

#if defined(__ANDROID__)
#include <paths.h>
#endif

/* Nothing to set up on Linux. */
static void os_start(void) {
}

/* A pipe, close-on-exec as it is made. */
static int os_pipe(int fds[2]) {
    return pipe2(fds, O_CLOEXEC);
}

/* Linux needs nothing more: every descriptor of ours is close-on-exec. */
static short os_spawn_prepare(posix_spawn_file_actions_t *actions, bool share) {
    (void)actions;
    (void)share;
    return 0;
}

/* On Android, bionic's `posix_spawnp` reports no failure to start: the
 * child exits 127 instead. So the program is looked for first, as
 * `posix_spawnp` looks: a name with `/` is a path, else each folder on
 * `PATH` in turn (bionic's own list when it is unset). Elsewhere
 * `posix_spawnp` says why itself. */
static int os_spawn_check(const char *cmd) {
#if defined(__ANDROID__)
    if (strchr(cmd, '/') != NULL) {
        return access(cmd, X_OK) == 0 ? 0 : errno;
    }
    const char *path = getenv("PATH");
    if (path == NULL) {
        path = _PATH_DEFPATH;
    }
    int why = ENOENT;
    for (const char *at = path;;) {
        const char *end = strchr(at, ':');
        int n = end != NULL ? (int)(end - at) : (int)strlen(at);
        char full[PATH_MAX];
        // An empty entry is the current folder, as for `posix_spawnp`.
        int len = n == 0 ? snprintf(full, sizeof full, "%s", cmd)
                         : snprintf(full, sizeof full, "%.*s/%s", n, at, cmd);
        struct stat st;
        if (len > 0 && (size_t)len < sizeof full) {
            if (access(full, X_OK) == 0 && stat(full, &st) == 0 && S_ISREG(st.st_mode)) {
                return 0;
            }
            if (errno == EACCES) {
                why = EACCES;
            }
        }
        if (end == NULL) {
            return why;
        }
        at = end + 1;
    }
#else
    (void)cmd;
    return 0;
#endif
}

/* Linux's socket addresses carry no length. */
static void os_sockaddr_len(struct sockaddr *at, socklen_t len) {
    (void)at;
    (void)len;
}
