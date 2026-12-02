/* Values C holds between calls (`Held<T>`): a table of counted boxes, each
 * a value an exported function gave C, kept until C releases its handle.
 *
 * A handle is a word, `generation << 32 | (slot + 1)`, never a box's
 * address: C (and Kotlin, as a `Long`) may hand back any number, so every
 * use checks the slot, its generation and the value's kind first, and a
 * released, made-up or other type's handle panics instead of reading freed
 * memory. 0 is no handle (`None`).
 *
 * One lock guards the table; it is taken alone, never with another. A box
 * leaves the table retained for the caller, so a release on another thread
 * can't free it while a call reads it. The table's memory is the system
 * allocator's: it outlives any one worker.
 */

typedef struct {
    void *box;        /* the counted box, or NULL when the slot is free */
    const void *kind; /* the held type's identity, `lugha_held_kind.<T>` */
    uint32_t generation;
    uint32_t next_free; /* the next free slot + 1, while free */
} HeldSlot;

static uint32_t held_lock;
static HeldSlot *held_slots;
static uint32_t held_len;
static uint32_t held_cap;
static uint32_t held_free; /* the first free slot + 1; 0 for none */

static const char HELD_GONE[] = "this held value was released, or isn't one";

/* The slot `word` names when it is live and of `kind` (any kind for NULL),
 * under `held_lock`; NULL otherwise. */
static HeldSlot *held_find(uint64_t word, const void *kind) {
    uint32_t index = (uint32_t)(word & 0xffffffffu);
    uint32_t generation = (uint32_t)(word >> 32);
    if (index == 0 || index > held_len) {
        return NULL;
    }
    HeldSlot *slot = &held_slots[index - 1];
    if (slot->box == NULL || slot->generation != generation) {
        return NULL;
    }
    if (kind != NULL && slot->kind != kind) {
        return NULL;
    }
    return slot;
}

/* Keeps `box` (already counted for the table, and marked shared) as a
 * value of `kind`, and answers its handle. */
uint64_t lugha_rt_held_put(void *box, const void *kind) {
    lock_take(&held_lock);
    uint32_t index;
    if (held_free != 0) {
        index = held_free - 1;
        held_free = held_slots[index].next_free;
    } else {
        if (held_len == held_cap) {
            uint32_t cap = held_cap == 0 ? 16 : held_cap * 2;
            HeldSlot *grown = cap > held_cap ? realloc(held_slots, (size_t)cap * sizeof *grown) : NULL;
            if (grown == NULL) {
                lock_give(&held_lock);
                die("panic: out of memory\n");
            }
            held_slots = grown;
            held_cap = cap;
        }
        index = held_len++;
        held_slots[index].generation = 1;
    }
    HeldSlot *slot = &held_slots[index];
    slot->box = box;
    slot->kind = kind;
    slot->next_free = 0;
    uint64_t word = (uint64_t)slot->generation << 32 | (uint64_t)(index + 1);
    lock_give(&held_lock);
    return word;
}

/* The box `word` holds, retained for the caller, who reads it and lets go;
 * panics (in the calling task) unless `word` is a live `kind`. */
void *lugha_rt_held_get(uint64_t word, const void *kind) {
    lock_take(&held_lock);
    HeldSlot *slot = held_find(word, kind);
    if (slot == NULL) {
        lock_give(&held_lock);
        panic_with(HELD_GONE, sizeof HELD_GONE - 1);
    }
    void *box = slot->box;
    lugha_rt_rc_retain(box);
    lock_give(&held_lock);
    return box;
}

/* C lets go of `word`: the slot is freed for a later value, under a new
 * generation, and the table's hold on the box let go of. C calls it on its
 * own thread, outside any task, so a bad handle ends the program here. */
void lugha_held_release(uint64_t word) {
    lock_take(&held_lock);
    HeldSlot *slot = held_find(word, NULL);
    if (slot == NULL) {
        lock_give(&held_lock);
        die("panic: this held value was released, or isn't one\n");
    }
    void *box = slot->box;
    uint32_t index = (uint32_t)(slot - held_slots);
    slot->box = NULL;
    slot->kind = NULL;
    // A generation of 0 is skipped, so no handle repeats a freed one's word
    // before the count wraps.
    slot->generation = slot->generation == UINT32_MAX ? 1 : slot->generation + 1;
    slot->next_free = held_free;
    held_free = index + 1;
    lock_give(&held_lock);
    lugha_rt_rc_release(box);
}
