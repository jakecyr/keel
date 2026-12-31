/* Records and variants own their fields. Generic functions pass these same
   tagged cells by value. A read parameter never drops its borrowed cell. */
typedef struct KData KData;
typedef struct {
    enum { K_EMPTY, K_CHANNEL, K_FLOAT, K_INT, K_BOOL, K_TEXT, K_LIST, K_OPTION, K_RESULT, K_TEXT_RESULT, K_DATA } kind;
    union {
        int64_t integer;
        double real;
        bool boolean;
        KText text;
        KList list;
        KChannel channel;
        KOption option;
        KResult result;
        KTextResult text_result;
        KData *data;
    } as;
} KField;
struct KData {
    size_t tag, count;
    KField fields[];
};
static KField k_data(size_t tag, size_t count) {
    if (count > (SIZE_MAX - sizeof(KData)) / sizeof(KField)) k_fail("allocation_limit", 0);
    KData *data = calloc(1, sizeof(KData) + count * sizeof(KField));
    if (!data) k_fail("allocation_failed", 0);
    data->tag = tag;
    data->count = count;
    return (KField){.kind=K_DATA, .as.data=data};
}
static KField k_field_move(KField *v) {
    KField out = *v;
    *v = (KField){0};
    return out;
}
static void k_field_drop(KField *v) {
    switch (v->kind) {
    case K_TEXT: k_drop(&v->as.text); break;
    case K_CHANNEL: k_channel_drop(&v->as.channel); break;
    case K_LIST: k_list_drop(&v->as.list); break;
    case K_RESULT: k_result_drop(&v->as.result); break;
    case K_TEXT_RESULT: k_text_result_drop(&v->as.text_result); break;
    case K_DATA:
        for (size_t i = 0; i < v->as.data->count; ++i)
            k_field_drop(&v->as.data->fields[i]);
        free(v->as.data);
        break;
    default: break;
    }
    *v = (KField){0};
}
static KField k_field_clone(KField v) {
    KField out = v;
    switch (v.kind) {
    case K_TEXT: out.as.text = k_clone(v.as.text); break;
    case K_CHANNEL: out.as.channel.storage = k_list_clone(v.as.channel.storage); break;
    case K_LIST: out.as.list = k_list_clone(v.as.list); break;
    case K_RESULT:
        if (!v.as.result.ok) out.as.result.error = k_clone(v.as.result.error);
        break;
    case K_TEXT_RESULT:
        out.as.text_result = v.as.text_result.ok ? k_text_ok(k_clone(v.as.text_result.value))
                                                 : k_text_err(k_clone(v.as.text_result.error));
        break;
    case K_DATA:
        out = k_data(v.as.data->tag, v.as.data->count);
        for (size_t i = 0; i < v.as.data->count; ++i)
            out.as.data->fields[i] = k_field_clone(v.as.data->fields[i]);
        break;
    default: break;
    }
    return out;
}
static bool k_field_equal(KField a, KField b) {
    if (a.kind != b.kind) return false;
    switch (a.kind) {
    case K_FLOAT: return a.as.real == b.as.real;
    case K_INT: return a.as.integer == b.as.integer;
    case K_BOOL: return a.as.boolean == b.as.boolean;
    case K_TEXT: return k_equal(a.as.text, b.as.text);
    case K_CHANNEL: return k_channel_equal(a.as.channel,b.as.channel);
    case K_LIST: return k_list_equal(a.as.list, b.as.list);
    case K_OPTION: return k_option_equal(a.as.option, b.as.option);
    case K_RESULT: return k_result_equal(a.as.result, b.as.result);
    case K_TEXT_RESULT: return k_text_result_equal(a.as.text_result, b.as.text_result);
    case K_DATA:
        if (a.as.data->tag != b.as.data->tag || a.as.data->count != b.as.data->count) return false;
        for (size_t i = 0; i < a.as.data->count; ++i)
            if (!k_field_equal(a.as.data->fields[i], b.as.data->fields[i])) return false;
        return true;
    default: return true;
    }
}
static int64_t k_field_summary(KField a) {
    switch (a.kind) {
    case K_FLOAT: return k_float_bits(a.as.real);
    case K_INT: return a.as.integer;
    case K_BOOL: return a.as.boolean;
    case K_TEXT: return (int64_t)a.as.text.len;
    case K_CHANNEL: return k_channel_len(a.as.channel);
    case K_LIST: return (int64_t)a.as.list.len;
    case K_OPTION: return a.as.option.some;
    case K_RESULT: return a.as.result.ok;
    case K_TEXT_RESULT: return a.as.text_result.ok;
    default: return 0;
    }
}
static int k_field_format(KField a) {
    switch (a.kind) {
    case K_FLOAT: return 6;
    case K_INT: return 0;
    case K_BOOL: return 1;
    case K_TEXT: return 2;
    case K_CHANNEL: case K_LIST: return 3;
    case K_OPTION: return 4;
    case K_RESULT: case K_TEXT_RESULT: return 5;
    default: return -1;
    }
}
#undef k_drop
#undef k_move
#define k_drop(value) _Generic((value), KText*: k_drop, KChannel*: k_channel_drop, KList*: k_list_drop, KResult*: k_result_drop, KTextResult*: k_text_result_drop, KField*: k_field_drop)(value)
#define k_move(value) _Generic((value), KText*: k_move, KChannel*: k_channel_move, KList*: k_list_move, KResult*: k_result_move, KTextResult*: k_text_result_move, KField*: k_field_move)(value)
