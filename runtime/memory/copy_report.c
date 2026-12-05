/* The copy report: with `LUGHA_COPY_REPORT=1`, the copies made because a
 * write found its array or interface value's box shared are counted by
 * the source place of the write, and listed at exit, most items first.
 * Codegen calls `lugha_rt_copy_note` only on the branch that copies, so a
 * program run without the variable pays one predicted branch per copy and
 * nothing per write.
 *
 * A fragment, not compiled on its own: joined before rc.c, whose start
 * calls `copy_report_start`.
 */

/* The places listed before the rest are summed into one line. */
#define COPY_REPORT_SHOWN 20

typedef struct {
    const char *file;
    int64_t line, col, count, items;
} CopySite;

static bool copy_reporting;
static CopySite *copy_sites;
static int64_t copy_sites_len, copy_sites_cap;
static pthread_mutex_t copy_sites_lock = PTHREAD_MUTEX_INITIALIZER;

/* Most items first; equal ones by count, then by place, so the order is
 * the same on every run. */
static int copy_site_order(const void *a, const void *b) {
    const CopySite *x = a, *y = b;
    if (x->items != y->items) {
        return x->items < y->items ? 1 : -1;
    }
    if (x->count != y->count) {
        return x->count < y->count ? 1 : -1;
    }
    int files = strcmp(x->file, y->file);
    if (files != 0) {
        return files;
    }
    if (x->line != y->line) {
        return x->line < y->line ? -1 : 1;
    }
    return x->col < y->col ? -1 : (x->col > y->col ? 1 : 0);
}

static void copy_report(void) {
    /* After the program's own output, which `exit` flushes only after
     * these handlers run. */
    fflush(stdout);
    pthread_mutex_lock(&copy_sites_lock);
    int64_t count = 0, items = 0;
    for (int64_t i = 0; i < copy_sites_len; i++) {
        count += copy_sites[i].count;
        items += copy_sites[i].items;
    }
    qsort(copy_sites, (size_t)copy_sites_len, sizeof(CopySite), copy_site_order);
    fprintf(stderr, "lugha: copies made by writes to shared values: %lld, %lld items\n",
            (long long)count, (long long)items);
    for (int64_t i = 0; i < copy_sites_len && i < COPY_REPORT_SHOWN; i++) {
        const CopySite *s = &copy_sites[i];
        fprintf(stderr, "  %lld \xC3\x97 %lld items  %s:%lld:%lld\n", (long long)s->count,
                (long long)s->items, s->file, (long long)s->line, (long long)s->col);
    }
    if (copy_sites_len > COPY_REPORT_SHOWN) {
        fprintf(stderr, "  \xE2\x80\xA6 and %lld more places\n",
                (long long)(copy_sites_len - COPY_REPORT_SHOWN));
    }
    pthread_mutex_unlock(&copy_sites_lock);
}

static void copy_report_start(void) {
    const char *report = getenv("LUGHA_COPY_REPORT");
    if (report != NULL && strcmp(report, "1") == 0) {
        copy_reporting = true;
        atexit(copy_report);
    }
}

/* A write at `file:line:col` copied `items` items, because what it wrote
 * had other holders. */
void lugha_rt_copy_note(const char *file, int64_t line, int64_t col, int64_t items) {
    if (!copy_reporting) {
        return;
    }
    pthread_mutex_lock(&copy_sites_lock);
    /* Few places copy, and each copy already costs a clone: a scan is enough. */
    for (int64_t i = 0; i < copy_sites_len; i++) {
        CopySite *s = &copy_sites[i];
        if (s->line == line && s->col == col && strcmp(s->file, file) == 0) {
            s->count++;
            s->items += items;
            pthread_mutex_unlock(&copy_sites_lock);
            return;
        }
    }
    if (copy_sites_len == copy_sites_cap) {
        int64_t cap = copy_sites_cap == 0 ? 16 : copy_sites_cap * 2;
        CopySite *grown = realloc(copy_sites, (size_t)cap * sizeof(CopySite));
        if (grown == NULL) {
            /* The report is an aid: without room, this place goes uncounted. */
            pthread_mutex_unlock(&copy_sites_lock);
            return;
        }
        copy_sites = grown;
        copy_sites_cap = cap;
    }
    copy_sites[copy_sites_len++] = (CopySite){file, line, col, 1, items};
    pthread_mutex_unlock(&copy_sites_lock);
}
