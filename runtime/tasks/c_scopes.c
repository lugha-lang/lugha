/*
 * c_scopes.c — part of lugha_rt.c: scopes C opens and closes. C opens one
 * (`lugha_scope_open`), passes its handle to exported functions, which
 * start tasks and actors in it that outlive their call, and closes it
 * (`lugha_scope_close`), which cancels what still runs, waits for it, and
 * answers the first failure as text.
 *
 * - The scope has no body: no task owns it while it is open. Its policy
 *   is `POLICY_C`, all-or-nothing: the first failure cancels its other
 *   tasks, and a task started after that is cancelled before it runs.
 * - A handle is a word, `generation << 32 | (slot + 1)`, as a held value's
 *   (held.c), so a closed or made-up one panics rather than reading freed
 *   memory. 0 is never one.
 * - Each export call using the scope counts as a user (`lugha_rt_c_scope_get`)
 *   until the call ends, however it ends (exports.c lets go of its uses),
 *   so closing waits for calls still inside before freeing the record.
 * - A failure's text: a panic's is made here; an error's is made by the
 *   failing task's entry, which alone can show the error, and kept
 *   (`lugha_rt_c_scope_keep`) when that task's failure was the first.
 *
 * A fragment, not compiled on its own: joined after exports.c, whose calls
 * it runs on and whose ends let go of the scopes a call used.
 */

typedef struct {
    /* First, so a `LughaScope *` of a C scope is one of these. */
    LughaScope s;
    /* Export calls still using it, and the task closing it, waiting for
     * them; both under `s.lock`. */
    int64_t users;
    Fiber *closer;
    /* Set once closing has begun: what is started from then on is
     * cancelled before it runs. */
    bool closing;
    /* The task whose error failed it first, and that error's text. */
    LughaTask *first;
    LughaString *text;
} CScope;

typedef struct {
    CScope *scope; /* NULL when the slot is free */
    uint32_t generation;
    uint32_t next_free; /* the next free slot + 1, while free */
} CScopeSlot;

static uint32_t c_scopes_lock;
static CScopeSlot *c_scope_slots;
static uint32_t c_scopes_len;
static uint32_t c_scopes_cap;
static uint32_t c_scopes_free;

static const char C_SCOPE_GONE[] = "this scope was closed, or isn't one";

static bool c_scope_of(const LughaScope *s) {
    return s != NULL && s->policy == POLICY_C;
}

static bool c_scope_closing(const LughaScope *s) {
    return c_scope_of(s) && __atomic_load_n(&((const CScope *)s)->closing, __ATOMIC_ACQUIRE);
}

/* The slot `word` names while its scope is open, under the table's lock. */
static CScopeSlot *c_scope_find(uint64_t word) {
    uint32_t index = (uint32_t)(word & 0xffffffffu);
    uint32_t generation = (uint32_t)(word >> 32);
    if (index == 0 || index > c_scopes_len) {
        return NULL;
    }
    CScopeSlot *slot = &c_scope_slots[index - 1];
    if (slot->scope == NULL || slot->generation != generation) {
        return NULL;
    }
    return slot;
}

/* C opens a scope: a new, empty one's handle. Any thread may; nothing
 * waits, so the runtime needn't be up. */
uint64_t lugha_scope_open(void) {
    CScope *cs = calloc(1, sizeof *cs);
    if (cs == NULL) {
        die("panic: out of memory\n");
    }
    cs->s.policy = POLICY_C;
    lock_take(&c_scopes_lock);
    uint32_t index;
    if (c_scopes_free != 0) {
        index = c_scopes_free - 1;
        c_scopes_free = c_scope_slots[index].next_free;
    } else {
        if (c_scopes_len == c_scopes_cap) {
            uint32_t cap = c_scopes_cap == 0 ? 8 : c_scopes_cap * 2;
            CScopeSlot *grown =
                cap > c_scopes_cap ? realloc(c_scope_slots, (size_t)cap * sizeof *grown) : NULL;
            if (grown == NULL) {
                lock_give(&c_scopes_lock);
                die("panic: out of memory\n");
            }
            c_scope_slots = grown;
            c_scopes_cap = cap;
        }
        index = c_scopes_len++;
        c_scope_slots[index].generation = 1;
    }
    CScopeSlot *slot = &c_scope_slots[index];
    slot->scope = cs;
    slot->next_free = 0;
    uint64_t word = (uint64_t)slot->generation << 32 | (uint64_t)(index + 1);
    lock_give(&c_scopes_lock);
    return word;
}

/* The record of the open scope `word`, for the running export call, which
 * uses it until it ends; panics (in the calling task) unless `word` is an
 * open scope's. */
LughaScope *lugha_rt_c_scope_get(uint64_t word) {
    lock_take(&c_scopes_lock);
    CScopeSlot *slot = c_scope_find(word);
    if (slot == NULL) {
        lock_give(&c_scopes_lock);
        panic_with(C_SCOPE_GONE, sizeof C_SCOPE_GONE - 1);
    }
    CScope *cs = slot->scope;
    // Under the table's lock: closing takes it out of the table first, so
    // no use begins after closing has.
    lock_take(&cs->s.lock);
    cs->users++;
    lock_give(&cs->s.lock);
    lock_give(&c_scopes_lock);
    export_uses(&cs->s);
    return &cs->s;
}

/* An export call that used `s` has ended: the closer, waiting for the
 * last, is woken. */
static void c_scope_put(LughaScope *s) {
    RT_SECTION();
    CScope *cs = (CScope *)s;
    lock_take(&s->lock);
    cs->users--;
    if (cs->users == 0 && cs->closer != NULL) {
        wake(cs->closer, 0);
    }
    // Nothing of the record is touched after: the closer may free it.
    lock_give(&s->lock);
}

/* `s` failed first through `t`'s error, whose text `t`'s entry keeps. */
static void c_scope_failed_by(LughaScope *s, LughaTask *t) {
    if (c_scope_of(s)) {
        ((CScope *)s)->first = t;
    }
}

/* `lugha_rt_c_scope_keep(text)`: the running task's failure, shown, kept
 * by its C scope if that failure was the scope's first. */
void lugha_rt_c_scope_keep(LughaString *text) {
    RT_SECTION();
    CScope *cs = (CScope *)current->started_in;
    lock_take(&cs->s.lock);
    if (cs->first == current->task && cs->text == NULL) {
        // Made by the failing task, read by the closer.
        lugha_rt_rc_mark(text);
        lugha_rt_rc_retain(text);
        cs->text = text;
    }
    lock_give(&cs->s.lock);
}

/* True if the running fiber is a task of `s`, or of a scope a task of
 * `s` runs: closing `s` there would wait for itself. */
static bool runs_in(const LughaScope *s) {
    for (const Fiber *f = current; f != NULL;) {
        const LughaScope *in = f->started_in;
        if (in == NULL) {
            return false;
        }
        if (in == s) {
            return true;
        }
        f = in->owner;
    }
    return false;
}

/* `a`, `b` and `c`, as one `malloc`ed text. */
static char *joined_text(const char *a, const char *b, const char *c) {
    size_t la = strlen(a);
    size_t lb = strlen(b);
    size_t lc = strlen(c);
    char *text = malloc(la + lb + lc + 1);
    if (text == NULL) {
        die("panic: out of memory\n");
    }
    memcpy(text, a, la);
    memcpy(text + la, b, lb);
    memcpy(text + la + lb, c, lc + 1);
    return text;
}

/* The first failure of `cs`, as C's text (`malloc`ed), or NULL: as an
 * `independent` scope prints it. */
static char *c_scope_failure(CScope *cs) {
    LughaScope *s = &cs->s;
    if (s->failed == TASK_OK) {
        return NULL;
    }
    if (s->failed != TASK_PANICKED && cs->text != NULL) {
        return joined_text(cs->text->bytes, "", "");
    }
    const char *task = s->failed_task != NULL ? s->failed_task->bytes : "";
    if (s->failed == TASK_PANICKED) {
        const char *message = s->panic != NULL ? s->panic->bytes : "";
        char *head = joined_text("task `", task, "` panicked: ");
        char *text = joined_text(head, message, "");
        free(head);
        return text;
    }
    return joined_text("task `", task, "` failed");
}

typedef struct {
    uint64_t word;
    char *failure;
} CloseCall;

/* Closing, as a task: out of the table, then what runs is cancelled, the
 * calls still using it finish, and every task ends; then the record goes. */
static void c_scope_close_body(void *frame) {
    CloseCall *call = frame;
    lock_take(&c_scopes_lock);
    CScopeSlot *slot = c_scope_find(call->word);
    if (slot == NULL) {
        lock_give(&c_scopes_lock);
        panic_with(C_SCOPE_GONE, sizeof C_SCOPE_GONE - 1);
    }
    CScope *cs = slot->scope;
    uint32_t index = (uint32_t)(slot - c_scope_slots);
    slot->scope = NULL;
    // A generation of 0 is skipped, so no handle repeats a closed one's.
    slot->generation = slot->generation == UINT32_MAX ? 1 : slot->generation + 1;
    slot->next_free = c_scopes_free;
    c_scopes_free = index + 1;
    lock_give(&c_scopes_lock);
    LughaScope *s = &cs->s;
    __atomic_store_n(&cs->closing, true, __ATOMIC_RELEASE);
    // Before the section: the callback lock comes before the scopes lock.
    callbacks_stop(s);
    {
        RT_SECTION();
        // Its owner from now on: woken as its tasks end. A failure never
        // cancels it (`scope_fail`), as it has no body.
        s->owner = current;
        cancel_tasks(s, REASON_PARENT);
        lock_take(&s->lock);
        while (cs->users > 0) {
            uint32_t *locks[1] = {&s->lock};
            may_wait(locks, 1);
            cs->closer = current;
            current->cancellable = false;
            block_holding(locks, 1);
            lock_take(&s->lock);
        }
        cs->closer = NULL;
        lock_give(&s->lock);
        // A task a call started after the cancel was cancelled as it began.
        scope_wait(s, NULL, 0, 0);
    }
    call->failure = c_scope_failure(cs);
    for (LughaTask *t = s->tasks; t != NULL;) {
        LughaTask *next = t->scope_next;
        lugha_rt_rc_release(t);
        t = next;
    }
    lugha_rt_rc_release(s->error_box);
    lugha_rt_rc_release(s->panic);
    lugha_rt_rc_release(s->failed_task);
    lugha_rt_rc_release(cs->text);
    free(cs);
}

/* C closes the scope `word`: everything it runs is cancelled and waited
 * for; NULL, or its first failure as text, C's to `free`. Runs as an
 * export's call does, so a bad handle panics as one would. */
char *lugha_scope_close(uint64_t word) {
    CloseCall call = {word, NULL};
    if (current != NULL) {
        lock_take(&c_scopes_lock);
        CScopeSlot *slot = c_scope_find(word);
        bool own = slot != NULL && runs_in(&slot->scope->s);
        lock_give(&c_scopes_lock);
        if (own) {
            static const char why[] = "a scope can't be closed from one of its own tasks";
            panic_with(why, sizeof why - 1);
        }
    }
    lugha_rt_export_run(c_scope_close_body, &call);
    return call.failure;
}
