/*
 * os/wasm/os.c — part of lugha_rt.c: the operating-system layer of a
 * WebAssembly module with no host (`wasm32-unknown-unknown`), which
 * imports nothing. There is no operating system: one thread, one call at
 * a time, memory from `malloc` over `memory.grow`, and no files, sockets,
 * processes, clocks, signals or randomness.
 *
 * lughac refuses what would need them (tasks, channels, waits) before the
 * module is built, so these functions are never reached; each that would
 * need the system traps, the call ending as the host sees. Nothing here
 * calls the C library's system calls, which would be imports.
 *
 * A fragment, not compiled on its own: joined right after the core, in
 * place of another system's `os.c`, with no `os/posix/` part after it.
 */

#if !defined(__wasm32__)
#error "os/wasm/ is for 32-bit WebAssembly"
#endif

/* What the system can't do here: the call traps. */
__attribute__((noreturn)) static void os_none(void) {
    __builtin_trap();
}

/* One thread: its worker is the one there is. */
static inline Worker *os_worker(void) {
    return &this_worker;
}

/* A clock for the shared parts' deadlines, never read: nothing waits. */
#define OS_MONOTONIC CLOCK_MONOTONIC

/* No system verifier: TLS isn't built for a module. */
#define OS_TLS_TRUST 0

/* No `MSG_NOSIGNAL` and no sockets to send on. */
#define OS_SEND_FLAGS 0

/* Folders are never opened. */
#define OS_DIR_FLAGS 0

/* A task switch: never made, since a module has one task. */
void lugha_rt_task_swap(void **save, void *load) {
    (void)save;
    (void)load;
    os_none();
}

void lugha_rt_task_boot(void) {
    os_none();
}

static void *cpu_first_frame(struct Fiber *f) {
    (void)f;
    os_none();
}

void lugha_rt_on_stack(void (*fn)(void *), void *arg, char *top) {
    (void)fn;
    (void)arg;
    (void)top;
    os_none();
}

/* Events, wake-ups and waits on a word: with one thread and nothing to
 * wait for, never reached. */
static void os_poll_open(void) {
    os_none();
}

static void os_poll_arm(int fd, uint32_t want) {
    (void)fd;
    (void)want;
    os_none();
}

static void os_poll_disarm(int fd) {
    (void)fd;
    os_none();
}

static int os_poll_wait(OsEvent *out, int max, int timeout_ms) {
    (void)out;
    (void)max;
    (void)timeout_ms;
    os_none();
}

static OsSignal os_signal_new(uint64_t token) {
    (void)token;
    os_none();
}

static void os_signal_raise(OsSignal s) {
    (void)s;
    os_none();
}

static void os_signal_take(OsSignal s) {
    (void)s;
    os_none();
}

/* A wait that would never end: no other thread could change the word. */
static void os_wait_on(uint32_t *word, uint32_t expected) {
    (void)word;
    (void)expected;
    os_none();
}

/* Nobody else waits. */
static void os_wake_on(uint32_t *word, int n) {
    (void)word;
    (void)n;
}

static int os_cpus(void) {
    return 1;
}

/* No randomness: `from_os()` panics, which traps. */
static bool os_random64(uint64_t *out) {
    (void)out;
    return false;
}

static bool posix_urandom64(uint64_t *out) {
    (void)out;
    return false;
}

/* The stack is the linker's, sized for the stack check at the first call. */
static bool os_thread_stack(void **base, size_t *size) {
    (void)base;
    (void)size;
    return false;
}

/* No reservations: every block comes from `calloc`, so the module's memory
 * grows only as it is used. Task stacks are never made. */
static void *os_reserve(size_t size) {
    (void)size;
    return NULL;
}

static void os_commit(void *at, size_t size) {
    (void)at;
    (void)size;
}

static void os_stack_ready(char *stack, size_t size) {
    (void)stack;
    (void)size;
}

static void os_stack_trim(char *stack, size_t size) {
    (void)stack;
    (void)size;
}

static bool os_stack_guard(char *stack, size_t guard) {
    (void)stack;
    (void)guard;
    return false;
}

static bool os_stack_unguard(char *stack, size_t guard) {
    (void)stack;
    (void)guard;
    return false;
}

/* No signals: a fault is the engine's trap. */
static void os_faults_install(void) {
}

static void os_thread_faults(void) {
}

static void os_interrupts_install(void (*on)(void)) {
    (void)on;
}

static void os_worker_signals(void) {
}

static int os_thread_start(pthread_t *thread, const pthread_attr_t *attr, void *(*run)(void *),
                           void *arg) {
    (void)thread;
    (void)attr;
    (void)run;
    (void)arg;
    os_none();
}

/* No standard streams. */
static void os_write(FILE *f, const char *text, size_t len) {
    (void)f;
    (void)text;
    (void)len;
    os_none();
}

static int64_t os_read_line(FILE *f, char **line, size_t *cap) {
    (void)f;
    (void)line;
    (void)cap;
    os_none();
}

static void os_stream_lock(FILE *f) {
    (void)f;
}

static void os_stream_unlock(FILE *f) {
    (void)f;
}

static void os_std_streams_open(void) {
}

static int os_dup(int fd) {
    (void)fd;
    os_none();
}

/* No arguments and no environment. */
static void os_args(int32_t *argc, char ***argv) {
    (void)argc;
    (void)argv;
}

static char *os_env(const char *name) {
    (void)name;
    return NULL;
}

static bool os_local_offset(int64_t seconds, int64_t *out) {
    (void)seconds;
    (void)out;
    return false;
}

/* No sockets. */
static OsSocket os_sock_open(int family, int type, int protocol, const char **message) {
    (void)family;
    (void)type;
    (void)protocol;
    (void)message;
    os_none();
}

static int64_t os_sock_listen(OsSocket s, const struct sockaddr *at, socklen_t len, int backlog,
                              const char **message) {
    (void)s;
    (void)at;
    (void)len;
    (void)backlog;
    (void)message;
    os_none();
}

static int64_t os_sock_bind_udp(OsSocket s, const struct sockaddr *at, socklen_t len, bool shared,
                                const char **message) {
    (void)s;
    (void)at;
    (void)len;
    (void)shared;
    (void)message;
    os_none();
}

static int64_t os_sock_connect(OsSocket s, const struct sockaddr *at, socklen_t len,
                               int64_t deadline, const char **message) {
    (void)s;
    (void)at;
    (void)len;
    (void)deadline;
    (void)message;
    os_none();
}

static OsSocket os_sock_accept(OsSocket s, int64_t deadline, const char **message) {
    (void)s;
    (void)deadline;
    (void)message;
    os_none();
}

static int64_t os_sock_recv(OsSocket s, char *buf, int64_t max, int64_t deadline,
                            const char **message) {
    (void)s;
    (void)buf;
    (void)max;
    (void)deadline;
    (void)message;
    os_none();
}

static int64_t os_sock_send(OsSocket s, const char *buf, int64_t n, int64_t deadline,
                            const char **message) {
    (void)s;
    (void)buf;
    (void)n;
    (void)deadline;
    (void)message;
    os_none();
}

static int64_t os_sock_recvfrom(OsSocket s, char *buf, int64_t max, struct sockaddr_storage *from,
                                socklen_t *len, int64_t deadline, const char **message) {
    (void)s;
    (void)buf;
    (void)max;
    (void)from;
    (void)len;
    (void)deadline;
    (void)message;
    os_none();
}

static int64_t os_sock_sendto(OsSocket s, const char *buf, int64_t n, const struct sockaddr *to,
                              socklen_t len, int64_t deadline, const char **message) {
    (void)s;
    (void)buf;
    (void)n;
    (void)to;
    (void)len;
    (void)deadline;
    (void)message;
    os_none();
}

static int64_t os_sock_name(OsSocket s, bool peer, struct sockaddr_storage *at, socklen_t *len,
                            const char **message) {
    (void)s;
    (void)peer;
    (void)at;
    (void)len;
    (void)message;
    os_none();
}

static void os_sock_close(OsSocket s) {
    (void)s;
    os_none();
}

/* The shared parts' socket table, which POSIX systems keep: never used. */
static void net_fd_ready(int fd, uint32_t ready) {
    (void)fd;
    (void)ready;
    os_none();
}

static void net_fd_closed(int fd) {
    (void)fd;
    os_none();
}

static int os_sock_raw(int family, int type, int protocol) {
    (void)family;
    (void)type;
    (void)protocol;
    os_none();
}

static int os_accept_raw(int s) {
    (void)s;
    os_none();
}

static bool os_udp_own_groups(int s, int family) {
    (void)s;
    (void)family;
    os_none();
}

static const char *os_lookup_message(int code) {
    (void)code;
    return "no name lookups in a WebAssembly module";
}

static void os_scope_name(char *host, size_t cap) {
    (void)host;
    (void)cap;
}

static bool os_scope_numeric(const char *host, size_t len, char *out, size_t cap) {
    (void)host;
    (void)len;
    (void)out;
    (void)cap;
    return false;
}

static void os_no_sigpipe(int fd) {
    (void)fd;
}

static void os_sockaddr_len(struct sockaddr *at, socklen_t len) {
    (void)at;
    (void)len;
}

/* Nothing to set up. */
static void os_start(void) {
}

/* No processes. */
static int os_pipe(int fds[2]) {
    (void)fds;
    os_none();
}

static short os_spawn_prepare(posix_spawn_file_actions_t *actions, bool share) {
    (void)actions;
    (void)share;
    os_none();
}

static int os_spawn_check(const char *cmd) {
    (void)cmd;
    os_none();
}

/* No folders. */
static int os_dir_resolve(int dirfd, const char *path, int flags, mode_t mode) {
    (void)dirfd;
    (void)path;
    (void)flags;
    (void)mode;
    os_none();
}

static int os_dir_stat(int dirfd, const char *path, struct stat *st) {
    (void)dirfd;
    (void)path;
    (void)st;
    os_none();
}

static int os_dir_chmod(int dirfd, const char *path, mode_t mode) {
    (void)dirfd;
    (void)path;
    (void)mode;
    os_none();
}

static ssize_t os_dir_where(int fd, char *buf, size_t len) {
    (void)fd;
    (void)buf;
    (void)len;
    os_none();
}

static const char *os_dir_message(int code) {
    (void)code;
    return NULL;
}
