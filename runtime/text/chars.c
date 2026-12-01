
/* Characters and strings: a `char` is a Unicode scalar value, written as
 * UTF-8 when printed or turned into text; strings join, slice and compare
 * by their bytes. */

/* `code` as UTF-8 into `out` (room for 4 bytes); the byte count. */
static int utf8_encode(uint32_t code, char *out) {
    if (code < 0x80) {
        out[0] = (char)code;
        return 1;
    }
    if (code < 0x800) {
        out[0] = (char)(0xC0 | (code >> 6));
        out[1] = (char)(0x80 | (code & 0x3F));
        return 2;
    }
    if (code < 0x10000) {
        out[0] = (char)(0xE0 | (code >> 12));
        out[1] = (char)(0x80 | ((code >> 6) & 0x3F));
        out[2] = (char)(0x80 | (code & 0x3F));
        return 3;
    }
    out[0] = (char)(0xF0 | (code >> 18));
    out[1] = (char)(0x80 | ((code >> 12) & 0x3F));
    out[2] = (char)(0x80 | ((code >> 6) & 0x3F));
    out[3] = (char)(0x80 | (code & 0x3F));
    return 4;
}

void lugha_rt_print_char(uint32_t code) {
    char text[4];
    os_write(stdout, text, (size_t)utf8_encode(code, text));
}

LughaString *lugha_rt_to_string_char(uint32_t code) {
    char text[4];
    return string_of(text, utf8_encode(code, text));
}

/* `'a'`, as a `char` appears inside a printed struct, enum or array:
 * quotes, with `'`, `\` and control characters escaped. */
LughaString *lugha_rt_char_quote(uint32_t code) {
    char text[16];
    int len;
    switch (code) {
    case '\'': len = snprintf(text, sizeof text, "'\\''"); break;
    case '\\': len = snprintf(text, sizeof text, "'\\\\'"); break;
    case '\n': len = snprintf(text, sizeof text, "'\\n'"); break;
    case '\t': len = snprintf(text, sizeof text, "'\\t'"); break;
    case '\r': len = snprintf(text, sizeof text, "'\\r'"); break;
    case 0: len = snprintf(text, sizeof text, "'\\0'"); break;
    default:
        if (code < 0x20) {
            len = snprintf(text, sizeof text, "'\\u{%02x}'", code);
        } else {
            text[0] = '\'';
            len = 1 + utf8_encode(code, text + 1);
            text[len++] = '\'';
        }
    }
    return string_of(text, len);
}

/* `a + b` for strings: a new string holding both. */
LughaString *lugha_rt_str_concat(const LughaString *a, const LughaString *b) {
    int64_t len = a->len + b->len;
    LughaString *s = lugha_rt_alloc((int64_t)sizeof(LughaString) + len + 1);
    s->len = len;
    memcpy(s->bytes, a->bytes, (size_t)a->len);
    memcpy(s->bytes + a->len, b->bytes, (size_t)b->len);
    s->bytes[len] = '\0';
    return s;
}

/* `s.slice(from, to)`: a new string of the bytes `from..to`. Panics at
 * the caller's location unless 0 <= from <= to <= len, so no byte outside
 * `s` is ever read. */
LughaString *lugha_rt_str_slice(const LughaString *s, int64_t from, int64_t to, const char *file,
                                int64_t line, int64_t col) {
    if (from < 0 || from > to || to > s->len) {
        panic_format("slice out of bounds: from %" PRId64 " to %" PRId64
                     " of a string of length %" PRId64 " at %s:%" PRId64 ":%" PRId64,
                     from, to, s->len, file, line, col);
    }
    int64_t len = to - from;
    LughaString *out = lugha_rt_alloc((int64_t)sizeof(LughaString) + len + 1);
    out->len = len;
    memcpy(out->bytes, s->bytes + from, (size_t)len);
    out->bytes[len] = '\0';
    return out;
}

/* `a == b` for strings compares contents; 1 or 0. */
int32_t lugha_rt_str_eq(const LughaString *a, const LughaString *b) {
    return a->len == b->len && memcmp(a->bytes, b->bytes, (size_t)a->len) == 0;
}

/* `a < b` and friends for strings: bytewise, as unsigned
 * values, and a proper prefix is smaller. -1, 0 or 1. Reads only `len` bytes
 * of each, never relying on the terminating NUL. */
int32_t lugha_rt_str_cmp(const LughaString *a, const LughaString *b) {
    size_t shorter = (size_t)(a->len < b->len ? a->len : b->len);
    int order = memcmp(a->bytes, b->bytes, shorter);
    if (order != 0) {
        return order < 0 ? -1 : 1;
    }
    return a->len < b->len ? -1 : a->len > b->len ? 1 : 0;
}
