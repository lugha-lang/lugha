/* The report after a deadlock: one line per task waiting on another task,
 * a channel, a scope or an actor, `main` first, then in the order the
 * tasks started. Each names who waits (and where it was spawned), where in
 * the source it waits, and what on, so a reader can follow who waits for
 * whom by the task numbers.
 *
 * A fragment, not compiled on its own: joined after actors.c, whose
 * records, and the tasks', scopes' and channels', it reads. */

/* Who `f` is: `main`, a task or an actor, with its number and where it was
 * spawned. */
static void report_who(const Fiber *f) {
    const LughaActor *actor = f->actor;
    const LughaTask *task = f->task;
    if (actor != NULL) {
        fprintf(stderr, "  actor `%s` (task %" PRId64, actor->name, f->number);
    } else if (task != NULL && task->name != NULL) {
        fprintf(stderr, "  `%.*s` (task %" PRId64, (int)task->name->len, task->name->bytes,
                f->number);
    } else if (f == &main_fiber && test_running != NULL) {
        fprintf(stderr, "  test `%s`", test_running);
        return;
    } else if (f == &main_fiber) {
        fputs("  `main`", stderr);
        return;
    } else {
        // Unnamed: only C's threads, which never wait in a deadlock.
        fprintf(stderr, "  task %" PRId64, f->number);
        return;
    }
    if (task != NULL && task->spawn_file != NULL) {
        fprintf(stderr, ", spawned at %s:%" PRId64 ":%" PRId64, task->spawn_file,
                task->spawn_line, task->spawn_col);
    }
    fputc(')', stderr);
}

/* A task another waits for: its name and number. */
static void report_task(const LughaTask *t) {
    if (t->name != NULL) {
        fprintf(stderr, "`%.*s` ", (int)t->name->len, t->name->bytes);
    }
    // Still running, so it still has its fiber; the check costs nothing.
    if (t->fiber != NULL) {
        fprintf(stderr, "(task %" PRId64 ")", t->fiber->number);
    }
}

/* What `f` waits on, from " waits" to the end of its line. */
static void report_wait(const Fiber *f) {
    fputs(" waits", stderr);
    if (f->wait_file != NULL) {
        fprintf(stderr, " at %s:%" PRId64 ":%" PRId64, f->wait_file, f->wait_line, f->wait_col);
    }
    switch (f->wait_kind) {
    case WAIT_RECV:
    case WAIT_SEND:
    case WAIT_SELECT: {
        const LughaChan *c = f->waits_on;
        const char *how = f->wait_kind == WAIT_SEND   ? "to send on"
                          : f->wait_kind == WAIT_RECV ? "to receive on"
                                                      : "in a select, on";
        fprintf(stderr, " %s the channel made at %s:%" PRId64 ":%" PRId64 "\n", how, c->file,
                c->line, c->col);
        return;
    }
    case WAIT_JOIN:
        fputs(" for ", stderr);
        report_task(f->waits_on);
        fputs(" to finish\n", stderr);
        return;
    case WAIT_SCOPE: {
        const LughaScope *s = f->waits_on;
        int64_t left = s->running - s->wait_left;
        fprintf(stderr, " for %" PRId64 " task%s of its scope to end\n", left,
                left == 1 ? "" : "s");
        return;
    }
    case WAIT_LIMIT: {
        const LughaScope *s = f->waits_on;
        fprintf(stderr, " for room in its scope (limit %" PRId64 ")\n", s->limit);
        return;
    }
    case WAIT_ANSWER: {
        const LughaActor *a = f->waits_on;
        fprintf(stderr, " for actor `%s` (task %" PRId64 ") to answer\n", a->name, a->number);
        return;
    }
    default: {
        const LughaActor *a = f->waits_on;
        fprintf(stderr, " for room in actor `%s`'s mailbox\n", a->name);
        return;
    }
    }
}

/* After a deadlock: each waiting task, and what it waits on. */
static void report_waits(void) {
    // Every worker is parked: nothing ends meanwhile, but the list is read
    // under its lock all the same.
    lock_take(&live_lock);
    int64_t count = 0;
    for (Fiber *f = live; f != NULL; f = f->next_live) {
        count += f->wait_kind != WAIT_NONE;
    }
    Fiber **waiting = malloc((size_t)(count > 0 ? count : 1) * sizeof(Fiber *));
    if (waiting == NULL) {
        lock_give(&live_lock);
        return;
    }
    // In the order they started: insertion, as the list is short and
    // this runs once, as the program ends.
    int64_t n = 0;
    for (Fiber *f = live; f != NULL; f = f->next_live) {
        if (f->wait_kind == WAIT_NONE) {
            continue;
        }
        int64_t at = n++;
        while (at > 0 && waiting[at - 1]->number > f->number) {
            waiting[at] = waiting[at - 1];
            at--;
        }
        waiting[at] = f;
    }
    for (int64_t i = 0; i < n; i++) {
        report_who(waiting[i]);
        report_wait(waiting[i]);
    }
    free(waiting);
    lock_give(&live_lock);
}
